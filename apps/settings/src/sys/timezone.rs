//! Time zone (documented): the list from the registry's Time Zones key, the current one from
//! GetDynamicTimeZoneInformation, and changing it with SetDynamicTimeZoneInformation. Windows gives
//! every user the "Change the time zone" privilege, so no admin prompt is needed; it only has to be
//! switched on in our token for the call.

use windows::Win32::System::Time::*;

use crate::reg::{self, Hive, Val};

const ZONES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones";

/// (key name, display name "(UTC+01:00) Amsterdam, Berlin, …"), sorted by offset as Windows does.
pub fn list() -> Vec<(String, String)> {
    let mut v: Vec<(i32, String, String)> = reg::subkeys(Hive::Hklm, ZONES).into_iter().map(|k| {
        let disp = reg::string(Hive::Hklm, &format!(r"{ZONES}\{k}"), "Display").unwrap_or_else(|| k.clone());
        let bias = match reg::get(Hive::Hklm, &format!(r"{ZONES}\{k}"), "TZI") { Val::Bin(b) if b.len() >= 4 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]), _ => 0 };
        (-bias, k, disp)
    }).collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
    v.into_iter().map(|(_, k, d)| (k, d)).collect()
}

fn wstr(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

/// Key name of the current time zone.
pub fn current() -> String {
    let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
    unsafe { GetDynamicTimeZoneInformation(&mut d); }
    wstr(&d.TimeZoneKeyName)
}

fn copy(dst: &mut [u16], s: &str) {
    for (i, c) in s.encode_utf16().take(dst.len() - 1).enumerate() { dst[i] = c; }
}

fn st(b: &[u8]) -> windows::Win32::Foundation::SYSTEMTIME {
    let w = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    windows::Win32::Foundation::SYSTEMTIME { wYear: w(0), wMonth: w(2), wDayOfWeek: w(4), wDay: w(6), wHour: w(8), wMinute: w(10), wSecond: w(12), wMilliseconds: w(14) }
}

fn enable_privilege() {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut tok = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok).is_err() { return; }
        let mut luid = windows::Win32::Foundation::LUID::default();
        if LookupPrivilegeValueW(None, windows::core::w!("SeTimeZonePrivilege"), &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            let _ = AdjustTokenPrivileges(tok, false, Some(&tp), 0, None, None);
        }
        let _ = windows::Win32::Foundation::CloseHandle(tok);
    }
}

/// Switch to the time zone with this registry key name.
pub fn set(key: &str) -> Result<(), String> {
    let k = format!(r"{ZONES}\{key}");
    let Val::Bin(tzi) = reg::get(Hive::Hklm, &k, "TZI") else { return Err(format!("unknown time zone {key}")) };
    if tzi.len() < 44 { return Err("damaged time zone data".into()); }
    let i32_at = |i: usize| i32::from_le_bytes([tzi[i], tzi[i + 1], tzi[i + 2], tzi[i + 3]]);
    let mut d = DYNAMIC_TIME_ZONE_INFORMATION { Bias: i32_at(0), StandardBias: i32_at(4), DaylightBias: i32_at(8),
        StandardDate: st(&tzi[12..28]), DaylightDate: st(&tzi[28..44]), DynamicDaylightTimeDisabled: 0, ..Default::default() };
    copy(&mut d.TimeZoneKeyName, key);
    copy(&mut d.StandardName, &reg::string(Hive::Hklm, &k, "Std").unwrap_or_default());
    copy(&mut d.DaylightName, &reg::string(Hive::Hklm, &k, "Dlt").unwrap_or_default());
    enable_privilege();
    unsafe { SetDynamicTimeZoneInformation(&d) }.map_err(|e| e.message())?;
    // tell running apps (clocks) about it
    crate::sys::visual::broadcast_area("intl");
    Ok(())
}
