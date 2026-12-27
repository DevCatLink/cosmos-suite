//! `GalaxyUpdate --publish` (on the laptop): hash a release folder, add it to the channel's
//! manifest (keeping every other app's entry), sign the manifest with the laptop's key, upload.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};
use crate::manifest::{self, FileEntry, Manifest, Release};
use crate::paths::{self, Paths};
use crate::{privacy, sys};
use crate::transport::Transport;
use crate::version;

pub struct Options {
    /// A release folder (Windows) or a single .apk (Android).
    pub source: PathBuf,
    pub app: String,
    pub version: String,
    pub channel: String,
    pub platform: String,
    pub notes: String,
    pub package: Option<String>,
    pub version_code: Option<u64>,
    /// Allow publishing a version that isn't newer than the one on the server.
    pub force: bool,
    /// Stop when the folder holds anything that isn't part of the release, instead of leaving it out.
    pub complete: bool,
}

pub(crate) const KEY: &str = "signing.key";
/// Signs dry runs on a PC without the real key, so that a dry run never puts a `signing.key` there.
const DRY_RUN_KEY: &str = "dry-run.key";

pub(crate) fn load_key(f: &Path) -> Result<Option<[u8; 32]>> {
    if !f.exists() { return Ok(None); }
    let text = std::fs::read_to_string(f)?;
    manifest::unhex(text.trim()).and_then(|b| b.try_into().ok()).map(Some)
        .ok_or_else(|| Error::Failed(format!("{} is damaged.", f.display())))
}

/// A new key, readable by the user only.
fn create_key(f: &Path) -> Result<[u8; 32]> {
    let mut seed = [0u8; 32];
    sys::random(&mut seed)?;
    // create empty, lock it down, then write the secret into the protected file
    std::fs::write(f, b"")?;
    sys::owner_only(f)?;
    std::fs::write(f, manifest::hex(&seed))?;
    Ok(seed)
}

/// The key to sign with. A new one is made only while the server has no updates at all: installed apps
/// refuse everything signed with another key. Every list counts, not just the one about to change,
/// because the first ARM64 release finds no list of its own next to a full x64 one.
fn signing_key(p: &Paths, t: &Transport, dry_run: bool, o: &Options, log: &mut dyn FnMut(&str)) -> Result<[u8; 32]> {
    let dir = p.publish();
    let own = load_key(&dir.join(KEY))?;
    if own.is_none() && dry_run {
        log("This PC has no signing key: this dry run is signed with a key of its own.");
        let f = dir.join(DRY_RUN_KEY);
        return match load_key(&f)? { Some(seed) => Ok(seed), None => create_key(&f) };
    }
    let public = own.map(|seed| manifest::public_from_seed(&seed));
    let mut channels = vec!["stable", "beta", o.channel.as_str()];
    channels.sort();
    channels.dedup();
    for channel in channels {
        for list in [manifest::list_name(manifest::PLATFORM_WINDOWS_ARM64), manifest::list_name(manifest::PLATFORM_WINDOWS_X64)] {
            let Some((bytes, sig)) = t.fetch_list(channel, list)? else { continue };
            match &public {
                None => return Err(Error::Failed("Nothing was published: this PC doesn't have the key that signs your updates, and the server already has some. No new key was made, because your PCs would refuse updates signed with it. Publish from the PC that has the key, or bring its key here first.".into())),
                Some(k) => check_signature(&bytes, &sig, k, o)?,
            }
        }
    }
    if let Some(seed) = own { return Ok(seed); }
    let seed = create_key(&dir.join(KEY))?;
    let public = manifest::public_from_seed(&seed);
    std::fs::write(dir.join("update_public.key"), public)?;
    std::fs::write(dir.join("update_public.txt"), manifest::hex(&public))?;
    log(&format!("Created the signing key in {} (only you can read it).", dir.display()));
    Ok(seed)
}

/// `--force` replaces another key's signature only once this program was itself rebuilt with the new key.
fn check_signature(bytes: &[u8], sig: &str, public: &[u8; 32], o: &Options) -> Result<()> {
    if manifest::verify(bytes, sig, public).is_ok() || (o.force && public == manifest::PUBLIC_KEY) { return Ok(()); }
    Err(Error::Failed("Nothing was published: the updates on the server are signed with another key than the one on this PC, so your PCs would refuse this one. Publish from the PC that has the right key, or bring its key here first.".into()))
}

