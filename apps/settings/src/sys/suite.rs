//! Cosmos Suite integration: the app list (installed? version), per-user default-app registration
//! (same keys every app writes for itself, see SUITE.md), start with Windows, Cosmos Taskbar on/off and
//! the shared look in %LOCALAPPDATA%\GalaxyStudio\suite.json.

use std::path::PathBuf;

use crate::reg::{self, Hive, Val};
use super::shell;

pub struct GApp {
    /// Exe stem and folder name, e.g. "GalaxyGallery".
    pub stem: &'static str,
    /// Short name used in registry paths and ProgIDs, e.g. "Gallery".
    pub short: &'static str,
    pub name: &'static str,
    pub what: &'static str,
    /// File types it can be the default for.
    pub types: &'static [&'static str],
    /// Handles mailto: links.
    pub mailto: bool,
    /// HKCU Run value name and arguments the app itself uses for "start with Windows".
    pub autostart: Option<(&'static str, &'static str)>,
}

impl GApp {
    /// The name it was registered under for default apps before 22 Dec 2026, if that was another one.
    fn old_name(&self) -> Option<&'static str> { (self.stem == "GalaxyVideo").then_some("Galaxy Video") } // COSMOS-KEEP
    /// Types only a newer version of the app opens, and that version.
    fn newer_types(&self) -> ((u32, u32, u32), &'static [&'static str]) { if self.stem == "GalaxyGallery" { ((0, 2, 13), GALLERY_0_2_13) } else { ((0, 0, 0), &[]) } }
    /// Types older versions of Cosmos Settings registered for it that it can't really open.
    fn old_types(&self) -> &'static [&'static str] { if self.stem == "GalaxyMail" { &[".eml"] } else { &[] } }
}

const IMAGES: &[&str] = &[".jpg", ".jpeg", ".png", ".heic", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".srw", ".dng"];
const GALLERY: &[&str] = &[".jpg", ".jpeg", ".png", ".heic", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".srw", ".dng", ".mp4", ".mov", ".mkv", ".m4v", ".avi", ".wmv"];
/// Added with Cosmos Gallery 0.2.13 (its sys.rs has the same list).
const GALLERY_0_2_13: &[&str] = &[".jpe", ".jfif", ".heif", ".avif", ".webm", ".3gp", ".mts", ".m2ts"];

