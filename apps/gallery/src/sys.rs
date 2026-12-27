//! Windows shell integration: Recycle Bin, Explorer, clipboard, share sheet, launching sibling Cosmos Suite
//! apps, and per-user "default app" registration (HKCU only, never HKLM).

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::core::{HSTRING, Interface, PCWSTR};

fn wide_list(paths: &[PathBuf]) -> Vec<u16> {
    // "a\0b\0\0"
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.as_os_str().to_string_lossy().encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

/// Move files to the Recycle Bin. Windows itself warns if a drive has no Recycle Bin (e.g. some SD cards).
pub fn recycle(hwnd: HWND, paths: &[PathBuf]) -> Result<(), String> {
    use windows::Win32::UI::Shell::*;
    let from = wide_list(paths);
    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let r = unsafe { SHFileOperationW(&mut op) };
    if r != 0 { return Err(format!("Windows couldn't delete it (code {r:#x}).")); }
    if op.fAnyOperationsAborted.as_bool() { return Err("Deleting was cancelled.".into()); }
    Ok(())
}

thread_local! { static CARDS: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) }; }

/// Call `f` when a card or USB stick was put in or taken out.
pub fn on_cards(hwnd: HWND, f: impl Fn() + 'static) {
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    const WM_DEVICECHANGE: u32 = 0x0219;
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        // arrived, or gone; Windows sends these to every window for drives
        if m == WM_DEVICECHANGE && matches!(w.0, 0x8000 | 0x8004) { CARDS.with_borrow(|f| if let Some(f) = f { f() }); }
        unsafe { DefSubclassProc(h, m, w, l) }
    }
    CARDS.set(Some(Box::new(f)));
    unsafe { let _ = SetWindowSubclass(hwnd, Some(proc), 0xCA4D, 0); }
}

/// Open Explorer with the file selected.
pub fn show_in_explorer(path: &Path) {
    use windows::Win32::UI::Shell::*;
    unsafe {
        let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
        if pidl.is_null() {
            let _ = std::process::Command::new("explorer").arg(path.parent().unwrap_or(path)).spawn();
            return;
        }
        let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
    }
}

fn set_clipboard(hwnd: HWND, items: &[(u32, Vec<u8>)]) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return false; }
        let _ = EmptyClipboard();
        let mut ok = true;
        for (fmt, bytes) in items {
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { ok = false; continue };
            let p = GlobalLock(h);
            if p.is_null() { let _ = GlobalFree(Some(h)); ok = false; continue; }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            let _ = GlobalUnlock(h);
            // on success the memory belongs to Windows
            if SetClipboardData(*fmt, Some(HANDLE(h.0))).is_err() { let _ = GlobalFree(Some(h)); ok = false; }
        }
        let _ = CloseClipboard();
        ok
    }
}

fn utf16_bytes(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect()
}

/// Copy files so they can be pasted in Explorer, chats and mail (CF_HDROP), plus their paths as text.
pub fn copy_files(hwnd: HWND, paths: &[PathBuf]) -> bool {
    // DROPFILES { pFiles: u32, pt: POINT, fNC: BOOL, fWide: BOOL } followed by the wide list
    let mut drop: Vec<u8> = Vec::new();
    drop.extend(20u32.to_le_bytes());
    drop.extend([0u8; 8]);
    drop.extend(0u32.to_le_bytes());
    drop.extend(1u32.to_le_bytes());
    for c in wide_list(paths) { drop.extend(c.to_le_bytes()); }
    let text = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n");
    set_clipboard(hwnd, &[(15 /* CF_HDROP */, drop), (13 /* CF_UNICODETEXT */, utf16_bytes(&text))])
}

pub fn copy_text(hwnd: HWND, s: &str) -> bool { set_clipboard(hwnd, &[(13, utf16_bytes(s))]) }

thread_local! {
    /// The share sheet's DataRequested handler of the last share (removed before the next one).
    static SHARE: std::cell::RefCell<Option<(windows::ApplicationModel::DataTransfer::DataTransferManager, i64)>> = const { std::cell::RefCell::new(None) };
}

