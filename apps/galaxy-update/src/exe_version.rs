//! Which version an app's exe really is, read from the file itself. `installed.json` is only
//! rewritten when the app starts, so after a build was swapped in by hand it can be stale.
//!
//! In order of trust:
//! 1. the VERSIONINFO resource (ProductVersion, else FileVersion), when the app's build embeds one;
//! 2. the exe is byte-for-byte a signed release's exe (its SHA-256), so it is that release's version;
//! 3. the version the app passes to the updater: Rust stores the literals of
//!    `galaxy_update::app_start("Gallery", env!("CARGO_PKG_VERSION"))` next to each other
//!    (`Gallery0.2.2`), and most apps show "Version 0.2.2" in their About section.
//!
//! Nothing is run: most Cosmos apps treat unknown arguments as a file to open.
//! Results are cached per file (size + modified time) in `Update\versions.json`.

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::manifest::{self, Release};
use crate::paths::{self, Paths};
use crate::version;

/// Where a version came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source { Resource, Release, Embedded }

/// A version number starting at `b[i]`: digits with 1–3 dots, optionally `-alpha|-beta|-rc[.N]`.
fn version_at(b: &[u8], i: usize) -> Option<String> {
    let mut j = i;
    let digits = |j: &mut usize| { let s = *j; while *j < b.len() && b[*j].is_ascii_digit() { *j += 1; } *j > s && *j - s <= 6 };
    if !digits(&mut j) { return None; }
    let mut dots = 0;
    while dots < 3 && j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() {
        j += 1;
        if !digits(&mut j) { return None; }
        dots += 1;
    }
    if dots == 0 { return None; }
    let core = j;
    for pre in [&b"-alpha"[..], b"-beta", b"-rc"] {
        if b[j..].starts_with(pre) {
            j += pre.len();
            if j + 1 < b.len() && b[j] == b'.' && b[j + 1].is_ascii_digit() { j += 1; digits(&mut j); }
            break;
        }
    }
    let s = String::from_utf8_lossy(&b[i..if j > core { j } else { core }]).into_owned();
    version::valid(&s).then_some(s)
}

fn find_all<'a>(hay: &'a [u8], needle: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let first = needle.first().copied().unwrap_or(0);
    (0..hay.len().saturating_sub(needle.len() - 1)).filter(move |&i| hay[i] == first && hay[i..].starts_with(needle))
}

fn utf16(s: &str) -> Vec<u8> { s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect() }

/// "0.2.2.0" → "0.2.2" (VERSIONINFO always has four numbers).
fn tidy(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() == 4 && parts[3] == "0" { parts[..3].join(".") } else { v.to_string() }
}

/// ProductVersion (or FileVersion) from the VERSIONINFO resource.
pub fn from_resource(b: &[u8]) -> Option<String> {
    for key in ["ProductVersion", "FileVersion"] {
        let mut needle = utf16(key);
        needle.extend_from_slice(&[0, 0]);
        for at in find_all(b, &needle) {
            // value after the key's NUL and the padding to 32 bits
            let mut i = at + needle.len();
            while i + 1 < b.len() && b[i] == 0 && b[i + 1] == 0 { i += 2; }
            let mut s = String::new();
            while i + 1 < b.len() && s.len() < 32 {
                let u = u16::from_le_bytes([b[i], b[i + 1]]);
                if u == 0 { break; }
                s.push(char::from_u32(u as u32).unwrap_or('?'));
                i += 2;
            }
            let s = tidy(s.trim());
            if version::valid(&s) { return Some(s); }
        }
    }
    None
}

/// The version the app hands to the updater, or its "Version x.y.z" text, if it's unambiguous.
pub fn from_text(app: &str, b: &[u8]) -> Option<String> {
    let distinct = |v: Vec<String>| { let mut v = v; v.sort(); v.dedup(); v };
    // `…\GalaxyStudio\Display` + an unrelated literal is a folder name, not app_start's id
    let direct = distinct(find_all(b, app.as_bytes()).filter(|&i| i == 0 || !matches!(b[i - 1], b'\\' | b'/'))
        .filter_map(|i| version_at(b, i + app.len())).collect());
    let about = distinct(find_all(b, b"Version ").filter_map(|i| version_at(b, i + 8)).collect());
    match (direct.as_slice(), about.as_slice()) {
        ([d], _) => Some(d.clone()),
        (ds, [a]) if ds.is_empty() || ds.contains(a) => Some(a.clone()),
        _ => None,
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct Entry { size: u64, modified: u64, sha256: String, resource: Option<String>, embedded: Option<String> }

fn cache_file(p: &Paths) -> std::path::PathBuf { crate::status::dir(p).join("versions.json") }

/// The exe's version and where it came from. `releases` = signed releases of this app the exe may
/// be (the server's and the downloaded one). Reads the whole file once per change (cached).
pub fn detect(p: &Paths, app: &str, exe: &Path, releases: &[&Release]) -> Option<(String, Source)> {
    let m = std::fs::metadata(exe).ok().filter(|m| m.is_file())?;
    let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let key = exe.to_string_lossy().to_lowercase();
    let mut cache: HashMap<String, Entry> = paths::read_json(&cache_file(p)).unwrap_or_default();
    let e = match cache.get(&key).filter(|e| e.size == m.len() && e.modified == modified) {
        Some(e) => e.clone(),
        None => {
            let b = std::fs::read(exe).ok()?;
            let e = Entry { size: m.len(), modified, sha256: manifest::sha256_hex(&b), resource: from_resource(&b), embedded: from_text(app, &b) };
            cache.retain(|k, _| Path::new(k).exists());
            cache.insert(key, e.clone());
            let _ = paths::write_json(&cache_file(p), &cache);
            e
        }
    };
    if let Some(v) = e.resource { return Some((v, Source::Resource)); }
    let name = exe.file_name().unwrap_or_default().to_string_lossy().to_string();
    for r in releases {
        if r.files.iter().any(|f| f.path.eq_ignore_ascii_case(&name) && f.size == e.size && f.sha256.eq_ignore_ascii_case(&e.sha256)) {
            return Some((r.version.clone(), Source::Release));
        }
    }
    e.embedded.map(|v| (v, Source::Embedded))
}

/// Correct `installed.json` from the exe. A version from the resource or a release hash is always
/// trusted; one found in the exe's text only when the exe changed after installed.json was
/// written (a build swapped in by hand), so a correct record is never overwritten by a guess.
pub fn reconcile(p: &Paths, app: &str, exe: &Path, releases: &[&Release]) -> Option<String> {
    let (v, src) = detect(p, app, exe, releases)?;
    let inst = crate::lifecycle::installed(p, app);
    if inst.as_ref().is_some_and(|i| i.version == v && i.exe == exe) { return Some(v); }
    let exe_time = std::fs::metadata(exe).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    // the record is about another exe, or older than this one, or this one says it's newer than the record
    let stale = inst.as_ref().is_none_or(|i| i.exe != exe || i.version.is_empty() || exe_time > i.updated || version::newer(&v, &i.version));
    if src != Source::Embedded || stale {
        crate::lifecycle::record_installed(p, app, &v, exe);
        paths::log(p, &format!("{app}: the exe is {v} ({src:?}), installed.json said {}", inst.map(|i| i.version).unwrap_or_else(|| "nothing".into())));
        return Some(v);
    }
    inst.map(|i| i.version)
}
