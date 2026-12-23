//! EXPERIMENTAL, off by default: "Cosmos Shell replaces Explorer".
//!
//! Turning it on writes the per-user shell value
//!   HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon\Shell = "<guard>" --shell
//! where <guard> is GalaxyShellGuard.exe next to our exe. It starts ours and, when that is missing
//! (removed by a security program, say), Explorer. Without the guard the value names our own exe.
//! (HKCU only, the previous state saved in %LOCALAPPDATA%\GalaxyStudio\Taskbar\undo.json) and puts
//! "Restore Windows shell.lnk" on the desktop and in the Start menu. It takes effect at the next
//! sign-in. Undo: Settings → "Restore Explorer as shell", the bar menu, `--restore-explorer`, or
//! that shortcut; all of them delete the value again.
//!
//! At sign-in the guard (or Winlogon) starts `GalaxyTaskbar.exe --shell`. That process is only a watchdog: it
//! starts Windows' host for Store apps (ShellAppRuntime.exe) and the real shell (`--shell-child`) and, if the shell crashes twice within 2 minutes,
//! starts explorer.exe instead. The shell child, when no Explorer shell is running, registers
//! as the shell (shell + taskman window, tray host `Shell_TrayWnd`, TaskbarCreated broadcast),
//! sets the work area itself and handles the Win hotkeys and app commands Explorer would.
//! The tray host re-implements the technique used by ManagedShell / Cairo Desktop (Apache-2.0),
//! credited here as the reference; no code was copied.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

static ACTIVE: AtomicBool = AtomicBool::new(false);

/// True when this process is the Windows shell.
pub fn active() -> bool { ACTIVE.load(Ordering::Relaxed) }

const WINLOGON: PCWSTR = w!(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon");

fn undo_path() -> PathBuf { crate::config::suite_dir().join("Taskbar").join("undo.json") }

#[derive(serde::Serialize, serde::Deserialize)]
struct Undo {
    shell_existed: bool, shell_value: String,
    /// The desktop's background colour ("r g b") before we made it black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    background: Option<String>,
}

const COLORS: PCWSTR = w!(r"Control Panel\Colors");
const BLACK: &str = "0 0 0";

fn read_background() -> Option<String> {
    let mut buf = [0u16; 32];
    let mut n = (buf.len() * 2) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, COLORS, w!("Background"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

fn write_background(v: &str) -> bool {
    let w: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, COLORS, w!("Background"), REG_SZ.0, Some(w.as_ptr() as _), (w.len() * 2) as u32) }.is_ok()
}

/// "r g b" as a COLORREF.
fn colorref(v: &str) -> Option<COLORREF> {
    let c: Vec<u32> = v.split_whitespace().filter_map(|n| n.parse::<u8>().ok()).map(u32::from).collect();
    (c.len() == 3).then(|| COLORREF(c[0] | c[1] << 8 | c[2] << 16))
}

fn set_background_now(c: COLORREF) {
    use windows::Win32::Graphics::Gdi::{COLOR_DESKTOP, SetSysColors};
    unsafe { let _ = SetSysColors(1, &COLOR_DESKTOP.0, &c); }
}

/// Windows paints its background colour from the sign-in until a shell covers it. With a picture as
/// wallpaper that colour is never seen otherwise, so it's black while Cosmos Shell is on (HKCU only;
/// the old colour is in undo.json and `disable` puts it back). A plain-colour desktop keeps its own.
fn dark_background() {
    if !crate::shelldesk::has_picture() { return; }
    let Some(now) = read_background().filter(|c| c != BLACK && colorref(c).is_some()) else { return };
    let Some(mut u) = std::fs::read(undo_path()).ok().and_then(|b| serde_json::from_slice::<Undo>(&b).ok()) else { return };
    u.background = Some(now.clone());
    if std::fs::write(undo_path(), serde_json::to_vec_pretty(&u).unwrap()).is_err() { return; }
    if write_background(BLACK) { crate::modules::log(&format!("shell: Windows' background colour before the shell: {now} -> black (put back with Explorer)")); }
}

fn read_shell() -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]))
}

fn write_shell(v: &str) -> bool {
    let w: Vec<u16> = v.encode_utf16().chain(Some(0)).collect();
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell"), REG_SZ.0, Some(w.as_ptr() as _), (w.len() * 2) as u32) }.is_ok()
}

fn exe() -> String { std::env::current_exe().map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_string()).unwrap_or_default() }

/// Is the experimental mode switched on for the next sign-in?
pub fn enabled() -> bool { read_shell().is_some_and(|s| s.contains("--shell")) }

const GUARD: &str = "GalaxyShellGuard.exe";