/// The only subfolders that ship: (app, folder, files; `*.txt` = every text file in it, `*.dll` = every library).
const SUBFOLDERS: &[(&str, &str, &[&str])] = &[
    // German dictionary and rules, and the licences of the dictionaries and libraries
    ("Write", "german", &["de.aff", "de.dic", "de_rules.bin", "de_tokenizer.bin"]),
    ("Write", "licences", &["*.txt"]),
    // the licences of UnRAR and of the virtual display driver
    ("Files", "licences", &["*.txt"]),
    ("Display", "licences", &["*.txt"]),
    // the package identity the taskbar needs for some Windows features
    ("Taskbar", "identity", &["install-identity.ps1", "AppxManifest.xml"]),
    // Microsoft's C# compiler, for the programs the local AI writes
    ("Chat", "csharp", &["*.dll", "csc.exe", "csc.exe.config", "Support.cs", "app.manifest", "ThirdPartyNotices.rtf"]),
    ("Taskbar", "identity/Assets", &["Square44x44Logo.png", "Square150x150Logo.png", "StoreLogo.png"]),
];

/// An app's own files, by name (`rel` with `/`): its program (and its helper programs), the libraries next to it, the how-to
/// and the licence texts (with the source archive a GPL app has to offer), and the few subfolders
/// above. Anything else in the folder (backups, older or waiting builds, scripts, logs, other
/// folders) stays on this PC.
pub fn is_release_file(rel: &str, app: &str) -> bool {
    let n = rel.to_lowercase();
    if n.starts_with('.') || n.contains("backup") || n.contains(".old") || n.contains(".new.") { return false; }
    if let Some((dir, name)) = n.rsplit_once('/') {
        return SUBFOLDERS.iter().any(|(a, d, files)| *a == app && d.eq_ignore_ascii_case(dir)
            && files.iter().any(|f| f.eq_ignore_ascii_case(name) || f.strip_prefix('*').is_some_and(|end| name.ends_with(end))));
    }
    let exe = format!("galaxy{}", app.to_lowercase());
    if [".exe", ".com", ".apk"].iter().any(|e| n == format!("{exe}{e}")) || n.ends_with(".dll") { return true; }
    if crate::suite::helpers(app).iter().chain(crate::suite::guards(app)).chain(crate::suite::extras(app)).any(|h| h.eq_ignore_ascii_case(&n)) { return true; }
    if n == format!("{exe}-source.tar.gz") || n == format!("{exe}-source.zip") { return true; }
    matches!(n.as_str(), "how to use.md" | "hosting.md" | "source.txt")
        || (n.ends_with(".txt") && (n.contains("license") || n.starts_with("third-party") || n.starts_with("notice")))
}

/// A folder that holds release files of this app (`identity` because of `identity/Assets`).
fn is_release_folder(rel: &str, app: &str) -> bool {
    let n = rel.to_lowercase();
    SUBFOLDERS.iter().any(|(a, d, _)| { let d = d.to_lowercase(); *a == app && (d == n || d.starts_with(&format!("{n}/"))) })
}

/// The Windows platform a program file was built for (None: not a program, or another processor).
fn platform_of(path: &Path) -> Result<Option<&'static str>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let (mut dos, mut pe) = ([0u8; 64], [0u8; 6]);
    if f.read_exact(&mut dos).is_err() || &dos[..2] != b"MZ" { return Ok(None); }
    f.seek(SeekFrom::Start(u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]).into()))?;
    if f.read_exact(&mut pe).is_err() || &pe[..4] != b"PE\0\0" { return Ok(None); }
    Ok(match u16::from_le_bytes([pe[4], pe[5]]) {
        0xAA64 => Some(manifest::PLATFORM_WINDOWS_ARM64),
        0x8664 => Some(manifest::PLATFORM_WINDOWS_X64),
        _ => None,
    })
}

