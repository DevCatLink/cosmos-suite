//! Small Windows helpers shared by the modules: paths, launching (incl. Cosmos Studio siblings),
//! the clipboard, the registry and message boxes.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Desktop
pub fn data_dir() -> PathBuf { suite_dir().join("Desktop") }

/// Directory this exe (or the host exe when we run inside Cosmos Taskbar) runs from.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// A Cosmos Studio app installed next to this one (`<exe dir>\..\<App>\<App>.exe`) or in
/// Downloads\Cosmos Studio. None = not installed (its actions are hidden).
pub fn sibling_exe(stem: &str) -> Option<PathBuf> {
    let parent = exe_dir().parent().map(Path::to_path_buf);
    let downloads = std::env::var_os("USERPROFILE").map(|u| PathBuf::from(u).join("Downloads").join("Galaxy Studio"));
    [parent, downloads].into_iter().flatten().map(|d| d.join(stem).join(format!("{stem}.exe"))).find(|p| p.is_file())
}

/// ShellExecute "open" (files, folders, URLs, ms-settings: pages, exes with arguments).
pub fn open(file: &str, args: Option<&str>) -> bool {
    let f = HSTRING::from(file);
    let a = args.map(HSTRING::from);
    let dir = Path::new(file).parent().filter(|p| p.is_dir()).map(|p| HSTRING::from(p.as_os_str()));
    let r = unsafe {
        ShellExecuteW(None, w!("open"), &f, a.as_ref().map(|a| PCWSTR(a.as_ptr())).unwrap_or(PCWSTR::null()),
            dir.as_ref().map(|d| PCWSTR(d.as_ptr())).unwrap_or(PCWSTR::null()), SW_SHOWNORMAL)
    };
    r.0 as isize > 32
}

/// Start a Cosmos Studio sibling with arguments. False when it is not installed.
pub fn run_sibling(stem: &str, args: &str) -> bool {
    match sibling_exe(stem) { Some(p) => open(&p.to_string_lossy(), (!args.is_empty()).then_some(args)), None => false }
}

/// Quote one argument for a command line.
pub fn quote(s: &str) -> String { format!("\"{}\"", s.replace('"', "")) }

pub fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

pub fn from_wide(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

// ---------------------------------------------------------------- clipboard

pub fn clipboard_text() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let mut out = None;
        if let Ok(h) = GetClipboardData(13 /* CF_UNICODETEXT */) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                // (never past the block, should its text have no end mark)
                let max = GlobalSize(g) / 2;
                let mut n = 0;
                while n < max && *p.add(n) != 0 { n += 1; }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

pub fn set_clipboard_text(t: &str) {
    let w = wide(t);
    unsafe {
        if OpenClipboard(None).is_err() { return; }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(g);
                if SetClipboardData(13, Some(HANDLE(g.0))).is_err() { let _ = GlobalFree(Some(g)); }
            }
        }
        let _ = CloseClipboard();
    }
}

// ---------------------------------------------------------------- registry (HKCU only)

pub fn reg_get_dword(key: &str, name: &str) -> Option<u32> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut v = 0u32;
    let mut len = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &k, &n, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut len)) };
    r.is_ok().then_some(v)
}

pub fn reg_set_dword(key: &str, name: &str, v: u32) -> bool {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &k, &n, REG_DWORD.0, Some(&v as *const _ as _), 4).is_ok() }
}

pub fn reg_get_string(key: &str, name: &str) -> Option<String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, &k, &n, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) };
    r.is_ok().then(|| from_wide(&buf))
}

pub fn reg_set_string(key: &str, name: &str, v: &str) -> bool {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let w = wide(v);
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &k, &n, REG_SZ.0, Some(w.as_ptr() as _), (w.len() * 2) as u32).is_ok() }
}

pub fn reg_delete(key: &str, name: &str) {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &k, &n); }
}

/// Plain message box (fatal errors, `--restore`).
pub fn message(text: &str, error: bool) {
    let t = HSTRING::from(text);
    unsafe { MessageBoxW(None, &t, w!("Cosmos Desktop"), if error { MB_ICONERROR } else { MB_ICONINFORMATION }); }
}

/// Write a file atomically (temp + rename) so a crash mid-write never loses it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".galaxydesktop.tmp");
    let tmp = PathBuf::from(tmp);
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        std::io::Write::write_all(&mut f, bytes)?;
        // on the disk before it takes the old file's place: a power cut can't leave an empty one
        f.sync_all()
    });
    let r = written.and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// Read a file another app may be replacing or scanning at this moment: a few quick tries.
pub fn read_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        match std::fs::read(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 4 => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(40)); }
            r => return r,
        }
    }
}

/// Append a line to %LOCALAPPDATA%\GalaxyStudio\Desktop\desktop.log (kept under 256 KB).
pub fn log(line: &str) {
    use std::io::Write;
    let p = data_dir().join("desktop.log");
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > 256 * 1024) { let _ = std::fs::remove_file(&p); }
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {line}", now_unix());
    }
}

/// Seconds since 1970 (UTC).
pub fn now_unix() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// Milliseconds since 1970 (UTC).
pub fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

/// Tiny xorshift for picking photos (no crate needed).
pub fn rand_u64() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static S: AtomicU64 = AtomicU64::new(0);
    let mut x = S.load(Ordering::Relaxed);
    if x == 0 { x = (now_ms() as u64) ^ 0x9E37_79B9_7F4A_7C15 | 1; }
    x ^= x << 13; x ^= x >> 7; x ^= x << 17;
    S.store(x, Ordering::Relaxed);
    x
}
