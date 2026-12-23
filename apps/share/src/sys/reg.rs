//! Per-user registry integration (HKCU only, never HKLM): Explorer "Send with Cosmos Share",
//! start with Windows, and the suite's app registration (read by Cosmos Settings → Apps).

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

const VERB: &str = r"Software\Classes\*\shell\GalaxyShare";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The exe Explorer and Cosmos Settings should start: GalaxyShare.exe even when Cosmos Share is
/// hosted by Cosmos Taskbar (it forwards its command line to the host).
fn exe() -> String {
    let own = std::env::current_exe().ok();
    let p = if crate::hosted() { crate::settings::sibling("GalaxyShare").or(own) } else { own };
    p.map(|p| p.display().to_string()).unwrap_or_default()
}

fn set(path: &str, name: Option<&str>, value: &str) -> bool {
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut k, None) != ERROR_SUCCESS {
            return false;
        }
        let w: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes = std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2);
        let n = name.map(HSTRING::from);
        let r = RegSetValueExW(k, n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null()), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(k);
        r == ERROR_SUCCESS
    }
}

fn get(path: &str, name: &str) -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len));
        (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }
}

fn delete_tree(path: &str) { unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(path)); } }

fn delete_value(path: &str, name: &str) { unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(name)); } }

// ---- Explorer context menu (Windows 11 shows it under "Show more options")

pub fn context_menu_installed() -> bool { get(&format!(r"{VERB}\command"), "").is_some_and(|c| c.contains(&exe())) }

pub fn install_context_menu(on: bool) -> bool {
    if !on { delete_tree(VERB); notify(); return true; }
    let e = exe();
    let ok = set(VERB, None, "Send with Cosmos Share")
        // Explorer starts one process per selected file (up to 15); the single-instance hand-off
        // collects them into one batch in the running Cosmos Share
        && set(VERB, Some("Icon"), &format!("\"{e}\",0"))
        && set(&format!(r"{VERB}\command"), None, &format!("\"{e}\" --send \"%1\""));
    notify();
    ok
}

fn notify() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); } }

// ---- start with Windows (tray only, no window)

pub fn autostart() -> bool { get(RUN, "GalaxyShare").is_some_and(|c| c.contains(&exe())) }

pub fn set_autostart(on: bool) -> bool {
    if on { set(RUN, Some("GalaxyShare"), &format!("\"{}\" --background", exe())) } else { delete_value(RUN, "GalaxyShare"); true }
}

/// Let Cosmos Settings list this app (path + version).
pub fn register_app() {
    let k = r"Software\GalaxyStudio\Share";
    set(k, Some("Path"), &exe());
    set(k, Some("Version"), env!("CARGO_PKG_VERSION"));
    set(k, Some("DisplayName"), "Cosmos Share");
}

// ---- what this PC is called (read-only)

/// Model shown in Cosmos Link on the phone.
pub fn pc_model() -> String {
    galaxy_device_info::device().product_name().map_or_else(|| "Windows PC".into(), |n| format!("Samsung {n}"))
}

/// First-start name for phones: the laptop's product name, or the Windows PC name elsewhere.
/// Changeable in Settings.
pub fn default_device_name() -> String { galaxy_device_info::device_name() }
