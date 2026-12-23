//! Installed apps: Store/packaged apps of this user (PackageManager) and desktop programs from the
//! Uninstall keys (HKLM, HKLM WOW6432Node, HKCU). Uninstalling a packaged app removes it for this
//! user (RemovePackageAsync, sys/appx.rs); a desktop program's own uninstaller is started, which
//! shows its own windows: never silently.

use windows::ApplicationModel::PackageSignatureKind;
use windows::Management::Deployment::PackageManager;
use windows::core::HSTRING;

use crate::reg::{self, Hive};

#[derive(Clone, Debug)]
pub enum Kind {
    /// Package family name.
    Packaged(String),
    /// The program's UninstallString (command line).
    Desktop(String),
}

#[derive(Clone, Debug)]
pub struct InstalledApp { pub name: String, pub publisher: String, pub version: String, pub size: u64, pub kind: Kind, pub all_users: bool }

const KEYS: [(Hive, &str, bool); 3] = [
    (Hive::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", true),
    (Hive::Hklm, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall", true),
    (Hive::Hkcu, r"Software\Microsoft\Windows\CurrentVersion\Uninstall", false),
];

fn desktop() -> Vec<InstalledApp> {
    let mut out: Vec<InstalledApp> = vec![];
    for (hive, key, all) in KEYS {
        for sub in reg::subkeys(hive, key) {
            let k = format!(r"{key}\{sub}");
            let Some(name) = reg::string(hive, &k, "DisplayName").filter(|n| !n.trim().is_empty()) else { continue };
            // updates, components and entries without an uninstaller aren't apps
            if reg::dword(hive, &k, "SystemComponent") == Some(1) || reg::string(hive, &k, "ParentKeyName").is_some() { continue; }
            if reg::string(hive, &k, "ReleaseType").is_some_and(|r| r.contains("Update") || r.contains("Hotfix")) { continue; }
            let Some(un) = reg::string(hive, &k, "UninstallString").filter(|u| !u.trim().is_empty()) else { continue };
            if out.iter().any(|o| o.name == name) { continue; }
            out.push(InstalledApp { name, publisher: reg::string(hive, &k, "Publisher").unwrap_or_default(), version: reg::string(hive, &k, "DisplayVersion").unwrap_or_default(),
                size: reg::dword(hive, &k, "EstimatedSize").unwrap_or(0) as u64 * 1024, kind: Kind::Desktop(un), all_users: all });
        }
    }
    out
}

fn packaged() -> Vec<InstalledApp> {
    let Ok(pm) = PackageManager::new() else { return vec![] };
    let Ok(list) = pm.FindPackagesByUserSecurityId(&HSTRING::new()) else { return vec![] };
    let mut out = vec![];
    for p in list {
        if p.IsFramework().unwrap_or(true) || p.IsResourcePackage().unwrap_or(true) { continue; }
        // parts of Windows can't be removed
        if p.SignatureKind().is_ok_and(|k| k == PackageSignatureKind::System) { continue; }
        let name = p.DisplayName().map(|n| n.to_string_lossy()).unwrap_or_default();
        if name.is_empty() || name.starts_with("ms-resource:") { continue; }
        let Ok(id) = p.Id() else { continue };
        let v = id.Version().map(|v| format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision)).unwrap_or_default();
        out.push(InstalledApp { name, publisher: p.PublisherDisplayName().map(|n| n.to_string_lossy()).unwrap_or_default(), version: v, size: 0,
            kind: Kind::Packaged(id.FamilyName().map(|f| f.to_string_lossy()).unwrap_or_default()), all_users: false });
    }
    out
}

/// Every installed app, sorted by name (blocking: a worker).
pub fn list() -> Vec<InstalledApp> {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut v = desktop();
    v.extend(packaged());
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// Start a desktop program's own uninstaller (it asks for admin itself if it needs it).
pub fn run_uninstaller(cmd: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let (exe, args) = crate::pure::cmdline::split_command(cmd);
    let r = unsafe { ShellExecuteW(None, windows::core::w!("open"), &HSTRING::from(exe.as_str()), &HSTRING::from(args.as_str()), windows::core::PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as isize > 32 { Ok(()) } else { Err(format!("the uninstaller didn't start (error {})", r.0 as isize)) }
}