pub const APPS: &[GApp] = &[
    GApp { stem: "GalaxyVideo", short: "Video", name: "Cosmos Studio", what: "Video editor", types: &[".galaxyvideo", ".splice"], mailto: false, autostart: None },
    GApp { stem: "GalaxyGallery", short: "Gallery", name: "Cosmos Gallery", what: "Photos and videos", types: GALLERY, mailto: false, autostart: None },
    GApp { stem: "GalaxyPhoto", short: "Photo", name: "Cosmos Photo", what: "Photo editor (NX raw)", types: IMAGES, mailto: false, autostart: None },
    GApp { stem: "GalaxyMotion", short: "Motion", name: "Cosmos Motion", what: "Motion graphics", types: &[".galaxymotion"], mailto: false, autostart: None },
    GApp { stem: "GalaxyFiles", short: "Files", name: "Cosmos Files", what: "File explorer", types: &[".zip", ".rar"], mailto: false, autostart: None },
    GApp { stem: "GalaxyChat", short: "Chat", name: "Cosmos AI", what: "Claude in tabs", types: &[], mailto: false,
        // the Run value keeps its old name: "Cosmos AI" is the one of its writing helper (GalaxyAI.exe)
        autostart: Some(("Galaxy Chat", "--minimized")) },
    GApp { stem: "GalaxySelect", short: "Select", name: "Cosmos Select", what: "Search your screen", types: &[], mailto: false, autostart: Some(("Galaxy Select", "--background")) },
    GApp { stem: "GalaxyShare", short: "Share", name: "Cosmos Share", what: "Share with your phone", types: &[], mailto: false, autostart: Some(("GalaxyShare", "--background")) },
    GApp { stem: "GalaxyMail", short: "Mail", name: "Cosmos Mail", what: "Email", types: &[], mailto: true, autostart: Some(("GalaxyMail", "--background")) },
    GApp { stem: "GalaxyMessenger", short: "Messenger", name: "Cosmos Messenger", what: "WhatsApp Web in its own window", types: &[], mailto: false, autostart: Some(("Galaxy Messenger", "--background")) },
    GApp { stem: "GalaxyRecord", short: "Record", name: "Cosmos Record", what: "Screen recorder", types: &[], mailto: false, autostart: Some(("Galaxy Record", "--background")) },
    GApp { stem: "GalaxyDisplay", short: "Display", name: "Cosmos Display", what: "Tablet as a second screen", types: &[], mailto: false, autostart: None },
    GApp { stem: "GalaxyPlay", short: "Play", name: "Cosmos Play", what: "Game streaming (Moonlight)", types: &[], mailto: false, autostart: None },
    GApp { stem: "GalaxyWrite", short: "Write", name: "Cosmos Write", what: "Grammar checker, only on this PC", types: &[], mailto: false, autostart: Some(("GalaxyWrite", "--background")) },
    GApp { stem: "GalaxyIndex", short: "Index", name: "Cosmos Index", what: "On-device AI search index (no window)", types: &[], mailto: false, autostart: Some(("GalaxyIndex", "--worker")) },
    GApp { stem: "GalaxyTasks", short: "Tasks", name: "Cosmos Tasks", what: "Task manager", types: &[], mailto: false, autostart: None },
    GApp { stem: "GalaxyDesktop", short: "Desktop", name: "Cosmos Desktop", what: "Desktop and widgets", types: &[], mailto: false, autostart: Some(("GalaxyDesktop", "")) },
    GApp { stem: "GalaxyTaskbar", short: "Taskbar", name: "Cosmos Taskbar", what: "Fast taskbar", types: &[], mailto: false, autostart: Some(("GalaxyTaskbar", "")) },
    GApp { stem: "GalaxyUpdate", short: "Update", name: "Cosmos Update", what: "Updates for every app", types: &[], mailto: false, autostart: None },
    GApp { stem: "GalaxySettings", short: "Settings", name: "Cosmos Settings", what: "This app", types: &[], mailto: false, autostart: None },
];

pub fn app(stem: &str) -> Option<&'static GApp> { APPS.iter().find(|a| a.stem == stem) }

pub fn exe(a: &GApp) -> PathBuf { if a.stem == "GalaxySettings" { shell::exe_path() } else { shell::sibling(a.stem) } }

pub fn installed(a: &GApp) -> bool { exe(a).exists() }

/// Is `v` (from `version`) this version or a newer one? No for a build date.
pub fn at_least(v: &str, min: (u32, u32, u32)) -> bool {
    let mut n = v.split('.').map(|x| x.parse::<u32>());
    matches!((n.next(), n.next(), n.next()), (Some(Ok(a)), Some(Ok(b)), Some(Ok(c))) if (a, b, c) >= min)
}

/// "1.2.0" from the version resource (a fourth number only when it isn't 0), else the build date of the exe.
pub fn version(a: &GApp) -> String {
    use windows::Win32::Storage::FileSystem::*;
    let p = exe(a);
    let h = windows::core::HSTRING::from(p.as_os_str());
    unsafe {
        let n = GetFileVersionInfoSizeW(&h, None);
        if n > 0 {
            let mut buf = vec![0u8; n as usize];
            if GetFileVersionInfoW(&h, None, n, buf.as_mut_ptr() as _).is_ok() {
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                if VerQueryValueW(buf.as_ptr() as _, windows::core::w!("\\"), &mut ptr, &mut len).as_bool() && !ptr.is_null() {
                    let f = &*(ptr as *const VS_FIXEDFILEINFO);
                    let v = format!("{}.{}.{}", f.dwFileVersionMS >> 16, f.dwFileVersionMS & 0xFFFF, f.dwFileVersionLS >> 16);
                    return match f.dwFileVersionLS & 0xFFFF { 0 => v, n => format!("{v}.{n}") };
                }
            }
        }
    }
    std::fs::metadata(&p).and_then(|m| m.modified()).map(|t| format!("build {}", date(t))).unwrap_or_default()
}

