//! "Index all drives now" (Cosmos Settings → Cosmos Index): `--index-all start|pause|stop`.
//!
//! The command only leaves a note (`all-drives.cmd`) and wakes or starts the worker, which does the
//! work (`indexer::run_all`). Progress goes to `all-drives.json`, which Cosmos Settings polls:
//! `{"format":1,"state":"scanning|indexing|paused|done|error","phase":"files|photos|documents",
//!   "drives":[..],"drive":"D:\\","found":n,"photos":{"done","total"},"documents":{"done","total"},
//!   "reason":"","error":"","updated":<unix ms>,"finished_at":<unix ms or 0>}`
//! `reason`: why it waits or what it left out: `battery`, `gallery_scan`, `gallery_missing`,
//! `gallery_old`, `models`, `stopped`. The file is also the worker's memory: a run that was
//! interrupted (restart, power cut) goes on when the worker starts again; a paused one stays paused.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::sys;

/// Wakes a worker that knows `--index-all`; it exists while one runs (0.4.x workers don't create it).
pub const READY_EVENT: &str = "GalaxyIndex-AllDrives";
/// Ends Cosmos Gallery's windowless scan early.
const GALLERY_STOP: &str = "GalaxyGallery-ScanStop";
/// First Cosmos Gallery with `--scan-all`; older ones would open a window.
const GALLERY_MIN: [u32; 3] = [0, 2, 7];

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Count { pub done: usize, pub total: usize }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub format: u32,
    pub state: String,
    pub phase: String,
    pub drives: Vec<PathBuf>,
    pub drive: PathBuf,
    pub found: usize,
    pub photos: Count,
    pub documents: Count,
    pub reason: String,
    pub error: String,
    pub updated: i64,
    pub finished_at: i64,
}

impl Status {
    pub fn active(&self) -> bool { matches!(self.state.as_str(), "scanning" | "indexing") }
    fn fresh() -> Status { Status { format: 1, state: "scanning".into(), phase: "files".into(), drives: fixed_drives(), ..Default::default() } }
}

fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

pub fn load() -> Option<Status> { serde_json::from_slice(&std::fs::read(crate::paths::all_drives_file()).ok()?).ok() }

fn save(s: &mut Status) {
    s.updated = now_ms();
    let _ = serde_json::to_vec(s).map(|b| sys::write_atomic(&crate::paths::all_drives_file(), &b));
}

/// The run going on in this process.
struct Run { status: Status, written: Instant, changed: bool }
static RUN: Mutex<Option<Run>> = Mutex::new(None);

pub fn begin(status: Status) {
    let mut r = Run { status, written: Instant::now(), changed: false };
    save(&mut r.status);
    *RUN.lock().unwrap() = Some(r);
}

/// Change the status of the current run (nothing happens in an ordinary indexing pass). Written at
/// once when the state, phase or reason changes, otherwise by the next [`beat`].
pub fn edit(f: impl FnOnce(&mut Status)) {
    let mut g = RUN.lock().unwrap();
    let Some(r) = g.as_mut() else { return };
    let before = (r.status.state.clone(), r.status.phase.clone(), r.status.reason.clone());
    f(&mut r.status);
    r.changed = true;
    if before != (r.status.state.clone(), r.status.phase.clone(), r.status.reason.clone()) {
        save(&mut r.status);
        (r.written, r.changed) = (Instant::now(), false);
    }
}

/// Called about once a second while a run is going on: writes news, and a sign of life every 5 s.
pub fn beat() {
    let mut g = RUN.lock().unwrap();
    let Some(r) = g.as_mut() else { return };
    if (r.changed && r.written.elapsed() >= Duration::from_millis(900)) || r.written.elapsed() >= Duration::from_secs(5) {
        save(&mut r.status);
        (r.written, r.changed) = (Instant::now(), false);
    }
}

pub fn end(f: impl FnOnce(&mut Status)) {
    if let Some(mut r) = RUN.lock().unwrap().take() { f(&mut r.status); save(&mut r.status); }
}

/// A complete look at all drives has just finished without the user asking (once a day).
pub fn refreshed() { if let Some(mut s) = load() { s.finished_at = now_ms(); save(&mut s); } }

/// Was the last complete run more than a day ago (and not stopped by the user)?
pub fn due() -> bool { load().is_some_and(|s| s.state == "done" && s.reason != "stopped" && now_ms() - s.finished_at > 24 * 3600 * 1000) }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd { Start, Pause, Stop }

impl Cmd {
    pub fn parse(s: &str) -> Option<Cmd> { match s.trim() { "start" => Some(Cmd::Start), "pause" => Some(Cmd::Pause), "stop" => Some(Cmd::Stop), _ => None } }
    fn name(self) -> &'static str { match self { Cmd::Start => "start", Cmd::Pause => "pause", Cmd::Stop => "stop" } }
}

/// The note the command line left, without removing it.
pub fn peek() -> Option<Cmd> { Cmd::parse(&std::fs::read_to_string(crate::paths::all_drives_cmd()).ok()?) }
pub fn take() -> Option<Cmd> { let c = peek(); if c.is_some() { let _ = std::fs::remove_file(crate::paths::all_drives_cmd()); } c }

