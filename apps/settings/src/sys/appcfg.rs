//! The settings change contract (SUITE.md "Settings change contract"): Cosmos Settings edits other
//! Cosmos apps' settings files without fighting them.
//!
//! Writing: the file is read again right before each write, only the edited keys change (a JSON
//! merge, so keys this version doesn't know survive), the result is written atomically (temp file +
//! rename, retried while the owner has it open), and then the registered window message
//! `GalaxyStudio.SettingsChanged` is broadcast with wParam = the app id below, so the owning app
//! reloads its file. Reading: pages re-read the file when they open and whenever that message
//! arrives (the owning app broadcasts it too after saving its own changes).

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

use crate::pure::json_merge::{self, Edit};
use super::shell;

/// wParam ids of `GalaxyStudio.SettingsChanged` (documented in SUITE.md).
pub const ID_ALL: u32 = 0;
pub const ID_TASKBAR: u32 = 1;
pub const ID_DESKTOP: u32 = 2;
pub const ID_SUITE: u32 = 3;
pub const ID_INDEX: u32 = 4;
pub const ID_UPDATE: u32 = 5;
// 6 = Cosmos Share (SUITE.md); Cosmos Settings doesn't edit its file.

/// The apps whose file Cosmos Settings edits: (name used in undo.json, file under %LOCALAPPDATA%\GalaxyStudio, id).
const FILES: &[(&str, &str, u32)] = &[
    ("Taskbar", r"Taskbar\settings.json", ID_TASKBAR),
    ("Desktop", r"Desktop\desktop.json", ID_DESKTOP),
    ("Index", r"Index\settings.json", ID_INDEX),
    // the look every Cosmos app shares
    ("Suite", "suite.json", ID_SUITE),
    // Cosmos Messenger has no id of its own: it re-reads its file on 0 ("everything").
    ("Messenger", r"Messenger\settings.json", ID_ALL),
];

pub fn path(app: &str) -> Option<PathBuf> {
    FILES.iter().find(|f| f.0.eq_ignore_ascii_case(app)).map(|f| shell::suite_dir().join(f.1))
}

pub fn app_id(app: &str) -> u32 { FILES.iter().find(|f| f.0.eq_ignore_ascii_case(app)).map(|f| f.2).unwrap_or(ID_ALL) }

/// The file as JSON: `{}` when it doesn't exist yet, `None` when it exists but can't be read.
pub fn read(app: &str) -> Option<Value> {
    let p = path(app)?;
    match std::fs::read(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Value::Object(Default::default())),
        Err(_) => None,
        Ok(b) => serde_json::from_slice::<Value>(&b).ok().filter(Value::is_object),
    }
}

/// The same, waiting a moment while the owner is just saving it.
pub fn read_retry(app: &str) -> Option<Value> {
    (0..4).find_map(|i| { if i > 0 { std::thread::sleep(std::time::Duration::from_millis(30)); } read(app) })
}

/// Edit keys of an app's settings file (blocking: runs on a worker) and tell the app.
pub fn write(app: &str, edits: &[Edit]) -> Result<(), String> {
    let p = path(app).ok_or_else(|| format!("unknown settings file {app}"))?;
    let dir = p.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.galaxysettings.tmp");
    let mut last = String::new();
    for attempt in 0..6u64 {
        if attempt > 0 { std::thread::sleep(std::time::Duration::from_millis(50 * attempt)); }
        // read fresh every attempt: the owner may have saved in between
        let cur = match std::fs::read(&p) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => { last = e.to_string(); continue; }
        };
        let out = json_merge::merge_bytes(cur.as_deref(), edits)?;
        match std::fs::write(&tmp, &out).and_then(|_| std::fs::rename(&tmp, &p)) {
            Ok(()) => { broadcast(app_id(app)); return Ok(()); }
            Err(e) => last = e.to_string(),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(format!("{} couldn't be saved ({last})", p.display()))
}

/// The registered message id (same string in every Cosmos app).
pub fn message() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("GalaxyStudio.SettingsChanged")) })
}

/// Tell every Cosmos app that settings of app `id` changed (posted, so nobody waits).
pub fn broadcast(id: u32) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW};
    let m = message();
    if m != 0 { unsafe { let _ = PostMessageW(Some(HWND_BROADCAST), m, WPARAM(id as usize), LPARAM(0)); } }
}

// ---- receiving it in Cosmos Settings' own window

/// Bit i = app id i changed since the last `take_changed` (bit 0 = "all").
static CHANGED: AtomicU32 = AtomicU32::new(0);
static WAKE: OnceLock<egui::Context> = OnceLock::new();

unsafe extern "system" fn subclass(h: windows::Win32::Foundation::HWND, msg: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM,
    _id: usize, _data: usize) -> windows::Win32::Foundation::LRESULT {
    if msg != 0 && msg == message() {
        CHANGED.fetch_or(1 << (w.0 as u32).min(31), Ordering::AcqRel);
        if let Some(c) = WAKE.get() { c.request_repaint(); }
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg == windows::Win32::UI::WindowsAndMessaging::WM_COPYDATA && super::handover::received(l) {
        if let Some(c) = WAKE.get() { c.request_repaint(); }
        return windows::Win32::Foundation::LRESULT(1);
    }
    unsafe { windows::Win32::UI::Shell::DefSubclassProc(h, msg, w, l) }
}

/// Watch for `GalaxyStudio.SettingsChanged` on our window (comctl32 subclass, chained in front of winit).
pub fn listen(hwnd: windows::Win32::Foundation::HWND, ctx: egui::Context) {
    let _ = WAKE.set(ctx);
    let _ = message();
    unsafe { let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(subclass), 0x6761_6c78, 0); }
}

/// Which app ids changed since the last call (bit mask).
pub fn take_changed() -> u32 { CHANGED.swap(0, Ordering::AcqRel) }

// ---- small typed readers with the owning app's defaults

pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> { json_merge::get_path(v, &json_merge::path(key)) }
pub fn get_bool(v: &Value, key: &str, default: bool) -> bool { get(v, key).and_then(Value::as_bool).unwrap_or(default) }
pub fn get_str<'a>(v: &'a Value, key: &str, default: &'a str) -> &'a str { get(v, key).and_then(Value::as_str).unwrap_or(default) }
pub fn get_u64(v: &Value, key: &str, default: u64) -> u64 { get(v, key).and_then(Value::as_u64).unwrap_or(default) }
pub fn get_f64(v: &Value, key: &str) -> Option<f64> { get(v, key).and_then(Value::as_f64) }
pub fn get_strings(v: &Value, key: &str) -> Vec<String> {
    get(v, key).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}
