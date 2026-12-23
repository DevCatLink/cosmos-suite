//! Which monitors show a full-screen app: the bars step behind it. Explorer's own notice
//! (ABN_FULLSCREENAPP) misses many borderless games and videos and doesn't exist at all without
//! Explorer (Cosmos Shell), so we look at the windows ourselves, monitor by monitor.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

/// What we look at in a window.
#[derive(Clone, Copy, Default, Debug)]
pub struct Look {
    /// It covers its whole monitor, the bar's strip included.
    pub covers: bool,
    /// Title bar and sizing frame styles, maximized.
    pub caption: bool, pub frame: bool, pub zoomed: bool,
    pub foreground: bool, pub topmost: bool,
    /// Windows that lie over others without being an app: click-through and never-active overlays,
    /// tool windows, menus and dialogs of another window.
    pub overlay: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Says { Full, NotFull, Skip }

/// A maximized window can reach over the bar's strip too (auto-hide, or its invisible frame): with
/// a title bar or frame it's still an ordinary window, not a full-screen one.
pub fn is_full(l: Look) -> bool { l.covers && !(l.zoomed && (l.caption || l.frame)) }

/// What the topmost windows of a monitor say, one after the other from the front: the first that
/// doesn't answer `Skip` decides.
pub fn judge(l: Look) -> Says {
    if l.foreground { return if is_full(l) { Says::Full } else if l.overlay { Says::Skip } else { Says::NotFull }; }
    if l.overlay { return Says::Skip; }
    if is_full(l) { return Says::Full; }
    // a small always-on-top window (picture in picture, a mini player) floats over a game or video
    if l.topmost { Says::Skip } else { Says::NotFull }
}

fn monitor(h: HWND) -> Option<(isize, RECT)> {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow};
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
        (!m.is_invalid() && GetMonitorInfoW(m, &mut mi).as_bool()).then_some((m.0 as isize, mi.rcMonitor))
    }
}

fn look(h: HWND, mon: &RECT, fg: HWND) -> Look {
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owned = GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        Look {
            covers: r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom,
            caption: style & WS_CAPTION.0 == WS_CAPTION.0, frame: style & WS_THICKFRAME.0 != 0, zoomed: IsZoomed(h).as_bool(),
            foreground: h == fg, topmost: ex & WS_EX_TOPMOST.0 != 0,
            overlay: ex & WS_EX_APPWINDOW.0 == 0 && (ex & (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) != 0 || owned),
        }
    }
}

/// Windows' own full-size helpers (Start, search, Alt+Tab, snapping) and the desktop.
fn windows_own(h: HWND) -> bool {
    if crate::shell::is_desktop_window(h) { return true; }
    match crate::shell::class_of(h).as_str() {
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "XamlExplorerHostIslandWindow" | "MultitaskingViewFrame" | "TaskSwitcherWnd" | "ForegroundStaging" | "SnapAssistFlyout" => true,
        // the Snipping Tool's overlay (seen on a real laptop): the bar has to stay to be in the picture
        "XamlWindow" | "ScreenClippingWindow" => crate::shell::window_exe(h).to_lowercase().ends_with(r"\snippingtool.exe"),
        "Windows.UI.Core.CoreWindow" => crate::shell::window_exe(h).to_lowercase().contains(r"\systemapps\"),
        _ => false,
    }
}

/// Is this one window full-screen on its monitor? (Cheap: for the window in front.)
pub fn window_is_full(h: HWND) -> bool {
    if h.is_invalid() { return false; }
    let Some((_, r)) = monitor(h) else { return false };
    is_full(look(h, &r, h)) && !windows_own(h)
}

/// The monitors a full-screen app is on, with that app's window.
pub fn monitors() -> Vec<(isize, HWND)> {
    struct S { fg: HWND, done: Vec<(isize, Option<HWND>)> }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            let s = &mut *(l.0 as *mut S);
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() { return true.into(); }
            let Some((m, r)) = monitor(h) else { return true.into() };
            if s.done.iter().any(|d| d.0 == m) { return true.into(); }
            let says = judge(look(h, &r, s.fg));
            if says == Says::Skip { return true.into(); }
            // (the costlier questions only for windows that would decide)
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == std::process::id() || crate::tasks::cloaked(h) || windows_own(h) { return true.into(); }
            s.done.push((m, (says == Says::Full).then_some(h)));
            true.into()
        }
    }
    let mut s = S { fg: unsafe { GetForegroundWindow() }, done: Vec::new() };
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut _ as isize)); }
    s.done.into_iter().filter_map(|(m, h)| h.map(|h| (m, h))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const FG: Look = Look { covers: true, caption: false, frame: false, zoomed: false, foreground: true, topmost: false, overlay: false };

    #[test]
    fn full_screen_apps_hide_the_bar() {
        assert_eq!(judge(FG), Says::Full);
        // a game or video on this monitor while you work on another one
        assert_eq!(judge(Look { foreground: false, ..FG }), Says::Full);
        assert_eq!(judge(Look { foreground: false, topmost: true, ..FG }), Says::Full);
        // UWP full screen keeps its title bar style, but isn't maximized
        assert_eq!(judge(Look { caption: true, frame: true, ..FG }), Says::Full);
        // borderless and "maximized", as some games do it
        assert_eq!(judge(Look { zoomed: true, ..FG }), Says::Full);
        // in front, whatever its extended styles are
        assert_eq!(judge(Look { overlay: true, ..FG }), Says::Full);
    }

    #[test]
    fn maximized_windows_do_not() {
        // with auto-hide a maximized window covers the whole monitor
        assert_eq!(judge(Look { zoomed: true, caption: true, frame: true, ..FG }), Says::NotFull);
        // browsers draw their own title bar but keep the frame
        assert_eq!(judge(Look { zoomed: true, frame: true, ..FG }), Says::NotFull);
        assert_eq!(judge(Look { covers: false, zoomed: true, caption: true, frame: true, ..FG }), Says::NotFull);
        assert_eq!(judge(Look { covers: false, ..FG }), Says::NotFull);
    }

    #[test]
    fn things_on_top_of_a_game() {
        let other = Look { foreground: false, covers: false, ..FG };
        // a click-through overlay over the whole screen is no app
        assert_eq!(judge(Look { covers: true, overlay: true, ..other }), Says::Skip);
        assert_eq!(judge(Look { topmost: true, ..other }), Says::Skip);
        // a menu or dialog of the game in front
        assert_eq!(judge(Look { foreground: true, overlay: true, ..other }), Says::Skip);
        // an ordinary window over the game brings the bar back
        assert_eq!(judge(other), Says::NotFull);
    }
}
