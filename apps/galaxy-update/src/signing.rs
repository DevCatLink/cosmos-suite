//! Updates through GitHub, in three steps, so that the signing key never leaves the PC that has it:
//!
//! 1. `prepare` (where the apps are built, no key): puts a release into a folder that is a copy of the
//!    branch `updates` and writes the new list as `<list>.pending`. Installed apps don't read that file.
//! 2. `waiting` + `sign` (the PC with the key, in the window or with `--sign-updates`): fetches the
//!    pending lists from GitHub, shows what changes, and signs exactly those bytes. The result is a line
//!    of text without secrets.
//! 3. `finish` (where step 1 ran): checks that line against the public key and puts the lists in place.

use std::path::Path;

use crate::error::{Error, Result};
use crate::manifest::{self, Manifest};
use crate::paths::{self, Paths};
use crate::publish::{self, Options};
use crate::transport::{self, Transport, Web};
use crate::version;

/// GitHub refuses files of 100 MB and more.
const MAX_FILE: u64 = 95_000_000;
const TAG: &str = "cosmos-updates";
/// The word for each list in the signed line.
const LISTS: [(&str, &str); 2] = [("arm64", manifest::PLATFORM_WINDOWS_ARM64), ("x64", manifest::PLATFORM_WINDOWS_X64)];

fn failed<T>(m: impl Into<String>) -> Result<T> { Err(Error::Failed(m.into())) }
fn pending_name(channel: &str, list: &str) -> String { format!("{channel}/{list}.pending") }

/// The list in the folder that installed apps read now, checked.
fn signed_list(root: &Path, channel: &str, list: &str, public: &[u8; 32]) -> Result<Option<Manifest>> {
    let f = root.join(channel).join(transport::signed_name(list));
    if !f.exists() { return Ok(None); }
    let (bytes, sig) = transport::split_signed(&std::fs::read(f)?)?;
    manifest::parse_verified(&bytes, &sig, public).map(Some)
}

// ---------------------------------------------------------------- 1: prepare

/// Put a release into `root` and into the pending list. False = that version is already in the list.
pub fn prepare(p: &Paths, root: &Path, o: &Options, log: &mut dyn FnMut(&str)) -> Result<bool> { prepare_with(p, root, o, manifest::PUBLIC_KEY, log) }

pub fn prepare_with(p: &Paths, root: &Path, o: &Options, public: &[u8; 32], log: &mut dyn FnMut(&str)) -> Result<bool> {
    if !LISTS.iter().any(|(_, platform)| *platform == o.platform) { return failed("Only Windows apps are published through GitHub."); }
    let list = manifest::list_name(&o.platform);
    let (files, rel) = publish::release_of(p, o, log)?;
    let pending = root.join(pending_name(&o.channel, list));
    let mut m = if pending.exists() { manifest::parse(&std::fs::read(&pending)?)? }
        else { signed_list(root, &o.channel, list, public)?.unwrap_or_else(|| Manifest::empty(&o.channel)) };
    if let Some(cur) = m.find(&o.app, &o.platform) {
        if cur.version == o.version { return Ok(false); }
        if !version::newer(&o.version, &cur.version) { return failed(format!("{} {} is already published; {} is older.", o.app, cur.version, o.version)); }
    }
    let dir = root.join(&o.channel).join(&rel.dir);
    if dir.exists() { return failed(format!("{} is already there. A published version never changes: raise the version.", dir.display())); }
    if let Some(f) = rel.files.iter().find(|f| f.size > MAX_FILE) { return failed(format!("{} is too large for GitHub.", f.path)); }
    for ((from, _), f) in files.iter().zip(&rel.files) {
        let to = dir.join(&f.path);
        if let Some(d) = to.parent() { std::fs::create_dir_all(d)?; }
        std::fs::copy(from, &to)?;
        if !manifest::file_matches(&to, f) { return failed(format!("{} changed while it was copied.", f.path)); }
    }
    m.upsert(rel);
    m.updated = paths::now_secs();
    paths::write_atomic(&pending, &m.to_bytes())?;
    Ok(true)
}

// ---------------------------------------------------------------- 2: look and sign (needs the key)

#[derive(Clone, Debug, PartialEq)]
pub struct Change { pub name: String, /** None = new on GitHub. */ pub from: Option<String>, /** None = no longer offered. */ pub to: Option<String> }

