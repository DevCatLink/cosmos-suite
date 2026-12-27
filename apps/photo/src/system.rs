//! Windows integration: folder picker, launching the sibling Cosmos Studio apps, and registering
//! Cosmos Photo as a per-user default app (HKCU only, no admin rights).

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, w};

pub fn pick_folder() -> Option<PathBuf> { open_dialog(false, &[], true).into_iter().next() }

fn open_dialog(multi: bool, filters: &[(&str, &str)], folders: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let names: Vec<(HSTRING, HSTRING)> = filters.iter().map(|(n, s)| (HSTRING::from(*n), HSTRING::from(*s))).collect();
        let specs: Vec<COMDLG_FILTERSPEC> = names.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }).collect();
        if !specs.is_empty() { let _ = d.SetFileTypes(&specs); }
        if let Ok(o) = d.GetOptions() {
            let mut o = o;
            if multi { o |= FOS_ALLOWMULTISELECT; }
            if folders { o |= FOS_PICKFOLDERS; }
            let _ = d.SetOptions(o);
        }
        if d.Show(None).is_err() { return out; }
        if let Ok(items) = d.GetResults() {
            for i in 0..items.GetCount().unwrap_or(0) {
                if let Ok(it) = items.GetItemAt(i) {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                        CoTaskMemFree(Some(p.0 as _));
                    }
                }
            }
        }
    }
    out
}

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_else(|_| PathBuf::from("GalaxyPhoto.exe")) }

/// `<own exe dir>\..\<App>\<App>.exe`
pub fn sibling(app: &str) -> PathBuf {
    let dir = exe_path().parent().map(Path::to_path_buf).unwrap_or_default();
    dir.join("..").join(app).join(format!("{app}.exe"))
}

pub fn installed(app: &str) -> bool { sibling(app).exists() }

/// Start a sibling Cosmos Studio app. Err explains what's missing.
pub fn launch_sibling(app: &str, args: &[std::ffi::OsString]) -> Result<(), String> {
    let exe = sibling(app);
    if !exe.exists() {
        return Err(format!("{} isn't installed next to Cosmos Photo (expected {}).", nice_name(app), exe.display()));
    }
    std::process::Command::new(&exe).args(args).spawn().map(|_| ()).map_err(|e| format!("Couldn't start {}: {e}", nice_name(app)))
}

fn nice_name(app: &str) -> String {
    // the video editor is shown as "Cosmos Studio"; its exe keeps the old name
    if app == "GalaxyVideo" { return "Cosmos Studio".into(); }
    app.strip_prefix("Galaxy").map(|n| format!("Cosmos {n}")).unwrap_or_else(|| app.to_string())
}

pub fn open_url(url: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL); }
}

pub fn reveal_in_explorer(p: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer splits its command line at commas, so the path itself is quoted (not the whole argument)
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
}

// ---------------------------------------------------------------------------------------------- default app

/// Suite naming: HKCU\Software\GalaxyStudio\Photo, ProgIDs GalaxyStudio.Photo.<ext>,
/// RegisteredApplications name "Galaxy Photo" (people see `APP_NAME`).
const APP_KEY: &str = "Software\\GalaxyStudio\\Photo";
/// "1" under `APP_KEY`: registering was undone on purpose, here or in Cosmos Settings, so a start doesn't bring it back.
const REMOVED: &str = "NotDefaultApp";
const REG_NAME: &str = "Galaxy Photo";
/// The name people see (the registry name is from before the suite was called Cosmos).
const APP_NAME: &str = "Cosmos Photo";
/// Extensions offered as defaults, with their ProgID.
pub const ASSOC: &[(&str, &str)] = &[(".srw", "GalaxyStudio.Photo.srw"), (".dng", "GalaxyStudio.Photo.dng"), (".jpg", "GalaxyStudio.Photo.jpg"), (".jpeg", "GalaxyStudio.Photo.jpeg"),
    (".png", "GalaxyStudio.Photo.png"), (".tif", "GalaxyStudio.Photo.tif"), (".tiff", "GalaxyStudio.Photo.tiff")];

fn reg_set(path: &str, name: Option<&str>, value: Option<&str>) -> Result<(), String> {
    unsafe {
        let mut key = HKEY::default();
        let r = RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None);
        if r.is_err() { return Err(format!("registry {path}: {r:?}")); }
        let n = name.map(HSTRING::from);
        let np = n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null());
        let r = match value {
            Some(v) => {
                let data: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
                let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
                RegSetValueExW(key, np, None, REG_SZ, Some(bytes))
            }
            None => RegSetValueExW(key, np, None, REG_NONE, None),
        };
        let _ = RegCloseKey(key);
        if r.is_err() { return Err(format!("registry {path}: {r:?}")); }
    }
    Ok(())
}

/// Register as a per-user handler, then open Windows' Default apps page for Cosmos Photo
/// (Windows 11 only lets the user confirm defaults; apps can't force them).
pub fn register_default_app() -> Result<(), String> {
    reg_delete_value(APP_KEY, REMOVED);
    register()?;
    open_url("ms-settings:defaultapps?registeredAppUser=Galaxy%20Photo");
    Ok(())
}

/// At every start: make sure Windows knows Cosmos Photo, or nobody can choose it. It only joins the
/// "Open with" and Default apps lists; which app opens photos stays as it is.
pub fn refresh_registration() {
    if wants_registration(&exe_path(), reg_string(APP_KEY, REMOVED).is_some(), has_flags(), registered_exe().as_deref()) { let _ = register(); }
}

