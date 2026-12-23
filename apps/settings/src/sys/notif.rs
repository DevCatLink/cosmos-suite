//! Notifications per app (HKCU ...\Notifications\Settings\<AppUserModelID>, "Enabled" = 0 turns an
//! app's banners off) and the main switch (PushNotifications\ToastEnabled). Names come from the
//! Apps folder (shell:AppsFolder) on a worker.

use crate::reg::{self, Hive};

pub const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
pub const PUSH: &str = r"Software\Microsoft\Windows\CurrentVersion\PushNotifications";

#[derive(Clone, Debug)]
pub struct App { pub aumid: String, pub name: String }

fn name(aumid: &str) -> Option<String> {
    use windows::Win32::UI::Shell::*;
    unsafe {
        let item: IShellItem = SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &windows::core::HSTRING::from(aumid)).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty())
    }
}

/// Apps that have notification settings (blocking: a worker).
pub fn apps() -> Vec<App> {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut v: Vec<App> = reg::subkeys(Hive::Hkcu, SETTINGS).into_iter().filter_map(|a| {
        // Windows' own internal senders have no name in the Apps folder: skip those
        let n = name(&a)?;
        Some(App { aumid: a, name: n })
    }).collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v.dedup_by(|a, b| a.name == b.name);
    v
}

pub fn enabled(aumid: &str) -> bool { reg::dword(Hive::Hkcu, &format!(r"{SETTINGS}\{aumid}"), "Enabled") != Some(0) }
pub fn all_enabled() -> bool { reg::dword(Hive::Hkcu, PUSH, "ToastEnabled") != Some(0) }
