//! Modules hosted in the taskbar process instead of running as their own apps (fewer processes,
//! less RAM): Cosmos Select on its own GUI thread, Cosmos Share on its own threads (sharehost.rs).
//!
//! Containment: the build uses panic = "unwind". A module runs inside catch_unwind; a panic is
//! logged to taskbar.log, the module restarts once, and after the 2nd panic it is disabled with a
//! "… stopped — Restart" banner. The bar itself never goes down with a module.
//! Select is started on first use and asked to exit after 60 s without use (frees its GPU
//! memory); the next Right-Ctrl tap starts it again.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// A module thread panicked (wParam = module id).
pub const WM_MODULE_PANIC: u32 = WM_APP + 30;
/// A hosted module wants to show a message (text in TOASTS).
pub const WM_MODULE_TOAST: u32 = WM_APP + 31;
pub const SELECT: usize = 1;
pub const SHARE: usize = 2;
pub const RECORD: usize = 3;

static SAFE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Safe mode (`--safe` or the Settings switch): optional modules stay off.
pub fn safe() -> bool { SAFE.load(std::sync::atomic::Ordering::Relaxed) }
pub fn set_safe() { SAFE.store(true, std::sync::atomic::Ordering::Relaxed); }

static BAR: AtomicIsize = AtomicIsize::new(0);
static SELECT_PANICS: AtomicU32 = AtomicU32::new(0);
static SHARE_PANICS: AtomicU32 = AtomicU32::new(0);
pub static TOASTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn set_bar(h: HWND) { BAR.store(h.0 as isize, Ordering::Relaxed); }

pub fn post(msg: u32, w: usize) {
    let b = BAR.load(Ordering::Relaxed);
    if b != 0 { unsafe { let _ = PostMessageW(Some(HWND(b as _)), msg, WPARAM(w), LPARAM(0)); } }
}

/// Append a line to %LOCALAPPDATA%\GalaxyStudio\Taskbar\taskbar.log (kept under 1 MB: the
/// previous megabyte moves to taskbar.log.1). If that file can't be opened, %TEMP%\GalaxyTaskbar.log
/// gets the line instead, with the reason, so a log problem is never silent.
pub fn log(line: &str) {
    let dir = crate::config::suite_dir().join("Taskbar");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("taskbar.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) { let _ = std::fs::rename(&path, dir.join("taskbar.log.1")); }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(mut f) => { let _ = writeln!(f, "[{t}] {line}"); }
        Err(e) => {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("GalaxyTaskbar.log")) {
                let _ = writeln!(f, "[{t}] ({} not writable: {e}) {line}", path.display());
            }
        }
    }
}

/// ", package identity <full name>" when this process runs with package identity (the
/// notifications setup): Windows may then redirect AppData writes, which matters when settings
/// seem not to stick. Empty for a normal start.
pub fn package_note() -> String {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let Ok(k) = GetModuleHandleW(windows::core::w!("kernel32.dll")) else { return String::new() };
        let Some(f) = GetProcAddress(k, windows::core::s!("GetCurrentPackageFullName")) else { return String::new() };
        let f: extern "system" fn(*mut u32, *mut u16) -> i32 = std::mem::transmute(f);
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        if f(&mut n, buf.as_mut_ptr()) != 0 { return String::new(); } // APPMODEL_ERROR_NO_PACKAGE
        let name = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(buf.len())]);
        format!(", package identity {name}")
    }
}

/// From the panic hook: which module does this thread belong to?
pub fn module_panicked(thread: &str) {
    if thread == "module:select" { return; } // counted by its own catch_unwind below
    if thread == "galaxy-record-ui" || thread == "record-client" || thread == "record-host" {
        post(WM_MODULE_PANIC, RECORD);
        return;
    }
    if thread == "share-ui" || thread == "share-host" || thread.starts_with("qs-") || thread.starts_with("link") || thread == "ipc" || thread == "mdns-qs" {
        SHARE_PANICS.fetch_add(1, Ordering::Relaxed);
        post(WM_MODULE_PANIC, SHARE);
    }
}

