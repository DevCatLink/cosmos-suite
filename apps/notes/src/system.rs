//! Windows integration: file dialogs, clipboard, recycle bin, and registering Cosmos Notes as a per-user
//! app for its files (HKCU only, no administrator rights).

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, w};

/// The window that dialogs belong to.
static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
pub fn set_window(h: HWND) { WINDOW.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed); }
pub fn window() -> Option<HWND> { let h = WINDOW.load(std::sync::atomic::Ordering::Relaxed); (h != 0).then_some(HWND(h as *mut _)) }

type Filters<'a> = &'a [(&'a str, &'a str)];
fn specs(filters: Filters) -> (Vec<(HSTRING, HSTRING)>, Vec<COMDLG_FILTERSPEC>) {
    let names: Vec<(HSTRING, HSTRING)> = filters.iter().map(|(n, s)| (HSTRING::from(*n), HSTRING::from(*s))).collect();
    let v = names.iter().map(|(n, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) }).collect();
    (names, v)
}
unsafe fn path_of(it: &IShellItem) -> Option<PathBuf> {
    unsafe { let p = it.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(PathBuf::from) }
}

pub fn open_files(filters: Filters, multi: bool) -> Vec<PathBuf> {
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return Vec::new() };
        let (_names, v) = specs(filters);
        let _ = d.SetFileTypes(&v);
        if multi && let Ok(o) = d.GetOptions() { let _ = d.SetOptions(o | FOS_ALLOWMULTISELECT); }
        if d.Show(window()).is_err() { return Vec::new(); }
        let Ok(items) = d.GetResults() else { return Vec::new() };
        (0..items.GetCount().unwrap_or(0)).filter_map(|i| path_of(&items.GetItemAt(i).ok()?)).collect()
    }
}

/// Ask where to save. `ext` without the dot.
pub fn save_file(name: &str, label: &str, ext: &str) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let pat = format!("*.{ext}");
        let f = [(label, pat.as_str())];
        let (_names, v) = specs(&f);
        let _ = d.SetFileTypes(&v);
        let _ = d.SetDefaultExtension(&HSTRING::from(ext));
        let _ = d.SetFileName(&HSTRING::from(format!("{name}.{ext}")));
        d.Show(window()).ok()?;
        path_of(&d.GetResult().ok()?)
    }
}

/// To the recycle bin. Where there is none, Windows asks before it deletes for good.
pub fn recycle(p: &Path) -> Result<(), String> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, windows::Win32::System::Com::CLSCTX_ALL).map_err(|e| e.message())?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING).map_err(|e| e.message())?;
        let it: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p), None).map_err(|e| e.message())?;
        op.DeleteItem(&it, None).map_err(|e| e.message())?;
        op.PerformOperations().map_err(|e| e.message())?;
        if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) || p.exists() { return Err("Windows didn't move it to the recycle bin.".into()); }
        Ok(())
    }
}

/// The user's Documents folder, wherever they moved it to.
pub fn documents() -> PathBuf {
    unsafe {
        SHGetKnownFolderPath(&FOLDERID_Documents, KNOWN_FOLDER_FLAG(0), None).ok().and_then(|p| { let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s }).map(PathBuf::from)
            .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents"))).unwrap_or_else(std::env::temp_dir)
    }
}

// ---------------------------------------------------------------------------------------------- clipboard

const OWN: PCWSTR = w!("CosmosNotes.Content");

struct Clip;
impl Clip {
    fn open() -> Option<Clip> {
        for _ in 0..10 { if unsafe { OpenClipboard(window()) }.is_ok() { return Some(Clip); } std::thread::sleep(std::time::Duration::from_millis(8)); }
        None
    }
    fn get(&self, f: u32) -> Option<Vec<u8>> {
        unsafe {
            let h = HGLOBAL(GetClipboardData(f).ok()?.0);
            let p = GlobalLock(h) as *const u8;
            if p.is_null() { return None; }
            let v = std::slice::from_raw_parts(p, GlobalSize(h)).to_vec();
            let _ = GlobalUnlock(h);
            Some(v)
        }
    }
    fn set(&self, f: u32, b: &[u8]) {
        unsafe {
            let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1)) else { return };
            let p = GlobalLock(h) as *mut u8;
            if !p.is_null() { std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()); let _ = GlobalUnlock(h); }
            // the clipboard owns the memory once this worked
            if p.is_null() || SetClipboardData(f, Some(HANDLE(h.0))).is_err() { let _ = GlobalFree(Some(h)); }
        }
    }
}
impl Drop for Clip { fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } } }

