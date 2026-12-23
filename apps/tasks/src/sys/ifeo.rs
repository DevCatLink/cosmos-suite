//! "Replace Windows Task Manager" (opt-in, off by default).
//!
//! How: the Image File Execution Options `Debugger` value for taskmgr.exe (HKLM, written by the
//! elevated helper after one UAC prompt) — the technique Process Explorer uses. Windows then starts
//! `"…\GalaxyTasks.exe" "C:\Windows\system32\taskmgr.exe" [args]` whenever anything asks for Task
//! Manager (Ctrl+Shift+Esc, Ctrl+Alt+Del → Task Manager, taskbar menu). Because taskmgr.exe
//! auto-elevates, Cosmos Tasks usually arrives elevated in that case.
//!
//! Reversible: a Debugger value that was there before (another tool's) is kept in
//! `GalaxyTasksPreviousDebugger` and put back when turned off; a value that isn't ours is never
//! touched.
//!
//! "Open Windows Task Manager" while replaced: Windows skips the IFEO debugger for processes that
//! are created *being debugged*, so Cosmos Tasks starts taskmgr.exe with DEBUG_ONLY_THIS_PROCESS
//! and detaches at once (DebugSetProcessKillOnExit(FALSE) + DebugActiveProcessStop). Nothing is
//! removed from the registry, so there is no window in which a crash could leave it switched off
//! or on. taskmgr.exe needs admin, so when Cosmos Tasks isn't elevated this runs in the elevated
//! helper (one UAC prompt).
//!
//! Never locked out:
//!  - started.json in %LOCALAPPDATA%\GalaxyStudio\Tasks counts starts that didn't reach the first
//!    frame. Started as the debugger after 2 such failures, Cosmos Tasks hands straight over to
//!    Windows Task Manager instead of trying its window again.
//!  - Cosmos Settings checks at its start: Debugger points to a GalaxyTasks.exe that no longer
//!    exists (or `fails` ≥ 3) → it removes the value (see HOW TO USE.md for the contract).
//!  - `GalaxyTasks.exe --restore-taskmgr` removes it (one UAC prompt), and the manual fallback is
//!    `reg delete "HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe" /v Debugger /f`
//!    in an admin terminal.

use serde::{Deserialize, Serialize};

use super::reg::{self, Hive, Val};
use super::shell;

pub const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
const BACKUP: &str = "GalaxyTasksPreviousDebugger";

pub fn current() -> Option<String> { reg::string(Hive::Hklm, KEY, "Debugger") }

/// Is Cosmos Tasks currently the Task Manager replacement?
pub fn active() -> bool { current().is_some_and(|d| d.to_ascii_lowercase().contains("galaxytasks.exe")) }

/// Someone else (e.g. Process Explorer) is set as the replacement.
pub fn other() -> Option<String> { current().filter(|d| !d.to_ascii_lowercase().contains("galaxytasks.exe")) }

/// Elevated helper: turn on (with our exe) or off.
pub fn set(on: bool) -> Result<(), String> {
    if on {
        if let Some(prev) = other() { reg::set(Hive::Hklm, KEY, BACKUP, &Val::Sz(prev))?; }
        reg::set(Hive::Hklm, KEY, "Debugger", &Val::Sz(format!("\"{}\"", shell::exe_path().display())))
    } else {
        if !active() { return Ok(()); }
        match reg::string(Hive::Hklm, KEY, BACKUP) {
            Some(prev) => { reg::set(Hive::Hklm, KEY, "Debugger", &Val::Sz(prev))?; reg::set(Hive::Hklm, KEY, BACKUP, &Val::None) }
            None => reg::set(Hive::Hklm, KEY, "Debugger", &Val::None),
        }
    }
}

/// Were we started by Windows in place of taskmgr.exe? (argv[1] is the taskmgr path)
pub fn launched_as_debugger(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a.to_ascii_lowercase().trim_matches('"').ends_with("taskmgr.exe"))
}

pub fn taskmgr_path() -> String {
    format!(r"{}\System32\Taskmgr.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
}

/// Start the real Windows Task Manager past the IFEO redirect. Err("elevation") when this process
/// isn't elevated (taskmgr.exe requires admin): run it through the helper then.
pub fn launch_windows_taskmgr(extra: &[String]) -> Result<(), String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::Debug::{DebugActiveProcessStop, DebugSetProcessKillOnExit};
    use windows::Win32::System::Threading::*;
    let exe = taskmgr_path();
    let mut cmd: Vec<u16> = format!("\"{exe}\" {}", extra.join(" ")).trim_end().encode_utf16().chain(Some(0)).collect();
    let app = windows::core::HSTRING::from(exe.as_str());
    let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        if let Err(e) = CreateProcessW(&app, Some(windows::core::PWSTR(cmd.as_mut_ptr())), None, None, false, DEBUG_ONLY_THIS_PROCESS, None, windows::core::PCWSTR::null(), &si, &mut pi) {
            return Err(if e.code().0 as u32 & 0xFFFF == 740 { "elevation".into() } else { e.message() });
        }
        let _ = DebugSetProcessKillOnExit(false);
        let r = DebugActiveProcessStop(pi.dwProcessId).map_err(|e| e.message());
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
        r
    }
}

// ---- start marker (lock-out protection)

#[derive(Serialize, Deserialize, Default)]
pub struct Marker {
    /// Exe that last started.
    pub exe: String,
    /// Starts since the last one that reached its first frame.
    pub fails: u32,
    /// FILETIME ticks of the last good start.
    pub ok_at: i64,
    /// Whether Cosmos Tasks was the Task Manager replacement at that time.
    pub replacing: bool,
}

fn marker_path() -> std::path::PathBuf { shell::data_dir().join("started.json") }

pub fn read_marker() -> Marker { std::fs::read(marker_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

fn write_marker(m: &Marker) {
    if let Ok(b) = serde_json::to_vec_pretty(m) { let _ = galaxy_window_state::write_atomic(&marker_path(), &b); }
}

/// Called first thing at start: counts this start as failed until `started_ok`. Returns the
/// number of earlier failed starts.
pub fn start_attempt() -> u32 {
    let mut m = read_marker();
    let before = m.fails;
    m.fails += 1;
    m.exe = shell::exe_path().display().to_string();
    write_marker(&m);
    before
}

/// First frame is on screen.
pub fn started_ok() {
    let m = Marker { exe: shell::exe_path().display().to_string(), fails: 0, ok_at: shell::now_ticks(), replacing: active() };
    write_marker(&m);
}
