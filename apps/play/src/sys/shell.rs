//! Paths, launching sibling Cosmos apps and URLs, message boxes, the log file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

pub fn open(target: &str) {
    let t = HSTRING::from(target);
    unsafe { ShellExecuteW(None, w!("open"), &t, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or_default()
}

/// `<own exe dir>\..\<stem>\<stem>.exe` (Cosmos Suite apps are installed next to each other).
pub fn sibling(stem: &str) -> PathBuf {
    let exe = exe_path();
    exe.parent().and_then(|p| p.parent()).unwrap_or(Path::new(".")).join(stem).join(format!("{stem}.exe"))
}

pub fn launch_sibling(stem: &str, args: &[&str]) -> bool {
    let p = sibling(stem);
    p.exists() && std::process::Command::new(p).args(args).spawn().is_ok()
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Play
pub fn data_dir() -> PathBuf { suite_dir().join("Play") }

/// Replace a file safely: write a temporary one, get it onto the disk, then rename. A crash or power
/// cut leaves the old or the new file, never half of one.
pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

pub fn message(text: &str, error: bool) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let t = HSTRING::from(text);
    unsafe { MessageBoxW(None, &t, w!("Cosmos Play"), if error { MB_ICONERROR } else { MB_ICONINFORMATION }); }
}

/// Session log (play.log): moonlight-common-c's messages and ours. Truncated at each stream start
/// so it stays small; the last lines are shown when a stream fails.
static LOG: Mutex<Option<std::fs::File>> = Mutex::new(None);
static TAIL: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn log_restart() {
    let _ = std::fs::create_dir_all(data_dir());
    *LOG.lock().unwrap() = std::fs::File::create(data_dir().join("play.log")).ok();
    TAIL.lock().unwrap().clear();
}

pub fn log(line: &str) {
    let line = line.trim_end();
    if line.is_empty() { return; }
    if let Some(f) = LOG.lock().unwrap().as_mut() { let _ = writeln!(f, "{line}"); }
    let mut t = TAIL.lock().unwrap();
    if t.len() >= 40 { t.remove(0); }
    t.push(line.to_string());
}

pub fn log_tail(n: usize) -> Vec<String> {
    let t = TAIL.lock().unwrap();
    t[t.len().saturating_sub(n)..].to_vec()
}

/// moonlight-common-c log lines (from csrc/glue.c).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gp_log_line(line: *const std::ffi::c_char) {
    log(&crate::stream::ffi::cstr(line));
}
