//! Windows integration: opening links, our data folder, the AppUserModelID entry, network cost.
//! Registry: HKCU only.

use std::path::PathBuf;

use windows::core::{HSTRING, PCWSTR};

pub const APP_NAME: &str = "Cosmos Music";
pub const AUMID: &str = "GalaxyStudio.Music";

pub fn suite_dir() -> PathBuf { galaxy_window_state::suite_dir() }
/// %LOCALAPPDATA%\GalaxyStudio\Music
pub fn data_dir() -> PathBuf { galaxy_window_state::app_dir("Music") }

/// Open a URL, file or ms-settings: page with the default handler.
pub fn open_uri(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

// ---------------------------------------------------------------- registry (HKCU)

fn utf16_bytes(s: &str) -> Vec<u8> { s.encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect() }

fn reg_set(key: &str, name: Option<&str>, value: &str) -> bool {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut hk, None).is_err() { return false; }
        let n = name.map(HSTRING::from);
        let np = n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null());
        let ok = RegSetValueExW(hk, np, None, REG_SZ, Some(&utf16_bytes(value))).is_ok();
        let _ = RegCloseKey(hk);
        ok
    }
}

/// Name and icon for Windows' media card and the taskbar.
pub fn register_runtime() {
    let key = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
    reg_set(&key, Some("DisplayName"), APP_NAME);
    let icon = data_dir().join("icon.png");
    const ICON_PNG: &[u8] = include_bytes!("../assets/music.png");
    if std::fs::metadata(&icon).map(|m| m.len() != ICON_PNG.len() as u64).unwrap_or(true) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(&icon, ICON_PNG);
    }
    reg_set(&key, Some("IconUri"), &icon.display().to_string());
    reg_set(&key, Some("IconBackgroundColor"), "FF000000");
}

/// The Client ID entered for the taskbar's Spotify button, so it needn't be created twice (read only).
pub fn taskbar_client_id() -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(suite_dir().join("Taskbar").join("settings.json")).ok()?).ok()?;
    v["spotify_client_id"].as_str().map(|s| s.trim().to_string()).filter(|s| crate::auth::valid_client_id(s))
}

// ---------------------------------------------------------------- network

/// Call `f` whenever Windows reports a network change (hotspot on/off, Wi-Fi switch, cable).
pub fn on_network_change(f: impl Fn() + Send + Sync + 'static) {
    use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
    let h = NetworkStatusChangedEventHandler::new(move |_| { f(); Ok(()) });
    // the registration lives for the whole process
    let _ = NetworkInformation::NetworkStatusChanged(&h);
}

pub fn working_set_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() {
            return pmc.WorkingSetSize as f32 / 1_048_576.0;
        }
    }
    0.0
}