/// A pending list, exactly as it was fetched.
#[derive(Clone, Debug, PartialEq)]
pub struct Waiting { pub platform: &'static str, pub changes: Vec<Change>, bytes: Vec<u8> }

/// `A1B2-C3D4-E5F6-0718`: the start of the SHA-256 of the pending lists, to compare with the number
/// that came with the request to sign.
pub fn check_number(w: &[Waiting]) -> String { number(w.iter().map(|w| w.bytes.as_slice())) }

fn number<'a>(lists: impl Iterator<Item = &'a [u8]>) -> String {
    let all: String = lists.map(manifest::sha256_hex).collect();
    let h = manifest::sha256_hex(all.as_bytes()).to_uppercase();
    h.as_bytes()[..16].chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// The key on this PC, if it's the one the apps trust.
fn trusted_key(p: &Paths, public: &[u8; 32]) -> Option<[u8; 32]> {
    publish::load_key(&p.publish().join(publish::KEY)).ok().flatten().filter(|seed| &manifest::public_from_seed(seed) == public)
}
pub fn can_sign(p: &Paths) -> bool { trusted_key(p, manifest::PUBLIC_KEY).is_some() }

fn changes(old: Option<&Manifest>, new: &Manifest) -> Vec<Change> {
    let old = old.map(|m| m.releases.as_slice()).unwrap_or_default();
    let mut v: Vec<Change> = new.releases.iter().filter_map(|r| {
        let from = old.iter().find(|x| x.app == r.app && x.platform == r.platform);
        (from != Some(r)).then(|| Change { name: crate::suite::display_name(&r.app), from: from.map(|x| x.version.clone()), to: Some(r.version.clone()) })
    }).collect();
    v.extend(old.iter().filter(|x| new.find(&x.app, &x.platform).is_none()).map(|x| Change { name: crate::suite::display_name(&x.app), from: Some(x.version.clone()), to: None }));
    v
}

/// What a fetched pending list would change; None = it's what is signed already.
fn waiting_in(channel: &str, platform: &'static str, bytes: Vec<u8>, signed: Option<(Vec<u8>, String)>, public: &[u8; 32]) -> Result<Option<Waiting>> {
    let m = manifest::parse(&bytes)?;
    if m.channel != channel || m.releases.iter().any(|r| r.platform != platform) { return Err(Error::BadManifest("it belongs to another channel or processor".into())); }
    let old = match &signed { Some((b, s)) => Some(manifest::parse_verified(b, s, public)?), None => None };
    // GitHub's servers may still hand out the pending list some minutes after it was put in place
    if signed.is_some_and(|(b, _)| b == bytes) || old.as_ref().is_some_and(|o| o.updated > m.updated) { return Ok(None); }
    Ok(Some(Waiting { platform, changes: changes(old.as_ref(), &m), bytes }))
}

/// The lists on GitHub that wait for a signature. Empty on a PC without the key.
pub fn waiting(p: &Paths, web: &Web, channel: &str) -> Result<Vec<Waiting>> {
    if !can_sign(p) || !web.github() { return Ok(vec![]); }
    let mut v = vec![];
    for (_, platform) in LISTS {
        let list = manifest::list_name(platform);
        let Some(bytes) = crate::web::get(web, &pending_name(channel, list), 16 << 20)? else { continue };
        v.extend(waiting_in(channel, platform, bytes, Transport::Web(web.clone()).fetch_list(channel, list)?, manifest::PUBLIC_KEY)?);
    }
    Ok(v)
}

/// The line to hand back. It holds signatures only, nothing secret.
pub fn sign(p: &Paths, w: &[Waiting]) -> Result<String> { sign_with(p, w, manifest::PUBLIC_KEY) }

pub fn sign_with(p: &Paths, w: &[Waiting], public: &[u8; 32]) -> Result<String> {
    let Some(seed) = trusted_key(p, public) else { return failed("This PC doesn't have the key that signs your updates.") };
    if w.is_empty() { return failed("No updates are waiting for a signature."); }
    let words: Vec<String> = w.iter().filter_map(|w| LISTS.iter().find(|(_, x)| *x == w.platform).map(|(word, _)| format!("{word}={}", manifest::sign(&w.bytes, &seed)))).collect();
    Ok(format!("{TAG} {}", words.join(" ")))
}

// ---------------------------------------------------------------- 3: finish

/// Which pending lists are in the folder, with their check number: what to tell the owner.
pub fn pending(root: &Path, channel: &str) -> Result<Option<String>> {
    let mut v = vec![];
    for (_, platform) in LISTS {
        let f = root.join(pending_name(channel, manifest::list_name(platform)));
        if f.exists() { v.push(std::fs::read(f)?); }
    }
    Ok((!v.is_empty()).then(|| number(v.iter().map(Vec::as_slice))))
}

/// Put the signed lists in place and clear away versions neither the new nor the previous list names.
/// All of them or none: every pending list needs its signature.
pub fn finish(root: &Path, channel: &str, line: &str, log: &mut dyn FnMut(&str)) -> Result<()> { finish_with(root, channel, line, manifest::PUBLIC_KEY, log) }

pub fn finish_with(root: &Path, channel: &str, line: &str, public: &[u8; 32], log: &mut dyn FnMut(&str)) -> Result<()> {
    if !manifest::valid_channel(channel) { return failed("The channel is stable or beta."); }
    let given: Vec<(&str, &str)> = line.split_whitespace().filter_map(|w| w.split_once('=')).collect();
    let mut ready = vec![];
    for (word, platform) in LISTS {
        let list = manifest::list_name(platform);
        let f = root.join(pending_name(channel, list));
        if !f.exists() { continue; }
        let bytes = std::fs::read(&f)?;
        let Some((_, sig)) = given.iter().find(|(w, _)| *w == word) else { return failed(format!("The signature for {word} is missing.")) };
        let m = manifest::parse_verified(&bytes, sig, public)?;
        for r in &m.releases {
            for x in &r.files {
                if !manifest::file_matches(&root.join(channel).join(&r.dir).join(&x.path), x) { return failed(format!("{}/{} isn't the file in the signed list.", r.dir, x.path)); }
            }
        }
        ready.push((word, list, f, m, bytes, sig.to_string()));
    }
    if ready.is_empty() { return failed("No updates are waiting for a signature."); }
    let t = Transport::Local(root.to_path_buf());
    for (word, list, pending, new, bytes, sig) in ready {
        let old = signed_list(root, channel, list, public)?;
        t.put_manifest(channel, list, &bytes, &sig)?;
        std::fs::remove_file(&pending)?;
        // the previous version stays: GitHub's servers may hand out the old list for some more minutes
        for r in old.iter().flat_map(|m| &m.releases) {
            let app = root.join(channel).join(&r.app);
            let keep: Vec<String> = [Some(r), new.find(&r.app, &r.platform)].into_iter().flatten().filter_map(|r| r.dir.rsplit('/').next().map(String::from)).collect();
            for e in std::fs::read_dir(&app).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if keep.contains(&name) || !of_platform(&name, &r.platform) { continue; }
                std::fs::remove_dir_all(e.path())?;
                log(&format!("Removed the old version {}/{name}.", r.app));
            }
        }
        log(&format!("{word}: {} apps are in the signed list.", new.releases.len()));
    }
    Ok(())
}