/// The last Cosmos Taskbar that came without GalaxyShellGuard.exe.
const LAST_WITHOUT_GUARD: &str = "0.3.27";

fn collect(o: &Options, log: &mut dyn FnMut(&str)) -> Result<Vec<(PathBuf, String)>> {
    let source = &o.source;
    if source.is_file() { // one file (an APK)
        let name = source.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return Ok(vec![(source.to_path_buf(), name)]);
    }
    let android = o.platform == manifest::PLATFORM_ANDROID;
    let (mut out, mut left) = (vec![], vec![]);
    let mut dirs = vec![(source.clone(), String::new())];
    while let Some((dir, prefix)) = dirs.pop() {
        for e in std::fs::read_dir(&dir)? {
            let path = e?.path();
            let rel = format!("{prefix}{}", path.file_name().unwrap_or_default().to_string_lossy());
            if path.is_dir() {
                if !android && is_release_folder(&rel, &o.app) { dirs.push((path, format!("{rel}/"))); } else { left.push(format!("{rel}/")); }
            } else if if android { rel.to_lowercase().ends_with(".apk") } else { is_release_file(&rel, &o.app) } { out.push((path, rel)); }
            else { left.push(rel); }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    left.sort();
    if o.complete && !left.is_empty() {
        return Err(Error::Failed(format!("Nothing was published: --complete is set, but these aren't part of the release: {}.", left.join(", "))));
    }
    if !left.is_empty() { log(&format!("Not part of the release, left out: {}", left.join(", "))); }
    if out.is_empty() { return Err(Error::Failed(format!("{} has no release files.", source.display()))); }
    let exe = paths::exe_name(&o.app);
    if !android && !out.iter().any(|(_, n)| n.eq_ignore_ascii_case(&exe)) {
        return Err(Error::Failed(format!("{exe} isn't in {}.", source.display())));
    }
    if let Some(g) = crate::suite::guards(&o.app).iter().find(|g| !android && version::newer(&o.version, LAST_WITHOUT_GUARD) && !out.iter().any(|(_, n)| n.eq_ignore_ascii_case(g))) {
        return Err(Error::Failed(format!("Nothing was published: {g} isn't in {}. It belongs to every {} from 0.3.28 on.", source.display(), crate::suite::display_name(&o.app))));
    }
    // a build for the other processor can't even start, so the app couldn't take the update back
    for (path, n) in out.iter().filter(|(_, n)| !android && (n.eq_ignore_ascii_case(&exe) || n.eq_ignore_ascii_case("libunwind.dll") || crate::suite::helpers(&o.app).iter().chain(crate::suite::guards(&o.app)).chain(crate::suite::extras(&o.app)).any(|h| h.eq_ignore_ascii_case(n)))) {
        if let Some(built) = platform_of(path)? && built != o.platform {
            return Err(Error::Failed(format!("Nothing was published: {n} is built for {built}, not for {}.", o.platform)));
        }
    }
    for (_, r) in &out {
        if !manifest::valid_rel_path(r) { return Err(Error::Failed(format!("\"{r}\": file names may only use letters, digits, spaces, dots, dashes and underscores."))); }
    }
    Ok(out)
}

/// The server disk is nearly full: keep only the new and the previous release of this app
/// (same platform) on the server. Failures here don't undo the publish.
fn prune(t: &Transport, o: &Options, new_dir: &str, previous: Option<&str>, log: &mut dyn FnMut(&str)) {
    let keep: Vec<&str> = [Some(new_dir), previous].into_iter().flatten().filter_map(|d| d.rsplit('/').next()).collect();
    let suffix = manifest::dir_suffix(&o.platform);
    let Ok(names) = t.list_dir(&format!("{}/{}", o.channel, o.app)) else { return };
    for name in names {
        // only this platform's folders: "1.0.1" (ARM64), "1.0.1-android", "1.0.1-x64"
        let Some(ver) = name.strip_suffix(suffix) else { continue };
        let other = ["-android", "-x64"].iter().any(|x| *x != suffix && ver.ends_with(x));
        if other || !version::valid(ver) || keep.contains(&name.as_str()) { continue; }
        match t.remove_release_dir(&format!("{}/{}/{name}", o.channel, o.app)) {
            Ok(()) => log(&format!("Removed the old version {name} from the server.")),
            Err(e) => log(&format!("Couldn't remove the old version {name}: {e}")),
        }
    }
}

/// The server's update list, checked: signed with this PC's key, and without this version or a newer one.
fn current_list(t: &Transport, o: &Options, list: &str, public: &[u8; 32], log: &mut dyn FnMut(&str)) -> Result<Manifest> {
    let m = match t.fetch_list(&o.channel, list)? {
        None => { log("No update list yet: starting a new one."); Manifest::empty(&o.channel) }
        Some((bytes, sig)) => {
            check_signature(&bytes, &sig, public, o)?;
            manifest::parse(&bytes)?
        }
    };
    if let Some(cur) = m.find(&o.app, &o.platform) && !version::newer(&o.version, &cur.version) && !o.force {
        return Err(Error::Failed(format!("The server already has {} {}. Raise the version (or use --force).", crate::suite::display_name(&o.app), cur.version)));
    }
    Ok(m)
}

fn check_names(o: &Options) -> Result<()> {
    if !manifest::valid_app(&o.app) { return Err(Error::Failed(format!("\"{}\" isn't an app id (letters and digits, e.g. Video).", o.app))); }
    if !version::valid(&o.version) { return Err(Error::Failed(format!("\"{}\" isn't a version like 1.0.1.", o.version))); }
    if !manifest::valid_channel(&o.channel) { return Err(Error::Failed("The channel is stable or beta.".into())); }
    Ok(())
}

/// Two publishes at once would each write a list without the other's app.
fn take_turn(p: &Paths, log: &mut dyn FnMut(&str)) -> Result<std::fs::File> {
    std::fs::create_dir_all(p.publish())?;
    let turn = std::fs::File::create(p.publish().join("publishing.lock"))?;
    if turn.try_lock().is_err() { log("Waiting for another publish to finish…"); turn.lock()?; }
    Ok(turn)
}

/// The app's own files (where they are, and their release path), checked, and the list entry for them.
pub(crate) fn release_of(p: &Paths, o: &Options, log: &mut dyn FnMut(&str)) -> Result<(Vec<(PathBuf, String)>, Release)> {
    check_names(o)?;
    let files = collect(o, log)?;
    log("Checking the files for private details…");
    let check = privacy::Check::of_this_pc(p);
    check.text(&o.notes, "the release note")?;
    for (path, rel) in &files { check.file(path, rel)?; }

    let mut entries = vec![];
    for (path, rel) in &files {
        let size = std::fs::metadata(path)?.len();
        entries.push(FileEntry { path: rel.clone(), size, sha256: manifest::sha256_file(path)? });
    }
    let rel = Release {
        app: o.app.clone(), platform: o.platform.clone(), version: o.version.clone(),
        dir: manifest::release_dir(&o.app, &o.version, &o.platform), notes: o.notes.clone(), published: paths::now_secs(),
        files: entries, package: o.package.clone(), version_code: o.version_code,
    };
    Ok((files, rel))
}

/// Publish to an own server, or into a local folder.
pub fn publish(p: &Paths, t: &Transport, o: &Options, log: &mut dyn FnMut(&str)) -> Result<Release> {
    check_names(o)?;
    let _turn = take_turn(p, log)?;
    let (files, rel) = release_of(p, o, log)?;

    log("Checking the signing key…");
    let seed = signing_key(p, t, matches!(t, Transport::Local(_)), o, log)?;
    let public = manifest::public_from_seed(&seed);
    if &public != manifest::PUBLIC_KEY && p.publish().join(KEY).exists() {
        log("NOTE: the apps were built with a different public key, so they will ignore updates signed by this laptop");
        log(&format!("      until they're rebuilt with {} (see HOW TO USE.md).", p.publish().join("update_public.key").display()));
    }

    log("Downloading the current update list…");
    let list = manifest::list_name(&o.platform);
    current_list(t, o, list, &public, log)?;

    // files first, the list last: clients never see an entry whose files aren't there yet
    let mut dirs: Vec<String> = vec![format!("{}/{}", o.channel, o.app), format!("{}/{}", o.channel, rel.dir)];
    for f in &rel.files {
        if let Some((d, _)) = f.path.rsplit_once('/') { dirs.push(format!("{}/{}/{d}", o.channel, rel.dir)); }
    }
    dirs.sort();
    dirs.dedup();
    t.mkdirs(&dirs)?;
    let mut uploaded = vec![];
    for ((path, _), f) in files.iter().zip(&rel.files) {
        log(&format!("Uploading {} ({:.1} MB)…", f.path, f.size as f64 / 1_048_576.0));
        let r = format!("{}/{}/{}", o.channel, rel.dir, f.path);
        t.upload(path, &r)?;
        uploaded.push(r);
    }
    // the web server runs as another user: everything must be world-readable
    t.set_modes(&dirs, &uploaded)?;
    // the list as it is now, after the upload: every other app keeps its entry
    let mut m = current_list(t, o, list, &public, &mut |_| {})?;
    let previous = m.find(&o.app, &o.platform).map(|r| r.dir.clone());
    m.upsert(rel.clone());
    m.updated = paths::now_secs();
    let bytes = m.to_bytes();
    let sig = manifest::sign(&bytes, &seed);
    t.put_manifest(&o.channel, list, &bytes, &sig)?;
    prune(t, o, &rel.dir, previous.as_deref(), log);
    log(&format!("Published {} {} ({}) to {}.", crate::suite::display_name(&o.app), o.version, o.platform, o.channel));
    Ok(rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Book4 Edge before its keys arrive: only x64 releases on the server, an ARM64 one to publish.
    #[test]
    fn no_second_key_next_to_existing_updates() {
        let d = std::env::temp_dir().join(format!("gu-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (p, root) = (Paths::at(d.join("data")), d.join("www"));
        let t = Transport::Local(root.clone());
        std::fs::create_dir_all(p.publish()).unwrap();
        std::fs::create_dir_all(root.join("stable")).unwrap();
        let key = p.publish().join(KEY);
        let mut o = Options { source: d.clone(), app: "Video".into(), version: "2.0.0".into(), channel: "stable".into(), platform: manifest::PLATFORM_WINDOWS_ARM64.into(),
            notes: String::new(), package: None, version_code: None, force: false, complete: false };
        let go = |o: &Options| signing_key(&p, &t, false, o, &mut |_| {});
        let put = |list: &str, seed: &[u8; 32]| {
            let bytes = Manifest::empty("stable").to_bytes();
            std::fs::write(root.join("stable").join(list), &bytes).unwrap();
            std::fs::write(root.join("stable").join(format!("{list}.sig")), manifest::sign(&bytes, seed)).unwrap();
        };

        // no key here, updates there: refused with either list, on either channel, also with --force, and nothing is created
        for list in ["manifest-x64.json", "manifest.json"] {
            put(list, &[7; 32]);
            for (channel, force) in [("stable", false), ("beta", false), ("stable", true)] {
                (o.channel, o.force) = (channel.into(), force);
                let e = go(&o).unwrap_err().to_string();
                assert!(e.contains("doesn't have the key"), "{e}");
                assert!(!key.exists() && !p.publish().join("update_public.key").exists());
            }
            std::fs::remove_file(root.join("stable").join(list)).unwrap();
        }
        (o.channel, o.force) = ("stable".into(), false);

        // an empty server: the first key is made, and stays
        let own = go(&o).unwrap();
        assert_eq!(go(&o).unwrap(), own);
        assert_eq!(std::fs::read(p.publish().join("update_public.key")).unwrap(), manifest::public_from_seed(&own));
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600); }
        put("manifest-x64.json", &own);
        assert_eq!(go(&o).unwrap(), own);

        // a key that isn't the server's: refused, also with --force and when the signature is missing
        put("manifest-x64.json", &[7; 32]);
        for force in [false, true] { o.force = force; assert!(go(&o).unwrap_err().to_string().contains("signed with another key")); }
        put("manifest-x64.json", &own);
        std::fs::remove_file(root.join("stable/manifest-x64.json.sig")).unwrap();
        assert!(go(&o).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
