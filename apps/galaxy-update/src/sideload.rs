//! Builds copied into an app's folder by hand as `Galaxy<App>.new.exe` (how new builds reached the
//! laptop before the update server). Cosmos Update shows them as "Ready to install" and swaps them
//! in like a server update: the old exe is kept as `Galaxy<App>.exe.old` and recorded in
//! `last_apply.json`, so "Go back to previous version" works for them too. No more .bat files.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};
use crate::lifecycle::{self, Installed, LastApply, Lock};
use crate::manifest::{self, Release};
use crate::paths::{self, Paths};
use crate::stage;

/// A file this young may still be being copied: wait before offering it.
pub const SETTLE: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq)]
pub struct SideLoad {
    pub app: String,
    /// `…\GalaxyVideo\GalaxyVideo.new.exe`
    pub new_exe: PathBuf,
    /// `…\GalaxyVideo\GalaxyVideo.exe` (may not exist yet)
    pub exe: PathBuf,
    pub size: u64,
    /// Unix seconds.
    pub modified: u64,
}

/// `GalaxyVideo.exe` → `GalaxyVideo.new.exe`
pub fn new_exe_of(exe: &Path) -> PathBuf {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy();
    exe.with_file_name(format!("{stem}.new.exe"))
}

/// The side-loaded build waiting next to `exe`, if there is one that's completely copied.
pub fn detect(app: &str, exe: &Path, now: SystemTime) -> Option<SideLoad> {
    let new_exe = new_exe_of(exe);
    let m = std::fs::metadata(&new_exe).ok().filter(|m| m.is_file() && m.len() > 0)?;
    let modified = m.modified().ok()?;
    if now.duration_since(modified).unwrap_or_default() < SETTLE { return None; }
    Some(SideLoad {
        app: app.into(), exe: exe.into(), size: m.len(),
        modified: modified.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0), new_exe,
    })
}

/// Every waiting `.new.exe` of the given apps (their exe paths as `crate::suite::exe_path` finds them).
pub fn find<'a>(apps: impl IntoIterator<Item = (&'a str, PathBuf)>) -> Vec<SideLoad> {
    let now = SystemTime::now();
    apps.into_iter().filter_map(|(app, exe)| detect(app, &exe, now)).collect()
}

/// The side-loaded file is byte-for-byte the exe of this signed release (then its version is known
/// and it counts as verified).
pub fn matches_release(s: &SideLoad, rel: &Release) -> bool {
    let name = s.exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    rel.files.iter().any(|f| f.path == name && manifest::file_matches(&s.new_exe, f))
}

/// Swap the `.new.exe` in. The app must already be closed (Cosmos Update itself may be running:
/// Windows allows renaming a running exe). `version` = the build's version when known.
pub fn install(p: &Paths, s: &SideLoad, version: Option<&str>) -> Result<String> {
    if !manifest::valid_app(&s.app) { return Err(Error::Unsafe(format!("bad app name {}", s.app))); }
    let _lock = Lock::take(p, &s.app)?;
    if !std::fs::metadata(&s.new_exe).is_ok_and(|m| m.len() > 0) {
        return Err(Error::Failed(format!("{} isn't there any more.", s.new_exe.display())));
    }
    // a guard program that came along (GalaxyShellGuard.new.exe); the app works without the new one too
    for g in crate::suite::guards(&s.app) {
        let guard = s.exe.with_file_name(g);
        let new = new_exe_of(&guard);
        if !std::fs::metadata(&new).is_ok_and(|m| m.is_file() && m.len() > 0) { continue; }
        match lifecycle::place_guard(&new, &guard) {
            Ok(()) => { let _ = std::fs::remove_file(&new); }
            Err(e) => paths::log(p, &format!("{}: couldn't replace {g}: {e}", s.app)),
        }
    }
    lifecycle::drop_previous(p, &s.app);
    let name = s.exe.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let old = lifecycle::old_of(&s.exe);
    let existed = s.exe.exists();
    let inst = lifecycle::installed(p, &s.app);
    let from_version = inst.as_ref().map(|i| i.version.clone()).unwrap_or_default();
    let rec = LastApply {
        app: s.app.clone(), version: version.unwrap_or_default().into(), from_version,
        install_dir: s.exe.parent().map(Path::to_path_buf).unwrap_or_default(), exe: s.exe.clone(),
        files: if existed { vec![name.clone()] } else { vec![] }, created: if existed { vec![] } else { vec![name.clone()] },
        at: paths::now_secs(), rolled_back: false,
    };
    lifecycle::begin_swap(p, &rec).map_err(|e| Error::Failed(format!("Couldn't replace {name}.old: {e}. Is it still running?")))?;
    if existed {
        std::fs::rename(&s.exe, &old).map_err(|e| { lifecycle::end_swap(p, &s.app); Error::Failed(format!("Couldn't replace {name}: {e}. Is it still open?")) })?;
    }
    if let Err(e) = std::fs::rename(&s.new_exe, &s.exe) {
        if !existed || std::fs::rename(&old, &s.exe).is_ok() { lifecycle::end_swap(p, &s.app); }
        return Err(Error::Failed(format!("Couldn't install {}: {e}. Nothing was changed.", s.new_exe.display())));
    }
    lifecycle::write_last_apply(p, &rec)?;
    lifecycle::end_swap(p, &s.app);
    if let Some(v) = version {
        let mut i = inst.unwrap_or(Installed { app: s.app.clone(), version: String::new(), exe: s.exe.clone(), install_dir: rec.install_dir.clone(), updated: 0 });
        i.version = v.into();
        i.updated = paths::now_secs();
        let _ = lifecycle::write_installed(p, &i);
    }
    lifecycle::clear_pending(p, &s.app);
    stage::write_ready(p);
    let msg = match version { Some(v) => format!("Installed {} {v} (side-loaded build).", crate::suite::display_name(&s.app)), None => format!("Installed the new build of {}.", crate::suite::display_name(&s.app)) };
    paths::log(p, &msg);
    Ok(msg)
}

/// A side-loaded build's version becomes known when it first starts (`installed.json`): fill it in
/// so the app's own "Roll back" button and the version shown here are right.
pub fn settle(p: &Paths, app: &str) {
    let (Some(mut rec), Some(inst)) = (lifecycle::last_apply(p, app), lifecycle::installed(p, app)) else { return };
    if rec.version.is_empty() && !rec.rolled_back && inst.updated >= rec.at && inst.version != rec.from_version {
        rec.version = inst.version;
        let _ = lifecycle::write_last_apply(p, &rec);
    }
}
