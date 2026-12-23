//! Visual effects (per user): animations, fades, shadows, transparency, menu delay.
//! SystemParametersInfo writes the user profile (SPIF_UPDATEINIFILE) and tells running apps.

use windows::Win32::UI::WindowsAndMessaging::*;

use crate::reg::{self, Hive, Val};

pub struct Effect {
    pub id: &'static str,
    pub name: &'static str,
    pub help: &'static str,
    /// Value the "Snappy" preset sets.
    pub snappy: u32,
    /// Numeric (ms) instead of on/off.
    pub ms: bool,
}

pub const EFFECTS: &[Effect] = &[
    Effect { id: "anim_windows", name: "Animate windows when minimizing and maximizing", help: "", snappy: 0, ms: false },
    Effect { id: "anim_client", name: "Animation effects", help: "Windows' master switch for animations inside apps (Settings → Accessibility).", snappy: 0, ms: false },
    Effect { id: "taskbar_anim", name: "Taskbar animations", help: "", snappy: 0, ms: false },
    Effect { id: "menu_fade", name: "Fade or slide menus", help: "", snappy: 0, ms: false },
    Effect { id: "combo", name: "Slide open combo boxes", help: "", snappy: 0, ms: false },
    Effect { id: "tooltip", name: "Fade tooltips", help: "", snappy: 0, ms: false },
    Effect { id: "selection_fade", name: "Fade out menu items after clicking", help: "", snappy: 0, ms: false },
    Effect { id: "smooth_scroll", name: "Smooth-scroll list boxes", help: "", snappy: 0, ms: false },
    Effect { id: "shadows", name: "Shadows under windows", help: "Cheap on the GPU; kept on by Snappy.", snappy: 1, ms: false },
    Effect { id: "cursor_shadow", name: "Shadow under the mouse pointer", help: "", snappy: 1, ms: false },
    Effect { id: "transparency", name: "Transparency effects", help: "Mica/Acrylic behind windows. Costs little; kept on by Snappy.", snappy: 1, ms: false },
    Effect { id: "menu_delay", name: "Menu open delay", help: "How long a submenu waits before opening.", snappy: 50, ms: true },
];

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// Read one value; None when Windows doesn't answer (0 would be taken for "was off").
fn spi_get<T>(get: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, v: &mut T) -> Option<()> {
    unsafe { SystemParametersInfoW(get, size, Some(v as *mut T as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()
}

fn spi_bool(get: SYSTEM_PARAMETERS_INFO_ACTION) -> Option<u32> {
    let mut b = windows::core::BOOL(0);
    spi_get(get, 0, &mut b)?;
    Some(b.as_bool() as u32)
}

fn spi_set_bool(set: SYSTEM_PARAMETERS_INFO_ACTION, v: u32) -> Result<(), String> {
    // these actions take the new value in pvParam itself
    unsafe { SystemParametersInfoW(set, 0, Some(v as usize as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }.map_err(|e| e.message())
}

pub fn get(id: &str) -> Option<u32> {
    Some(match id {
        "anim_windows" => {
            let mut a = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
            spi_get(SPI_GETANIMATION, a.cbSize, &mut a)?;
            (a.iMinAnimate != 0) as u32
        }
        "anim_client" => spi_bool(SPI_GETCLIENTAREAANIMATION)?,
        "menu_fade" => spi_bool(SPI_GETMENUANIMATION)?,
        "combo" => spi_bool(SPI_GETCOMBOBOXANIMATION)?,
        "tooltip" => spi_bool(SPI_GETTOOLTIPANIMATION)?,
        "selection_fade" => spi_bool(SPI_GETSELECTIONFADE)?,
        "smooth_scroll" => spi_bool(SPI_GETLISTBOXSMOOTHSCROLLING)?,
        "shadows" => spi_bool(SPI_GETDROPSHADOW)?,
        "cursor_shadow" => spi_bool(SPI_GETCURSORSHADOW)?,
        "menu_delay" => {
            let mut v = 0u32;
            spi_get(SPI_GETMENUSHOWDELAY, 0, &mut v)?;
            v
        }
        "taskbar_anim" => reg::dword(Hive::Hkcu, ADV, "TaskbarAnimations").unwrap_or(1),
        "transparency" => reg::dword(Hive::Hkcu, PERSONALIZE, "EnableTransparency").unwrap_or(1),
        _ => return None,
    })
}

pub fn set(id: &str, v: u32) -> Result<(), String> {
    match id {
        "anim_windows" => {
            let mut a = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: v as i32 };
            unsafe { SystemParametersInfoW(SPI_SETANIMATION, a.cbSize, Some(&mut a as *mut _ as _), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }.map_err(|e| e.message())
        }
        "anim_client" => spi_set_bool(SPI_SETCLIENTAREAANIMATION, v),
        "menu_fade" => spi_set_bool(SPI_SETMENUANIMATION, v),
        "combo" => spi_set_bool(SPI_SETCOMBOBOXANIMATION, v),
        "tooltip" => spi_set_bool(SPI_SETTOOLTIPANIMATION, v),
        "selection_fade" => spi_set_bool(SPI_SETSELECTIONFADE, v),
        "smooth_scroll" => spi_set_bool(SPI_SETLISTBOXSMOOTHSCROLLING, v),
        "shadows" => spi_set_bool(SPI_SETDROPSHADOW, v),
        "cursor_shadow" => spi_set_bool(SPI_SETCURSORSHADOW, v),
        "menu_delay" => unsafe { SystemParametersInfoW(SPI_SETMENUSHOWDELAY, v, None, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) }.map_err(|e| e.message()),
        "taskbar_anim" => { reg::set(Hive::Hkcu, ADV, "TaskbarAnimations", &Val::Dword(v))?; broadcast_change(ADV); Ok(()) }
        "transparency" => { reg::set(Hive::Hkcu, PERSONALIZE, "EnableTransparency", &Val::Dword(v))?; broadcast_change(PERSONALIZE); Ok(()) }
        _ => Err(format!("unknown effect {id}")),
    }
}

/// Tell Explorer and apps that a per-user setting under `key` changed (so it applies without sign-out).
pub fn broadcast_change(key: &str) {
    let area = if key.contains("Themes\\Personalize") || key.ends_with("\\DWM") { "ImmersiveColorSet" }
        else if key.starts_with("Control Panel\\International") { "intl" }
        else if key.starts_with("Control Panel\\Desktop") || key.starts_with("Control Panel\\Mouse") { "WindowMetrics" }
        else { "Policy" };
    broadcast_area(area);
}

/// WM_SETTINGCHANGE with this area name ("ImmersiveColorSet", "intl", "Policy", …).
pub fn broadcast_area(area: &'static str) {
    // off the UI thread: a broadcast waits for every top-level window to answer
    std::thread::spawn(move || {
        let a = windows::core::HSTRING::from(area);
        unsafe {
            let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(a.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
        }
    });
}