/// "2026-12-21 04:10" (UTC) from a file time.
pub fn date(t: std::time::SystemTime) -> String {
    let s = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (s.div_euclid(86400), s.rem_euclid(86400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

pub fn launch(a: &GApp) -> Result<(), String> { shell::launch(&exe(a), &[]) }

// ---- default apps (HKCU only)

fn caps(a: &GApp) -> String { format!(r"Software\GalaxyStudio\{}\Capabilities", a.short) }
fn prog_id(a: &GApp, ext: &str) -> String { format!("GalaxyStudio.{}.{}", a.short, ext.trim_start_matches('.')) }
const REGISTERED: &str = r"Software\RegisteredApplications";

pub fn can_be_default(a: &GApp) -> bool { !a.types.is_empty() || a.mailto }

pub fn is_registered(a: &GApp) -> bool {
    let listed = |n: &str| reg::string(Hive::Hkcu, REGISTERED, n).is_some();
    (listed(&reg_name(a)) || a.old_name().is_some_and(listed)) && reg::string(Hive::Hkcu, &caps(a), "ApplicationName").is_some()
}

/// Name of an app's default-app entry in the registry: the one from before the suite was called Cosmos, so
/// updates don't leave a second entry. People see `ApplicationName`.
fn reg_name(a: &GApp) -> String { format!("Galaxy {}", match a.short { "Video" => "Studio", "Chat" => "AI", s => s }) } // COSMOS-KEEP

/// Register as a per-user handler, then open Windows' Default apps page so the user confirms.
pub fn register(a: &GApp) -> Result<(), String> {
    let exe = exe(a).display().to_string();
    let cmd = Val::Sz(format!("\"{exe}\" \"%1\""));
    let icon = Val::Sz(format!("\"{exe}\",0"));
    let sz = |s: &str| Val::Sz(s.to_string());
    let c = caps(a);
    for ext in a.old_types() { remove_type(a, ext); }
    reg::set(Hive::Hkcu, &c, "ApplicationName", &sz(a.name))?;
    reg::set(Hive::Hkcu, &c, "ApplicationDescription", &sz(&format!("{} — Cosmos Suite", a.what)))?;
    reg::set(Hive::Hkcu, &c, "ApplicationIcon", &icon)?;
    let (min, newer) = a.newer_types();
    let newer = if at_least(&version(a), min) { newer } else { &[] };
    for ext in a.types.iter().chain(newer) {
        let p = prog_id(a, ext);
        let base = format!(r"Software\Classes\{p}");
        let label = format!("{} file", ext.trim_start_matches('.').to_uppercase());
        reg::set(Hive::Hkcu, &base, "", &sz(&label))?;
        reg::set(Hive::Hkcu, &base, "FriendlyTypeName", &sz(&label))?;
        reg::set(Hive::Hkcu, &format!(r"{base}\DefaultIcon"), "", &icon)?;
        reg::set(Hive::Hkcu, &format!(r"{base}\shell\open"), "FriendlyAppName", &sz(a.name))?;
        reg::set(Hive::Hkcu, &format!(r"{base}\shell\open\command"), "", &cmd)?;
        reg::set(Hive::Hkcu, &format!(r"{c}\FileAssociations"), ext, &sz(&p))?;
        reg::set(Hive::Hkcu, &format!(r"Software\Classes\{ext}\OpenWithProgids"), &p, &sz(""))?;
    }
    if a.mailto {
        let p = prog_id(a, "mailto");
        let base = format!(r"Software\Classes\{p}");
        reg::set(Hive::Hkcu, &base, "", &sz("URL:MailTo Protocol"))?;
        reg::set(Hive::Hkcu, &base, "URL Protocol", &sz(""))?;
        reg::set(Hive::Hkcu, &format!(r"{base}\DefaultIcon"), "", &icon)?;
        reg::set(Hive::Hkcu, &format!(r"{base}\shell\open\command"), "", &cmd)?;
        reg::set(Hive::Hkcu, &format!(r"{c}\URLAssociations"), "mailto", &sz(&p))?;
    }
    reg::set(Hive::Hkcu, REGISTERED, &reg_name(a), &sz(&c))?;
    if let Some(n) = a.old_name() { reg::set(Hive::Hkcu, REGISTERED, n, &Val::None)?; }
    assoc_changed();
    shell::open(&format!("ms-settings:defaultapps?registeredAppUser={}", reg_name(a).replace(' ', "%20")));
    Ok(())
}

fn remove_type(a: &GApp, ext: &str) {
    let p = prog_id(a, ext);
    reg::delete_tree(Hive::Hkcu, &format!(r"Software\Classes\{p}"));
    let _ = reg::set(Hive::Hkcu, &format!(r"{}\FileAssociations", caps(a)), ext, &Val::None);
    let _ = reg::set(Hive::Hkcu, &format!(r"Software\Classes\{ext}\OpenWithProgids"), &p, &Val::None);
}

/// Remove what `register` wrote (the app's own data under Software\GalaxyStudio\<App> stays).
pub fn unregister(stem: &str) {
    let Some(a) = app(stem) else { return };
    for ext in a.types.iter().chain(a.newer_types().1).chain(a.old_types()) { remove_type(a, ext); }
    if a.mailto { reg::delete_tree(Hive::Hkcu, &format!(r"Software\Classes\{}", prog_id(a, "mailto"))); }
    reg::delete_tree(Hive::Hkcu, &caps(a));
    for n in [Some(reg_name(a).as_str()), a.old_name()].into_iter().flatten() { let _ = reg::set(Hive::Hkcu, REGISTERED, n, &Val::None); }
    assoc_changed();
}

fn assoc_changed() {
    use windows::Win32::UI::Shell::*;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
}

// ---- start with Windows (HKCU Run)

pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The Run value that starts this app, whatever name it was written under.
pub fn autostart_value(a: &GApp) -> Option<String> {
    let needle = format!("{}.exe", a.stem).to_lowercase();
    reg::values(Hive::Hkcu, RUN).into_iter().find(|n| reg::string(Hive::Hkcu, RUN, n).is_some_and(|d| d.to_lowercase().contains(&needle)))
}

/// (value name, data) to write for "start with Windows".
pub fn autostart_entry(a: &GApp) -> Option<(String, String)> {
    let (name, args) = a.autostart?;
    let exe = exe(a).display().to_string();
    Some((name.to_string(), if args.is_empty() { format!("\"{exe}\"") } else { format!("\"{exe}\" {args}") }))
}

// ---- Cosmos Taskbar

fn pids(exe_name: &str) -> Vec<u32> {
    let mut s = super::procs::Sampler::default();
    s.snapshot().into_iter().filter(|p| p.name.eq_ignore_ascii_case(exe_name)).map(|p| p.pid).collect()
}

pub fn taskbar_running() -> bool { !pids("GalaxyTaskbar.exe").is_empty() }

pub fn desktop_running() -> bool { !pids("GalaxyDesktop.exe").is_empty() }

/// Ask Cosmos Taskbar to quit (WM_CLOSE to its windows); it restores the Windows taskbar itself.
pub fn stop_taskbar() {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let list = pids("GalaxyTaskbar.exe");
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let list = unsafe { &*(l.0 as *const Vec<u32>) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
        if list.contains(&pid) { unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } }
        true.into()
    }
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&list as *const _ as isize)); }
}

