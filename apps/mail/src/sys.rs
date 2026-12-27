//! Windows integration: launching sibling Cosmos Studio apps, opening links/files, file dialogs,
//! per-user registration (mailto: handler, galaxymail: protocol for toast clicks, AppUserModelID,
//! start with Windows) — HKCU only, never HKLM — and the network cost (phone hotspot = metered).

use std::path::{Path, PathBuf};

use windows::core::{HSTRING, PCWSTR};

pub const APP_NAME: &str = "Cosmos Mail";
/// Name of the default-app entry in the registry. Kept from before the suite was called Cosmos, so updates don't leave a second one.
const REG_NAME: &str = "Galaxy Mail";
pub const AUMID: &str = "GalaxyStudio.Mail";
const APP_KEY: &str = "Software\\GalaxyStudio\\Mail";
const MAILTO_PROGID: &str = "GalaxyStudio.Mail.mailto";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "GalaxyMail";

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_default() }

/// Sibling Cosmos Studio app: `<own exe dir>\..\<App>\<App>.exe`.
pub fn sibling(app: &str) -> PathBuf {
    let me = exe_path();
    let root = me.parent().and_then(|d| d.parent()).map(Path::to_path_buf).unwrap_or_default();
    root.join(app).join(format!("{app}.exe"))
}

/// Which sibling apps are installed (actions for missing ones are hidden).
#[derive(Clone, Copy, Default, Debug)]
pub struct Siblings { pub gallery: bool, pub photo: bool, pub files: bool, pub share: bool }

impl Siblings {
    pub fn detect() -> Self {
        let has = |a: &str| sibling(a).exists();
        Siblings { gallery: has("GalaxyGallery"), photo: has("GalaxyPhoto"), files: has("GalaxyFiles"), share: has("GalaxyShare") }
    }
}

/// Launch a sibling with arguments. Err = message for the user.
pub fn launch(app: &str, nice: &str, args: &[std::ffi::OsString]) -> Result<(), String> {
    let exe = sibling(app);
    if !exe.exists() { return Err(format!("{nice} isn't installed next to Cosmos Mail.")); }
    std::process::Command::new(&exe).args(args).spawn().map(|_| ()).map_err(|e| format!("Couldn't start {nice}: {e}"))
}

/// Open a URL, file or ms-settings: page with the default handler.
pub fn open_uri(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

pub fn open_path(p: &Path) { open_uri(&p.display().to_string()); }

/// Explorer with the file selected (fallback when Cosmos Files isn't installed).
pub fn show_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer wants the quotes around the path only, not around the whole argument
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Reveal a file: Cosmos Files when installed, else Explorer.
pub fn reveal(path: &Path) {
    if launch("GalaxyFiles", "Cosmos Files", &["--select".into(), path.as_os_str().to_owned()]).is_err() { show_in_explorer(path); }
}

/// Replace a file in one step, so neither a crash nor a full disk leaves half of it.
pub fn replace_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// Read a JSON file. Ok(None) = there is none; Err(true) = readable but damaged; Err(false) = can't be read.
/// Tries a few times: another program may be writing or scanning it right now.
pub fn read_json(path: &Path) -> Result<Option<serde_json::Value>, bool> {
    let mut damaged = false;
    for i in 0..8 {
        if i > 0 { std::thread::sleep(std::time::Duration::from_millis(25)); }
        match std::fs::read(path) {
            Ok(b) => match serde_json::from_slice(&b) { Ok(v) => return Ok(Some(v)), Err(_) => damaged = true },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => damaged = false,
        }
    }
    Err(damaged)
}

pub fn downloads_dir() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() { return PathBuf::from(s); }
        }
    }
    std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Downloads")).unwrap_or_else(std::env::temp_dir)
}

/// Our temp folder (attachments opened from mail, "Open in browser" pages). Cleared at start.
pub fn temp_dir() -> PathBuf { std::env::temp_dir().join("GalaxyMail") }

pub fn clear_temp() { let _ = std::fs::remove_dir_all(temp_dir()); }

/// `dir\name`, or `dir\name (2).ext` … when taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() { return p; }
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) => (s.to_string(), format!(".{e}")), None => (name.to_string(), String::new()) };
    (2..1000).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap_or(p)
}

