//! Our bar as a Windows AppBar: SHAppBarMessage(ABM_NEW / ABM_SETPOS) reserves a strip at the
//! bottom of the primary monitor, so maximized windows stop above it, and Windows tells us about
//! full-screen apps (ABN_FULLSCREENAPP) and layout changes (ABN_POSCHANGED).

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;

use crate::config::{Config, Shape};

pub fn primary_monitor() -> RECT {
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut mi);
        mi.rcMonitor
    }
}

/// Where everything goes, in physical pixels (window/reserve) and points (pill, inside the window).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geo {
    pub win: RECT,
    /// Height of the strip reserved from other windows.
    pub reserve: i32,
    pub pill: egui::Rect,
    pub radius: f32,
    pub floating: bool,
    /// The bar window *is* the visible shape (Mica/Acrylic: DWM draws corners and shadow).
    pub material: bool,
}

impl Default for Geo {
    fn default() -> Self { Geo { win: RECT::default(), reserve: 0, pill: egui::Rect::NOTHING, radius: 0.0, floating: true, material: false } }
}

pub fn compute(cfg: &Config, material: bool, mon: RECT, scale: f32) -> Geo {
    let px = |dip: f32| (dip * scale).round() as i32;
    let h = px(cfg.size as f32);
    let floating = matches!(cfg.shape, Shape::Floating | Shape::Islands);
    // islands are always drawn by us (a window material would fill the gaps between them)
    let material = material && cfg.shape != Shape::Islands;
    let (gx, gtop, gbot) = if floating { (px(8.0), px(6.0), px(6.0)) } else { (0, 0, 0) };
    let reserve = h + gtop + gbot;
    let strip = RECT { left: mon.left, top: mon.bottom - reserve, right: mon.right, bottom: mon.bottom };
    let pt = |v: i32| v as f32 / scale;
    if floating && material {
        let win = RECT { left: mon.left + gx, top: mon.bottom - gbot - h, right: mon.right - gx, bottom: mon.bottom - gbot };
        let pill = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(pt(win.right - win.left), pt(h)));
        return Geo { win, reserve, pill, radius: 0.0, floating, material };
    }
    // self-drawn: the window spans the strip down to the screen edge (shadow in the margins,
    // and clicks on the very bottom pixel still reach the bar)
    let w = strip.right - strip.left;
    let pill = egui::Rect::from_min_max(egui::pos2(pt(gx), pt(gtop)), egui::pos2(pt(w - gx), pt(gtop + h)));
    let radius = if floating { (pt(h) / 2.0).min(26.0) } else { 0.0 };
    Geo { win: strip, reserve, pill, radius, floating, material }
}

/// One registered AppBar (the full bar, and one per other monitor's simple bar).
pub struct AppBar {
    hwnd: HWND,
    registered: bool,
    /// The strip we last reserved with ABM_SETPOS.
    last: std::cell::Cell<Option<(i32, i32, i32, i32)>>,
    /// The full bar (the crash path unregisters it through safety::BAR; simple bars through SECONDARY).
    primary: bool,
}

/// The simple bars' AppBar windows, so the crash path can unregister them from any thread.
pub static SECONDARY: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

/// Every monitor (handle, full rect, work area), the primary one first.
pub fn monitors() -> Vec<(isize, RECT, RECT, bool)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {
        let v = unsafe { &mut *(l.0 as *mut Vec<(isize, RECT, RECT, bool)>) };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if unsafe { GetMonitorInfoW(m, &mut mi) }.as_bool() { v.push((m.0 as isize, mi.rcMonitor, mi.rcWork, mi.dwFlags & 1 != 0)); }
        windows::core::BOOL(1)
    }
    let mut v: Vec<(isize, RECT, RECT, bool)> = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), windows::Win32::Foundation::LPARAM(&mut v as *mut _ as isize)); }
    v.sort_by_key(|m| (!m.3, m.1.left, m.1.top));
    v
}

fn abd(hwnd: HWND) -> APPBARDATA { APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() } }

/// SHAppBarMessage, always answered by Explorer itself (never through our tray window).
pub unsafe fn message(msg: u32, d: *mut APPBARDATA) -> usize { crate::trayhost::direct(|| unsafe { SHAppBarMessage(msg, d) }) }

