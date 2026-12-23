//! Launching things: ms-settings: deep links, sibling Cosmos apps, Store apps, folders.
//! Plus small shared helpers (paths, size formatting, Store package names).

use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::reg::{self, Hive};

/// Open a URI or file with its default handler (ms-settings:, shell:AppsFolder\…, folders).
pub fn open(target: &str) {
    let t = HSTRING::from(target);
    unsafe { ShellExecuteW(None, w!("open"), &t, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

/// Start an exe with arguments (not elevated).
pub fn launch(exe: &Path, args: &[&str]) -> Result<(), String> {
    std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or_default()
}

/// `<own exe dir>\..\<stem>\<stem>.exe` (Cosmos apps are installed next to each other).
pub fn sibling(stem: &str) -> PathBuf {
    let exe = exe_path();
    exe.parent().and_then(|p| p.parent()).unwrap_or(Path::new(".")).join(stem).join(format!("{stem}.exe"))
}

pub fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf { local_appdata().join("GalaxyStudio") }

/// %LOCALAPPDATA%\GalaxyStudio\Settings
pub fn data_dir() -> PathBuf { suite_dir().join("Settings") }

pub fn bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 { v /= 1024.0; i += 1; }
    if i == 0 { format!("{n} B") } else if v >= 100.0 { format!("{v:.0} {}", U[i]) } else { format!("{v:.1} {}", U[i]) }
}

pub fn duration(secs: u64) -> String {
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    if h > 0 { format!("{h} h {m} min") } else { format!("{m} min") }
}

// ---- Store (packaged) apps

const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// Resolve "@{…ms-resource…}" and "@dll,-id" strings to text.
pub fn indirect(s: &str) -> String {
    if !s.starts_with('@') { return s.to_string(); }
    let src = HSTRING::from(s);
    let mut buf = [0u16; 512];
    match unsafe { windows::Win32::UI::Shell::SHLoadIndirectString(&src, &mut buf, None) } {
        Ok(()) => { let n = buf.iter().position(|&c| c == 0).unwrap_or(0); String::from_utf16_lossy(&buf[..n]) }
        Err(_) => String::new(),
    }
}

/// Full package names installed for this user whose family is `pfn` (Name_PublisherId).
fn full_names(pfn: &str) -> Vec<String> {
    let Some((name, publisher)) = pfn.rsplit_once('_') else { return vec![] };
    reg::subkeys(Hive::Hkcu, PACKAGES).into_iter()
        .filter(|k| k.starts_with(&format!("{name}_")) && k.ends_with(&format!("_{publisher}")))
        .collect()
}

/// Friendly name of a Store app from its package family name (falls back to a tidied name).
pub fn package_display_name(pfn: &str) -> String {
    for full in full_names(pfn) {
        if let Some(d) = reg::string(Hive::Hkcu, &format!("{PACKAGES}\\{full}"), "DisplayName") {
            let d = indirect(&d);
            if !d.is_empty() && !d.starts_with("ms-resource") { return d; }
        }
    }
    let base = pfn.split('_').next().unwrap_or(pfn);
    base.rsplit('.').next().unwrap_or(base).to_string()
}

/// Samsung Settings (where Samsung's "Battery Life Extender / protect battery" lives): the AppUserModelID to
/// launch it with, when installed.
pub fn samsung_settings() -> Option<String> {
    let full = reg::subkeys(Hive::Hkcu, PACKAGES).into_iter().find(|k| {
        let l = k.to_ascii_lowercase();
        l.starts_with("samsungelectronics") && l.contains("samsungsettings")
    })?;
    // Each app of the package is a subkey carrying its AppUserModelID.
    for app in reg::subkeys(Hive::Hkcu, &format!("{PACKAGES}\\{full}")) {
        if let Some(a) = reg::string(Hive::Hkcu, &format!("{PACKAGES}\\{full}\\{app}"), "AppUserModelID") { return Some(a); }
    }
    let mut parts = full.split('_');
    let name = parts.next()?;
    let publisher = full.rsplit('_').next()?;
    Some(format!("{name}_{publisher}!App"))
}

/// Windows' folder picker (blocking: call on an STA thread). Empty = cancelled.
pub fn pick_folder() -> Vec<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::*;
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return vec![] };
        if let Ok(o) = d.GetOptions() { let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM); }
        if d.Show(None).is_err() { return vec![]; }
        let Ok(p) = d.GetResult().and_then(|it| it.GetDisplayName(SIGDN_FILESYSPATH)) else { return vec![] };
        let out = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as _));
        vec![out]
    }
}