/// Plain text, the same as HTML for other programs, our own content and a picture.
pub fn copy(text: &str, html: &str, own: &[u8], png: Option<&[u8]>) {
    let Some(c) = Clip::open() else { return };
    unsafe { let _ = EmptyClipboard(); }
    if !text.is_empty() { let v: Vec<u8> = text.replace('\n', "\r\n").encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect(); c.set(13, &v); }
    if !html.is_empty() {
        let (a, b) = ("<html><body>\r\n<!--StartFragment-->", "<!--EndFragment-->\r\n</body></html>");
        let head = |s: usize, e: usize, fs: usize, fe: usize| format!("Version:0.9\r\nStartHTML:{s:010}\r\nEndHTML:{e:010}\r\nStartFragment:{fs:010}\r\nEndFragment:{fe:010}\r\n");
        let n = head(0, 0, 0, 0).len();
        let t = format!("{}{a}{html}{b}\0", head(n, n + a.len() + html.len() + b.len(), n + a.len(), n + a.len() + html.len()));
        c.set(unsafe { RegisterClipboardFormatW(w!("HTML Format")) }, t.as_bytes());
    }
    if let Some(p) = png { c.set(unsafe { RegisterClipboardFormatW(w!("PNG")) }, p); }
    if !own.is_empty() { c.set(unsafe { RegisterClipboardFormatW(OWN) }, own); }
}

pub enum Pasted { Own(Vec<u8>), Picture(Vec<u8>, &'static str), Files(Vec<PathBuf>), Text(String) }

pub fn paste(plain: bool) -> Option<Pasted> {
    let c = Clip::open()?;
    let text = || c.get(13).map(|b| { let v: Vec<u16> = b.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).take_while(|u| *u != 0).collect(); String::from_utf16_lossy(&v).replace("\r\n", "\n").replace('\r', "\n") }).filter(|t| !t.is_empty());
    if plain { return text().map(Pasted::Text); }
    unsafe {
        if let Some(b) = c.get(RegisterClipboardFormatW(OWN)) { return Some(Pasted::Own(b)); }
        if let Ok(h) = GetClipboardData(15) {
            let d = HDROP(h.0);
            let n = DragQueryFileW(d, u32::MAX, None);
            let v: Vec<PathBuf> = (0..n).map(|i| { let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1]; let k = DragQueryFileW(d, i, Some(&mut b)) as usize; PathBuf::from(String::from_utf16_lossy(&b[..k])) }).collect();
            if !v.is_empty() { return Some(Pasted::Files(v)); }
        }
    }
    // programs that copy cells or text add a picture of it: the text is what is meant
    if let Some(t) = text() { return Some(Pasted::Text(t)); }
    if let Some(b) = c.get(unsafe { RegisterClipboardFormatW(w!("PNG")) }) { return Some(Pasted::Picture(b, "png")); }
    // a bitmap without its file header
    let b = c.get(8)?;
    if b.len() < 40 { return None; }
    let u = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (head, bits, comp, used) = (u(0), u16::from_le_bytes([b[14], b[15]]), u(16), u(32));
    let table = if bits <= 8 { (if used == 0 { 1 << bits } else { used }) * 4 } else if comp == 3 && head == 40 { 12 } else { 0 };
    let mut f = b"BM".to_vec();
    f.extend((14 + b.len() as u32).to_le_bytes());
    f.extend([0; 4]);
    f.extend((14 + head + table).to_le_bytes());
    f.extend(&b);
    Some(Pasted::Picture(f, "bmp"))
}

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_else(|_| PathBuf::from("GalaxyNotes.exe")) }

pub fn open_url(url: &str) {
    unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL); }
}

pub fn reveal_in_explorer(p: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer splits its command line at commas, so the path itself is quoted (not the whole argument)
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
}

// ---------------------------------------------------------------------------------------------- default app

/// Suite naming: HKCU\Software\GalaxyStudio\Notes, ProgIDs GalaxyStudio.Notes.<ext>,
/// RegisteredApplications name "Cosmos Notes".
const APP_KEY: &str = "Software\\GalaxyStudio\\Notes";
const REG_NAME: &str = "Galaxy Notes";
/// The name people see (the registry name is from before the suite was called Cosmos).
const APP_NAME: &str = "Cosmos Notes";
/// Extensions offered as defaults, with their ProgID.
pub const ASSOC: &[(&str, &str, &str)] = &[(".cosmosnote", "GalaxyStudio.Notes.cosmosnote", "Cosmos note"), (".docx", "GalaxyStudio.Notes.docx", "Word document"), (".md", "GalaxyStudio.Notes.md", "Markdown text")];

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

