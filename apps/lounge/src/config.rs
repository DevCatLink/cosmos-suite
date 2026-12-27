//! Preferences in %LOCALAPPDATA%\GalaxyStudio\Lounge\settings.json, and "Start with Windows" (HKCU Run).
//! Nothing from Discord is ever stored here: the sign-in and everything else live only inside the WebView2
//! profile (the WebView2 folder next to this file), managed by Discord itself.
use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, w};

use crate::util::{data_dir, exe_path, wide};

pub const ZOOM_MIN: u32 = 50;
pub const ZOOM_MAX: u32 = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Closing the window hides it to the tray, so messages keep arriving.
    pub close_to_tray: bool,
    /// Show Discord's notifications (as our Windows toasts).
    pub notifications: bool,
    /// The Cosmos look for Discord (look.rs).
    pub galaxy_look: bool,
    /// Page zoom in percent.
    pub zoom_pct: u32,
    /// The one-time "still running in the tray" hint was shown.
    pub tray_hint_shown: bool,
    /// Discord has sent a notification since signing in: its own switch, off at first in every web window, is on.
    pub discord_notified: bool,
    /// How often we said that the switch still looks off.
    pub notif_hints: u32,
}
impl Default for Settings {
    fn default() -> Self { Settings { close_to_tray: true, notifications: true, galaxy_look: true, zoom_pct: 100, tray_hint_shown: false, discord_notified: false, notif_hints: 0 } }
}

fn path() -> std::path::PathBuf { data_dir().join("settings.json") }

pub fn load() -> Settings {
    let mut s: Settings = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    s.zoom_pct = s.zoom_pct.clamp(ZOOM_MIN, ZOOM_MAX);
    s
}

/// Atomic write (tmp + rename), keeping keys a newer version or Cosmos Settings may have added.
pub fn save(s: &Settings) {
    let mut v = std::fs::read_to_string(path()).ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .filter(|v| v.is_object())
        .unwrap_or_else(|| serde_json::json!({}));
    if let (Some(obj), Ok(serde_json::Value::Object(ours))) = (v.as_object_mut(), serde_json::to_value(s)) {
        for (k, val) in ours { obj.insert(k, val); }
    }
    let _ = std::fs::create_dir_all(data_dir());
    let _ = galaxy_window_state::write_atomic(&path(), serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes());
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Galaxy Lounge");

/// "Start with Windows": a per-user Run entry (HKCU only), off by default. Starts hidden in the tray.
pub fn autostart_enabled() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let cmd = wide(&format!("\"{}\" --background", exe_path().display()));
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(bytes.as_ptr() as _), bytes.len() as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

/// Registry string value under HKCU (for the per-user registration in notify.rs).
pub fn reg_set(key: &str, name: Option<&str>, value: &str) {
    let k = wide(key);
    let n = name.map(wide);
    let v = wide(value);
    unsafe {
        let bytes = std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2);
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), n.as_ref().map(|n| PCWSTR(n.as_ptr())).unwrap_or(PCWSTR::null()),
            REG_SZ.0, Some(bytes.as_ptr() as _), bytes.len() as u32);
    }
}
