//! Windows shell integration: opening files, "Open with", Properties, sibling Cosmos Suite apps,
//! Explorer fallbacks, the Recycle Bin and dark native menus.

pub mod assoc;
pub mod clip;
pub mod dnd;
pub mod extra;
pub mod menu;
pub mod ops;
pub mod recycle;

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};

/// An absolute shell item ID list, freed on drop.
pub struct Pidl(pub *mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) { unsafe { ILFree(Some(self.0)); } }
}

pub fn pidl_of(path: &Path) -> Option<Pidl> {
    let p = unsafe { ILCreateFromPathW(&HSTRING::from(path.as_os_str())) };
    (!p.is_null()).then_some(Pidl(p))
}

/// The files as one shell item array (works across folders, e.g. search results).
pub fn item_array(paths: &[PathBuf]) -> Option<IShellItemArray> {
    let pidls: Vec<Pidl> = paths.iter().filter_map(|p| pidl_of(p)).collect();
    if pidls.is_empty() { return None; }
    let raw: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| p.0 as *const _).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&raw).ok() }
}

pub fn shell_item(path: &Path) -> Option<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok() }
}

/// Default action for a file (its associated app), off the UI thread: some handlers block.
/// Project files of Cosmos Suite fall back to the sibling app when Windows has no association.
pub fn open(hwnd: HWND, path: PathBuf) {
    let h = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("open".into()).spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        let file = HSTRING::from(path.as_os_str());
        let dir = HSTRING::from(path.parent().map(|p| p.as_os_str()).unwrap_or_default());
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
            hwnd: HWND(h as _),
            lpFile: PCWSTR(file.as_ptr()),
            lpDirectory: PCWSTR(dir.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = unsafe { ShellExecuteExW(&mut sei) } {
            match (e.code().0 as u32) & 0xFFFF {
                1155 => {} // no app for this kind of file: ask which one, below
                1223 => return, // the user said no (to Windows' administrator question, for one)
                // anything else has nothing to do with the app: let Windows say what's wrong
                _ => { sei.fMask = SEE_MASK_NOASYNC; unsafe { let _ = ShellExecuteExW(&mut sei); } return; }
            }
            let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let sibling = match ext.as_str() { "galaxyvideo" | "splice" => Some("GalaxyVideo"), "galaxymotion" | "splicemotion" => Some("GalaxyMotion"), _ => None };
            if let Some(app) = sibling.filter(|a| installed(a)) {
                let _ = launch(app, &[path.as_os_str().to_string_lossy().into_owned()]);
            } else {
                open_with_on(HWND(h as _), &path);
            }
        }
    });
}

fn open_with_on(hwnd: HWND, path: &Path) {
    let file = HSTRING::from(path.as_os_str());
    let info = OPENASINFO { pcszFile: PCWSTR(file.as_ptr()), oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC, ..Default::default() };
    unsafe { let _ = SHOpenWithDialog(Some(hwnd), &info); }
}

/// Windows' "Open with" dialog.
pub fn open_with(hwnd: HWND, path: PathBuf) {
    let h = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("openwith".into()).spawn(move || {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        open_with_on(HWND(h as _), &path);
    });
}

/// Windows' Properties sheet (one item, or the combined sheet for several).
pub fn properties(hwnd: HWND, paths: &[PathBuf]) {
    unsafe {
        if paths.len() == 1 {
            let _ = SHObjectProperties(Some(hwnd), SHOP_FILEPATH, &HSTRING::from(paths[0].as_os_str()), PCWSTR::null());
        } else if let Some(arr) = item_array(paths) {
            if let Ok(d) = arr.BindToHandler::<_, windows::Win32::System::Com::IDataObject>(None, &BHID_DataObject) {
                let _ = SHMultiFileProperties(&d, 0);
            }
        }
    }
}