/// What Winlogon has to start: the guard if it's there, else ourselves.
fn shell_value() -> String {
    let me = exe();
    let guard = std::path::Path::new(&me).with_file_name(GUARD);
    if guard.is_file() { format!("\"{}\" --shell", guard.display()) } else { format!("\"{me}\" --shell") }
}

/// Is `now` one of our two forms, for the same folder, but not the one it should be?
fn needs_repair(now: &str, want: &str) -> bool {
    fn dir(v: &str) -> Option<String> {
        let exe = v.strip_prefix('"')?.strip_suffix("\" --shell")?.to_lowercase();
        let (dir, name) = exe.rsplit_once('\\')?;
        (name == "galaxytaskbar.exe" || name == "galaxyshellguard.exe").then(|| dir.to_string())
    }
    !now.eq_ignore_ascii_case(want) && dir(now).is_some() && dir(now) == dir(want)
}

/// While Cosmos Shell is on, keep its value pointing at a file that exists: at the guard once it is
/// installed, at us again if the guard is gone. Never switches the shell on or off.
pub fn check_shell_value() {
    let Some(now) = read_shell() else { return };
    let want = shell_value();
    if needs_repair(&now, &want) && write_shell(&want) {
        crate::modules::log(if want.contains(GUARD) { "shell: the guard starts Cosmos Shell from the next sign-in" } else { "shell: the guard is missing; Windows starts Cosmos Shell directly from the next sign-in" });
    }
}

pub fn enable() -> Result<(), String> {
    if !undo_path().exists() {
        let prev = read_shell();
        let u = Undo { shell_existed: prev.is_some(), shell_value: prev.unwrap_or_default(), background: None };
        let _ = std::fs::create_dir_all(undo_path().parent().unwrap());
        std::fs::write(undo_path(), serde_json::to_vec_pretty(&u).unwrap()).map_err(|e| format!("couldn't save undo.json: {e}"))?;
    }
    if !write_shell(&shell_value()) { return Err("couldn't write the per-user shell value".into()); }
    dark_background();
    for dir in shortcut_dirs() { let _ = make_restore_shortcut(&dir); }
    Ok(())
}

/// Put Explorer back as the shell for the next sign-in (deletes our HKCU value).
pub fn disable() {
    let undo: Option<Undo> = std::fs::read(undo_path()).ok().and_then(|b| serde_json::from_slice(&b).ok());
    // (only while it's still our black: the user may have picked another one since)
    if let Some(old) = undo.as_ref().and_then(|u| u.background.as_deref()) && read_background().as_deref() == Some(BLACK) && let Some(c) = colorref(old) {
        write_background(old);
        set_background_now(c);
    }
    match undo {
        Some(u) if u.shell_existed && !u.shell_value.contains("--shell") => { write_shell(&u.shell_value); }
        _ => unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, WINLOGON, w!("Shell")); },
    }
    let _ = std::fs::remove_file(undo_path());
    for dir in shortcut_dirs() { let _ = std::fs::remove_file(dir.join("Restore Windows shell.lnk")); }
}

fn shortcut_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(u) = std::env::var_os("USERPROFILE") { v.push(PathBuf::from(u).join("Desktop")); }
    if let Some(a) = std::env::var_os("APPDATA") { v.push(PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs")); }
    v
}

fn make_restore_shortcut(dir: &std::path::Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::Interface;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe()))?;
        link.SetArguments(w!("--restore-explorer"))?;
        link.SetDescription(w!("Make Explorer the Windows shell again (Cosmos Taskbar)"))?;
        let pf: IPersistFile = link.cast()?;
        pf.Save(&HSTRING::from(dir.join("Restore Windows shell.lnk").as_os_str()), true)
    }
}

/// Say the result of a command-line switch: on the console it was started from, else in a box.
fn cli_result(text: &str, error: bool) {
    crate::modules::log(&format!("shell: {text}"));
    if unsafe { crate::ffi::AttachConsole(u32::MAX) }.as_bool() {
        use std::io::Write;
        let mut o = std::io::stdout();
        let _ = writeln!(o, "\n{text}");
        let _ = o.flush();
    } else {
        crate::safety::message(text, error);
    }
}

/// `--restore-explorer`: undo the shell value and bring Explorer back right away.
pub fn restore_explorer_cli() {
    disable();
    if !explorer_is_shell() {
        // a running Cosmos Shell hands over itself when it quits
        crate::quit_running();
        if !wait_for(10, explorer_is_shell) { hand_back_to_explorer(); }
    }
    cli_result("Explorer is the Windows shell again (from the next sign-in; started now if it wasn't running). Cosmos Taskbar keeps working as a normal taskbar.", false);
}