/// Register as a per-user handler, then open Windows' Default apps page for Cosmos Notes
/// (Windows 11 only lets the user confirm defaults; apps can't force them).
pub fn register_default_app() -> Result<(), String> {
    let exe = exe_path();
    let exe_s = exe.display().to_string();
    let cmd = format!("\"{exe_s}\" \"%1\"");
    let caps = format!("{APP_KEY}\\Capabilities");
    reg_set(&caps, Some("ApplicationName"), Some(APP_NAME))?;
    reg_set(&caps, Some("ApplicationDescription"), Some("Documents and handwritten notes"))?;
    for (ext, progid, desc) in ASSOC {
        let base = format!("Software\\Classes\\{progid}");
        reg_set(&base, None, Some(desc))?;
        reg_set(&base, Some("FriendlyTypeName"), Some(desc))?;
        reg_set(&format!("{base}\\DefaultIcon"), None, Some(&format!("\"{exe_s}\",0")))?;
        reg_set(&format!("{base}\\shell\\open"), Some("FriendlyAppName"), Some(APP_NAME))?;
        reg_set(&format!("{base}\\shell\\open\\command"), None, Some(&cmd))?;
        reg_set(&format!("{caps}\\FileAssociations"), Some(ext), Some(progid))?;
        reg_set(&format!("Software\\Classes\\{ext}\\OpenWithProgids"), Some(progid), None)?;
    }
    reg_set("Software\\RegisteredApplications", Some(REG_NAME), Some(&caps))?;
    // "Open with" list entry for the exe itself
    let app = format!("Software\\Classes\\Applications\\{}", exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "GalaxyNotes.exe".into()));
    reg_set(&format!("{app}\\shell\\open\\command"), None, Some(&cmd))?;
    reg_set(&app, Some("FriendlyAppName"), Some(APP_NAME))?;
    for (ext, ..) in ASSOC { reg_set(&format!("{app}\\SupportedTypes"), Some(ext), Some(""))?; }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    open_url("ms-settings:defaultapps?registeredAppUser=Galaxy%20Notes");
    Ok(())
}

/// Undo `register_default_app` (only our own keys).
pub fn unregister_default_app() {
    unsafe {
        let mut keys = vec![APP_KEY.to_string(), format!("Software\\Classes\\Applications\\{}", exe_path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())];
        keys.extend(ASSOC.iter().map(|(_, p, _)| format!("Software\\Classes\\{p}")));
        for k in keys { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k)); }
        for (ext, progid, _) in ASSOC {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(format!("Software\\Classes\\{ext}\\OpenWithProgids")), None, KEY_WRITE, &mut key).is_ok() {
                let _ = RegDeleteValueW(key, &HSTRING::from(*progid));
                let _ = RegCloseKey(key);
            }
        }
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\RegisteredApplications"), None, KEY_WRITE, &mut key).is_ok() {
            let _ = RegDeleteValueW(key, &HSTRING::from(REG_NAME));
            let _ = RegCloseKey(key);
        }
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

/// Is Cosmos Notes registered (our Capabilities key exists)?
pub fn is_registered() -> bool {
    unsafe {
        let mut key = HKEY::default();
        let ok = RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(format!("{APP_KEY}\\Capabilities")), None, KEY_READ, &mut key).is_ok();
        if ok { let _ = RegCloseKey(key); }
        ok
    }
}

/// Date and time for the name of a note: "2026-12-25 01.30".
pub fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}-{:02}-{:02} {:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// "14:05" today, "Yesterday", else the date.
pub fn when(t: std::time::SystemTime) -> String {
    use windows::Win32::System::{SystemInformation::GetLocalTime, Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    let ticks = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 / 100).unwrap_or(0) + 116_444_736_000_000_000;
    let day = |s: &SYSTEMTIME| { let (y, m) = (s.wYear as i64 - (s.wMonth <= 2) as i64, (s.wMonth as i64 + 9) % 12); y * 365 + y / 4 - y / 100 + y / 400 + (m * 306 + 5) / 10 + s.wDay as i64 };
    unsafe {
        let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        if FileTimeToSystemTime(&FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 }, &mut u).is_err() || SystemTimeToTzSpecificLocalTime(None, &u, &mut l).is_err() { return String::new(); }
        let now = GetLocalTime();
        match day(&now) - day(&l) { 0 => format!("{:02}:{:02}", l.wHour, l.wMinute), 1 => "Yesterday".into(), _ => {
            const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            let m = M[(l.wMonth as usize).clamp(1, 12) - 1];
            if l.wYear == now.wYear { format!("{} {m}", l.wDay) } else { format!("{} {m} {}", l.wDay, l.wYear) }
        } }
    }
}
