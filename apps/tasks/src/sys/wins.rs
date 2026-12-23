//! Which processes own a visible app window (Task Manager's "Apps"), with the window's title.
//! Store apps draw inside ApplicationFrameHost's frame; their real process owns the CoreWindow child.

use std::collections::HashMap;

use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

#[derive(Clone, Debug)]
pub struct AppWindow { pub hwnd: isize, pub title: String }

fn pid_of(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    pid
}

fn title(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

unsafe extern "system" fn child(h: HWND, l: LPARAM) -> BOOL {
    let found = unsafe { &mut *(l.0 as *mut Option<u32>) };
    if class(h) == "Windows.UI.Core.CoreWindow" { *found = Some(pid_of(h)); return false.into(); }
    true.into()
}

unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
    let out = unsafe { &mut *(l.0 as *mut HashMap<u32, AppWindow>) };
    unsafe {
        if !IsWindowVisible(h).as_bool() { return true.into(); }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) { return true.into(); }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 { return true.into(); }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 { return true.into(); }
    }
    let t = title(h);
    if t.is_empty() { return true.into(); }
    let mut pid = pid_of(h);
    if class(h) == "ApplicationFrameWindow" {
        let mut inner: Option<u32> = None;
        unsafe { let _ = EnumChildWindows(Some(h), Some(child), LPARAM(&mut inner as *mut _ as isize)); }
        if let Some(p) = inner { pid = p; }
    }
    if pid != 0 { out.entry(pid).or_insert(AppWindow { hwnd: h.0 as isize, title: t }); }
    true.into()
}

/// pid → its main visible window.
pub fn app_windows() -> HashMap<u32, AppWindow> {
    let mut out: HashMap<u32, AppWindow> = HashMap::new();
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize)); }
    out
}

/// Ask an app to close nicely (WM_CLOSE to its top-level windows), like closing it from the taskbar.
pub fn close_windows(pid: u32) -> bool {
    struct C { pid: u32, sent: bool }
    unsafe extern "system" fn f(h: HWND, l: LPARAM) -> BOOL {
        let c = unsafe { &mut *(l.0 as *mut C) };
        if pid_of(h) == c.pid && unsafe { IsWindowVisible(h) }.as_bool() {
            unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default()); }
            c.sent = true;
        }
        true.into()
    }
    let mut c = C { pid, sent: false };
    unsafe { let _ = EnumWindows(Some(f), LPARAM(&mut c as *mut _ as isize)); }
    c.sent
}

/// Does the process still show an app window that responds?
pub fn window_open(pid: u32) -> bool {
    app_windows().get(&pid).is_some_and(|w| !unsafe { IsHungAppWindow(HWND(w.hwnd as _)) }.as_bool())
}

/// Bring a window to the front (restoring it when minimised).
pub fn activate(hwnd: isize) {
    let h = HWND(hwnd as _);
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
            // Windows doesn't let a normal process do that to an elevated window; ours accepts this message
            if IsIconic(h).as_bool() { let _ = PostMessageW(Some(h), WM_SYSCOMMAND, windows::Win32::Foundation::WPARAM(SC_RESTORE as usize), LPARAM(0)); }
        }
        let _ = SetForegroundWindow(h);
    }
}
