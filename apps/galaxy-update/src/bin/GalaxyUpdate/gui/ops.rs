//! The Windows calls the window and the background checker need: which Cosmos apps are running,
//! closing them politely (WM_CLOSE), starting them again, the sign-in entry, the `galaxyupdate:`
//! link that notifications open, notifications themselves, and running winget.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR};

use galaxy_update::sys;

/// AppUserModelID and window class (SUITE.md: `GalaxyStudio.<App>`).
pub const AUMID: &str = "GalaxyStudio.Update";
pub const CLASS: &str = "GalaxyStudio.Update";
/// The link a notification opens: `galaxyupdate:open`.
pub const PROTOCOL: &str = "galaxyupdate";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "GalaxyStudio.Update";
/// Named objects of the background checker (per session).
pub const TRAY_MUTEX: &str = "Local\\GalaxyStudio.Update.Tray";
pub const TRAY_QUIT: &str = "Local\\GalaxyStudio.Update.TrayQuit";

pub fn exe_path() -> PathBuf { std::env::current_exe().unwrap_or_default() }
fn quoted_exe() -> String { format!("\"{}\"", exe_path().display()) }

// ---------------------------------------------------------------- processes

/// Full paths (lower case) of every running `Galaxy*.exe`: one process snapshot for all rows.
pub fn running_exes() -> HashSet<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = HashSet::new();
    let me = std::process::id();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
            if name.starts_with("galaxy") && e.th32ProcessID != me && let Some(p) = sys::image_path(e.th32ProcessID) {
                out.insert(p.to_lowercase());
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

pub fn is_running(exe: &Path) -> bool { !sys::pids_of(exe).is_empty() }

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

/// Ask every window of the app to close, like its own close button (it may still ask to save).
/// Only its visible top-level windows and its own `GalaxyStudio.*` windows get WM_CLOSE.
pub fn post_close(exe: &Path) -> usize {
    struct C { pids: Vec<u32>, sent: usize }
    unsafe extern "system" fn f(h: HWND, l: LPARAM) -> BOOL {
        let c = unsafe { &mut *(l.0 as *mut C) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
        if !c.pids.contains(&pid) { return true.into(); }
        let owned = unsafe { GetWindow(h, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
        let ours = class_of(h).starts_with("GalaxyStudio.");
        if ours || (!owned && unsafe { IsWindowVisible(h) }.as_bool()) {
            unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, Default::default(), Default::default()); }
            c.sent += 1;
        }
        true.into()
    }
    let mut c = C { pids: sys::pids_of(exe), sent: 0 };
    if c.pids.is_empty() { return 0; }
    unsafe { let _ = EnumWindows(Some(f), LPARAM(&mut c as *mut _ as isize)); }
    c.sent
}

/// Only after the user said yes ("Close by force").
pub fn kill_all(exe: &Path) { for pid in sys::pids_of(exe) { sys::kill(pid); } }

/// Start a program on its own (it outlives us), in its own folder.
pub fn spawn(exe: &Path, args: &[&str]) -> bool {
    let mut c = Command::new(exe);
    c.args(args);
    if let Some(d) = exe.parent() { c.current_dir(d); }
    sys::detached(&mut c).spawn().is_ok()
}

/// Run a program and wait for it (at most `timeout`). None = didn't start or didn't finish.
pub fn run_wait(exe: &Path, args: &[&str], timeout: Duration) -> Option<i32> {
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(d) = exe.parent() { c.current_dir(d); }
    let mut child = sys::no_window(&mut c).spawn().ok()?;
    let end = Instant::now() + timeout;
    loop {
        if let Ok(Some(s)) = child.try_wait() { return Some(s.code().unwrap_or(1)); }
        if Instant::now() >= end { return None; }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// winget's own place, %LOCALAPPDATA%\Microsoft\WindowsApps, if it's there. Looked up directly: one
/// stray quote mark in the PATH setting hides every folder behind it from Rust's search (seen on the laptop).
pub fn winget_path() -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\winget.exe");
    // not is_file(): it's an app alias, a link that can't be opened as a file
    std::fs::symlink_metadata(&p).is_ok().then_some(p)
}

/// Run winget: from its own place, else wherever PATH finds it.
pub fn run_winget(args: &[String], timeout: Duration, low_priority: bool, mut on_chunk: impl FnMut(&[u8])) -> std::io::Result<(i32, Vec<u8>)> {
    if let Some(p) = winget_path() {
        match run_capture(p.as_os_str(), args, timeout, low_priority, &mut on_chunk) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            r => return r,
        }
    }
    run_capture("winget".as_ref(), args, timeout, low_priority, on_chunk)
}

/// winget's output and exit code. `on_chunk` gets output as it arrives (for the live view).
/// Err(NotFound) = winget isn't installed.
fn run_capture(program: &std::ffi::OsStr, args: &[String], timeout: Duration, low_priority: bool, mut on_chunk: impl FnMut(&[u8])) -> std::io::Result<(i32, Vec<u8>)> {
    let mut c = Command::new(program);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW, + BELOW_NORMAL_PRIORITY_CLASS for the background list
        c.creation_flags(0x0800_0000 | if low_priority { 0x0000_4000 } else { 0 });
    }
    let mut child = c.spawn()?;
    // both pipes feed one channel; None = that pipe ended
    let (tx, rx) = std::sync::mpsc::channel::<Option<Vec<u8>>>();
    fn reader(mut r: impl Read + Send + 'static, tx: std::sync::mpsc::Sender<Option<Vec<u8>>>) {
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = r.read(&mut buf) { if n == 0 || tx.send(Some(buf[..n].to_vec())).is_err() { break; } }
            let _ = tx.send(None);
        });
    }
    if let Some(o) = child.stdout.take() { reader(o, tx.clone()); }
    if let Some(e) = child.stderr.take() { reader(e, tx.clone()); }
    drop(tx);
    let end = Instant::now() + timeout;
    let mut out = vec![];
    let mut open = 2;
    let mut take = |m: Option<Vec<u8>>, out: &mut Vec<u8>, open: &mut i32| match m {
        Some(chunk) => { on_chunk(&chunk); out.extend_from_slice(&chunk); }
        None => *open -= 1,
    };
    let code = loop {
        while let Ok(m) = rx.try_recv() { take(m, &mut out, &mut open); }
        if let Some(s) = child.try_wait()? { break s.code().unwrap_or(1); }
        if Instant::now() >= end { let _ = child.kill(); let _ = child.wait(); break -1; }
        std::thread::sleep(Duration::from_millis(150));
    };
    // the rest of the output; a program winget started may keep the pipes open, so don't wait long
    let grace = Instant::now() + Duration::from_secs(2);
    while open > 0 {
        match rx.recv_timeout(grace.saturating_duration_since(Instant::now())) { Ok(m) => take(m, &mut out, &mut open), Err(_) => break }
    }
    Ok((code, out))
}