/// Windows' mark for files from the internet: Windows warns before it starts such a program, and Office opens such a
/// document protected. (Only NTFS can hold it; elsewhere this does nothing.)
pub fn mark_from_internet(p: &Path) {
    let mut s = p.as_os_str().to_os_string();
    s.push(":Zone.Identifier");
    let _ = std::fs::write(s, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// Standard "Open" dialog for attachments (any file type, several files).
pub fn pick_files() -> Vec<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::*;
    let mut out = Vec::new();
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        if let Ok(o) = d.GetOptions() { let _ = d.SetOptions(o | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM); }
        let _ = d.SetTitle(&HSTRING::from("Attach files"));
        if d.Show(None).is_err() { return out; }
        if let Ok(items) = d.GetResults() {
            for i in 0..items.GetCount().unwrap_or(0) {
                if let Ok(p) = items.GetItemAt(i).and_then(|it| it.GetDisplayName(SIGDN_FILESYSPATH)) {
                    out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                    CoTaskMemFree(Some(p.0 as _));
                }
            }
        }
    }
    out
}

/// Standard "Save as" dialog.
pub fn save_dialog(name: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = d.SetFileName(&HSTRING::from(name));
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(downloads_dir().as_os_str()), None) { let _ = d.SetFolder(&folder); }
        d.Show(None).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        Some(PathBuf::from(s))
    }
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

fn reg_get(key: &str, name: &str) -> Option<String> {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).ok().ok()?;
        Some(String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]))
    }
}

fn reg_delete_tree(key: &str) {
    use windows::Win32::System::Registry::*;
    unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)); }
}

fn reg_delete_value(key: &str, name: &str) {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_WRITE, &mut hk).is_ok() {
            let _ = RegDeleteValueW(hk, &HSTRING::from(name));
            let _ = RegCloseKey(hk);
        }
    }
}

fn quoted_exe() -> String { format!("\"{}\"", exe_path().display()) }

/// Always-on registration (cheap, idempotent): the `galaxymail:` protocol that toast clicks use,
/// and the AppUserModelID with name + icon so Windows can show our toasts.
pub fn register_runtime() {
    let exe = quoted_exe();
    let base = "Software\\Classes\\galaxymail";
    reg_set(base, None, "URL:Cosmos Mail");
    reg_set(base, Some("URL Protocol"), "");
    reg_set(&format!("{base}\\DefaultIcon"), None, &format!("{exe},0"));
    reg_set(&format!("{base}\\shell\\open\\command"), None, &format!("{exe} \"%1\""));
    let aumid = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
    reg_set(&aumid, Some("DisplayName"), APP_NAME);
    let icon = crate::mail::data_dir().join("icon.png");
    // Rewritten when the bundled icon changes (a new icon set ships with an update), not only on first run.
    const ICON_PNG: &[u8] = include_bytes!("../assets/mail.png");
    if std::fs::metadata(&icon).map(|m| m.len() != ICON_PNG.len() as u64).unwrap_or(true) {
        let _ = std::fs::create_dir_all(crate::mail::data_dir());
        let _ = std::fs::write(&icon, ICON_PNG);
    }
    reg_set(&aumid, Some("IconUri"), &icon.display().to_string());
    reg_set(&aumid, Some("IconBackgroundColor"), "FF000000");
}

/// Register as a mailto: handler for this user, then open Default apps so the user can pick it
/// (Windows 11 doesn't let apps set defaults themselves).
pub fn register_mailto() -> Result<(), String> {
    let exe = quoted_exe();
    let icon = format!("{exe},0");
    let caps = format!("{APP_KEY}\\Capabilities");
    let prog = format!("Software\\Classes\\{MAILTO_PROGID}");
    let mut ok = true;
    ok &= reg_set(&prog, None, "URL:MailTo Protocol");
    ok &= reg_set(&prog, Some("URL Protocol"), "");
    ok &= reg_set(&prog, Some("FriendlyTypeName"), "E-mail link");
    ok &= reg_set(&format!("{prog}\\DefaultIcon"), None, &icon);
    ok &= reg_set(&format!("{prog}\\shell\\open"), Some("FriendlyAppName"), APP_NAME);
    ok &= reg_set(&format!("{prog}\\shell\\open\\command"), None, &format!("{exe} \"%1\""));
    ok &= reg_set(&caps, Some("ApplicationName"), APP_NAME);
    ok &= reg_set(&caps, Some("ApplicationDescription"), "Fast e-mail for Windows (Cosmos Suite).");
    ok &= reg_set(&caps, Some("ApplicationIcon"), &icon);
    ok &= reg_set(&format!("{caps}\\URLAssociations"), Some("mailto"), MAILTO_PROGID);
    ok &= reg_set("Software\\RegisteredApplications", Some(REG_NAME), &caps);
    unsafe { windows::Win32::UI::Shell::SHChangeNotify(windows::Win32::UI::Shell::SHCNE_ASSOCCHANGED, windows::Win32::UI::Shell::SHCNF_IDLIST, None, None); }
    if !ok { return Err("Some registry entries couldn't be written.".into()); }
    open_uri(&format!("ms-settings:defaultapps?registeredAppUser={}", REG_NAME.replace(' ', "%20")));
    Ok(())
}

