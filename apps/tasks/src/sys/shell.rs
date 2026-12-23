//! Paths, launching (sibling Cosmos apps, URLs, folders), and formatting helpers.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

/// COM for the life of a worker thread, single-threaded as the shell functions want it.
pub struct Com(bool);
impl Com { pub fn new() -> Self { Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok()) } }
impl Drop for Com { fn drop(&mut self) { if self.0 { unsafe { CoUninitialize() } } } }

/// Open a URL, file or folder with its default handler.
pub fn open(target: &str) {
    let t = HSTRING::from(target);
    unsafe { ShellExecuteW(None, w!("open"), &t, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

/// Start an exe with arguments (not elevated, not waited for).
pub fn launch(exe: &Path, args: &[&str]) -> Result<(), String> {
    std::process::Command::new(exe).args(args).spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or_default()
}

/// `<own exe dir>\..\<stem>\<stem>.exe` (Cosmos Suite apps are installed next to each other).
pub fn sibling(stem: &str) -> PathBuf {
    let exe = exe_path();
    exe.parent().and_then(|p| p.parent()).unwrap_or(Path::new(".")).join(stem).join(format!("{stem}.exe"))
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Tasks
pub fn data_dir() -> PathBuf { suite_dir().join("Tasks") }

/// Split a typed command into program and arguments: a quoted program, a path that exists as typed
/// (spaces allowed), else everything up to the first space.
pub fn split_command(cmd: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let c = cmd.trim();
    if let Some(r) = c.strip_prefix('"') {
        let (p, a) = r.split_once('"').unwrap_or((r, ""));
        return (p.to_string(), a.trim().to_string());
    }
    if exists(c) { return (c.to_string(), String::new()); }
    let (p, a) = c.split_once(' ').unwrap_or((c, ""));
    (p.to_string(), a.trim().to_string())
}

/// Start what was typed into "Run new task" (blocking while Windows asks for admin).
pub fn run_task(cmd: &str, admin: bool, owner: isize) -> Result<(), String> {
    let full = super::startup::expand(cmd.trim());
    let (file, args) = split_command(&full, |p| Path::new(p).exists());
    if file.is_empty() { return Err("Type the name of a program, folder, document or website.".into()); }
    let (f, a) = (HSTRING::from(file.as_str()), HSTRING::from(args));
    let home = HSTRING::from(std::env::var("USERPROFILE").unwrap_or_default());
    let r = unsafe { ShellExecuteW(Some(windows::Win32::Foundation::HWND(owner as _)), if admin { w!("runas") } else { w!("open") }, &f, &a, &home, SW_SHOWNORMAL) };
    match r.0 as isize {
        n if n > 32 => Ok(()),
        2 | 3 => Err(format!("Windows can't find \"{file}\". Check the name and try again.")),
        5 => Err("Cancelled, or Windows refused access.".into()),
        n => Err(format!("Windows couldn't start \"{file}\" (error {n}).")),
    }
}

/// Tell the other Cosmos apps that suite.json changed (SUITE.md "Settings change contract", id 3 = suite-wide).
pub fn announce_suite_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};
    unsafe {
        let m = RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged"));
        if m != 0 { let _ = PostMessageW(Some(HWND_BROADCAST), m, WPARAM(3), LPARAM(0)); }
    }
}

/// Show a file in Cosmos Files (selected), or in Explorer when Cosmos Files isn't installed.
pub fn reveal(file: &str) {
    use std::os::windows::process::CommandExt;
    let gf = sibling("GalaxyFiles");
    if gf.exists() && launch(&gf, &["--select", file]).is_ok() { return; }
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{file}\"")).spawn();
}

/// Web search in the default browser (same idea as Task Manager's "Search online").
pub fn search_online(q: &str) {
    let enc: String = q.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        b' ' => "+".into(),
        _ => format!("%{b:02X}"),
    }).collect();
    open(&format!("https://www.bing.com/search?q={enc}"));
}

/// Windows' own file Properties sheet.
pub fn file_properties(owner: isize, file: &str) {
    use windows::Win32::UI::Shell::{SHOP_FILEPATH, SHObjectProperties};
    let f = HSTRING::from(file);
    unsafe { let _ = SHObjectProperties(Some(windows::Win32::Foundation::HWND(owner as _)), SHOP_FILEPATH, &f, PCWSTR::null()); }
}

pub fn bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < 4 { v /= 1024.0; i += 1; }
    if i == 0 { format!("{n} B") } else if v >= 100.0 { format!("{v:.0} {}", U[i]) } else { format!("{v:.1} {}", U[i]) }
}

/// "12.3 MB/s", "0 MB/s" style rate.
pub fn rate(bps: f32) -> String {
    if bps < 1.0 { "0 MB/s".into() } else if bps < 1024.0 * 1024.0 / 10.0 { format!("{:.0} KB/s", bps / 1024.0) } else { format!("{:.1} MB/s", bps / 1048576.0) }
}

/// Network rate in bits like Windows shows it ("1.2 Mbps").
pub fn bits(bps: f32) -> String {
    let b = bps * 8.0;
    if b < 1000.0 { format!("{b:.0} bps") } else if b < 1e6 { format!("{:.0} Kbps", b / 1e3) } else { format!("{:.1} Mbps", b / 1e6) }
}

pub fn duration(secs: u64) -> String {
    let (d, h, m) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if d > 0 { format!("{d} d {h} h") } else if h > 0 { format!("{h} h {m} min") } else if m > 0 { format!("{m} min") } else { format!("{secs} s") }
}

/// FILETIME-style 100 ns ticks since 1601 → local "2026-12-21 04:10".
pub fn local_time(ticks: i64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() { return String::new(); }
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc).is_err() { loc = utc; }
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}", loc.wYear, loc.wMonth, loc.wDay, loc.wHour, loc.wMinute)
}

/// Now as FILETIME ticks.
pub fn now_ticks() -> i64 {
    let ft = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (ft.dwHighDateTime as i64) << 32 | ft.dwLowDateTime as i64
}

/// Is this process running with admin rights (elevated token)?
pub fn elevated() -> bool {
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut tok = windows::Win32::Foundation::HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() { return false; }
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, Some(&mut e as *mut _ as _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        ok && e.TokenIsElevated != 0
    }
}

/// Simple message box (used by the command-line switches that have no window).
pub fn message(text: &str, error: bool) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let t = HSTRING::from(text);
    unsafe { MessageBoxW(None, &t, w!("Cosmos Tasks"), if error { MB_ICONERROR } else { MB_ICONINFORMATION }); }
}

#[cfg(test)]
mod tests {
    use super::split_command;
    #[test]
    fn commands() {
        let no = |_: &str| false;
        let t = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(split_command(" notepad ", no), t("notepad", ""));
        assert_eq!(split_command("ping -t ::1", no), t("ping", "-t ::1"));
        assert_eq!(split_command(r#""C:\a b\c.exe" /x "y z""#, no), t(r"C:\a b\c.exe", r#"/x "y z""#));
        assert_eq!(split_command(r"C:\a b\c.exe", |_| true), t(r"C:\a b\c.exe", ""));
    }
}