/// `--enable-shell`: Cosmos Shell replaces Explorer from the next sign-in (HKCU only, undo.json,
/// "Restore Windows shell" shortcuts on the desktop and in Start).
pub fn enable_shell_cli() {
    match enable() {
        Ok(()) => cli_result(&format!("Cosmos Shell will replace Explorer from your next sign-in.\nShell value: HKCU\\Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon\\Shell = {}\nUndo: GalaxyTaskbar.exe --restore-explorer, or the \"Restore Windows shell\" shortcut on the desktop.", shell_value()), false),
        Err(e) => cli_result(&format!("Couldn't switch the shell: {e}"), true),
    }
}

// ---------------------------------------------------------------- watchdog

/// The sign-out has begun: start nothing any more.
static ENDING: AtomicBool = AtomicBool::new(false);

/// Winlogon starts us with `--shell`: watch the real shell and fall back to Explorer.
/// Whatever happens, the session must end up with a shell: ours or Explorer.
pub fn run_watchdog() -> ! {
    // sign-out / shutdown: don't restart anything
    std::thread::spawn(watch_session_end);
    // Winlogon may start its shell again after we handed over to Explorer: nothing to do then
    // (code 1: Windows takes that as "ended on purpose")
    if explorer_is_shell() {
        crate::modules::log("shell: Explorer is the shell already; the watchdog stops");
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::process::exit(1);
    }
    let started = std::time::Instant::now();
    crate::shelldesk::cover_sign_in(started);
    // this sign-in: a colour change without a trace; the next one: from its start
    if crate::shelldesk::has_picture() { set_background_now(COLORREF(0)); }
    dark_background();
    start_host();
    crate::modules::log(&format!("shell: starting the taskbar after {} ms", started.elapsed().as_millis()));
    let mut crashes: Vec<std::time::Instant> = Vec::new();
    loop {
        let code = std::process::Command::new(exe()).arg("--shell-child").spawn().and_then(|mut c| c.wait());
        if ENDING.load(Ordering::SeqCst) { std::process::exit(0); }
        match code {
            Ok(s) if s.success() => { crate::modules::log("shell: Cosmos Shell was quit"); break; }
            Ok(s) => {
                crashes.retain(|t| t.elapsed().as_secs() < 120);
                crashes.push(std::time::Instant::now());
                crate::modules::log(&format!("shell: Cosmos Shell stopped unexpectedly ({s}), {} of 2 within 2 minutes", crashes.len()));
                // failsafe: two crashes within 2 minutes → Explorer, and stop
                if crashes.len() >= 2 { break; }
            }
            Err(e) => { crate::modules::log(&format!("shell: Cosmos Shell couldn't start: {e}")); break; }
        }
    }
    // on a normal quit our shell has started Explorer itself: give that a moment
    if !wait_for(8, explorer_is_shell) && !ENDING.load(Ordering::SeqCst) { hand_back_to_explorer(); }
    std::process::exit(1);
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
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("GalaxyStudio.Taskbar.Watchdog"), ..Default::default() };
        RegisterClassW(&wc);
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("GalaxyStudio.Taskbar.Watchdog"), w!(""), WS_OVERLAPPED, 0, 0, 0, 0, None, None, None, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() { DispatchMessageW(&msg); }
    }
}

