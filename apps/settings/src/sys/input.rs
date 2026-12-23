//! Mouse and keyboard settings (per user) through SystemParametersInfo with
//! SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, so they're saved in the profile and apps hear about it.

use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Setting { pub id: &'static str, pub help: &'static str, pub min: i64, pub max: i64 }

pub const SETTINGS: &[Setting] = &[
    Setting { id: "mouse_speed", help: "How far the pointer moves (Windows default 10).", min: 1, max: 20 },
    Setting { id: "swap_buttons", help: "Left or right.", min: 0, max: 1 },
    Setting { id: "wheel_lines", help: "Mouse wheel (Windows default 3).", min: 1, max: 100 },
    Setting { id: "key_delay", help: "How long a key is held before it repeats (short … long).", min: 0, max: 3 },
    Setting { id: "key_speed", help: "How fast a held key repeats (slow … fast).", min: 0, max: 31 },
];

pub fn setting(id: &str) -> Option<&'static Setting> { SETTINGS.iter().find(|s| s.id == id) }

fn get_u32(action: SYSTEM_PARAMETERS_INFO_ACTION) -> Option<i64> {
    let mut v = 0u32;
    unsafe { SystemParametersInfoW(action, 0, Some(&mut v as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    Some(v as i64)
}

pub fn get(id: &str) -> Option<i64> {
    match id {
        "mouse_speed" => get_u32(SPI_GETMOUSESPEED),
        "swap_buttons" => Some(unsafe { GetSystemMetrics(SM_SWAPBUTTON) } as i64),
        "wheel_lines" => get_u32(SPI_GETWHEELSCROLLLINES),
        "key_delay" => get_u32(SPI_GETKEYBOARDDELAY),
        "key_speed" => get_u32(SPI_GETKEYBOARDSPEED),
        _ => None,
    }
}

pub fn set(id: &str, v: i64) -> Result<(), String> {
    if setting(id).is_none() { return Err(format!("unknown input setting {id}")); }
    // not clamped to what the page offers: Undo puts back exactly what was there (e.g. "one screen at a
    // time" for the wheel is 0xFFFFFFFF)
    let f = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
    unsafe {
        match id {
            // the speed is passed in pvParam itself
            "mouse_speed" => SystemParametersInfoW(SPI_SETMOUSESPEED, 0, Some(v as usize as _), f),
            "swap_buttons" => SystemParametersInfoW(SPI_SETMOUSEBUTTONSWAP, v as u32, None, f),
            "wheel_lines" => SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, v as u32, None, f),
            "key_delay" => SystemParametersInfoW(SPI_SETKEYBOARDDELAY, v as u32, None, f),
            _ => SystemParametersInfoW(SPI_SETKEYBOARDSPEED, v as u32, None, f),
        }
    }.map_err(|e| e.message())
}