/// Windows share sheet for files (Nearby sharing, Mail, Phone Link, WhatsApp…).
pub fn share(hwnd: HWND, paths: &[PathBuf]) -> Result<(), String> {
    use windows::ApplicationModel::DataTransfer::*;
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile};
    use windows::Win32::UI::Shell::IDataTransferManagerInterop;
    let err = |e: windows::core::Error| e.message().to_string();
    let interop: IDataTransferManagerInterop = windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>().map_err(err)?;
    let dtm: DataTransferManager = unsafe { interop.GetForWindow(hwnd) }.map_err(err)?;
    // resolve the files before the sheet asks for them
    let mut items: Vec<Option<IStorageItem>> = Vec::new();
    for p in paths {
        let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(p.as_os_str())).and_then(|op| op.join()).map_err(err)?;
        items.push(Some(f.cast().map_err(err)?));
    }
    let title = if paths.len() == 1 { paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { format!("{} files", paths.len()) };
    SHARE.with(|s| { if let Some((m, t)) = s.borrow_mut().take() { let _ = m.RemoveDataRequested(t); } });
    /// StorageFile is an agile WinRT object: usable from the share broker's thread.
    struct Agile(Vec<Option<IStorageItem>>);
    unsafe impl Send for Agile {}
    unsafe impl Sync for Agile {}
    let items = Agile(items);
    let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
        if let Some(a) = args.as_ref() {
            let data = a.Request()?.Data()?;
            data.Properties()?.SetTitle(&HSTRING::from(title.as_str()))?;
            // SAFETY: the stored StorageFile objects are agile (free-threaded)
            let all = &items; // capture the whole wrapper (not just its field)
            let list = unsafe { windows_collections::IIterable::<IStorageItem>::from_unchecked(all.0.clone()) };
            data.SetStorageItemsReadOnly(&list)?;
        }
        Ok(())
    });
    let token = dtm.DataRequested(&handler).map_err(err)?;
    SHARE.with(|s| *s.borrow_mut() = Some((dtm, token)));
    unsafe { interop.ShowShareUIForWindow(hwnd) }.map_err(err)
}

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_default() }

/// Sibling Cosmos Suite app: `<own exe dir>\..\<App>\<App>.exe`.
pub fn sibling(app: &str) -> PathBuf {
    let me = exe_path();
    let root = me.parent().and_then(|d| d.parent()).map(Path::to_path_buf).unwrap_or_default();
    root.join(app).join(format!("{app}.exe"))
}

/// Launch a sibling app with files. Err = a message for the user.
pub fn launch(app: &str, nice_name: &str, files: &[PathBuf]) -> Result<(), String> {
    let exe = sibling(app);
    if !exe.exists() {
        return Err(format!("{nice_name} isn't installed next to Cosmos Gallery (expected {}).", exe.display()));
    }
    std::process::Command::new(&exe).args(files).spawn().map(|_| ()).map_err(|e| format!("Couldn't start {nice_name}: {e}"))
}

/// Which Cosmos Suite apps are installed next to us (actions for missing ones are hidden).
#[derive(Clone, Copy, Default, Debug)]
pub struct Siblings { pub photo: bool, /* new enough to develop raw photos for us */ pub develop: bool, pub video: bool, pub share: bool, pub mail: bool, pub files: bool, pub select: bool, pub index: bool }

impl Siblings {
    pub fn detect() -> Self {
        let has = |a: &str| sibling(a).exists();
        let develop = file_version(&sibling("GalaxyPhoto")).is_some_and(|v| v >= crate::develop::PHOTO_VERSION);
        Siblings { photo: has("GalaxyPhoto"), develop, video: has("GalaxyVideo"), share: has("GalaxyShare"), mail: has("GalaxyMail"), files: has("GalaxyFiles"), select: has("GalaxySelect"), index: has("GalaxyIndex") }
    }
}

/// The version in a program's file properties.
fn file_version(exe: &Path) -> Option<(u16, u16, u16)> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
    let name = HSTRING::from(exe.as_os_str());
    unsafe {
        let n = GetFileVersionInfoSizeW(&name, None);
        if n == 0 { return None; }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&name, None, n, buf.as_mut_ptr().cast()).ok()?;
        let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
        let found = VerQueryValueW(buf.as_ptr().cast(), windows::core::w!("\\"), &mut p, &mut len).as_bool();
        if !found || p.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() { return None; }
        let v = p.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        Some(((v.dwFileVersionMS >> 16) as u16, v.dwFileVersionMS as u16, (v.dwFileVersionLS >> 16) as u16))
    }
}