/// `1.0.1` is ARM64, `1.0.1-x64` is x64.
fn of_platform(folder: &str, platform: &str) -> bool {
    let suffix = manifest::dir_suffix(platform);
    folder.strip_suffix(suffix).is_some_and(|v| version::valid(v) && !(suffix.is_empty() && ["-x64", "-android"].iter().any(|x| v.ends_with(x))))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: [u8; 32] = [42; 32];

    #[test]
    fn prepare_sign_finish() {
        let d = std::env::temp_dir().join(format!("gu-sign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let public = manifest::public_from_seed(&SEED);
        // the builder has no key, the owner's PC has it
        let (builder, owner, root, src) = (Paths::at(d.join("builder")), Paths::at(d.join("owner")), d.join("updates"), d.join("build"));
        std::fs::create_dir_all(owner.publish()).unwrap();
        std::fs::write(owner.publish().join(publish::KEY), manifest::hex(&SEED)).unwrap();
        std::fs::create_dir_all(src.join("licences")).unwrap();
        std::fs::write(src.join("licences/unrar.txt"), "licence").unwrap();
        let prepare = |v: &str, platform: &str, content: &str| {
            std::fs::write(src.join("GalaxyFiles.exe"), content).unwrap();
            let o = Options { source: src.clone(), app: "Files".into(), version: v.into(), channel: "stable".into(), platform: platform.into(), notes: "n".into(), package: None, version_code: None, force: false, complete: true };
            prepare_with(&builder, &root, &o, &public, &mut |_| {})
        };
        // what the owner's PC sees on GitHub
        let look = || -> Vec<Waiting> {
            LISTS.iter().filter_map(|(_, platform)| {
                let list = manifest::list_name(platform);
                let bytes = std::fs::read(root.join(pending_name("stable", list))).ok()?;
                let signed = std::fs::read(root.join("stable").join(transport::signed_name(list))).ok().map(|b| transport::split_signed(&b).unwrap());
                waiting_in("stable", platform, bytes, signed, &public).unwrap()
            }).collect()
        };
        let installed_apps_see = |v: &str| {
            let t = Transport::Local(root.clone());
            let (b, s) = t.fetch_list("stable", "manifest-x64.json").unwrap().unwrap();
            assert_eq!(manifest::parse_verified(&b, &s, &public).unwrap().find("Files", manifest::PLATFORM_WINDOWS_X64).unwrap().version, v);
        };
        let (x64, arm) = (manifest::PLATFORM_WINDOWS_X64, manifest::PLATFORM_WINDOWS_ARM64);

        assert!(prepare("1.0.0", x64, "x1").unwrap() && prepare("1.0.0", arm, "a1").unwrap());
        assert!(!prepare("1.0.0", x64, "x1 built again").unwrap(), "the same version isn't prepared twice");
        assert!(prepare("0.9.0", x64, "older").is_err());
        assert!(!builder.publish().join(publish::KEY).exists() && !root.join("stable/manifest-x64.json").exists(), "nothing is offered before it is signed");
        let w = look();
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].changes, [Change { name: crate::suite::display_name("Files"), from: None, to: Some("1.0.0".into()) }]);
        assert_eq!(Some(check_number(&w)), pending(&root, "stable").unwrap());
        assert_eq!(check_number(&w).len(), 19);

        // only the right key signs, and only its signature counts
        assert!(sign_with(&builder, &w, &public).is_err());
        let line = sign_with(&owner, &w, &public).unwrap();
        assert!(!line.contains(&manifest::hex(&SEED)));
        for bad in ["", "cosmos-updates", &line.replace("arm64=", "x64="), line.rsplit_once(' ').unwrap().0] { assert!(finish_with(&root, "stable", bad, &public, &mut |_| {}).is_err(), "{bad}"); }
        assert!(!root.join("stable/manifest.json").exists(), "both lists or none");
        finish_with(&root, "stable", &line, &public, &mut |_| {}).unwrap();
        installed_apps_see("1.0.0");
        assert!(pending(&root, "stable").unwrap().is_none() && look().is_empty());

        // the next rounds: the previous version stays, the one before goes, the other processor's isn't touched
        for (v, c) in [("1.1.0", "x2"), ("1.2.0", "x3")] {
            assert!(prepare(v, x64, c).unwrap());
            let w = look();
            assert_eq!((w.len(), w[0].changes.len()), (1, 1));
            finish_with(&root, "stable", &sign_with(&owner, &w, &public).unwrap(), &public, &mut |_| {}).unwrap();
            installed_apps_see(v);
        }
        let mut left: Vec<String> = std::fs::read_dir(root.join("stable/Files")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["1.0.0", "1.1.0-x64", "1.2.0-x64"]);

        // a file changed after signing, or a list changed after looking, isn't published
        assert!(prepare("1.3.0", x64, "x4").unwrap());
        let line = sign_with(&owner, &look(), &public).unwrap();
        let exe = root.join("stable/Files/1.3.0-x64/GalaxyFiles.exe");
        std::fs::write(&exe, "xx").unwrap();
        assert!(finish_with(&root, "stable", &line, &public, &mut |_| {}).is_err());
        std::fs::write(&exe, "x4").unwrap();
        assert!(prepare("1.4.0", x64, "x5").unwrap());
        assert!(matches!(finish_with(&root, "stable", &line, &public, &mut |_| {}), Err(Error::BadSignature)));
        installed_apps_see("1.2.0");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
