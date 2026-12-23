//! "Second screen" in Cosmos Taskbar's quick settings: the popup controls Cosmos Display without
//! its window. Commands arrive as command lines (`--connect`, `--disconnect`, `--status`,
//! `--install-driver`, `--set`), the answer is `%LOCALAPPDATA%\GalaxyStudio\Display\status.json`,
//! replaced only when something changed.
//!
//! The tablet always dials the PC, so "connect" streams at once when the tablet is there and
//! otherwise waits [`WAIT`] for it. A copy started by the popup quits by itself when no tablet
//! was connected for as long; opening the window makes it a normal start.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use galaxy_display_proto::Mode;
use serde_json::{json, Value};

use crate::net::{server, session};
use crate::settings::{self, ModePref};
use crate::state::{self, DriverState};
use crate::{driver, stream, sys::tray};

/// How long a requested tablet is waited for, and how long an unused quiet copy stays.
const WAIT: Duration = Duration::from_secs(120);
/// `--connect any`
const ANY: &str = "any";

/// Tablet id (or "any") to stream to as soon as it connects, until when.
static WANT: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// Started by the popup and never opened by the user.
static QUIET: AtomicBool = AtomicBool::new(false);
/// Since when a quiet copy has had nothing to do.
static UNUSED: Mutex<Option<Instant>> = Mutex::new(None);
static LAST: Mutex<String> = Mutex::new(String::new());

/// Does this command line start the app without its window?
pub fn is_quiet_start(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("--connect" | "--install-driver"))
}

/// Commands that need no running app: `--status`, `--set`, `--disconnect`.
pub fn is_one_shot(args: &[String]) -> bool {
    matches!(args.first().map(String::as_str), Some("--status" | "--set" | "--disconnect"))
}

pub fn set_quiet(on: bool) { QUIET.store(on, Ordering::Relaxed); }

/// `--connect <tablet id|any> [extend|mirror]`
pub fn connect(id: &str, mode: Option<ModePref>) {
    let mode_changed = state::with(|s| {
        s.banner = None;
        let changed = mode.is_some_and(|m| m != s.settings.mode);
        if let Some(m) = mode.filter(|_| changed) { s.settings.mode = m; s.settings.save(); }
        changed
    });
    match session::current().filter(|s| id == ANY || s.tablet.id == id) {
        Some(s) => {
            *WANT.lock().unwrap() = None;
            // display changes block for a moment: never on the UI thread
            if mode_changed || !stream::is_running() { std::thread::spawn(move || stream::start(s)); }
        }
        None => *WANT.lock().unwrap() = Some((id.to_string(), Instant::now() + WAIT)),
    }
    state::wake();
}

/// `--disconnect`: stop streaming or stop waiting. The tablet stays connected, ready for the next time.
pub fn disconnect() {
    *WANT.lock().unwrap() = None;
    if stream::is_running() { std::thread::spawn(stream::stop); }
    else if QUIET.load(Ordering::Relaxed) && session::current().is_none() { tray::QUIT.store(true, Ordering::Relaxed); }
    state::wake();
}

/// A tablet connected: was it waited for?
pub fn take_want(id: &str) -> bool {
    let mut w = WANT.lock().unwrap();
    let hit = w.as_ref().is_some_and(|(want, _)| want == ANY || want == id);
    if hit { *w = None; }
    hit
}

/// Called by the UI thread on every wake-up: ends a wait that took too long and a quiet copy
/// nobody uses, publishes the status. Returns when to look again (None = nothing to wait for).
pub fn tick() -> Option<Instant> {
    let now = Instant::now();
    let mut next = None;
    {
        let mut w = WANT.lock().unwrap();
        if w.as_ref().is_some_and(|(_, until)| *until <= now) {
            *w = None;
            drop(w);
            state::banner("The tablet didn't connect. Open Cosmos Display on it, then try again.", true);
        } else if let Some((_, until)) = w.as_ref() { next = Some(*until); }
    }
    let used = { let s = state::lock(); s.tablet.is_some() || s.busy.is_some() } || next.is_some();
    let mut unused = UNUSED.lock().unwrap();
    if used || !QUIET.load(Ordering::Relaxed) { *unused = None; }
    else {
        let until = *unused.get_or_insert(now) + WAIT;
        if until <= now { tray::QUIT.store(true, Ordering::Relaxed); } else { next = Some(until); }
    }
    drop(unused);
    publish(true);
    next
}

