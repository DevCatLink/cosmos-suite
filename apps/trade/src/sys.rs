//! Windows integration: opening links, our data folder, the AppUserModelID entry, network cost.
//! Registry: HKCU only.

use std::path::PathBuf;

use windows::core::{HSTRING, PCWSTR};

pub const APP_NAME: &str = "Cosmos Trade";
pub const AUMID: &str = "GalaxyStudio.Trade";

pub fn suite_dir() -> PathBuf { galaxy_window_state::suite_dir() }
/// %LOCALAPPDATA%\GalaxyStudio\Trade
pub fn data_dir() -> PathBuf { galaxy_window_state::app_dir("Trade") }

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

/// Name and icon for notifications and the taskbar.
pub fn register_runtime() {
    let key = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
    reg_set(&key, Some("DisplayName"), APP_NAME);
    let icon = data_dir().join("icon.png");
    const ICON_PNG: &[u8] = include_bytes!("../assets/trade.png");
    if std::fs::metadata(&icon).map(|m| m.len() != ICON_PNG.len() as u64).unwrap_or(true) {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(&icon, ICON_PNG);
    }
    reg_set(&key, Some("IconUri"), &icon.display().to_string());
    reg_set(&key, Some("IconBackgroundColor"), "FF000000");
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

/// True on metered connections (phone hotspot, roaming, over the data limit).
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    let Ok(cost) = profile.GetConnectionCost() else { return false };
    let t = cost.NetworkCostType().unwrap_or(NetworkCostType::Unrestricted);
    (t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown) || cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false)
}

/// Seconds between UTC and this PC's clock at a moment (summer time included).
pub fn local_offset(t: i64) -> i64 {
    use cosmos_trade_core::time::{DAY, date, days};
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let ((y, m, d), s) = (date(t.div_euclid(DAY)), t.rem_euclid(DAY));
    let utc = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, wSecond: (s % 60) as u16, ..Default::default() };
    let mut l = SYSTEMTIME::default();
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut l) }.is_err() { return 0; }
    days(l.wYear as i64, l.wMonth as i64, l.wDay as i64) * DAY + l.wHour as i64 * 3600 + l.wMinute as i64 * 60 + l.wSecond as i64 - t
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
pub fn clock(t: i64) -> String { let l = t + local_offset(t); let s = l.rem_euclid(86400); format!("{:02}:{:02}", s / 3600, s / 60 % 60) }
/// "24 Dec", with the year when it isn't this one.
pub fn day(t: i64) -> String {
    let of = |t: i64| cosmos_trade_core::time::date((t + local_offset(t)).div_euclid(86400));
    let ((y, m, d), (now, ..)) = (of(t), of(now()));
    if y == now { format!("{d} {}", MONTHS[m as usize - 1]) } else { format!("{d} {} {y}", MONTHS[m as usize - 1]) }
}
pub fn month(t: i64) -> String { let (y, m, _) = cosmos_trade_core::time::date((t + local_offset(t)).div_euclid(86400)); format!("{} {y}", MONTHS[m as usize - 1]) }
/// "24 Dec, 15:30"; only the time when it was today.
pub fn moment(t: i64) -> String { if day(t) == day(now()) { clock(t) } else { format!("{}, {}", day(t), clock(t)) } }

pub fn now() -> i64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // test builds can live at another time, to see an open market at night
    #[cfg(feature = "selftest")]
    let t = t + std::env::var("GALAXY_TRADE_SHIFT").ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    t
}

/// Where "Save as a table" puts its file.
pub fn documents() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe { let p = SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).ok()?; let s = p.to_string().ok(); windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _)); s.map(PathBuf::from) }
}
