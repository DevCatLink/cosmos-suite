//! Cosmos Suite integration: per-user file association ("Set as default app", HKCU only — no
//! admin) and the interconnection map — launching sibling apps installed next to this one
//! (`<own exe dir>\..\<Exe stem>\<Exe>.exe`). Actions for missing siblings are hidden by the UI.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::core::HSTRING;

pub const APP_NAME: &str = "Cosmos Motion";
/// Name of the default-app entry in the registry, kept from before the suite was called Cosmos.
const REG_NAME: &str = "Galaxy Motion";
pub const PROGID: &str = "GalaxyStudio.Motion.galaxymotion";
pub const EXT_NAME: &str = "galaxymotion";
const CAPS: &str = "Software\\GalaxyStudio\\Motion\\Capabilities";

/// Sibling apps (exe stems).
pub const VIDEO: &str = "GalaxyVideo";
pub const GALLERY: &str = "GalaxyGallery";
pub const PHOTO: &str = "GalaxyPhoto";
pub const FILES: &str = "GalaxyFiles";
pub const SHARE: &str = "GalaxyShare";
pub const MAIL: &str = "GalaxyMail";

fn set(key: &str, name: Option<&str>, value: &str) -> Result<(), String> {
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let key_h = HSTRING::from(key);
    let bytes = (data.len() * 2) as u32;
    let r = unsafe {
        match name {
            Some(n) => RegSetKeyValueW(HKEY_CURRENT_USER, &key_h, &HSTRING::from(n), REG_SZ.0, Some(data.as_ptr() as _), bytes),
            None => RegSetKeyValueW(HKEY_CURRENT_USER, &key_h, windows::core::PCWSTR::null(), REG_SZ.0, Some(data.as_ptr() as _), bytes),
        }
    };
    if r.is_ok() { Ok(()) } else { Err(format!("registry write failed ({key}): {}", r.0)) }
}

/// Register Cosmos Motion for .galaxymotion and open Windows' Default Apps page for it
/// (Windows 11 lets only the user confirm a default).
pub fn register_default() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy();
    set(&format!("Software\\Classes\\{PROGID}"), None, "Cosmos Motion project")?;
    set(&format!("Software\\Classes\\{PROGID}\\DefaultIcon"), None, &format!("\"{exe}\",0"))?;
    set(&format!("Software\\Classes\\{PROGID}\\shell\\open\\command"), None, &format!("\"{exe}\" \"%1\""))?;
    set(&format!("Software\\Classes\\.{EXT_NAME}\\OpenWithProgids"), Some(PROGID), "")?;
    set(CAPS, Some("ApplicationName"), APP_NAME)?;
    set(CAPS, Some("ApplicationDescription"), "Motion graphics and compositing for Cosmos Suite")?;
    set(&format!("{CAPS}\\FileAssociations"), Some(&format!(".{EXT_NAME}")), PROGID)?;
    set("Software\\RegisteredApplications", Some(REG_NAME), CAPS)?;
    unsafe {
        use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    let _ = std::process::Command::new("explorer.exe").arg("ms-settings:defaultapps?registeredAppUser=Galaxy%20Motion").spawn();
    Ok(())
}

/// `<this exe's folder>\..\<app>\<app>.exe`, if installed.
pub fn sibling(app: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.parent()?.join(app).join(format!("{app}.exe"));
    p.exists().then_some(p)
}

/// Installed siblings, cached: the top bar and render queue ask every frame, and a file-system
/// probe per frame would wake the disk. Refreshed when the window gets focus (`refresh`).
static INSTALLED: std::sync::Mutex<Vec<(&'static str, bool)>> = std::sync::Mutex::new(Vec::new());

pub fn has(app: &'static str) -> bool {
    let Ok(mut g) = INSTALLED.lock() else { return sibling(app).is_some() };
    if let Some(&(_, v)) = g.iter().find(|(a, _)| *a == app) { return v; }
    let v = sibling(app).is_some();
    g.push((app, v));
    v
}

/// Forget the cache (another Cosmos app may have been installed or removed meanwhile).
pub fn refresh() { if let Ok(mut g) = INSTALLED.lock() { g.clear(); } }

pub fn launch(app: &str, args: Vec<OsString>) -> Result<(), String> {
    let exe = sibling(app).ok_or_else(|| format!("{app} isn't installed next to Cosmos Motion."))?;
    std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn os(s: &str) -> OsString { OsString::from(s) }

/// Motion render → Cosmos Studio (added to its current project).
pub fn open_video(file: &Path) -> Result<(), String> { launch(VIDEO, vec![os("--import"), file.into()]) }
pub fn share(file: &Path) -> Result<(), String> { launch(SHARE, vec![os("--send"), file.into()]) }
pub fn email(file: &Path) -> Result<(), String> { launch(MAIL, vec![os("--compose"), os("--attach"), file.into()]) }
pub fn view_in_gallery(file: &Path) -> Result<(), String> { launch(GALLERY, vec![file.into()]) }
pub fn edit_photo(file: &Path) -> Result<(), String> { launch(PHOTO, vec![file.into()]) }

/// Show a file in Cosmos Files (or File Explorer when it isn't installed).
pub fn reveal(path: &Path) {
    if has(FILES) {
        let r = if path.is_dir() { launch(FILES, vec![path.into()]) } else { launch(FILES, vec![os("--select"), path.into()]) };
        if r.is_ok() { return; }
    }
    let _ = if path.is_dir() {
        std::process::Command::new("explorer.exe").arg(path).spawn()
    } else {
        // Explorer wants only the path in quotes, not the whole argument
        use std::os::windows::process::CommandExt;
        std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn()
    };
}
