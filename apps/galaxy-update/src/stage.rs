//! Downloads into `Updates\<App>\<version>\` and finding what's ready to install.
//!
//! A staged folder is complete once `release.json` (the signed manifest entry) is written, which
//! happens only after every file matched its SHA-256. Interrupted downloads resume per file: a
//! file already there with the right hash isn't fetched again.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::manifest::{self, Release};
use crate::paths::{self, Paths};
use crate::transport::Transport;
use crate::version::{self, Version};

const RELEASE_FILE: &str = "release.json";

/// Download a release (from a manifest that was already signature-checked).
/// `progress(done_bytes, total_bytes)` is called a few times a second at most.
pub fn download_with(p: &Paths, t: &Transport, channel: &str, r: &Release, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf> {
    if !manifest::valid_app(&r.app) || !version::valid(&r.version) { return Err(Error::Unsafe("bad release name".into())); }
    let dir = p.stage(&r.app, &r.version);
    let _ = std::fs::remove_file(dir.join(RELEASE_FILE)); // incomplete until every file is verified
    let total = r.size();
    let mut done = 0u64;
    for f in &r.files {
        if !manifest::valid_rel_path(&f.path) { return Err(Error::Unsafe(f.path.clone())); }
        let dest = dir.join(f.path.replace('/', std::path::MAIN_SEPARATOR_STR));
        if manifest::file_matches(&dest, f) { done += f.size; progress(done, total); continue; }
        // the name is ours alone: an app and Cosmos Update may fetch the same release at the same time
        let part = dest.with_file_name(format!("{}.{}.part", dest.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
        let base = done;
        let mut last = std::time::Instant::now();
        t.download(&format!("{channel}/{}/{}", r.dir, f.path), &part, f.size, &mut |n| {
            if last.elapsed().as_millis() >= 500 { last = std::time::Instant::now(); progress(base + n.min(f.size), total); }
        }).inspect_err(|_| { let _ = std::fs::remove_file(&part); })?; // half a file is no use later, and the disk may be full
        if !manifest::file_matches(&part, f) {
            let _ = std::fs::remove_file(&part);
            return Err(Error::HashMismatch(f.path.clone()));
        }
        if let Err(e) = std::fs::rename(&part, &dest) {
            let _ = std::fs::remove_file(&part);
            // the other one was faster
            if !manifest::file_matches(&dest, f) { return Err(e.into()); }
        }
        done += f.size;
        progress(done, total);
    }
    paths::write_json(&dir.join(RELEASE_FILE), r)?;
    Ok(dir)
}

/// The newest completely downloaded release for `app` that wasn't rolled back.
pub fn staged_in(p: &Paths, app: &str) -> Option<Release> {
    let skip = skipped(p, app);
    std::fs::read_dir(p.app(app)).ok()?
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| paths::read_json::<Release>(&e.path().join(RELEASE_FILE)))
        .filter(|r| r.app == app && r.platform == manifest::PLATFORM_WINDOWS && version::valid(&r.version) && !skip.contains(&r.version))
        .max_by(|a, b| Version::parse(&a.version).cmp(&Version::parse(&b.version)))
}

/// The staged release, if newer than what's running.
pub fn ready_in(p: &Paths, app: &str, current: &str) -> Option<Release> {
    staged_in(p, app).filter(|r| version::newer(&r.version, current))
}

/// Staged folders at or below the running version aren't needed any more.
pub fn clean_old(p: &Paths, app: &str, current: &str) {
    let Ok(rd) = std::fs::read_dir(p.app(app)) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if e.path().is_dir() && version::valid(&name) && !version::newer(&name, current) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

// ---------------------------------------------------------------- versions that were rolled back

#[derive(Serialize, Deserialize, Default)]
struct Skip { versions: Vec<String> }

pub fn skipped(p: &Paths, app: &str) -> Vec<String> {
    paths::read_json::<Skip>(&p.app(app).join("skip.json")).map(|s| s.versions).unwrap_or_default()
}

pub fn add_skipped(p: &Paths, app: &str, v: &str) {
    let mut s = Skip { versions: skipped(p, app) };
    if !s.versions.iter().any(|x| x == v) { s.versions.push(v.into()); }
    let _ = paths::write_json(&p.app(app).join("skip.json"), &s);
}

// ---------------------------------------------------------------- ready.json (read by apps and the Now Bar)

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ReadyApp { pub app: String, pub name: String, pub version: String, pub notes: String, pub size: u64 }

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Ready { pub updated: u64, pub apps: Vec<ReadyApp> }

/// Rebuild `Updates\ready.json` from what's installed and what's staged.
pub fn write_ready(p: &Paths) -> Ready {
    let mut apps = vec![];
    for i in crate::lifecycle::installed_apps(p) {
        if let Some(r) = ready_in(p, &i.app, &i.version) {
            apps.push(ReadyApp { name: crate::suite::display_name(&i.app), app: i.app, version: r.version.clone(), notes: r.notes.clone(), size: r.size() });
        }
    }
    let ready = Ready { updated: paths::now_ms(), apps };
    if ready.apps.is_empty() { let _ = std::fs::remove_file(p.ready()); } else { let _ = paths::write_json(&p.ready(), &ready); }
    ready
}