/// Ask every 100 ms, up to `secs` seconds.
fn wait_for(secs: u64, f: impl Fn() -> bool) -> bool {
    let t = std::time::Instant::now();
    loop {
        if f() { return true; }
        if t.elapsed().as_secs() >= secs { return false; }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

// ---------------------------------------------------------------- Windows' app host

/// Store apps (Settings, Calculator, the touch keyboard…) need the part of Explorer that manages
/// their windows; without it they stay on their splash screen. Windows 11 has that part on its own
/// for kiosk shells: ShellAppRuntime.exe. It then owns the shell window. Windows 10 lacks it.
const APP_HOST: &str = "shellappruntime.exe";

fn owner(h: HWND) -> Option<String> {
    if h.is_invalid() { return None; }
    Some(crate::shell::window_exe(h).to_lowercase().rsplit('\\').next().unwrap_or_default().to_string())
}

/// Is Explorer this session's shell? (A folder window alone doesn't count.)
pub fn explorer_is_shell() -> bool {
    if crate::trayhost::explorer_tray().and_then(owner).is_some_and(|e| e == "explorer.exe") { return true; }
    // an owner we can't name is not ours to replace
    owner(unsafe { GetShellWindow() }).is_some_and(|e| e != APP_HOST && e != own_name())
}

fn own_name() -> String { exe().to_lowercase().rsplit('\\').next().unwrap_or_default().to_string() }

/// Windows' app host runs in place of Explorer's.
pub fn host_is_shell() -> bool { owner(unsafe { GetShellWindow() }).is_some_and(|e| e == APP_HOST) }

fn start_host() {
    if host_is_shell() { return; }
    let p = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\ShellAppRuntime.exe");
    if !p.is_file() { crate::modules::log("shell: this Windows has no ShellAppRuntime; Store apps may not open"); return; }
    let started = std::process::Command::new(&p).spawn();
    // before our shell: it has to find the shell window free
    let up = started.is_ok() && wait_for(6, host_is_shell);
    crate::modules::log(&format!("shell: Windows' app host for Store apps {}", match (&started, up) { (Err(e), _) => format!("couldn't start: {e}"), (_, true) => "runs".into(), _ => "started, but didn't take the shell window".into() }));
}

/// Pids of the programs of this session with one of these (lowercase) names.
pub fn pids_of(names: &[&str]) -> Vec<u32> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let session = |pid: u32| { let mut s = u32::MAX; unsafe { ProcessIdToSessionId(pid, &mut s) }.is_ok().then_some(s) };
    let mine = session(std::process::id());
    let mut v = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            if names.contains(&n.as_str()) && session(e.th32ProcessID) == mine { v.push(e.th32ProcessID); }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    v
}

/// End the app host, so that Explorer finds the shell window free and becomes the shell.
fn stop_host() {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    for pid in pids_of(&[APP_HOST]) {
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) { let _ = TerminateProcess(p, 1); let _ = CloseHandle(p); }
        }
    }
    wait_for(3, || unsafe { GetShellWindow() }.is_invalid());
}

// ---------------------------------------------------------------- becoming the shell

fn user32(name: &[u8]) -> Option<unsafe extern "system" fn(HWND) -> windows::core::BOOL> {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    unsafe {
        let m = GetModuleHandleW(w!("user32.dll")).ok()?;
        GetProcAddress(m, windows::core::PCSTR(name.as_ptr())).map(|f| std::mem::transmute(f))
    }
}