/// Until this start has looked for the driver itself: what the last status said (no flicker in the popup).
pub fn recall_driver() {
    let old: Value = std::fs::read(settings::data_dir().join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let d = match old["driver"].as_str() {
        Some("ready") => DriverState::Installed { monitor: None },
        Some("missing") => DriverState::NotInstalled { leftovers: false },
        _ => return,
    };
    let mut s = state::lock();
    if s.driver == Some(DriverState::Unknown) { s.driver = Some(d); }
}

/// Write the status file if it would change.
pub fn publish(running: bool) {
    let mut v = snapshot(running);
    let key = v.to_string();
    let mut last = LAST.lock().unwrap();
    if *last == key { return; }
    v["updated"] = json!(state::now_ms());
    if settings::write_atomic(&settings::data_dir().join("status.json"), &serde_json::to_vec_pretty(&v).unwrap_or_default()).is_ok() { *last = key; }
}

fn mode_key(m: Mode) -> &'static str { match m { Mode::Extend => "extend", Mode::Mirror => "mirror", Mode::Window => "window" } }

fn snapshot(running: bool) -> Value {
    let known = server::trusted();
    let want = WANT.lock().unwrap().as_ref().map(|(id, _)| id.clone());
    let busy_streaming = stream::is_running();
    let s = state::lock();
    let st = &s.settings;
    let tablet = s.tablet.as_ref().filter(|_| running);
    let tablets: Vec<Value> = known.iter().map(|k| {
        let here = tablet.filter(|t| t.id == k.id);
        json!({ "id": k.id, "name": here.map_or(&k.name, |t| &t.name), "model": k.model, "connected": here.is_some(), "link": here.map(|t| t.link.label()) })
    }).collect();
    let (state, title, text) = match (tablet, &s.streaming) {
        (Some(t), Some(x)) => ("streaming", format!("Showing on {}", t.name),
            format!("{} · {}", match x.mode { Mode::Extend => "Second screen", Mode::Mirror => "Same picture as the main screen", Mode::Window => "One window" }, t.link.label())),
        (Some(t), None) if busy_streaming => ("starting", format!("Starting on {}", t.name), t.link.label().to_string()),
        (Some(t), None) => ("connected", format!("{} connected", t.name), format!("{} · ready", t.link.label())),
        (None, _) => match want.filter(|_| running) {
            Some(id) => {
                let name = known.iter().find(|k| k.id == id).map_or("the tablet", |k| k.name.as_str());
                ("waiting", format!("Waiting for {name}"), "Open Cosmos Display on the tablet, or tap Connect there".to_string())
            }
            None if known.is_empty() => ("off", "No tablet paired yet".into(), "Pair one in Cosmos Display".into()),
            None => ("off", "No tablet connected".into(), "Open Cosmos Display on the tablet".into()),
        },
    };
    let lower = |d: String| d.to_ascii_lowercase();
    json!({
        "v": 1, "running": running, "pid": std::process::id(), "version": env!("CARGO_PKG_VERSION"),
        "state": state, "title": title, "text": text,
        "message": s.banner.as_ref().map(|(t, e)| json!({ "text": t, "error": e })),
        "tablets": tablets,
        "mode": lower(format!("{:?}", st.mode)), "showing": s.streaming.as_ref().filter(|_| running).map(|x| mode_key(x.mode)),
        "arrange": lower(format!("{:?}", st.arrange)), "preset": lower(format!("{:?}", st.preset())), "input": st.input,
        "driver": match &s.driver { Some(DriverState::Installed { .. }) => "ready", Some(DriverState::NotInstalled { .. }) => "missing", _ => "unknown" },
        "driver_can_install": driver::CAN_INSTALL, "driver_busy": s.busy.is_some(), "driver_url": driver::DOWNLOAD_URL,
    })
}
