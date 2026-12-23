//! `GalaxyGallery.exe --scan-all`: scan the whole PC without a window (Cosmos Settings → "Index all
//! drives now"). Cosmos Index reads the result from `index.jsonl`.
//!
//! Only one process may write the index, so the command and Gallery's windows agree on who scans:
//! - every window holds `Local\GalaxyGallery-Window` for as long as it lives;
//! - a windowless scan owns the mutex `Local\GalaxyGallery-Headless`;
//! - a window is open: the command asks it through the event `Local\GalaxyGallery-ScanAll` and waits;
//! - a window opens during a windowless scan: the command saves, hands the scan over and waits.
//!
//! The event `Local\GalaxyGallery-ScanStop` ends the command early (a window's own scan goes on).
//!
//! Progress: `scan.json`, rewritten about once a second:
//! `{"format":1,"state":"scanning|done|error|stopped","files":…,"dirs":…,"probing":…,"error":"","updated":<unix ms>,"finished_at":<unix ms or 0>}`.
//! Exit codes: 0 done, 1 error, 2 stopped.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, w};

use crate::app::Settings;
use crate::picker::index;
use crate::scan::{self, Cmd, Progress};

const WINDOW: PCWSTR = w!("Local\\GalaxyGallery-Window");
const HEADLESS: PCWSTR = w!("Local\\GalaxyGallery-Headless");
const REQUEST: PCWSTR = w!("Local\\GalaxyGallery-ScanAll");
const STOP: PCWSTR = w!("Local\\GalaxyGallery-ScanStop");

/// scan.json is rewritten every second; this old means the process that wrote it is gone or hangs.
const STALE_MS: u64 = 15_000;

/// A whole-PC scan the user asked for is wanted or running: don't pause it to save power.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The windowless scan should save and return.
static CANCEL: AtomicBool = AtomicBool::new(false);
static REPORT: Mutex<Option<Status>> = Mutex::new(None);

pub fn active() -> bool { ACTIVE.load(Ordering::Relaxed) }
pub fn cancelled() -> bool { CANCEL.load(Ordering::Relaxed) }

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct Status { format: u32, state: String, files: usize, dirs: usize, probing: usize, error: String, updated: u64, finished_at: u64 }

fn path() -> PathBuf { index::app_dir().join("scan.json") }

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

impl Status {
    fn write(&mut self) -> bool {
        self.updated = now_ms();
        serde_json::to_vec(self).is_ok_and(|b| galaxy_window_state::write_atomic(&path(), &b).is_ok())
    }
    fn read() -> Option<Status> { serde_json::from_slice(&std::fs::read(path()).ok()?).ok() }
}

/// Start reporting. A small thread keeps `updated` fresh, also while one file takes long.
fn begin() {
    let mut g = REPORT.lock().unwrap();
    let running = g.is_some();
    let s = g.get_or_insert_with(|| Status { format: 1, state: "scanning".into(), ..Default::default() });
    s.write();
    if running { return; }
    let _ = std::thread::Builder::new().name("scan-report".into()).stack_size(128 * 1024).spawn(|| loop {
        std::thread::sleep(Duration::from_secs(1));
        match REPORT.lock().unwrap().as_mut() { Some(s) => { s.write(); } None => return }
    });
}

/// The scanner's counters.
pub fn note(p: &Progress) {
    if !active() { return; }
    if let Some(s) = REPORT.lock().unwrap().as_mut() { (s.files, s.dirs, s.probing) = (p.files, p.dirs, p.probing); }
}

/// Write the final state. The lock keeps the reporting thread from writing "scanning" after it.
fn end(state: &str, error: &str) {
    ACTIVE.store(false, Ordering::Relaxed);
    let mut g = REPORT.lock().unwrap();
    let Some(mut s) = g.take() else { return };
    s.state = state.into();
    s.error = error.into();
    s.finished_at = now_ms();
    // a reader may have the file open for a moment
    for _ in 0..20 { if s.write() { return; } std::thread::sleep(Duration::from_millis(50)); }
}

/// The scanner finished the whole-PC pass.
pub fn finished(result: Result<(), String>) {
    match result { Ok(()) => end("done", ""), Err(e) => end("error", &e) }
}

/// From the panic hook: never blocks on a lock the crashed thread may hold.
pub fn crashed(msg: &str) {
    if let Ok(mut g) = REPORT.try_lock() {
        if let Some(mut s) = g.take() { s.state = "error".into(); s.error = msg.into(); s.finished_at = now_ms(); s.write(); }
    }
}

// ---------------------------------------------------------------- named objects

struct Obj(HANDLE);
unsafe impl Send for Obj {}
impl Drop for Obj { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

impl Obj {
    fn event(name: PCWSTR, manual: bool) -> Option<Obj> { unsafe { CreateEventW(None, manual, false, name) }.ok().map(Obj) }
    fn mutex(name: PCWSTR) -> Option<Obj> { unsafe { CreateMutexW(None, false, name) }.ok().map(Obj) }
    /// Signalled (or a mutex now owned by this thread) within `ms`.
    fn wait(&self, ms: u32) -> bool { let r = unsafe { WaitForSingleObject(self.0, ms) }; r == WAIT_OBJECT_0 || r == WAIT_ABANDONED }
}

fn exists(name: PCWSTR) -> bool { unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, name) }.map(Obj).is_ok() }

