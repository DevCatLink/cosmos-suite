//! Everything that changes Windows, and how it is undone.
//!
//! Cosmos Taskbar changes exactly three things outside its own folder:
//!  1. the stock taskbar's auto-hide state (via SHAppBarMessage(ABM_SETSTATE)), so ours can sit
//!     where it was. The original state is written to HKCU\Software\GalaxyStudio\Taskbar *before* it is
//!     changed, together with a "hidden" marker, and put back on quit, on a crash (panic hook +
//!     unhandled-exception filter), at logoff/shutdown, from the menu, or by the next start
//!     (if the marker is still set, the previous run died without restoring).
//!  2. optionally HKCU\...\Run\GalaxyTaskbar (start with Windows; off by default).
//!  3. while our notification center replaces Windows': Windows' banner and center windows are
//!     transparent (wintoast.rs, nothing stored) and its main notification switch is on; a switch
//!     that was off is remembered in our key and put back on every path of 1.

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, w};

const KEY: PCWSTR = w!(r"Software\GalaxyStudio\Taskbar");
const RUN_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const RUN_VALUE: PCWSTR = w!("GalaxyTaskbar");

/// Our AppBar window, so the crash path can unregister it from any thread.
pub static BAR: AtomicIsize = AtomicIsize::new(0);

fn get_dword(name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) };
    r.is_ok().then_some(v)
}

fn set_dword(name: PCWSTR, v: u32) {
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_DWORD.0, Some(&v as *const _ as _), 4); }
}

fn tray() -> HWND { crate::trayhost::explorer_tray().unwrap_or_default() }

fn abd(hwnd: HWND) -> APPBARDATA { APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() } }

fn stock_state() -> u32 { unsafe { crate::appbar::message(ABM_GETSTATE, &mut abd(tray())) as u32 } }

fn set_stock_state(s: u32) {
    let mut d = abd(tray());
    d.lParam = LPARAM(s as isize);
    unsafe { crate::appbar::message(ABM_SETSTATE, &mut d); }
}

/// Is the stock taskbar currently hidden by us?
pub fn stock_hidden_by_us() -> bool { get_dword(w!("TaskbarHidden")) == Some(1) }

/// Set the stock taskbar to auto-hide, remembering how it was. Safe to call repeatedly: if a
/// previous run left the marker (crash), the remembered original is kept, not overwritten
/// with our own auto-hide state.
pub fn hide_stock_taskbar() {
    if !stock_hidden_by_us() {
        set_dword(w!("OriginalTaskbarState"), stock_state());
        set_dword(w!("TaskbarHidden"), 1);
    }
    let orig = get_dword(w!("OriginalTaskbarState")).unwrap_or(ABS_ALWAYSONTOP);
    set_stock_state(orig | ABS_AUTOHIDE);
}

// ---- hiding the Windows taskbar windows themselves (not persistent: only while we run)

static HIDDEN_TRAYS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// Explorer's taskbar windows: Shell_TrayWnd and every Shell_SecondaryTrayWnd (other monitors).
fn tray_windows() -> Vec<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;
    let mut v: Vec<HWND> = crate::trayhost::explorer_tray().into_iter().collect();
    let mut prev: Option<HWND> = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Shell_SecondaryTrayWnd"), None) } {
        if h.is_invalid() { break; }
        v.push(h);
        prev = Some(h);
    }
    v
}

/// Hide Explorer's taskbar windows (auto-hide alone still pops up at the bottom edge).
/// Start, Win+X, toasts and flyouts are separate windows and keep working.
/// Explorer shows them again on its own at times (a mouse at the bottom edge, its Start opening),
/// so they are made transparent and click-through as well: until the re-hide there is nothing to see.
pub fn hide_tray_windows() {
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
    crate::hang::mark("shell_tray_hide");
    let wins = tray_windows();
    for h in &wins { crate::wintoast::hide(*h); unsafe { let _ = ShowWindow(*h, SW_HIDE); } }
    *HIDDEN_TRAYS.lock().unwrap_or_else(|e| e.into_inner()) = wins.iter().map(|h| h.0 as isize).collect();
}

/// Show them again (every restore path; also from a separate `--restore` process).
pub fn show_tray_windows() {
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNA, ShowWindow};
    HIDDEN_TRAYS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for h in tray_windows() { crate::wintoast::unhide(h); unsafe { let _ = ShowWindow(h, SW_SHOWNA); } }
}

/// For the hidden icons flyout: Explorer needs its taskbar shown to open it, but nobody has to see
/// it, so it stays transparent. `hide_tray_windows` ends this.
pub fn lend_tray_windows() {
    use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNA, ShowWindow};
    HIDDEN_TRAYS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for h in tray_windows() { crate::wintoast::hide(h); unsafe { let _ = ShowWindow(h, SW_SHOWNA); } }
}

/// A taskbar window we hid is showing again; `true` if it is at least transparent. None = all hidden.
pub fn tray_came_back() -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let v = HIDDEN_TRAYS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    v.into_iter().map(|h| HWND(h as _)).find(|h| unsafe { IsWindowVisible(*h) }.as_bool()).map(crate::wintoast::hidden_by_us)
}

/// Is this one of the taskbar windows we keep hidden? (WinEvent re-hide filter; never ours.)
pub fn is_hidden_tray(h: isize) -> bool { HIDDEN_TRAYS.lock().map(|v| v.contains(&h)).unwrap_or(false) }

/// A Shell_SecondaryTrayWnd (Explorer's taskbar on another monitor).
pub fn is_secondary_tray(h: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())]) == "Shell_SecondaryTrayWnd"
}

pub fn trays_hidden() -> bool { HIDDEN_TRAYS.lock().map(|v| !v.is_empty()).unwrap_or(false) }