pub fn unregister_mailto() {
    reg_delete_tree(&format!("Software\\Classes\\{MAILTO_PROGID}"));
    reg_delete_tree(&format!("{APP_KEY}\\Capabilities"));
    reg_delete_value("Software\\RegisteredApplications", REG_NAME);
}

pub fn mailto_registered() -> bool { reg_get(&format!("{APP_KEY}\\Capabilities\\URLAssociations"), "mailto").is_some() }

/// Is Cosmos Mail the user's chosen mailto: app?
pub fn is_default_mailto() -> bool {
    reg_get("Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\mailto\\UserChoice", "ProgId").is_some_and(|p| p == MAILTO_PROGID)
}

pub fn start_with_windows() -> bool { reg_get(RUN_KEY, RUN_VALUE).is_some() }

pub fn set_start_with_windows(on: bool) {
    if on { reg_set(RUN_KEY, Some(RUN_VALUE), &format!("{} --background", quoted_exe())); } else { reg_delete_value(RUN_KEY, RUN_VALUE); }
}

/// Start-menu shortcut carrying our AppUserModelID (makes toasts reliable on every Windows build
/// and puts Cosmos Mail in Start). Created once, in the user's own Start menu.
/// The folder was called "Cosmos Studio" until 0.2.3: our shortcut moves from there with its ID, so toasts keep working.
pub fn ensure_start_menu_shortcut() {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{IShellLinkW, SHCNE_CREATE, SHCNE_DELETE, ShellLink};
    use windows::core::Interface;
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join("Microsoft\\Windows\\Start Menu\\Programs\\Cosmos Suite");
    let lnk = dir.join("Cosmos Mail.lnk");
    let old = old_start_menu_shortcut();
    if lnk.exists() {
        if old.exists() && std::fs::remove_file(&old).is_ok() { shell_changed(&old, SHCNE_DELETE); }
        remove_if_empty(old.parent());
        return;
    }
    let _ = std::fs::create_dir_all(&dir);
    if old.exists() && std::fs::rename(&old, &lnk).is_ok() {
        shell_changed(&old, SHCNE_DELETE);
        shell_changed(&lnk, SHCNE_CREATE);
        remove_if_empty(old.parent());
        return;
    }
    unsafe {
        let Ok(link): windows::core::Result<IShellLinkW> = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return };
        let exe = exe_path();
        let _ = link.SetPath(&HSTRING::from(exe.as_os_str()));
        if let Some(d) = exe.parent() { let _ = link.SetWorkingDirectory(&HSTRING::from(d.as_os_str())); }
        let _ = link.SetDescription(&HSTRING::from("Cosmos Mail"));
        if let Ok(store) = link.cast::<IPropertyStore>() {
            // PKEY_AppUserModel_ID
            let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };
            let pv = PROPVARIANT::from(AUMID);
            let _ = store.SetValue(&key, &pv);
            let _ = store.Commit();
        }
        if let Ok(pf) = link.cast::<IPersistFile>() { let _ = pf.Save(&HSTRING::from(lnk.as_os_str()), true); }
    }
}

/// Where our shortcut was before the suite was called Cosmos.
pub fn old_start_menu_shortcut() -> PathBuf {
    let programs = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Microsoft\\Windows\\Start Menu\\Programs");
    let [suite, studio] = ["Galaxy Suite", "Galaxy Studio"].map(|f| programs.join(f).join("Galaxy Mail.lnk")); // COSMOS-KEEP
    if suite.exists() { suite } else { studio }
}

/// Other apps may still have shortcuts in the old folder: `remove_dir` only succeeds on an empty one.
fn remove_if_empty(dir: Option<&std::path::Path>) {
    if let Some(d) = dir { let _ = std::fs::remove_dir(d); }
}

fn shell_changed(p: &std::path::Path, event: windows::Win32::UI::Shell::SHCNE_ID) {
    let h = HSTRING::from(p.as_os_str());
    unsafe { windows::Win32::UI::Shell::SHChangeNotify(event, windows::Win32::UI::Shell::SHCNF_PATHW, Some(h.as_ptr() as _), None); }
}

// ---------------------------------------------------------------- network cost

/// True on metered connections (phone hotspot, roaming, over the data limit).
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    let Ok(cost) = profile.GetConnectionCost() else { return false };
    let t = cost.NetworkCostType().unwrap_or(NetworkCostType::Unrestricted);
    (t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown) || cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false)
}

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