/// Should a normal start register the app? `registered`: the program its entries start now, if there are any.
/// Only from the folder the suite installs it in, so a test or backup copy never takes the entries over.
fn wants_registration(exe: &Path, removed: bool, has_args: bool, registered: Option<&str>) -> bool {
    let installed = exe.parent().and_then(|d| d.file_name()).zip(exe.file_stem()).is_some_and(|(d, e)| d.eq_ignore_ascii_case(e));
    installed && !removed && !has_args && registered.is_none_or(|r| !r.eq_ignore_ascii_case(&exe.to_string_lossy()))
}

/// Started as a test or a helper (`--…`)?
fn has_flags() -> bool { std::env::args_os().skip(1).any(|a| a.to_string_lossy().starts_with("--")) }

fn reg_string(key: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = size_of_val(&buf) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

/// The program that opens photos registered for us.
fn registered_exe() -> Option<String> {
    reg_string("Software\\RegisteredApplications", REG_NAME)?;
    let cmd = reg_string("Software\\Classes\\GalaxyStudio.Photo.jpg\\shell\\open\\command", "")?;
    Some(cmd.strip_prefix('"')?.split('"').next()?.to_string())
}

fn reg_delete_value(path: &str, name: &str) {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_WRITE, &mut key).is_ok() {
            let _ = RegDeleteValueW(key, &HSTRING::from(name));
            let _ = RegCloseKey(key);
        }
    }
}

fn register() -> Result<(), String> {
    let exe = exe_path();
    let exe_s = exe.display().to_string();
    let cmd = format!("\"{exe_s}\" \"%1\"");
    let caps = format!("{APP_KEY}\\Capabilities");
    reg_set(&caps, Some("ApplicationName"), Some(APP_NAME))?;
    reg_set(&caps, Some("ApplicationDescription"), Some("Photo editor for Samsung NX raw (SRW) and JPEG photos"))?;
    for (ext, progid) in ASSOC {
        let raw = matches!(*ext, ".srw" | ".dng");
        let desc = if raw { format!("Camera raw photo ({})", ext[1..].to_uppercase()) } else { format!("{} image", ext[1..].to_uppercase()) };
        let base = format!("Software\\Classes\\{progid}");
        reg_set(&base, None, Some(&desc))?;
        reg_set(&base, Some("FriendlyTypeName"), Some(&desc))?;
        reg_set(&format!("{base}\\DefaultIcon"), None, Some(&format!("\"{exe_s}\",0")))?;
        reg_set(&format!("{base}\\shell\\open"), Some("FriendlyAppName"), Some(APP_NAME))?;
        reg_set(&format!("{base}\\shell\\open\\command"), None, Some(&cmd))?;
        reg_set(&format!("{caps}\\FileAssociations"), Some(ext), Some(progid))?;
        reg_set(&format!("Software\\Classes\\{ext}\\OpenWithProgids"), Some(progid), None)?;
    }
    reg_set("Software\\RegisteredApplications", Some(REG_NAME), Some(&caps))?;
    // "Open with" list entry for the exe itself
    let app = format!("Software\\Classes\\Applications\\{}", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "GalaxyPhoto.exe".into()));
    reg_set(&format!("{app}\\shell\\open\\command"), None, Some(&cmd))?;
    reg_set(&app, Some("FriendlyAppName"), Some(APP_NAME))?;
    for (ext, _) in ASSOC { reg_set(&format!("{app}\\SupportedTypes"), Some(ext), Some(""))?; }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    Ok(())
}

/// Undo `register_default_app` (only our own keys), for good.
pub fn unregister_default_app() {
    let _ = reg_set(APP_KEY, Some(REMOVED), Some("1"));
    unsafe {
        let mut keys = vec![format!("{APP_KEY}\\Capabilities"), format!("Software\\Classes\\Applications\\{}", exe_path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())];
        keys.extend(ASSOC.iter().map(|(_, p)| format!("Software\\Classes\\{p}")));
        for k in keys { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k)); }
        for (ext, progid) in ASSOC { reg_delete_value(&format!("Software\\Classes\\{ext}\\OpenWithProgids"), progid); }
        reg_delete_value("Software\\RegisteredApplications", REG_NAME);
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

/// Is Cosmos Photo registered (our Capabilities key exists)?
pub fn is_registered() -> bool {
    unsafe {
        let mut key = HKEY::default();
        let ok = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(format!("{APP_KEY}\\Capabilities")), None, KEY_READ, &mut key).is_ok();
        if ok { let _ = RegCloseKey(key); }
        ok
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    #[test]
    fn when_to_register() {
        let exe = Path::new(r"C:\Suite\GalaxyPhoto\GalaxyPhoto.exe");
        assert!(wants_registration(exe, false, false, None));
        assert!(wants_registration(exe, false, false, Some(r"D:\Old\GalaxyPhoto\GalaxyPhoto.exe")), "moved");
        assert!(!wants_registration(exe, false, false, Some(r"c:\suite\galaxyphoto\GALAXYPHOTO.EXE")), "already done");
        assert!(!wants_registration(exe, true, false, None), "removed on purpose");
        assert!(!wants_registration(exe, false, true, None), "a test or helper");
        assert!(!wants_registration(Path::new(r"C:\Suite\GalaxyPhoto\backup\GalaxyPhoto.exe"), false, false, None), "a copy");
    }
}
