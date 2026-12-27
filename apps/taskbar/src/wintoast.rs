//! Keeps Windows' own notification banners and its notification center out of sight while ours
//! replace them. Both are windows of ShellExperienceHost.exe; they are made fully transparent and
//! click-through (a layered window with alpha 0), nothing is switched off. So toasts still arrive,
//! Windows still keeps them, and our listener (winnotif.rs) sees every one.
//!
//! Nothing is stored: `restore()` recognizes a window we hid by its state (layered, alpha 0), so
//! quitting, a crash, `--restore` or the next start puts it back without a saved handle.

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use crate::toast_logic::{Kind, kind_of};

static ON: AtomicBool = AtomicBool::new(false);
static BANNER: AtomicIsize = AtomicIsize::new(0);
static CENTER: AtomicIsize = AtomicIsize::new(0);
/// "No banner window found" was logged (once per run).
static SAID: AtomicBool = AtomicBool::new(false);

fn title(h: HWND) -> String {
    let mut b = [0u16; 96];
    let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n.min(b.len())])
}

/// Is this one of Windows' two notification windows? (class, process and title must all fit)
fn classify(h: HWND) -> Option<Kind> {
    if crate::shell::class_of(h) != "Windows.UI.Core.CoreWindow" { return None; }
    let k = kind_of(&title(h))?;
    crate::shell::window_exe(h).to_lowercase().ends_with("shellexperiencehost.exe").then_some(k)
}

/// Every top-level CoreWindow (EnumWindows leaves these out).
fn core_windows() -> Vec<HWND> {
    let mut v = Vec::new();
    let mut prev: Option<HWND> = None;
    while let Ok(h) = unsafe { FindWindowExW(None, prev, w!("Windows.UI.Core.CoreWindow"), None) } {
        // (a window closing while we walk could restart the list: never loop forever)
        if h.is_invalid() || v.len() > 500 { break; }
        v.push(h);
        prev = Some(h);
    }
    v
}

/// Fully transparent and click-through (safety.rs does the same to Windows' taskbar).
pub fn hide(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let want = ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;
        if ex != want { SetWindowLongPtrW(h, GWL_EXSTYLE, want); }
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
    }
}

pub fn hidden_by_us(h: HWND) -> bool {
    let (mut a, mut f) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
    unsafe {
        GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 != 0
            && GetLayeredWindowAttributes(h, None, Some(&mut a), Some(&mut f)).is_ok() && f.0 & LWA_ALPHA.0 != 0 && a == 0
    }
}

/// Undo `hide` (only on a window that is in that state).
pub fn unhide(h: HWND) {
    if !hidden_by_us(h) { return; }
    unsafe {
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !((WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize));
    }
}

/// Start (or keep) hiding them. Cheap enough to call again whenever something changed.
pub fn enable() {
    let first = !ON.swap(true, Ordering::Relaxed);
    let mut other = Vec::new();
    for h in core_windows() {
        match classify(h) {
            Some(k) => { slot(k).store(h.0 as isize, Ordering::Relaxed); hide(h); }
            None => if first && crate::shell::window_exe(h).to_lowercase().ends_with("shellexperiencehost.exe") { other.push(title(h)); }
        }
    }
    let banner = HWND(BANNER.load(Ordering::Relaxed) as _);
    if first {
        // did Windows accept it? (says in the log which windows were found, for support)
        let state = |v: isize| if v == 0 { "not open yet" } else if hidden_by_us(HWND(v as _)) { "hidden" } else { "REFUSED" };
        crate::modules::log(&format!("notifications: Windows' banner {}, center {}, other ShellExperienceHost windows {other:?}", state(banner.0 as isize), state(CENTER.load(Ordering::Relaxed))));
    }
}

/// A notification was announced: if Windows' banner isn't known yet, find it now rather than when
/// it shows (any thread).
pub fn look() {
    if !ON.load(Ordering::Relaxed) || BANNER.load(Ordering::Relaxed) != 0 { return; }
    for h in core_windows() {
        if let Some(k) = classify(h) { slot(k).store(h.0 as isize, Ordering::Relaxed); hide(h); }
    }
}

fn slot(k: Kind) -> &'static AtomicIsize { match k { Kind::Banner => &BANNER, Kind::Center => &CENTER } }

/// Give both windows back (thread-safe, also from a separate `--restore` process).
pub fn restore() {
    ON.store(false, Ordering::Relaxed);
    for h in core_windows() {
        if classify(h).is_some() { unhide(h); }
    }
    BANNER.store(0, Ordering::Relaxed);
    CENTER.store(0, Ordering::Relaxed);
}

/// A window was shown, uncloaked or came to the front (WinEvent hook). Returns which of the two
/// it is, after hiding it again: Windows makes new ones when ShellExperienceHost restarts.
pub fn on_shown(h: HWND) -> Option<Kind> {
    if !ON.load(Ordering::Relaxed) { return None; }
    let v = h.0 as isize;
    let k = if v == BANNER.load(Ordering::Relaxed) { Kind::Banner } else if v == CENTER.load(Ordering::Relaxed) { Kind::Center } else {
        let k = classify(h)?;
        slot(k).store(v, Ordering::Relaxed);
        k
    };
    hide(h);
    if k == Kind::Banner && !hidden_by_us(h) && !SAID.swap(true, Ordering::Relaxed) {
        crate::modules::log("notifications: Windows didn't let its banner be hidden; both banners will show");
    }
    Some(k)
}