/// `--shell-child`: become the shell if no Explorer shell runs. Returns true if we did.
pub fn try_become_shell(shell_window: HWND, taskman: HWND) -> bool {
    if explorer_is_shell() { return false; }
    unsafe {
        // (Windows' app host keeps the shell window when it runs)
        if GetShellWindow().is_invalid() && let Some(f) = user32(b"SetShellWindow\0") { let _ = f(shell_window); }
        if let Some(f) = user32(b"SetTaskmanWindow\0") { let _ = f(taskman); }
        // minimized windows disappear into the taskbar instead of becoming small bars at the
        // bottom left; Windows also sends its shell messages only with this (for this session)
        let mut m = MINIMIZEDMETRICS { cbSize: std::mem::size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, m.cbSize, Some(&mut m as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        m.iArrange = MINIMIZEDMETRICS_ARRANGE(m.iArrange.0 | ARW_HIDE);
        if SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, m.cbSize, Some(&mut m as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_err() { crate::modules::log("shell: minimized windows can't be hidden"); }
    }
    ACTIVE.store(true, Ordering::SeqCst);
    crate::modules::log(&format!("shell: Cosmos Shell is the shell ({} Windows' app host)", if host_is_shell() { "with" } else { "without" }));
    true
}

/// Some programs wait at sign-in until the taskbar is *visible*: Samsung's background program (its
/// performance modes, SamsungSystemSupportEngine) asks every second and does nothing until then. So
/// our stand-in is visible to them, but not to the eye: fully transparent, clicks go through, and
/// outside all screens, where it can't get in the way of a full-screen app either.
pub fn show_tray_host(h: HWND) {
    unsafe {
        SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) | (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 as isize);
        if let Err(e) = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA) { return crate::modules::log(&format!("shell: tray host stays hidden ({e})")); }
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN) - 200, GetSystemMetrics(SM_YVIRTUALSCREEN) - 200);
        let _ = SetWindowPos(h, None, x, y, 10, 10, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// Apps look for the first "Shell_TrayWnd": keep ours ahead of any other.
pub fn keep_tray_first(h: HWND) {
    unsafe {
        if FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default() != h {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

/// Tell every app the taskbar (re)appeared, so they add their tray icons to us.
pub fn broadcast_taskbar_created() {
    unsafe {
        let m = RegisterWindowMessageW(w!("TaskbarCreated"));
        let _ = SendNotifyMessageW(HWND_BROADCAST, m, WPARAM(0), LPARAM(0));
    }
}

/// Reserve the bar's strip ourselves (no Explorer AppBar server in shell mode).
pub fn set_work_area(r: RECT) {
    unsafe { let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&r as *const _ as _), SPIF_SENDCHANGE); }
}

/// Leaving the shell: start Explorer so the session keeps a shell (called after our shell
/// windows are gone, so Explorer takes over as the shell rather than opening a folder).
pub fn hand_back_to_explorer() {
    stop_host();
    crate::modules::log("shell: starting Explorer as the shell");
    let _ = std::process::Command::new("explorer.exe").spawn();
}

// ---------------------------------------------------------------- touch keyboard

#[allow(non_snake_case)]
mod tip {
    use windows::Win32::Foundation::HWND;
    /// TabTip's undocumented-but-stable touch keyboard toggle interface.
    #[windows_core::interface("37c994e7-432b-4834-a2f7-dce1f13b834b")]
    pub unsafe trait ITipInvocation: windows_core::IUnknown {
        fn Toggle(&self, hwnd: HWND) -> windows_core::HRESULT;
    }
    pub fn toggle(t: &ITipInvocation, hwnd: HWND) -> windows_core::HRESULT { unsafe { t.Toggle(hwnd) } }
}
use tip::ITipInvocation;

/// Show/hide the touch keyboard through TabTip's ITipInvocation (what Explorer's keyboard button
/// does). Starts TabTip.exe first if its COM server isn't running yet.
pub fn toggle_touch_keyboard() {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
    const CLSID_UIHOSTNOLAUNCH: windows_core::GUID = windows_core::GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
    std::thread::spawn(|| unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let try_toggle = || -> bool {
            match CoCreateInstance::<_, ITipInvocation>(&CLSID_UIHOSTNOLAUNCH, None, CLSCTX_LOCAL_SERVER) {
                Ok(t) => tip::toggle(&t, GetDesktopWindow()).is_ok(),
                Err(_) => false,
            }
        };
        if try_toggle() { return; }
        let tabtip = std::env::var("CommonProgramFiles").unwrap_or_else(|_| r"C:\Program Files\Common Files".into()) + r"\microsoft shared\ink\TabTip.exe";
        let _ = std::process::Command::new(tabtip).spawn();
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if try_toggle() { return; }
        }
    });
}

// ---------------------------------------------------------------- media keys

/// Media keys in shell mode: forward to the current media session (Spotify, Edge, …) through
/// GlobalSystemMediaTransportControlsSessionManager, as Explorer would. Off the UI thread.
pub fn media_command(cmd: u32) {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Mgr;
    std::thread::spawn(move || {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let Ok(s) = Mgr::RequestAsync().and_then(|op| op.join()).and_then(|m| m.GetCurrentSession()) else { return };
        let op = match cmd {
            11 => s.TrySkipNextAsync(),
            12 => s.TrySkipPreviousAsync(),
            13 => s.TryStopAsync(),
            46 => s.TryPlayAsync(),
            47 => s.TryPauseAsync(),
            _ => s.TryTogglePlayPauseAsync(), // 14 play/pause
        };
        let _ = op.and_then(|o| o.join());
    });
}

/// Run dialog (Win+R) from shell32 (ordinal 61, RunFileDlg).
pub fn run_dialog(owner: HWND) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let Ok(m) = LoadLibraryW(w!("shell32.dll")) else { return };
        if let Some(f) = GetProcAddress(m, windows::core::PCSTR(61 as _)) {
            let f: unsafe extern "system" fn(HWND, HICON, PCWSTR, PCWSTR, PCWSTR, u32) = std::mem::transmute(f);
            f(owner, HICON::default(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), 0);
        }
    }
}

#[cfg(test)]
mod guard_tests {
    use super::needs_repair;
    #[test]
    fn only_our_own_value_in_our_own_folder_is_repaired() {
        let (bar, guard) = (r#""C:\Galaxy Suite\GalaxyTaskbar\GalaxyTaskbar.exe" --shell"#, r#""C:\Galaxy Suite\GalaxyTaskbar\GalaxyShellGuard.exe" --shell"#);
        assert!(needs_repair(bar, guard));
        assert!(needs_repair(guard, bar));
        assert!(!needs_repair(guard, guard));
        assert!(!needs_repair(&bar.to_lowercase(), bar));
        assert!(!needs_repair("explorer.exe", guard));
        assert!(!needs_repair(r#""D:\Test\GalaxyTaskbar.exe" --shell"#, guard));
        assert!(!needs_repair(r#""C:\Galaxy Suite\GalaxyTaskbar\Other.exe" --shell"#, guard));
    }
}
