//! Desktop wallpaper through IDesktopWallpaper (documented): the picture of every monitor and how
//! it fits. Blocking COM calls: worker threads only.

use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

fn com() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } }

fn obj() -> Result<IDesktopWallpaper, String> {
    com();
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.map_err(|e| e.message())
}

fn take(p: PWSTR) -> String { unsafe { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s } }

/// (monitor id, picture path) for every monitor, and the fit.
pub fn current() -> Result<(Vec<(String, String)>, i32), String> {
    let w = obj()?;
    let mut v = vec![];
    unsafe {
        for i in 0..w.GetMonitorDevicePathCount().map_err(|e| e.message())? {
            let Ok(id) = w.GetMonitorDevicePathAt(i) else { continue };
            let id = take(id);
            let pic = w.GetWallpaper(&HSTRING::from(id.as_str())).map(take).unwrap_or_default();
            v.push((id, pic));
        }
        let pos = w.GetPosition().map(|p| p.0).unwrap_or(DWPOS_FILL.0);
        Ok((v, pos))
    }
}

/// The same picture on every monitor.
pub fn set_all(path: &str) -> Result<(), String> {
    if !std::path::Path::new(path).is_file() { return Err(format!("{path} doesn't exist")); }
    let w = obj()?;
    unsafe { w.SetWallpaper(PCWSTR::null(), &HSTRING::from(path)) }.map_err(|e| e.message())
}

/// Put back each monitor's previous picture (undo). A monitor that isn't connected any more is skipped.
pub fn restore(prev: &[(String, String)]) -> Result<(), String> {
    if prev.is_empty() { return Err("the earlier wallpaper isn't known".into()); }
    if prev.iter().all(|p| p.1.is_empty()) { return none(); }
    let w = obj()?;
    let (mut done, mut err) = (false, None);
    for (id, pic) in prev.iter().filter(|p| !p.1.is_empty()) {
        match unsafe { w.SetWallpaper(&HSTRING::from(id.as_str()), &HSTRING::from(pic.as_str())) } { Ok(()) => done = true, Err(e) => err = Some(e.message()) }
    }
    match err { Some(e) if !done => Err(format!("the earlier wallpaper couldn't be set: {e}")), _ => Ok(()) }
}

/// No picture: the plain background colour.
fn none() -> Result<(), String> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut empty = [0u16; 1];
    unsafe { SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(empty.as_mut_ptr() as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }.map_err(|e| e.message())
}

/// Fill, Fit, Stretch, Tile, Centre or Span (DESKTOP_WALLPAPER_POSITION values).
pub const POSITIONS: [(i32, &str); 6] = [(4, "Fill"), (3, "Fit"), (2, "Stretch"), (1, "Tile"), (0, "Centre"), (5, "Span")];

pub fn set_position(p: i32) -> Result<(), String> {
    if !(0..=5).contains(&p) { return Err("unknown wallpaper fit".into()); }
    let w = obj()?;
    unsafe { w.SetPosition(DESKTOP_WALLPAPER_POSITION(p)) }.map_err(|e| e.message())
}
