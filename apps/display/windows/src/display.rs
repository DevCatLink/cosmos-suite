//! Monitors and windows: find the virtual monitor (EDID id MTT1337), switch it on next to the
//! laptop screen with the tablet's mode, switch it off again, and list windows for "Send window
//! to tablet". Uses the classic display-settings API (per-user, no admin).

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINTL, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::settings::Arrange;

#[derive(Clone, Debug, PartialEq)]
pub struct Mon {
    /// GDI device name, e.g. `\\.\DISPLAY2`.
    pub name: String,
    pub attached: bool,
    pub primary: bool,
    pub virt: bool,
    /// Desktop rectangle in physical pixels: x, y, width, height.
    pub rect: (i32, i32, i32, i32),
}

fn wstr(a: &[u16]) -> String { String::from_utf16_lossy(&a[..a.iter().position(|&c| c == 0).unwrap_or(a.len())]) }

fn current(name: &str) -> Option<(i32, i32, u32, u32, u32)> {
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    unsafe {
        if !EnumDisplaySettingsExW(&HSTRING::from(name), ENUM_CURRENT_SETTINGS, &mut dm, ENUM_DISPLAY_SETTINGS_FLAGS(0)).as_bool() { return None; }
        let p = dm.Anonymous1.Anonymous2.dmPosition;
        Some((p.x, p.y, dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency))
    }
}

/// Every display output Windows knows, attached or not.
pub fn monitors() -> Vec<Mon> {
    let mut out = vec![];
    unsafe {
        let mut i = 0;
        loop {
            let mut ad = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            if !EnumDisplayDevicesW(PCWSTR::null(), i, &mut ad, 0).as_bool() { break; }
            i += 1;
            let name = wstr(&ad.DeviceName);
            // the monitor on this output: its device interface path carries the EDID id
            let mut md = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            let has_mon = EnumDisplayDevicesW(&HSTRING::from(name.as_str()), 0, &mut md, EDD_GET_DEVICE_INTERFACE_NAME).as_bool();
            let mon_id = if has_mon { wstr(&md.DeviceID).to_ascii_uppercase() } else { String::new() };
            let adapter = wstr(&ad.DeviceString);
            let virt = mon_id.contains("MTT1337") || adapter.contains("Virtual Display Driver");
            if !has_mon && !virt { continue; }
            let attached = ad.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != DISPLAY_DEVICE_STATE_FLAGS(0);
            let primary = ad.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != DISPLAY_DEVICE_STATE_FLAGS(0);
            let rect = if attached { current(&name).map(|(x, y, w, h, _)| (x, y, w as i32, h as i32)).unwrap_or_default() } else { (0, 0, 0, 0) };
            out.push(Mon { name, attached, primary, virt, rect });
        }
    }
    out
}

pub fn find_virtual() -> Option<Mon> { monitors().into_iter().find(|m| m.virt) }
pub fn primary() -> Option<Mon> { monitors().into_iter().find(|m| m.primary) }

fn apply() -> Result<(), String> {
    let r = unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), None, None, CDS_TYPE(0), None) };
    if r == DISP_CHANGE_SUCCESSFUL { Ok(()) } else { Err(format!("Windows refused the display change (code {})", r.0)) }
}

/// Exists while we have the virtual monitor switched on. After a crash or power cut it tells the
/// next start to switch the monitor off, or windows could sit on a screen nobody sees.
fn attached_mark() -> std::path::PathBuf { crate::settings::data_dir().join("monitor-on") }

/// At start: switch off a virtual monitor that an earlier run left on (never one we didn't switch on).
pub fn detach_leftover() {
    if !attached_mark().exists() { return; }
    match find_virtual().filter(|m| m.attached) {
        Some(m) => match detach(&m.name) {
            Ok(()) => crate::state::log("switched off the virtual monitor left on by the last run"),
            Err(e) => crate::state::log(&e),
        },
        None => { let _ = std::fs::remove_file(attached_mark()); }
    }
}

/// Switch the virtual monitor on at `w`×`h` and place it next to the laptop screen.
pub fn attach(name: &str, w: u32, h: u32, fps: u32, arrange: Arrange) -> Result<(), String> {
    let p = primary().ok_or("no primary display")?;
    let (px, py, pw, ph) = p.rect;
    let (w_i, h_i) = (w as i32, h as i32);
    let (x, y) = match arrange {
        Arrange::Right => (px + pw, py + (ph - h_i).min(0) / 2),
        Arrange::Left => (px - w_i, py + (ph - h_i).min(0) / 2),
        Arrange::Above => (px + (pw - w_i) / 2, py - h_i),
    };
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_POSITION | DM_DISPLAYFREQUENCY;
    dm.dmPelsWidth = w;
    dm.dmPelsHeight = h;
    dm.dmDisplayFrequency = fps;
    dm.Anonymous1.Anonymous2.dmPosition = POINTL { x, y };
    let r = unsafe { ChangeDisplaySettingsExW(&HSTRING::from(name), Some(&dm), None, CDS_UPDATEREGISTRY | CDS_NORESET, None) };
    if r != DISP_CHANGE_SUCCESSFUL {
        return Err(if r == DISP_CHANGE_BADMODE { format!("The virtual monitor doesn't offer {w} × {h}") } else { format!("Couldn't set up the virtual monitor (code {})", r.0) });
    }
    let _ = std::fs::write(attached_mark(), b"");
    apply()
}

/// Switch the virtual monitor off (windows on it move back to the laptop screen).
pub fn detach(name: &str) -> Result<(), String> {
    let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_POSITION;
    let r = unsafe { ChangeDisplaySettingsExW(&HSTRING::from(name), Some(&dm), None, CDS_UPDATEREGISTRY | CDS_NORESET, None) };
    if r != DISP_CHANGE_SUCCESSFUL { return Err(format!("Couldn't switch the virtual monitor off (code {})", r.0)); }
    apply()?;
    let _ = std::fs::remove_file(attached_mark());
    Ok(())
}

/// Top-level windows worth sending to the tablet: visible, titled, not cloaked, not tool windows.
pub fn window_list() -> Vec<(isize, String)> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows::core::BOOL {
        unsafe {
            let out = &mut *(lp.0 as *mut Vec<(isize, String)>);
            if !IsWindowVisible(h).as_bool() || GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) { return true.into(); }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 { return true.into(); }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 { return true.into(); }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(h, &mut buf);
            if n <= 0 { return true.into(); }
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != std::process::id() && title != "Program Manager" { out.push((h.0 as isize, title)); }
            true.into()
        }
    }
    let mut out: Vec<(isize, String)> = vec![];
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut _ as isize)); }
    out
}

/// Visible bounds of a window (without the invisible resize border), physical pixels.
pub fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let h = HWND(hwnd as _);
    unsafe {
        if !IsWindow(Some(h)).as_bool() { return None; }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, std::mem::size_of::<RECT>() as u32).is_err() {
            GetWindowRect(h, &mut r).ok()?;
        }
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}