// ---------------------------------------------------------------- shell

pub fn open_uri(uri: &str) {
    use windows::Win32::UI::Shell::ShellExecuteW;
    unsafe { ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
}

/// Show a folder in Cosmos Files when it's installed, otherwise in Explorer.
pub fn open_folder(root: &Path, dir: &Path) {
    let files = root.join("GalaxyFiles").join("GalaxyFiles.exe");
    if files.is_file() && spawn(&files, &[&dir.display().to_string()]) { return; }
    let _ = Command::new("explorer.exe").arg(dir).spawn();
}

/// Bring an already open Cosmos Update window to the front. True when there was one.
pub fn activate_existing() -> bool {
    unsafe {
        let Ok(h) = FindWindowW(&HSTRING::from(CLASS), PCWSTR::null()) else { return false };
        if h.is_invalid() { return false; }
        if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetForegroundWindow(h);
        true
    }
}

pub fn set_app_id() {
    unsafe { let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(AUMID)); }
}

// ---------------------------------------------------------------- registry (HKCU only)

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

/// "Check for updates in the background": the sign-in entry exists.
pub fn background_on() -> bool { reg_get(RUN_KEY, RUN_VALUE).is_some() }

/// Add or remove the sign-in entry (HKCU Run), and start or stop the checker right now.
pub fn set_background(on: bool) {
    if on {
        reg_set(RUN_KEY, Some(RUN_VALUE), &format!("{} --tray", quoted_exe()));
        if !tray_running() { spawn(&exe_path(), &["--tray"]); }
    } else {
        reg_delete_value(RUN_KEY, RUN_VALUE);
        stop_tray();
    }
}

/// The background checker is running (it holds its mutex).
pub fn tray_running() -> bool {
    use windows::Win32::System::Threading::*;
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(TRAY_MUTEX)) {
            Ok(h) => { let _ = CloseHandle(h); true }
            Err(_) => false,
        }
    }
}

/// Tell a running background checker to exit (it watches this event).
pub fn stop_tray() {
    use windows::Win32::System::Threading::*;
    unsafe {
        if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(TRAY_QUIT)) {
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}

/// The `galaxyupdate:` link (notification clicks) and the AppUserModelID with name + icon, so
/// Windows can show our notifications. Cheap and idempotent: done at every start.
pub fn register_runtime(data_dir: &Path) {
    let exe = quoted_exe();
    let base = format!("Software\\Classes\\{PROTOCOL}");
    reg_set(&base, None, "URL:Cosmos Update");
    reg_set(&base, Some("URL Protocol"), "");
    reg_set(&format!("{base}\\DefaultIcon"), None, &format!("{exe},0"));
    reg_set(&format!("{base}\\shell\\open\\command"), None, &format!("{exe} \"%1\""));
    let aumid = format!("Software\\Classes\\AppUserModelId\\{AUMID}");
    reg_set(&aumid, Some("DisplayName"), "Cosmos Update");
    const ICON_PNG: &[u8] = include_bytes!("../../../../assets/update.png");
    let icon = data_dir.join("icon.png");
    if std::fs::metadata(&icon).map(|m| m.len() != ICON_PNG.len() as u64).unwrap_or(true) {
        let _ = std::fs::create_dir_all(data_dir);
        let _ = std::fs::write(&icon, ICON_PNG);
    }
    reg_set(&aumid, Some("IconUri"), &icon.display().to_string());
    reg_set(&aumid, Some("IconBackgroundColor"), "FF000000");
}

// ---------------------------------------------------------------- notifications

fn xml_escape(s: &str) -> String {
    // control characters aren't allowed in XML: one of them and there would be no notification
    let s: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// One Windows notification; clicking it (or "Open") opens the Cosmos Update window.
pub fn notify(title: &str, body: &str) -> bool {
    let launch = format!("{PROTOCOL}:open");
    let xml = format!("<toast launch=\"{l}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
        <actions><action content=\"Open Cosmos Update\" activationType=\"protocol\" arguments=\"{l}\"/></actions></toast>",
        xml_escape(title), xml_escape(body), l = xml_escape(&launch));
    (|| -> windows::core::Result<()> {
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml))?;
        let t = ToastNotification::CreateToastNotification(&doc)?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&t)
    })().is_ok()
}