/// Put the stock taskbar back the way it was. `force` turns auto-hide off even without a
/// saved state (used by `--restore`, the "it must come back" path).
pub fn restore_stock_taskbar(force: bool) -> bool {
    // in shell mode the only "Shell_TrayWnd" is ours: Explorer's saved state is left for later
    if crate::shellmode::active() { return false; }
    show_tray_windows();
    if stock_hidden_by_us() {
        let orig = get_dword(w!("OriginalTaskbarState")).unwrap_or(ABS_ALWAYSONTOP);
        set_stock_state(orig);
        set_dword(w!("TaskbarHidden"), 0);
        true
    } else if force {
        set_stock_state(stock_state() & !ABS_AUTOHIDE);
        true
    } else { false }
}

/// Crash / exit path: unregister our AppBar (frees the reserved strip) and restore the taskbar.
/// Only does thread-safe Win32 calls, so it can run from the panic hook on any thread.
pub fn emergency_restore() {
    let h = BAR.swap(0, Ordering::SeqCst);
    if h != 0 { unsafe { crate::appbar::message(ABM_REMOVE, &mut abd(HWND(h as _))); } }
    // the simple bars on other monitors
    let others: Vec<isize> = std::mem::take(&mut *crate::appbar::SECONDARY.lock().unwrap_or_else(|e| e.into_inner()));
    for h in others { unsafe { crate::appbar::message(ABM_REMOVE, &mut abd(HWND(h as _))); } }
    restore_stock_taskbar(false);
    // without our panel running, Windows' own notifications must be visible again
    restore_windows_notifications();
}

/// Panic hook + unhandled-exception filter, so the taskbar comes back even if we crash.
pub fn install_crash_guards() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let name = std::thread::current().name().unwrap_or("").to_string();
        crate::modules::log(&format!("panic on thread '{name}': {info}"));
        if name == "main" && crate::keys::catching() {
            // inside the keyboard hook: caught there, the key is passed on and the bar runs on
        } else if name == "main" {
            // the bar itself: give Windows its taskbar back before the process ends
            emergency_restore();
        } else {
            // a hosted module or helper thread: contained (panic = unwind); the bar keeps running
            crate::modules::module_panicked(&name);
        }
        prev(info);
    }));
    unsafe extern "system" fn filter(_: *const std::ffi::c_void) -> i32 {
        emergency_restore();
        0 // EXCEPTION_CONTINUE_SEARCH: let Windows report the crash as usual
    }
    unsafe { crate::ffi::SetUnhandledExceptionFilter(Some(filter)); }
}

// ---- our notification center in place of Windows' (HKCU only, undone whenever we stop)

const POLICY_KEY: PCWSTR = w!(r"Software\Policies\Microsoft\Windows\Explorer");
const POLICY_VALUE: PCWSTR = w!("DisableNotificationCenter");
/// Windows' main notification switches. Off means a toast never exists, for us either.
const SWITCHES: [(PCWSTR, PCWSTR, PCWSTR); 2] = [
    (w!(r"Software\Microsoft\Windows\CurrentVersion\PushNotifications"), w!("ToastEnabled"), w!("ToastSwitchWasOff")),
    (w!(r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings"), w!("NOC_GLOBAL_SETTING_TOASTS_ENABLED"), w!("ToastGlobalWasOff")),
];

fn user_dword(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) }.is_ok().then_some(v)
}

fn set_user_dword(key: PCWSTR, name: PCWSTR, v: u32) {
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_DWORD.0, Some(&v as *const _ as _), 4); }
}

/// Up to 0.3.4.2 "Hide Windows' own" wrote the DisableNotificationCenter policy. With it Windows
/// keeps no notifications at all, so there would be nothing to show: take ours back (never an
/// admin's own; the marker tells them apart).
pub fn remove_center_policy() {
    if get_dword(w!("WroteNotificationPolicy")) == Some(1) {
        unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, POLICY_KEY, POLICY_VALUE); }
        set_dword(w!("WroteNotificationPolicy"), 0);
    }
}

/// Make sure toasts are delivered while our notification center is the one that shows them.
/// A switch that was off is remembered first and put back by `restore_toast_switches`.
/// Returns true if something had to be switched on.
pub fn turn_on_toasts() -> bool {
    let mut changed = false;
    for (key, name, marker) in SWITCHES {
        if user_dword(key, name) == Some(0) {
            set_dword(marker, 1);
            set_user_dword(key, name, 1);
            changed = true;
        }
    }
    changed
}

pub fn restore_toast_switches() {
    for (key, name, marker) in SWITCHES {
        if get_dword(marker) == Some(1) {
            set_user_dword(key, name, 0);
            set_dword(marker, 0);
        }
    }
}

/// Everything back to Windows: its banner and center visible, its switches as they were.
pub fn restore_windows_notifications() {
    crate::wintoast::restore();
    restore_toast_switches();
    remove_center_policy();
}

// ---- start with Windows (HKCU Run, off by default)

pub fn autostart_enabled() -> bool {
    let mut n = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, Some(&mut n)).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).unwrap_or_default();
            let v: Vec<u16> = format!("\"{exe}\"").encode_utf16().chain(Some(0)).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

/// Message box from inside the running app: on its own thread, so the UI thread never sits in
/// a modal loop.
pub fn message_async(text: &str, error: bool) {
    let t = text.to_string();
    std::thread::spawn(move || message(&t, error));
}

/// Plain message box (used by `--restore` and on fatal errors).
pub fn message(text: &str, error: bool) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let t = HSTRING::from(text);
    unsafe { MessageBoxW(None, &t, w!("Cosmos Taskbar"), if error { MB_ICONERROR } else { MB_ICONINFORMATION }); }
}
