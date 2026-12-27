//! Small Win32 helpers: wide strings, paths, clipboard, opening links outside the app, power state.
use std::path::PathBuf;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

/// Window class of the menus (common/webview/menu.rs).
pub const MENU_CLASS: windows::core::PCWSTR = windows::core::w!("GalaxyStudio.Chat.Menu");

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Chat (state.json, perf.jsonl, WebView2 user data folder)
pub fn data_dir() -> PathBuf { suite_dir().join("Chat") }

pub fn exe_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Links `open_external` will open.
pub fn is_external_link(url: &str) -> bool { matches!(url_scheme(url).as_str(), "https" | "http" | "mailto") }

/// Opens a link in the default browser. Only web and mail links: anything else could start a program.
/// Runs on a short-lived thread because ShellExecute may block or pump messages.
pub fn open_external(url: &str) {
    if !is_external_link(url) { return; }
    let url = url.to_owned();
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let u = wide(&url);
        ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL);
    });
}

/// Opens a folder in the shell (Cosmos Files if it is the default folder handler, else Explorer).
pub fn open_folder(path: &std::path::Path) {
    let p = path.to_string_lossy().into_owned();
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let u = wide(&p);
        ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), None, None, SW_SHOWNORMAL);
    });
}

/// Shows a downloaded file: Cosmos Files when it is installed next to us, else Explorer.
pub fn reveal(path: &str) {
    let p = path.to_owned();
    std::thread::spawn(move || {
        let files = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("GalaxyFiles").join("GalaxyFiles.exe"))).filter(|f| f.is_file());
        let ok = match files {
            Some(f) => std::process::Command::new(f).arg("--select").arg(&p).spawn().is_ok(),
            None => false,
        };
        if !ok {
            use std::os::windows::process::CommandExt;
            // explorer wants `/select,"path"` as one raw argument
            let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{p}\"")).spawn();
        }
    });
}

/// The file name part of a path, for messages.
pub fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into())
}

pub fn copy_text(hwnd: HWND, text: &str) -> bool {
    let data = wide(text);
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return false; }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(h);
                ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0))).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// The text on the clipboard, or nothing.
#[allow(dead_code)] // the helper's boxes paste by themselves
pub fn paste_text(hwnd: HWND) -> String {
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return String::new(); }
        let mut out = String::new();
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT.0 as u32) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let all = std::slice::from_raw_parts(p, GlobalSize(g) / 2);
                out = String::from_utf16_lossy(&all[..all.iter().position(|u| *u == 0).unwrap_or(all.len())]);
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Windows battery saver (Energy saver) on: we put hidden tabs to sleep almost immediately.
pub fn battery_saver_on() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.SystemStatusFlag & 1 != 0 }
}

/// Host part of an absolute URL, lower case ("https://Claude.ai:443/x" → "claude.ai").
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let auth = rest.split(['/', '?', '#']).next()?;
    let host = auth.rsplit('@').next()?; // drop user:pass@
    let host = if host.starts_with('[') { host } else { host.split(':').next()? };
    if host.is_empty() { None } else { Some(host.to_ascii_lowercase()) }
}

pub fn url_scheme(url: &str) -> String {
    url.split(':').next().unwrap_or("").to_ascii_lowercase()
}
