//! Per-user registration (HKCU only): Cosmos Settings → Apps lists Cosmos Display from here, and
//! Cosmos Taskbar offers its quick action (`GalaxyDisplay.exe --toggle`) when the key exists.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;

fn set(path: &str, name: &str, value: &str) {
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None) != ERROR_SUCCESS { return; }
        let w: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
        let n = HSTRING::from(name);
        let _ = RegSetValueExW(k, PCWSTR(n.as_ptr()), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(k);
    }
}

pub fn register_app() {
    let k = r"Software\GalaxyStudio\Display";
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    set(k, "Path", &exe);
    set(k, "Version", env!("CARGO_PKG_VERSION"));
    set(k, "DisplayName", "Cosmos Display");
    set(k, "QuickAction", &format!("\"{exe}\" --toggle"));
}
