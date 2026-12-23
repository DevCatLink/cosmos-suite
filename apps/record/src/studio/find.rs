//! What can be added to a scene: the displays and the open windows, and finding them again later.

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PWSTR};

use super::model::Kind;
use crate::rec::Target;

#[derive(Clone, Debug)]
pub struct Display { pub handle: isize, pub device: String, pub w: i32, pub h: i32, pub main: bool }

pub fn displays() -> Vec<Display> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<Display>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() {
            let r = mi.monitorInfo.rcMonitor;
            let n = mi.szDevice.iter().position(|c| *c == 0).unwrap_or(mi.szDevice.len());
            out.push(Display { handle: m.0 as isize, device: String::from_utf16_lossy(&mi.szDevice[..n]), w: r.right - r.left, h: r.bottom - r.top, main: mi.monitorInfo.dwFlags & 1 != 0 });
        }
        BOOL(1)
    }
    let mut v: Vec<Display> = Vec::new();
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize)); }
    v.sort_by_key(|d| !d.main);
    v
}

fn text(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut b = [0u16; 512];
    let n = f(&mut b).max(0) as usize;
    String::from_utf16_lossy(&b[..n.min(b.len())])
}

fn exe(h: HWND) -> String {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok { return String::new(); }
        String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap_or("").to_string()
    }
}

/// Open windows with a title, front to back, without our own.
pub fn windows() -> Vec<Kind> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<Kind>) };
        unsafe {
            if !IsWindowVisible(h).as_bool() { return BOOL(1); }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 { return BOOL(1); }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if cloaked != 0 || pid == std::process::id() { return BOOL(1); }
            let title = text(|b| GetWindowTextW(h, b));
            let class = text(|b| GetClassNameW(h, b));
            if title.is_empty() || matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") { return BOOL(1); }
            out.push(Kind::Window { hwnd: h.0 as i64, exe: exe(h), class, title });
        }
        BOOL(1)
    }
    let mut v: Vec<Kind> = Vec::new();
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)); }
    v
}

/// The live display or window behind a source, if it is there now.
pub fn target(k: &Kind) -> Option<Target> {
    match k {
        Kind::Display { device } => {
            let all = displays();
            // a display that is gone (undocked): the main one, so the scene isn't empty
            all.iter().find(|d| d.device == *device).or(all.first()).map(|d| Target::Monitor(d.handle))
        }
        Kind::Window { hwnd, exe: e, class: c, title: t } => {
            let h = HWND(*hwnd as _);
            // the very window that was picked (handles are reused, so its class must still fit)
            if *hwnd != 0 && unsafe { IsWindow(Some(h)) }.as_bool() && text(|b| unsafe { GetClassNameW(h, b) }) == *c && exe(h).eq_ignore_ascii_case(e) {
                return Some(Target::Window(*hwnd as isize));
            }
            best(&windows(), e, c, t).map(|h| Target::Window(h as isize))
        }
        _ => None,
    }
}

/// The same program and window class; the same title if there are several.
fn best(all: &[Kind], e: &str, c: &str, t: &str) -> Option<i64> {
    all.iter().filter_map(|k| match k {
        Kind::Window { hwnd, exe, class, title } if exe.eq_ignore_ascii_case(e) && class == c => Some((title != t, *hwnd)),
        _ => None,
    }).min_by_key(|x| x.0).map(|x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finds_the_window_again() {
        let w = |hwnd, exe: &str, title: &str| Kind::Window { hwnd, exe: exe.into(), class: "C".into(), title: title.into() };
        let all = [w(1, "a.exe", "One"), w(2, "b.exe", "Two"), w(3, "A.exe", "Three")];
        assert_eq!(best(&all, "a.exe", "C", "Three"), Some(3));
        assert_eq!(best(&all, "a.exe", "C", "gone"), Some(1));
        assert_eq!(best(&all, "c.exe", "C", "One"), None);
    }
}
