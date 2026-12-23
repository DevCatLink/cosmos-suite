//! Now Bar live activity (Cosmos Taskbar): while streaming, %LOCALAPPDATA%\GalaxyStudio\live\Play.json
//! shows the host, game, fps and delay with a Disconnect button. Taskbar runs
//! `GalaxyPlay.exe --live-action <id> <action>`; that second process forwards the action to the
//! running window with a registered window message and exits.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn dir() -> std::path::PathBuf { crate::sys::shell::suite_dir().join("live") }
fn file() -> std::path::PathBuf { dir().join("Play.json") }
fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

pub const ID: &str = "galaxyplay-stream";

/// Write/refresh the activity (atomic: temp + rename). Call at most once a second.
pub fn publish(title: &str, text: &str) {
    let _ = std::fs::create_dir_all(dir());
    let v = serde_json::json!({
        "id": ID, "app": "Play", "icon": "\u{E7FC}", "title": title, "text": text, "progress": null, "accent": "#3E91FF",
        "actions": [{ "id": "disconnect", "label": "Disconnect", "icon": "\u{E711}" }, { "id": "quit", "label": "Quit game", "icon": "\u{E71A}" }],
        "updated": now_ms(), "expires": now_ms() + 10_000,
    });
    let tmp = dir().join("Play.json.tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() { let _ = std::fs::rename(&tmp, file()); }
}

pub fn clear() { let _ = std::fs::remove_file(file()); }

/// Actions as numbers in the window message.
pub const ACT_DISCONNECT: usize = 1;
pub const ACT_QUIT: usize = 2;

fn message() -> u32 { unsafe { RegisterWindowMessageW(w!("GalaxyStudio.Play.LiveAction")) } }

/// Second process: hand `--live-action <id> <action>` to the running Cosmos Play.
pub fn forward(args: &[String], class: &str) {
    let act = match args.get(1).map(String::as_str) { Some("disconnect") => ACT_DISCONNECT, Some("quit") => ACT_QUIT, _ => return };
    if args.first().map(String::as_str) != Some(ID) { return; }
    let class = windows::core::HSTRING::from(class);
    if let Ok(h) = unsafe { FindWindowW(&class, None) } {
        unsafe { let _ = PostMessageW(Some(h), message(), WPARAM(act), LPARAM(0)); }
    } else { clear(); } // nobody streaming: remove a stale activity
}

static MSG: AtomicU32 = AtomicU32::new(0);
static mut HANDLER: Option<fn(usize)> = None;

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _d: usize) -> LRESULT {
    if msg != 0 && msg == MSG.load(Ordering::Relaxed) {
        if let Some(f) = unsafe { HANDLER } { f(wp.0); }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

/// Receive forwarded actions in the main window.
pub fn listen(hwnd: HWND, f: fn(usize)) {
    MSG.store(message(), Ordering::Relaxed);
    unsafe {
        HANDLER = Some(f);
        // the taskbar's process may run at a different integrity level than us: allow the message
        let _ = ChangeWindowMessageFilterEx(hwnd, MSG.load(Ordering::Relaxed), MSGFLT_ALLOW, None);
        let _ = SetWindowSubclass(hwnd, Some(subclass), 0x4C49, 0);
    }
}