pub fn panics(module: usize) -> u32 {
    match module { SELECT => SELECT_PANICS.load(Ordering::Relaxed), _ => SHARE_PANICS.load(Ordering::Relaxed) }
}

pub fn reset_panics(module: usize) {
    match module { SELECT => SELECT_PANICS.store(0, Ordering::Relaxed), _ => SHARE_PANICS.store(0, Ordering::Relaxed) }
}

// ---------------------------------------------------------------- Cosmos Select

#[cfg(feature = "select")]
pub mod select {
    use super::*;

    /// Open the selection overlay, starting the module thread if it isn't running.
    /// false: disabled after repeated panics (the caller shows the Restart banner).
    pub fn trigger() -> bool {
        if SELECT_PANICS.load(Ordering::Relaxed) >= 2 { return false; }
        if galaxy_select::running() { return galaxy_select::trigger(); }
        let _ = galaxy_select::HOST_TOAST.set(Box::new(|title, text| {
            TOASTS.lock().unwrap().push((title.to_string(), text.to_string()));
            post(WM_MODULE_TOAST, 0);
        }));
        let _ = galaxy_select::HOST_LOG.set(Box::new(log));
        std::thread::Builder::new().name("module:select".into()).spawn(|| {
            let start = std::time::Instant::now();
            let r = std::panic::catch_unwind(|| galaxy_select::run(vec!["--now".into()], true, start));
            if r.is_err() {
                galaxy_select::reset_after_panic();
                let n = SELECT_PANICS.fetch_add(1, Ordering::Relaxed) + 1;
                log(&format!("Cosmos Select stopped after a problem ({n})"));
                post(WM_MODULE_PANIC, SELECT);
            }
        }).is_ok()
    }

    /// 60 s after the last use: let the module free its memory (it stays if a window is open).
    pub fn idle() { if galaxy_select::running() { galaxy_select::request_idle_exit(); } }
    pub fn running() -> bool { galaxy_select::running() }
}

#[cfg(not(feature = "select"))]
pub mod select {
    pub fn trigger() -> bool { false }
    pub fn idle() {}
    pub fn running() -> bool { false }
}

// ---------------------------------------------------------------- module autostart (HKCU Run)

const RUN_KEY: windows::core::PCWSTR = windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const SAVED_KEY: windows::core::PCWSTR = windows::core::w!(r"Software\GalaxyStudio\Taskbar\SavedRun");

fn get_sz(key: windows::core::PCWSTR, name: &str) -> Option<Vec<u16>> {
    use windows::Win32::System::Registry::*;
    let n = windows::core::HSTRING::from(name);
    let mut size = 0u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, &n, RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut buf = vec![0u16; size as usize / 2 + 1];
        RegGetValueW(HKEY_CURRENT_USER, key, &n, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
        buf.truncate(size as usize / 2);
        Some(buf)
    }
}

fn set_sz(key: windows::core::PCWSTR, name: &str, v: &[u16]) {
    use windows::Win32::System::Registry::*;
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, &windows::core::HSTRING::from(name), REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32); }
}

fn del(key: windows::core::PCWSTR, name: &str) {
    use windows::Win32::System::Registry::*;
    unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, key, &windows::core::HSTRING::from(name)); }
}

/// Hosting a module: its own "start with Windows" entry would start a second copy. Move it
/// aside (remembered under HKCU\Software\GalaxyStudio\Taskbar\SavedRun so "Run separately" can
/// put it back).
pub fn take_over_autostart(run_value: &str) {
    if let Some(v) = get_sz(RUN_KEY, run_value) {
        set_sz(SAVED_KEY, run_value, &v);
        del(RUN_KEY, run_value);
    }
}

/// "Run separately": restore the module's own autostart entry, if we moved it aside.
pub fn give_back_autostart(run_value: &str) {
    if let Some(v) = get_sz(SAVED_KEY, run_value) {
        set_sz(RUN_KEY, run_value, &v);
        del(SAVED_KEY, run_value);
    }
}