// ---------------------------------------------------------------- the window's side

/// Held by a Gallery window while it is open.
pub struct WindowMark { _window: Option<Obj>, request: Option<Obj> }

/// Call before the scanner starts: from now on windowless scans leave the index to this window.
pub fn mark_window() -> WindowMark { WindowMark { _window: Obj::event(WINDOW, true), request: Obj::event(REQUEST, false) } }

impl WindowMark {
    /// Wait for `--scan-all` requests and pass them to this window's scanner.
    pub fn listen(&mut self, tx: Sender<Cmd>) {
        let Some(request) = self.request.take() else { return };
        let _ = std::thread::Builder::new().name("scan-request".into()).stack_size(128 * 1024).spawn(move || {
            while request.wait(INFINITE) {
                if ACTIVE.swap(true, Ordering::Relaxed) { continue; } // already at it
                begin();
                if tx.send(Cmd::ScanAll).is_err() { return; }
            }
        });
    }
}

/// A windowless scan is running: wait until it has saved and let go of the index (at most 30 s).
/// `first` runs before the wait, so the window can show what is known already.
pub fn wait_for_headless(first: impl FnOnce()) {
    let Some(m) = Obj::mutex(HEADLESS) else { return };
    let mut got = m.wait(0);
    if !got { first(); got = m.wait(30_000); }
    if got { unsafe { let _ = ReleaseMutex(m.0); } }
}

// ---------------------------------------------------------------- the command's side

enum Wait { Done, Failed, Gone, Stopped }

/// The answer to a request made at `since`, if there is one yet.
fn answer(since: u64) -> Option<Wait> {
    let s = Status::read()?;
    if s.finished_at < since { return None; }
    match s.state.as_str() { "done" => Some(Wait::Done), "error" => Some(Wait::Failed), _ => None }
}

/// Ask the open window to scan and wait for it.
fn ask_window(since: u64, request: &Obj, stop: &Obj) -> Wait {
    let mut asked = 0;
    loop {
        if let Some(a) = answer(since) { return a; }
        if !exists(WINDOW) { return Wait::Gone; }
        // also after the window that scanned was closed while another one is still open
        let alive = Status::read().map_or(0, |s| s.updated).max(asked);
        if asked == 0 || now_ms().saturating_sub(alive) > STALE_MS {
            unsafe { let _ = SetEvent(request.0); }
            asked = now_ms();
        }
        if stop.wait(500) { return Wait::Stopped; }
    }
}

/// `--scan-all`: returns the exit code.
pub fn run() -> i32 {
    let since = now_ms();
    let (Some(stop), Some(request), Some(headless)) = (Obj::event(STOP, true), Obj::event(REQUEST, false), Obj::mutex(HEADLESS)) else {
        begin();
        end("error", "Windows refused the objects used to coordinate the scan.");
        return 1;
    };
    unsafe { let _ = ResetEvent(stop.0); } // left over from an earlier scan
    Settings::turn_on_whole_device();
    loop {
        if exists(WINDOW) {
            match ask_window(since, &request, &stop) {
                Wait::Done => return 0,
                Wait::Failed => return 1,
                Wait::Stopped => return 2,
                Wait::Gone => {} // the window was closed: scan here
            }
        }
        // another windowless scan may be running: wait for it, then look at what it reached
        while !headless.wait(500) { if stop.wait(0) { return 2; } }
        let done = answer(since);
        let r = if done.is_some() || exists(WINDOW) { None } else { Some(scan_here(&stop)) };
        unsafe { let _ = ReleaseMutex(headless.0); }
        match (done, r) {
            (Some(Wait::Failed), _) => return 1,
            (Some(_), _) => return 0,
            (_, Some(Some(code))) => return code,
            _ => {} // a window opened: it takes over
        }
    }
}

/// Scan in this process. None = a window opened and gets the rest.
fn scan_here(stop: &Obj) -> Option<i32> {
    CANCEL.store(false, Ordering::Relaxed);
    ACTIVE.store(true, Ordering::Relaxed);
    begin();
    // look for the stop signal and for a window that opens
    let over = std::sync::Arc::new(AtomicBool::new(false));
    let stopped = std::sync::Arc::new(AtomicBool::new(false));
    let (o, s, h) = (over.clone(), stopped.clone(), Obj::event(STOP, true));
    let watcher = std::thread::spawn(move || {
        while !o.load(Ordering::Relaxed) {
            if h.as_ref().is_some_and(|h| h.wait(250)) { s.store(true, Ordering::Relaxed); CANCEL.store(true, Ordering::Relaxed); return; }
            if h.is_none() { std::thread::sleep(Duration::from_millis(250)); }
            if exists(WINDOW) { CANCEL.store(true, Ordering::Relaxed); return; }
        }
    });
    let r = scan::scan_once(crate::app::App::rules_from(&Settings::load()));
    over.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    match r {
        Err(e) => { end("error", &e); Some(1) }
        Ok(true) => { end("done", ""); Some(0) }
        Ok(false) if stopped.load(Ordering::Relaxed) || stop.wait(0) => { end("stopped", ""); Some(2) }
        // handed over: the window reports from here on
        Ok(false) => { ACTIVE.store(false, Ordering::Relaxed); *REPORT.lock().unwrap() = None; None }
    }
}