impl AppBar {
    pub fn new(hwnd: HWND, callback_msg: u32) -> Self { Self::register(hwnd, callback_msg, true) }

    /// A simple bar on another monitor.
    pub fn new_secondary(hwnd: HWND, callback_msg: u32) -> Self { Self::register(hwnd, callback_msg, false) }

    fn register(hwnd: HWND, callback_msg: u32, primary: bool) -> Self {
        crate::hang::mark("appbar:new");
        let mut d = abd(hwnd);
        d.uCallbackMessage = callback_msg;
        let registered = unsafe { message(ABM_NEW, &mut d) } != 0;
        if registered {
            if primary { crate::safety::BAR.store(hwnd.0 as isize, std::sync::atomic::Ordering::SeqCst); }
            else { SECONDARY.lock().unwrap_or_else(|e| e.into_inner()).push(hwnd.0 as isize); }
        }
        AppBar { hwnd, registered, last: std::cell::Cell::new(None), primary }
    }

    /// Where Windows would put a `reserve` px strip at the bottom of `mon` (ABM_QUERYPOS only:
    /// nothing is reserved and no window moves). Returns the bottom edge it would grant.
    pub fn query(&self, mon: RECT, reserve: i32) -> i32 {
        if !self.registered { return mon.bottom; }
        let mut d = abd(self.hwnd);
        d.uEdge = ABE_BOTTOM;
        d.rc = RECT { left: mon.left, top: mon.bottom - reserve, right: mon.right, bottom: mon.bottom };
        unsafe { message(ABM_QUERYPOS, &mut d); }
        d.rc.bottom
    }

    /// Reserve `reserve` px at the bottom of `mon`; returns the bottom edge Windows granted
    /// (higher up if another bar, e.g. a visible Windows taskbar, already sits there).
    pub fn set_pos(&self, mon: RECT, reserve: i32) -> i32 {
        crate::hang::mark("appbar:setpos");
        if !self.registered { return mon.bottom; }
        let mut d = abd(self.hwnd);
        d.uEdge = ABE_BOTTOM;
        d.rc = RECT { left: mon.left, top: mon.bottom - reserve, right: mon.right, bottom: mon.bottom };
        unsafe {
            message(ABM_QUERYPOS, &mut d);
            d.rc.top = d.rc.bottom - reserve;
            // only when it changes: every ABM_SETPOS makes Windows recompute the work area and move
            // maximized windows, so a repeated one is never "free"
            if self.last.get() != Some((d.rc.left, d.rc.top, d.rc.right, d.rc.bottom)) {
                message(ABM_SETPOS, &mut d);
                self.last.set(Some((d.rc.left, d.rc.top, d.rc.right, d.rc.bottom)));
                let mut wa = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(windows::Win32::UI::WindowsAndMessaging::SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
                crate::modules::log(&format!("appbar: reserved {reserve} px, strip {}..{} x {}..{}; work area now {}..{} x {}..{}",
                    d.rc.left, d.rc.right, d.rc.top, d.rc.bottom, wa.left, wa.right, wa.top, wa.bottom));
            }
        }
        d.rc.bottom
    }

    /// The next set_pos sends ABM_SETPOS even for the same strip.
    pub fn forget(&self) { self.last.set(None); }

    pub fn remove(&mut self) {
        crate::hang::mark("appbar:remove");
        if self.registered {
            unsafe { message(ABM_REMOVE, &mut abd(self.hwnd)); }
            self.registered = false;
            if self.primary { crate::safety::BAR.store(0, std::sync::atomic::Ordering::SeqCst); }
            else { SECONDARY.lock().unwrap_or_else(|e| e.into_inner()).retain(|h| *h != self.hwnd.0 as isize); }
        }
    }
}

impl Drop for AppBar { fn drop(&mut self) { self.remove(); } }

/// AppBar housekeeping Windows asks for on activation / moves (stateless, safe in any wndproc).
pub fn notify(hwnd: HWND, msg: u32) {
    let mut d = abd(hwnd);
    unsafe { SHAppBarMessage(msg, &mut d); }
}
