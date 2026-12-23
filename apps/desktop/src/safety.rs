//! Everything Cosmos Desktop changes outside its own folder, and how it is undone.
//!
//! 1. Explorer's desktop icons, only with "Replace desktop icons" on. Before hiding them a marker
//!    (HKCU\Software\GalaxyStudio\Desktop\IconsHiddenByUs = 1) is written; the icons come back on
//!    quit, on a crash (panic hook + unhandled-exception filter), at sign-out, from
//!    "Restore Windows desktop", from `GalaxyDesktop.exe --restore`, and at the next start if the
//!    marker is still set while the grid is off.
//! 2. Our wallpaper window inside the WorkerW: a child window of our process, so Windows removes it
//!    when we exit; the WorkerW is asked to repaint the Windows wallpaper.
//! 3. Optionally HKCU\...\Run\GalaxyDesktop (start with Windows; off by default).
//!
//! Nothing touches HKLM, services, or Explorer's process.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use crate::util::{reg_delete, reg_get_dword, reg_get_string, reg_set_dword, reg_set_string};

const KEY: &str = r"Software\GalaxyStudio\Desktop";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "GalaxyDesktop";
const ADV_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

/// Our wallpaper window (crash path hides it so the Windows wallpaper shows at once).
pub static WALL: AtomicIsize = AtomicIsize::new(0);
/// Video wallpaper windows on the other monitors (lock-free: the crash path reads them).
static EXTRA_WALLS: [AtomicIsize; 8] = [const { AtomicIsize::new(0) }; 8];

pub fn add_extra_wall(h: isize) {
    if let Some(slot) = EXTRA_WALLS.iter().find(|s| s.load(Ordering::SeqCst) == 0) { slot.store(h, Ordering::SeqCst); }
}
pub fn clear_extra_walls() { for s in &EXTRA_WALLS { s.store(0, Ordering::SeqCst); } }
/// Our wallpaper window, if we show one.
pub fn wall() -> Option<windows::Win32::Foundation::HWND> {
    let h = WALL.load(Ordering::SeqCst);
    (h != 0).then_some(windows::Win32::Foundation::HWND(h as _))
}
pub fn is_wall(h: windows::Win32::Foundation::HWND) -> bool {
    let h = h.0 as isize;
    h != 0 && (WALL.load(Ordering::SeqCst) == h || EXTRA_WALLS.iter().any(|s| s.load(Ordering::SeqCst) == h))
}
static GUARDS: AtomicBool = AtomicBool::new(false);

pub fn icons_hidden_by_us() -> bool { reg_get_dword(KEY, "IconsHiddenByUs") == Some(1) }

/// Hide Explorer's desktop icons (our grid replaces them). Nothing to do, and nothing to remember,
/// while Explorer's desktop isn't there.
pub fn hide_explorer_icons() {
    if crate::layer::defview().is_none() { return; }
    if !icons_hidden_by_us() {
        // remember whether the user had them hidden already, so restoring keeps that choice
        let was_hidden = crate::layer::explorer_icons_visible().map(|v| !v).unwrap_or(reg_get_dword(ADV_KEY, "HideIcons") == Some(1));
        reg_set_dword(KEY, "IconsWereHidden", was_hidden as u32);
        reg_set_dword(KEY, "IconsHiddenByUs", 1);
    }
    crate::layer::set_explorer_icons(false);
}

/// Put Explorer's icons back the way they were. Thread-safe Win32 only (runs in the crash path).
pub fn restore_explorer_icons(force: bool) {
    if icons_hidden_by_us() {
        let were_hidden = reg_get_dword(KEY, "IconsWereHidden") == Some(1);
        show_explorer_icons(!were_hidden);
        reg_set_dword(KEY, "IconsHiddenByUs", 0);
    } else if force {
        show_explorer_icons(true);
    }
}

/// Explorer's icons on or off; while Explorer isn't there, through the setting it reads when it starts.
fn show_explorer_icons(show: bool) {
    if !crate::layer::set_explorer_icons(show) { reg_set_dword(ADV_KEY, "HideIcons", !show as u32); }
}

/// Crash / exit path: icons back, our wallpaper window gone.
pub fn emergency_restore() {
    restore_explorer_icons(false);
    for w in std::iter::once(WALL.swap(0, Ordering::SeqCst)).chain(EXTRA_WALLS.iter().map(|s| s.swap(0, Ordering::SeqCst))) {
        if w == 0 { continue; }
        use windows::Win32::UI::WindowsAndMessaging::*;
        unsafe { let _ = ShowWindow(windows::Win32::Foundation::HWND(w as _), SW_HIDE); }
    }
}

/// Panic hook + unhandled-exception filter (chained to whatever the host process had), so the
/// Windows desktop comes back even if we crash — also when hosted inside Cosmos Taskbar.
pub fn install_crash_guards() {
    if GUARDS.swap(true, Ordering::SeqCst) { return; }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        emergency_restore();
        prev(info);
    }));
    use windows::Win32::System::Diagnostics::Debug::*;
    static PREV: AtomicIsize = AtomicIsize::new(0);
    unsafe extern "system" fn filter(e: *const EXCEPTION_POINTERS) -> i32 {
        emergency_restore();
        let p = PREV.load(Ordering::SeqCst);
        if p != 0 {
            let f: unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32 = unsafe { std::mem::transmute(p) };
            return unsafe { f(e) };
        }
        0 // EXCEPTION_CONTINUE_SEARCH: let Windows report the crash as usual
    }
    let old = unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    if let Some(f) = old { PREV.store(f as usize as isize, Ordering::SeqCst); }
}

// ---- start with Windows (HKCU Run, off by default)

pub fn autostart_enabled() -> bool { reg_get_string(RUN_KEY, RUN_VALUE).is_some() }

pub fn set_autostart(on: bool) {
    if on {
        // when hosted inside Cosmos Taskbar, register our own exe, not the host's
        let me = std::env::current_exe().ok().filter(|p| p.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("GalaxyDesktop")));
        let Some(p) = me.or_else(|| crate::util::sibling_exe("GalaxyDesktop")) else { return };
        let exe = p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
        reg_set_string(RUN_KEY, RUN_VALUE, &format!("\"{exe}\""));
    } else {
        reg_delete(RUN_KEY, RUN_VALUE);
    }
}
