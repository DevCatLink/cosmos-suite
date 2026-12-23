#![windows_subsystem = "windows"]
//! Cosmos Shell's guard: the program Winlogon starts while Cosmos Shell is on (HKCU value "Shell").
//!
//! It starts `GalaxyTaskbar.exe --shell` from its own folder and waits. If that program is missing,
//! can't start or is gone without leaving a shell behind, the guard starts Windows' Explorer, so a
//! sign-in never ends on an empty screen. It is a program of its own because the taskbar's watchdog
//! is GalaxyTaskbar.exe itself and disappears together with it.
//!
//! It changes no setting and never puts a missing file back.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PWSTR, w};

const APP_HOST: &str = "shellappruntime.exe";
/// No taskbar window for this long: the session has no shell any more.
const EMPTY: Duration = Duration::from_secs(8);

/// The sign-out has begun: start nothing.
static ENDING: AtomicBool = AtomicBool::new(false);

fn main() {
    std::thread::spawn(watch_session_end);
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let taskbar = dir.join("GalaxyTaskbar.exe");
    let why = match Command::new(&taskbar).arg("--shell").spawn().and_then(|mut c| c.wait()) {
        // it has handed over to Explorer, or something ended it: see what is left
        Ok(s) => {
            log(&format!("Cosmos Taskbar's watchdog ended ({s})"));
            if wait_until_empty() == Left::Explorer { std::process::exit(1); }
            None
        }
        Err(e) => {
            log(&format!("Cosmos Taskbar couldn't start: {e}"));
            Some(if taskbar.is_file() { "Windows couldn't start it" } else { "the file is missing" })
        }
    };
    start_explorer();
    if let Some(why) = why {
        let text = format!("Cosmos Taskbar didn't start: {why}. Windows' own desktop is running instead.\n\nA security program may have removed it. Install Cosmos Taskbar again to get Cosmos Shell back.");
        unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Cosmos Shell"), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND); }
    }
    // code 1: Winlogon doesn't start its shell again
    std::process::exit(1);
}

#[derive(PartialEq)]
enum Left { Explorer, Nothing }

/// Wait while a shell of ours is still there. Ends when Explorer is the shell or when there is none.
fn wait_until_empty() -> Left {
    let mut since = Instant::now();
    loop {
        match tray() {
            Tray::Explorer => return Left::Explorer,
            Tray::Other => since = Instant::now(),
            Tray::None if ENDING.load(Ordering::SeqCst) => since = Instant::now(),
            Tray::None => if since.elapsed() >= EMPTY { return Left::Nothing; },
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn start_explorer() {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("explorer.exe");
    for _ in 0..2 {
        if ENDING.load(Ordering::SeqCst) || matches!(tray(), Tray::Explorer) { return; }
        stop_host();
        let r = Command::new(&exe).spawn();
        log(&match &r { Ok(_) => "no shell left: Explorer started".into(), Err(e) => format!("Explorer couldn't start: {e}") });
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(15) {
            if matches!(tray(), Tray::Explorer) { return; }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    log("Explorer started, but shows no taskbar");
}

enum Tray { Explorer, Other, None }

/// Whose taskbar window is there? Explorer's counts first.
fn tray() -> Tray {
    let mut found = Tray::None;
    let mut h = HWND::default();
    // (a window that disappears in between ends the search; the next look finds the rest)
    while let Ok(next) = unsafe { FindWindowExW(None, Some(h), w!("Shell_TrayWnd"), None) } {
        if next.is_invalid() { break; }
        h = next;
        if owner(h).as_deref() == Some("explorer.exe") { return Tray::Explorer; }
        found = Tray::Other;
    }
    found
}

fn owner(h: HWND) -> Option<String> {
    let mut pid = 0u32;
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
    }
    String::from_utf16_lossy(&buf[..n as usize]).to_lowercase().rsplit('\\').next().map(str::to_string)
}

/// Windows' host for Store apps holds the shell window; Explorer only becomes the shell without it.
fn stop_host() {
    let session = |pid: u32| { let mut s = 0; unsafe { ProcessIdToSessionId(pid, &mut s) }.is_ok().then_some(s) };
    let mine = session(std::process::id());
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(APP_HOST) && session(e.th32ProcessID) == mine
                && let Ok(p) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, e.th32ProcessID) {
                let _ = TerminateProcess(p, 1);
                WaitForSingleObject(p, 3000);
                let _ = CloseHandle(p);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
}

fn watch_session_end() {
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match m {
            WM_QUERYENDSESSION => { ENDING.store(true, Ordering::SeqCst); LRESULT(1) }
            // wParam 0: another app cancelled the sign-out
            WM_ENDSESSION => { ENDING.store(w.0 != 0, Ordering::SeqCst); LRESULT(0) }
            _ => unsafe { DefWindowProcW(h, m, w, l) },
        }
    }
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("GalaxyStudio.Shell.Guard"), ..Default::default() };
        RegisterClassW(&wc);
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GalaxyStudio.Shell.Guard"), w!(""), WS_OVERLAPPED, 0, 0, 0, 0, None, None, None, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() { DispatchMessageW(&msg); }
    }
}

/// %LOCALAPPDATA%\GalaxyStudio\Taskbar\shell-guard.log, started anew above 64 KB. Seconds since 1970, UTC.
fn log(text: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
    let dir = PathBuf::from(base).join(r"GalaxyStudio\Taskbar");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("shell-guard.log");
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 64 * 1024);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(path) { let _ = writeln!(f, "{now} {text}"); }
}