/// The "it must come back" path of Cosmos Taskbar: puts the stock taskbar back.
pub fn restore_windows_taskbar() -> Result<(), String> {
    let a = app("GalaxyTaskbar").unwrap();
    shell::launch(&exe(a), &["--restore"])
}

// ---- shared look (suite.json)

pub fn suite_key(key: &str) -> Option<serde_json::Value> { super::appcfg::read("Suite")?.get(key).cloned() }

/// Write (or with None remove) one key; other keys other apps keep there are preserved.
pub fn set_suite_key(key: &str, v: Option<serde_json::Value>) -> Result<(), String> {
    super::appcfg::write("Suite", &[(vec![key.to_string()], v)])
}
/// Apps with their own settings window that `--settings` opens (the others just open).
pub fn has_settings_arg(stem: &str) -> bool { matches!(stem, "GalaxyDesktop" | "GalaxyRecord" | "GalaxySelect") }

// ---- Cosmos Update's background checker (HKCU Run "GalaxyStudio.Update" = "<exe>" --tray)

pub const UPDATE_RUN: &str = "GalaxyStudio.Update";

pub fn update_background_on() -> bool { reg::string(Hive::Hkcu, RUN, UPDATE_RUN).is_some() }

pub fn update_run_value() -> String { format!("\"{}\" --tray", shell::sibling("GalaxyUpdate").display()) }

