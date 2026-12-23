//! Data behind the Cosmos Start menu: pinned apps, the Start-menu shortcut files (for "Open file
//! location"), the Recommended list (search history + Windows' recent files), the account name,
//! and the Win+X-style menu's commands. Everything slow runs on a worker; the UI only reads.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{BOOL, PWSTR};

/// A pinned app in the Start menu's grid.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StartPin { pub name: String, /// AUMID / Apps-folder parsing name, or an exe path
    pub id: String }

/// A recently used file for "Recommended".
#[derive(Clone, Debug)]
pub struct RecentFile { pub name: String, pub path: String, pub at_ms: i64 }

#[derive(Default)]
pub struct Shared {
    /// Start-menu shortcut name (lower case) → .lnk path.
    pub links: std::collections::HashMap<String, PathBuf>,
    pub recent_files: Vec<RecentFile>,
    /// "Ann …" (display name of the Windows account), else the user name.
    pub account: String,
    pub loaded: bool,
}

pub struct StartData { pub shared: Arc<Mutex<Shared>> }

fn programs_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("ProgramData") { v.push(PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")); }
    if let Some(a) = std::env::var_os("APPDATA") { v.push(PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs")); }
    v
}

fn walk_links(dir: &Path, depth: u32, out: &mut std::collections::HashMap<String, PathBuf>) {
    if depth > 4 { return; }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() { walk_links(&p, depth + 1, out); continue; }
        if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            && let Some(stem) = p.file_stem() { out.entry(stem.to_string_lossy().to_lowercase()).or_insert(p.clone()); }
    }
}

/// Windows' recent files (%APPDATA%\Microsoft\Windows\Recent\*.lnk), newest first, files only.
fn recent_files(n: usize) -> Vec<RecentFile> {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent")) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().filter_map(|e| {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { return None; }
        Some((e.metadata().ok()?.modified().ok()?, p))
    }).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    for (t, lnk) in v.into_iter().take(40) {
        if out.len() >= n { break; }
        let Some(target) = crate::config::lnk_target(&lnk) else { continue };
        let tp = Path::new(&target);
        if !tp.is_file() { continue; } // folders and gone files aren't recommended
        let at_ms = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        out.push(RecentFile { name: tp.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(target.clone()), path: target, at_ms });
    }
    out
}

#[link(name = "secur32")]
unsafe extern "system" {
    fn GetUserNameExW(format: u32, name: PWSTR, size: *mut u32) -> BOOL;
}

/// The account's display name ("Ann …"), else the user name.
fn account_name() -> String {
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    // NameDisplay = 3 (works for Microsoft and domain accounts; local ones may have none)
    if unsafe { GetUserNameExW(3, PWSTR(buf.as_mut_ptr()), &mut n) }.as_bool() && n > 0 {
        let s = String::from_utf16_lossy(&buf[..n as usize]);
        if !s.trim().is_empty() { return s; }
    }
    std::env::var("USERNAME").unwrap_or_else(|_| "You".into())
}

impl StartData {
    pub fn new() -> Self { StartData { shared: Arc::new(Mutex::new(Shared::default())) } }

    /// (Re)load in the background; `notify` gets `msg` when done.
    pub fn refresh(&self, notify: HWND, msg: u32) {
        let sh = self.shared.clone();
        let target = notify.0 as isize;
        std::thread::Builder::new().name("start-data".into()).spawn(move || {
            crate::power::eco_thread();
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
            let mut links = std::collections::HashMap::new();
            for d in programs_dirs() { walk_links(&d, 0, &mut links); }
            let recent = recent_files(6);
            let account = account_name();
            { let mut s = sh.lock().unwrap(); s.links = links; s.recent_files = recent; s.account = account; s.loaded = true; }
            unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); }
        }).ok();
    }
}

/// The default pinned grid: Cosmos apps first, then Windows' everyday apps that exist.
pub fn default_pins(apps: &[crate::launcher::AppEntry]) -> Vec<StartPin> {
    let mut v: Vec<StartPin> = Vec::new();
    let mut add = |name: &str| {
        if v.len() >= 18 || v.iter().any(|p| p.name.eq_ignore_ascii_case(name)) { return; }
        if let Some(a) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(name)) { v.push(StartPin { name: a.name.clone(), id: a.id.clone() }); }
    };
    for n in ["Cosmos Files", "Cosmos Gallery", "Cosmos Photo", "Cosmos Studio", "Cosmos Mail", "Cosmos AI", "Cosmos Settings", "Cosmos Share",
        "Microsoft Edge", "File Explorer", "Settings", "Microsoft Store", "Calculator", "Notepad", "Snipping Tool", "Clock", "Camera", "Terminal",
        "Einstellungen", "Rechner", "Editor", "Explorer", "Uhr", "Kamera"] { add(n); }
    v
}

// ------------------------------------------------------------------ Win+X menu commands

/// What the Start button's right-click menu runs (each a normal Windows call, nothing forced).
pub fn winx(cmd: &str) {
    use crate::shell::{open_path, run};
    let sib = |stem: &str| crate::config::sibling_exe(stem).map(|p| p.to_string_lossy().to_string());
    match cmd {
        "apps" => open_path("ms-settings:appsfeatures"),
        "power" => open_path("ms-settings:powersleep"),
        "events" => open_path("eventvwr.msc"),
        "system" => open_path("ms-settings:about"),
        "devices" => open_path("devmgmt.msc"),
        "network" => open_path("ms-settings:network"),
        "disks" => open_path("diskmgmt.msc"),
        "computer" => open_path("compmgmt.msc"),
        "terminal" => { if !crate::shell::launch(Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), None) { run("powershell.exe", ""); } }
        // elevation through the normal UAC prompt ("runas" verb), never anything forced
        "terminal-admin" => crate::shell::run_as_admin(if crate::shell::exe_on_path("wt.exe") { "wt.exe" } else { "powershell.exe" }),
        "taskmgr" => match sib("GalaxyTasks") { Some(e) => run(&e, ""), None => crate::shell::task_manager() },
        "settings" => match sib("GalaxySettings") { Some(e) => run(&e, ""), None => open_path("ms-settings:") },
        "files" => match sib("GalaxyFiles") { Some(e) => run(&e, ""), None => crate::shell::run_explorer() },
        "run" => { crate::shell::win_key(Some('R')); }
        "desktop" => crate::shell::show_desktop(),
        // Cosmos Lock's own lock screen when it's installed; Windows' lock otherwise. Win+L is
        // never touched: it always locks the Windows way.
        "lock" => match sib("GalaxyLock") { Some(e) => run(&e, "--lock-now"), None => unsafe { let _ = crate::ffi::LockWorkStation(); } },
        _ => {}
    }
}
