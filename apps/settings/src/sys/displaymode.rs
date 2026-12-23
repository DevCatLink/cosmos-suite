//! Screens and their modes (documented GDI calls): every attached display, its supported
//! resolutions and refresh rates, and changing the mode or orientation with
//! ChangeDisplaySettingsExW. The UI applies a new mode for this session first and only saves it
//! ("Keep changes?" within 15 s, like Windows), otherwise it puts the old one back.

use windows::Win32::Graphics::Gdi::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    /// GDI device name, e.g. `\\.\DISPLAY1`.
    pub device: String,
    /// The screen's own name ("Generic PnP Monitor", "Cosmos Display virtual screen", …).
    pub name: String,
    pub adapter: String,
    pub primary: bool,
    /// Current [width, height, refresh Hz, orientation 0–3].
    pub mode: [u32; 4],
    pub pos: (i32, i32),
}

fn wstr(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

fn devmode() -> DEVMODEW { DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() } }

fn current(device: &str) -> Option<DEVMODEW> {
    let mut dm = devmode();
    unsafe { EnumDisplaySettingsW(&HSTRING::from(device), ENUM_CURRENT_SETTINGS, &mut dm).as_bool().then_some(dm) }
}

fn orientation(dm: &DEVMODEW) -> u32 { unsafe { dm.Anonymous1.Anonymous2.dmDisplayOrientation.0 } }
fn position(dm: &DEVMODEW) -> (i32, i32) { unsafe { let p = dm.Anonymous1.Anonymous2.dmPosition; (p.x, p.y) } }

/// Every display attached to the desktop, primary first.
pub fn monitors() -> Vec<Monitor> {
    let mut out = vec![];
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), i, &mut d, 0) }.as_bool() { break; }
        if (d.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP).0 == 0 { continue; }
        let device = wstr(&d.DeviceName);
        let mut m = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let name = if unsafe { EnumDisplayDevicesW(&HSTRING::from(device.as_str()), 0, &mut m, 0) }.as_bool() { wstr(&m.DeviceString) } else { String::new() };
        let Some(dm) = current(&device) else { continue };
        out.push(Monitor { name, adapter: wstr(&d.DeviceString), primary: (d.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE).0 != 0,
            mode: [dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency, orientation(&dm)], pos: position(&dm), device });
    }
    out.sort_by_key(|m| !m.primary);
    out
}

/// Supported (width, height, Hz) in the current orientation's terms, biggest first.
pub fn modes(device: &str) -> Vec<(u32, u32, u32)> {
    let mut v = vec![];
    let cur = current(device);
    let portrait = cur.as_ref().is_some_and(|c| orientation(c) % 2 == 1);
    let bpp = cur.as_ref().map(|c| c.dmBitsPerPel).unwrap_or(32);
    let dev = HSTRING::from(device);
    for i in 0.. {
        let mut dm = devmode();
        if !unsafe { EnumDisplaySettingsW(&dev, ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm) }.as_bool() { break; }
        if dm.dmBitsPerPel != bpp || dm.dmPelsWidth < 800 { continue; }
        // modes are listed for the native orientation: swap for portrait
        let (w, h) = if portrait { (dm.dmPelsHeight, dm.dmPelsWidth) } else { (dm.dmPelsWidth, dm.dmPelsHeight) };
        let m = (w, h, dm.dmDisplayFrequency);
        if !v.contains(&m) { v.push(m); }
    }
    v.sort_by(|a, b| (b.0 * b.1).cmp(&(a.0 * a.1)).then(b.2.cmp(&a.2)));
    v
}

/// Change a screen to [w, h, Hz, orientation]. `save` = also store it in the registry (kept after
/// sign-out); otherwise it applies for now only.
pub fn apply(device: &str, mode: &[u32; 4], save: bool) -> Result<(), String> {
    let mut dm = current(device).ok_or("this screen isn't available")?;
    dm.dmPelsWidth = mode[0];
    dm.dmPelsHeight = mode[1];
    dm.dmDisplayFrequency = mode[2];
    dm.Anonymous1.Anonymous2.dmDisplayOrientation = DEVMODE_DISPLAY_ORIENTATION(mode[3].min(3));
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY | DM_DISPLAYORIENTATION;
    let dev = HSTRING::from(device);
    let flags = if save { CDS_UPDATEREGISTRY } else { CDS_TYPE(0) };
    let r = unsafe { ChangeDisplaySettingsExW(&dev, Some(&dm), None, flags, None) };
    match r {
        DISP_CHANGE_SUCCESSFUL => Ok(()),
        DISP_CHANGE_RESTART => Err("Windows needs a restart for this mode".into()),
        DISP_CHANGE_BADMODE => Err("the screen doesn't support this mode".into()),
        // the mode is on screen, only saving it wasn't allowed
        DISP_CHANGE_NOTUPDATED if save => Ok(()),
        e => Err(format!("Windows refused the display change ({})", e.0)),
    }
}

pub fn orientation_name(o: u32) -> &'static str {
    match o { 1 => "Portrait", 2 => "Landscape (flipped)", 3 => "Portrait (flipped)", _ => "Landscape" }
}

/// [w, h] for orientation `o` starting from a mode in orientation `from` (portrait swaps the sides).
pub fn rotate(mode: &[u32; 4], o: u32) -> [u32; 4] {
    let (w, h) = if (mode[3] % 2) != (o % 2) { (mode[1], mode[0]) } else { (mode[0], mode[1]) };
    [w, h, mode[2], o]
}