/// Start the checker now, or ask a running one to quit (it waits on this event).
pub fn update_tray(on: bool) {
    use windows::Win32::System::Threading::*;
    unsafe {
        if on {
            let running = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, windows::core::w!("Local\\GalaxyStudio.Update.Tray")).map(|h| { let _ = windows::Win32::Foundation::CloseHandle(h); }).is_ok();
            if !running { let _ = shell::launch(&shell::sibling("GalaxyUpdate"), &["--tray"]); }
        } else if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, windows::core::w!("Local\\GalaxyStudio.Update.TrayQuit")) {
            let _ = SetEvent(h);
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
}

/// %LOCALAPPDATA%\GalaxyStudio\Update\status.json (SUITE.md "Update status file"); None before the first check.
pub fn update_status() -> Option<serde_json::Value> {
    std::fs::read(shell::suite_dir().join("Update").join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Fork features cannot be inferred from the upstream version number.
/// Read the sibling's version resource without loading or running the application.
pub fn features(stem: &str) -> String {
    app(stem).map(|a| file_features(&exe(a))).unwrap_or_default()
}

fn file_features(path: &std::path::Path) -> String {
    use windows::Win32::Storage::FileSystem::*;
    let h = windows::core::HSTRING::from(path.as_os_str());
    unsafe {
        let n = GetFileVersionInfoSizeW(&h, None);
        if n == 0 { return String::new(); }
        let mut buf = vec![0u8; n as usize];
        if GetFileVersionInfoW(&h, None, n, buf.as_mut_ptr() as _).is_err() { return String::new(); }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0;
        let key = windows::core::w!("\\StringFileInfo\\040904B0\\CosmosFeatures");
        if !VerQueryValueW(buf.as_ptr() as _, key, &mut ptr, &mut len).as_bool() || ptr.is_null() || len == 0 {
            return String::new();
        }
        // The returned UTF-16 string is a view into buf. Check its range before reading it.
        let start = (ptr as usize).wrapping_sub(buf.as_ptr() as usize);
        let Some(bytes) = buf.get(start..start.saturating_add(2 * len as usize)) else { return String::new() };
        let units: Vec<_> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|&x| x != 0).collect();
        String::from_utf16(&units).unwrap_or_default()
    }
}

#[test]
fn missing_features_are_unsupported() {
    assert!(file_features(std::path::Path::new("missing-component.exe")).is_empty());
    assert!(file_features(&std::env::current_exe().unwrap()).is_empty());
}