/// Real File Explorer (never "open" on a folder: with Cosmos Files as the default that would loop).
pub fn explorer(path: &Path, select: bool) {
    let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let mut c = std::process::Command::new(win.join("explorer.exe"));
    if select { c.arg(format!("/select,{}", path.display())); } else { c.arg(path); }
    let _ = c.spawn();
}

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_default() }

/// Sibling app: `<own exe dir>\..\<Stem>\<Stem>.exe`.
pub fn sibling(stem: &str) -> PathBuf {
    let me = exe_path();
    let root = me.parent().and_then(|d| d.parent()).map(Path::to_path_buf).unwrap_or_default();
    root.join(stem).join(format!("{stem}.exe"))
}

/// Is that sibling installed? Cached for 10 s (menus ask every frame they are open).
pub fn installed(stem: &str) -> bool {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    static CACHE: Mutex<Option<HashMap<String, (bool, Instant)>>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if let Some((v, t)) = m.get(stem) { if t.elapsed().as_secs() < 10 { return *v; } }
    let v = sibling(stem).exists();
    m.insert(stem.to_string(), (v, Instant::now()));
    v
}

/// Launch a sibling app. Err = a message for the user.
pub fn launch(stem: &str, args: &[String]) -> Result<(), String> {
    let exe = sibling(stem);
    if !exe.exists() { return Err(format!("{} isn't installed next to Cosmos Files.", nice(stem))); }
    std::process::Command::new(&exe).args(args).spawn().map(|_| ()).map_err(|e| format!("Couldn't start {}: {e}", nice(stem)))
}

/// How an app is called on screen (GalaxyVideo.exe is shown as Cosmos Studio).
pub fn nice(stem: &str) -> String {
    if stem == "GalaxyVideo" { return "Cosmos Studio".into(); }
    stem.strip_prefix("Galaxy").map(|s| format!("Cosmos {s}")).unwrap_or_else(|| stem.to_string())
}

/// Another Cosmos Files window.
pub fn new_window(path: Option<&Path>) {
    let mut c = std::process::Command::new(exe_path());
    if let Some(p) = path { c.arg(p); }
    let _ = c.spawn();
}

/// Dark Win32 menus (the native shell context menu) to match the app. Uses uxtheme's
/// SetPreferredAppMode (ordinal 135) and FlushMenuThemes (136), which Windows 10 1903+ has had
/// for years; skipped silently if missing.
pub fn dark_menus() {
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        let Ok(ux) = LoadLibraryExW(windows::core::w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(2); // ForceDark
        }
        if let Some(f) = GetProcAddress(ux, windows::core::PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}

/// Drag threshold in pixels at the given egui scale (pixels per point): a drag starts once the
/// pointer is more than SM_CXDRAG / SM_CYDRAG pixels (the system metric at this DPI, the one
/// Explorer uses) away from the press, and never less than 8 px scaled with the DPI (10 px at
/// 125 %), so a touchpad click or a shaky click is never a drag. Cached per DPI.
pub fn drag_rect_px(ppp: f32) -> (i32, i32) {
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows::Win32::UI::WindowsAndMessaging::{SM_CXDRAG, SM_CYDRAG};
    static CACHE: AtomicU64 = AtomicU64::new(0); // dpi << 32 | cx << 16 | cy
    let dpi = (ppp * 96.0).round().max(96.0) as u32;
    let c = CACHE.load(Ordering::Relaxed);
    if c >> 32 == dpi as u64 { return (((c >> 16) & 0xFFFF) as i32, (c & 0xFFFF) as i32); }
    let floor = (8.0 * dpi as f32 / 96.0).round() as i32;
    let (cx, cy) = unsafe { (GetSystemMetricsForDpi(SM_CXDRAG, dpi), GetSystemMetricsForDpi(SM_CYDRAG, dpi)) };
    let (cx, cy) = (cx.max(floor).min(0xFFFF), cy.max(floor).min(0xFFFF));
    CACHE.store((dpi as u64) << 32 | (cx as u64) << 16 | cy as u64, Ordering::Relaxed);
    (cx, cy)
}