/// Apply a command to the saved status (the worker between runs, or the command line when no worker runs).
pub fn apply(c: Cmd) {
    let old = load();
    let mut s = match (c, old) {
        // go on with a paused or interrupted run
        (Cmd::Start, Some(s)) if s.active() || s.state == "paused" => Status { state: "scanning".into(), phase: "files".into(), drives: fixed_drives(), reason: String::new(), error: String::new(), ..s },
        (Cmd::Start, _) => Status::fresh(),
        (Cmd::Pause, Some(s)) if s.active() => Status { state: "paused".into(), reason: String::new(), ..s },
        (Cmd::Stop, Some(s)) if s.active() || s.state == "paused" => Status { state: "done".into(), reason: "stopped".into(), finished_at: now_ms(), ..s },
        _ => return,
    };
    save(&mut s);
}

/// `--index-all <cmd>`: returns at once, the worker does the rest.
pub fn request(c: Cmd) -> Result<(), String> {
    crate::paths::ensure();
    if c == Cmd::Start { crate::settings::Settings::change(&[("all_drives", true.into())])?; }
    let running = sys::instance_exists("GalaxyIndex-Worker");
    // a worker that has only just started creates the event a moment after its mutex
    let knows = running && (0..20).any(|i| { if i > 0 { std::thread::sleep(Duration::from_millis(100)); } sys::event_exists(READY_EVENT) });
    if !knows { let _ = std::fs::remove_file(crate::paths::all_drives_cmd()); apply(c); }
    if knows {
        sys::write_atomic(&crate::paths::all_drives_cmd(), c.name().as_bytes()).map_err(|e| e.to_string())?;
        sys::signal(READY_EVENT);
    } else if c == Cmd::Start {
        // still the worker of an older version (the exe was updated underneath it)
        if running { sys::end_other_instances(); }
        sys::spawn_self(&["--worker"]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Roots of the built-in and permanently connected drives (no USB sticks, network or CD drives).
pub fn fixed_drives() -> Vec<PathBuf> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|r| unsafe { GetDriveTypeW(&windows::core::HSTRING::from(r.as_str())) } == 3)
        .map(PathBuf::from).collect()
}

/// Folders never searched on a whole drive: Windows, installed programs and games, their data, and
/// developers' dependency folders. `top` = directly on the drive.
pub fn skip_dir(name: &str, top: bool) -> bool {
    let n = name.to_lowercase();
    if name.starts_with('.') || name.starts_with('$') { return true; }
    if top && matches!(n.as_str(), "windows" | "windows.old" | "program files" | "program files (x86)" | "program files (arm)" | "programdata"
        | "perflogs" | "recovery" | "system volume information" | "msocache" | "windowsapps" | "xboxgames" | "wpsystem" | "wudownloadcache") { return true; }
    matches!(n.as_str(), "appdata" | "steamapps" | "node_modules" | "target" | "__pycache__" | "site-packages" | "windowsapps" | "$recycle.bin")
}

/// Is the drive (or network share) of `p` there right now? Files on a disconnected drive are not "deleted".
pub fn drive_there(p: &Path) -> bool { p.ancestors().last().is_some_and(|r| r.exists()) }

/// Cosmos Gallery's whole-PC scan (`--scan-all`, no window), which keeps the photo list we index from.
pub struct Gallery { child: Option<std::process::Child>, pub note: &'static str }

impl Gallery {
    pub fn start() -> Gallery {
        let exe = crate::paths::exe_dir().join("..").join("GalaxyGallery").join("GalaxyGallery.exe");
        let none = |note| Gallery { child: None, note };
        let Ok(b) = std::fs::read(&exe) else { return none("gallery_missing") };
        let ver: Vec<u32> = galaxy_update::exe_version::from_resource(&b).unwrap_or_default().split('.').map(|x| x.parse().unwrap_or(0)).collect();
        drop(b);
        if ver.as_slice() < GALLERY_MIN.as_slice() { return none("gallery_old"); }
        match std::process::Command::new(&exe).arg("--scan-all").spawn() {
            Ok(c) => Gallery { child: Some(c), note: "" },
            Err(e) => { sys::log(&format!("Cosmos Gallery scan: {e}")); none("gallery_missing") }
        }
    }

    pub fn none() -> Gallery { Gallery { child: None, note: "" } }

    pub fn finished(&mut self) -> bool {
        if let Some(c) = &mut self.child && matches!(c.try_wait(), Ok(None)) { return false; }
        self.child = None;
        true
    }
}

impl Drop for Gallery {
    /// Paused or stopped: Gallery saves what it has and goes on from there next time.
    /// Gallery resets the event when it starts, so an early signal is lost: repeat it until the scan ends.
    fn drop(&mut self) {
        for _ in 0..25 {
            if self.finished() { return; }
            sys::signal(GALLERY_STOP);
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders() {
        for (n, top, skip) in [("Windows", true, true), ("windows", false, false), ("Program Files", true, true), ("Uni", true, false), ("AppData", false, true), (".git", false, true), ("SteamApps", false, true), ("Games", true, false)] {
            assert_eq!(skip_dir(n, top), skip, "{n}");
        }
    }

    #[test]
    fn gallery_versions() {
        let v = |s: &str| s.split('.').map(|x| x.parse().unwrap_or(0)).collect::<Vec<u32>>();
        assert!(v("0.2.6").as_slice() < GALLERY_MIN.as_slice() && v("").as_slice() < GALLERY_MIN.as_slice());
        assert!(v("0.10.0").as_slice() >= GALLERY_MIN.as_slice());
    }
}
