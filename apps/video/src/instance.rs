//! One Cosmos Studio window: a second start with media files (`--import "<file>"`, plain paths) or a
//! Now Bar `--live-action <id> <action>` hands its arguments to the open window and exits.
//!
//! How: the window's class is `GalaxyStudio.Video`. The second process writes its arguments as a
//! JSON file into `%LOCALAPPDATA%\GalaxyStudio\Video\inbox\` (temp + rename, so the reader never
//! sees half a file) and posts a registered message to that window. winit's message hook sees the
//! posted message and wakes the app (`user_event`), which reads and deletes the inbox files.
//! Posting instead of WM_COPYDATA: winit's window procedure can't be extended, but its message
//! hook sees every *posted* message.

use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW};
use windows::core::{HSTRING, PCWSTR, w};

pub const CLASS: &str = "GalaxyStudio.Video";

/// The registered "look in the inbox" message (same id in every process of this session).
pub fn msg_id() -> u32 {
    static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("GalaxyStudio.Video.Inbox")) })
}

fn inbox() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
        .join("GalaxyStudio").join("Video").join("inbox")
}

fn running_window() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(CLASS), PCWSTR::null()).ok().filter(|h| !h.0.is_null()) }
}

/// Should these arguments go to an open window? Media files / `--import` / `--live-action`, but
/// not a project (opening a project keeps its own window, also "Restart to update").
pub fn forwardable(args: &[String]) -> bool {
    if args.first().is_some_and(|a| a == "--live-action") { return true; }
    let files: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let project = files.iter().any(|f| { let l = f.to_ascii_lowercase(); l.ends_with(".galaxyvideo") || l.ends_with(".splice") });
    !project && !files.is_empty()
}

/// Hand `args` to the open window. False if there is none (or it couldn't be reached): start normally.
pub fn forward(args: &[String]) -> bool {
    let Some(hwnd) = running_window() else { return false };
    let dir = inbox();
    if std::fs::create_dir_all(&dir).is_err() { return false; }
    // absolute paths: the other process has another working directory
    let abs: Vec<String> = args.iter().map(|a| {
        if a.starts_with("--") { return a.clone(); }
        let p = std::path::Path::new(a);
        if p.exists() { std::path::absolute(p).map(|p| p.display().to_string()).unwrap_or_else(|_| a.clone()) } else { a.clone() }
    }).collect();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let name = format!("{stamp:032}-{}", std::process::id());
    let (tmp, file) = (dir.join(format!("{name}.tmp")), dir.join(format!("{name}.json")));
    let Ok(body) = serde_json::to_vec(&abs) else { return false };
    if std::fs::write(&tmp, body).is_err() || std::fs::rename(&tmp, &file).is_err() { let _ = std::fs::remove_file(&tmp); return false; }
    unsafe {
        // let the open window come to the front (a background process may not take focus itself)
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 { let _ = AllowSetForegroundWindow(pid); }
        if PostMessageW(Some(hwnd), msg_id(), WPARAM(0), LPARAM(0)).is_err() { let _ = std::fs::remove_file(&file); return false; }
    }
    true
}

/// Everything forwarded so far (oldest first); the files are deleted as they're read.
pub fn take() -> Vec<Vec<String>> {
    let Ok(rd) = std::fs::read_dir(inbox()) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    files.into_iter().filter_map(|p| {
        let v = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Vec<String>>(&b).ok());
        let _ = std::fs::remove_file(&p);
        v
    }).collect()
}

/// At start: drop what a sender left behind when the window it aimed at had just closed.
pub fn clear_stale() { let _ = take(); }