/// Launch a sibling with raw arguments (flags + paths).
pub fn launch_args(app: &str, nice_name: &str, args: &[std::ffi::OsString]) -> Result<(), String> {
    let exe = sibling(app);
    if !exe.exists() { return Err(format!("{nice_name} isn't installed next to Cosmos Gallery.")); }
    std::process::Command::new(&exe).args(args).spawn().map(|_| ()).map_err(|e| format!("Couldn't start {nice_name}: {e}"))
}

pub fn open_uri(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

// ---- default apps (per user)

/// Name under HKCU\Software\RegisteredApplications (shown in Windows Settings → Default apps).
const REG_NAME: &str = "Galaxy Gallery";
/// The name people see. (The registry name is the one from before the suite was called Cosmos, so updates don't leave a second entry.)
pub const APP_NAME: &str = "Cosmos Gallery";
const APP_KEY: &str = "Software\\GalaxyStudio\\Gallery";
/// "1" under `APP_KEY`: registering was undone on purpose, here or in Cosmos Settings, so a start doesn't bring it back.
const REMOVED: &str = "NotDefaultApp";
pub const IMAGE_TYPES: &[&str] = &[".jpg", ".jpeg", ".png", ".jpe", ".jfif", ".heic", ".heif", ".avif", ".webp", ".bmp", ".gif", ".tif", ".tiff", ".srw", ".dng"];
pub const VIDEO_TYPES: &[&str] = &[".mp4", ".mov", ".mkv", ".m4v", ".avi", ".wmv", ".webm", ".3gp", ".mts", ".m2ts"];

/// ProgID per extension: GalaxyStudio.Gallery.jpg
fn prog_id(ext: &str) -> String { format!("GalaxyStudio.Gallery.{}", ext.trim_start_matches('.')) }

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

fn reg_has_value(key: &str, name: &str) -> bool {
    use windows::Win32::System::Registry::*;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

fn assoc_changed() {
    use windows::Win32::UI::Shell::*;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
}

/// Register Cosmos Gallery as a handler for photos and videos (HKCU), then open Windows' Default apps
/// page for it so the user confirms (Windows 11 doesn't let apps force defaults).
pub fn register_default_app() -> Result<(), String> {
    reg_delete_value(APP_KEY, REMOVED);
    register()?;
    open_uri(&format!("ms-settings:defaultapps?registeredAppUser={}", REG_NAME.replace(' ', "%20")));
    Ok(())
}

/// At every start: make sure Windows knows Cosmos Gallery, or nobody can choose it, and with every file
/// type (an older version knew fewer). The types only join the "Open with" and Default apps lists;
/// which app opens them stays as it is.
pub fn refresh_registration() {
    let caps = format!("{APP_KEY}\\Capabilities\\FileAssociations");
    let removed = reg_has_value(APP_KEY, REMOVED);
    let registered = registered_exe();
    let ours = registered.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(&exe_path().to_string_lossy()));
    let fewer = ours && IMAGE_TYPES.iter().chain(VIDEO_TYPES).any(|e| !reg_has_value(&caps, e));
    if fewer || wants_registration(&exe_path(), removed, has_flags(), registered.as_deref()) { let _ = register(); }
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
    use windows::Win32::System::Registry::*;
    let mut buf = [0u16; 1024];
    let mut n = size_of_val(&buf) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

/// The program that opens photos registered for us.
fn registered_exe() -> Option<String> {
    reg_string("Software\\RegisteredApplications", REG_NAME)?;
    let cmd = reg_string("Software\\Classes\\GalaxyStudio.Gallery.jpg\\shell\\open\\command", "")?;
    Some(cmd.strip_prefix('"')?.split('"').next()?.to_string())
}

fn register() -> Result<(), String> {
    let exe = exe_path();
    let exe_s = exe.display().to_string();
    let cmd = format!("\"{exe_s}\" \"%1\"");
    let icon = format!("\"{exe_s}\",0");
    let caps = format!("{APP_KEY}\\Capabilities");
    let mut ok = true;
    ok &= reg_set(&caps, Some("ApplicationName"), APP_NAME);
    ok &= reg_set(&caps, Some("ApplicationDescription"), "Fast photo and video gallery of Cosmos Suite.");
    ok &= reg_set(&caps, Some("ApplicationIcon"), &icon);
    for ext in IMAGE_TYPES.iter().chain(VIDEO_TYPES) {
        let prog = prog_id(ext);
        let kind = if VIDEO_TYPES.contains(ext) { "video" } else { "photo" };
        let name = format!("{} {kind}", ext.trim_start_matches('.').to_uppercase());
        let base = format!("Software\\Classes\\{prog}");
        ok &= reg_set(&base, None, &name);
        ok &= reg_set(&base, Some("FriendlyTypeName"), &name);
        ok &= reg_set(&format!("{base}\\DefaultIcon"), None, &icon);
        ok &= reg_set(&format!("{base}\\shell\\open"), Some("FriendlyAppName"), APP_NAME);
        ok &= reg_set(&format!("{base}\\shell\\open\\command"), None, &cmd);
        ok &= reg_set(&format!("{caps}\\FileAssociations"), Some(ext), &prog);
        ok &= reg_set(&format!("Software\\Classes\\{ext}\\OpenWithProgids"), Some(&prog), "");
    }
    ok &= reg_set("Software\\RegisteredApplications", Some(REG_NAME), &caps);
    // "Open with" list entry for the exe itself
    let app = format!("Software\\Classes\\Applications\\{}", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    ok &= reg_set(&format!("{app}\\shell\\open\\command"), None, &cmd);
    ok &= reg_set(&app, Some("FriendlyAppName"), APP_NAME);
    for ext in IMAGE_TYPES.iter().chain(VIDEO_TYPES) { ok &= reg_set(&format!("{app}\\SupportedTypes"), Some(ext), ""); }
    assoc_changed();
    if ok { Ok(()) } else { Err("Some registry entries couldn't be written.".into()) }
}

/// Remove everything `register_default_app` wrote, for good.
pub fn unregister_default_app() {
    reg_set(APP_KEY, Some(REMOVED), "1");
    for ext in IMAGE_TYPES.iter().chain(VIDEO_TYPES) {
        let prog = prog_id(ext);
        reg_delete_tree(&format!("Software\\Classes\\{prog}"));
        reg_delete_value(&format!("Software\\Classes\\{ext}\\OpenWithProgids"), &prog);
    }
    reg_delete_tree(&format!("{APP_KEY}\\Capabilities"));
    reg_delete_value("Software\\RegisteredApplications", REG_NAME);
    if let Some(n) = exe_path().file_name() { reg_delete_tree(&format!("Software\\Classes\\Applications\\{}", n.to_string_lossy())); }
    assoc_changed();
}

/// Is Cosmos Gallery registered?
pub fn is_registered() -> bool {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut hk = HKEY::default();
        let ok = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(format!("{APP_KEY}\\Capabilities")), None, KEY_READ, &mut hk).is_ok();
        if ok { let _ = RegCloseKey(hk); }
        ok
    }
}

/// Memory in use (working set), for the performance overlay.
pub fn working_set_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() {
            return pmc.WorkingSetSize as f32 / (1024.0 * 1024.0);
        }
    }
    0.0
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    #[test]
    fn when_to_register() {
        let exe = Path::new(r"C:\Suite\GalaxyGallery\GalaxyGallery.exe");
        assert!(wants_registration(exe, false, false, None));
        assert!(wants_registration(exe, false, false, Some(r"D:\Old\GalaxyGallery\GalaxyGallery.exe")), "moved");
        assert!(!wants_registration(exe, false, false, Some(r"c:\suite\galaxygallery\GALAXYGALLERY.EXE")), "already done");
        assert!(!wants_registration(exe, true, false, None), "removed on purpose");
        assert!(!wants_registration(exe, false, true, None), "a test or helper");
        assert!(!wants_registration(Path::new(r"C:\Suite\GalaxyGallery\backup\GalaxyGallery.exe"), false, false, None), "a copy");
    }
}
