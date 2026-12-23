//! Windows plumbing for the setup: HKCU registry, shortcuts with AppUserModelIDs, closing our
//! running apps, known folders and a short description of this PC. Everything is per-user.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------------------------------------------------------------- registry (HKCU only)

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

pub fn reg_string(key: &str, name: &str) -> Option<String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut len = 0u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, &k, &n, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, None, Some(&mut len)).is_err() { return None; }
        let mut buf = vec![0u16; len as usize / 2 + 1];
        if RegGetValueW(HKEY_CURRENT_USER, &k, &n, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).is_err() { return None; }
        Some(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]))
    }
}

pub fn reg_set_string(key: &str, name: &str, value: &str) {
    let v = wide(value);
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(v.as_ptr() as _), (v.len() * 2) as u32); }
}

pub fn reg_set_dword(key: &str, name: &str, value: u32) {
    unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_DWORD.0, Some(&value as *const u32 as _), 4); }
}

pub fn reg_delete_value(key: &str, name: &str) {
    unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)); }
}

pub fn reg_delete_tree(key: &str) {
    let k = HSTRING::from(key);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &k);
        // RegDeleteTreeW empties the key; remove the key itself too
        let _ = windows::Win32::System::Registry::RegDeleteKeyW(HKEY_CURRENT_USER, &k);
    }
}

fn open(key: &str) -> Option<HKEY> {
    let mut h = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_READ, &mut h).is_ok().then_some(h) }
}

/// (name, string data) of every value of a key (non-string values have empty data).
pub fn reg_values(key: &str) -> Vec<(String, String)> {
    let Some(h) = open(key) else { return vec![] };
    let mut out = vec![];
    for i in 0.. {
        let mut name = [0u16; 512];
        let mut nlen = name.len() as u32;
        let mut data = vec![0u8; 8192];
        let mut dlen = data.len() as u32;
        let mut ty = 0u32;
        let r = unsafe { RegEnumValueW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut nlen, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut dlen)) };
        if r == ERROR_MORE_DATA { continue; } // longer than anything of ours
        if r.is_err() { break; } // the end (or the key was deleted meanwhile)
        let n = String::from_utf16_lossy(&name[..nlen as usize]);
        let d = if ty == REG_SZ.0 || ty == REG_EXPAND_SZ.0 {
            let w: Vec<u16> = data[..dlen as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            String::from_utf16_lossy(&w)
        } else { String::new() };
        out.push((n, d));
    }
    unsafe { let _ = RegCloseKey(h); }
    out
}

pub fn reg_subkeys(key: &str) -> Vec<String> {
    let Some(h) = open(key) else { return vec![] };
    let mut out = vec![];
    for i in 0.. {
        let mut name = [0u16; 512];
        let mut nlen = name.len() as u32;
        let r = unsafe { RegEnumKeyExW(h, i, Some(PWSTR(name.as_mut_ptr())), &mut nlen, None, None, None, None) };
        if r.is_err() { break; }
        out.push(String::from_utf16_lossy(&name[..nlen as usize]));
    }
    unsafe { let _ = RegCloseKey(h); }
    out
}

pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const WINLOGON_KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\GalaxyStudio";
pub const SETUP_KEY: &str = r"Software\GalaxyStudio\Setup";

// ---------------------------------------------------------------- folders

pub fn env_dir(var: &str) -> PathBuf { PathBuf::from(std::env::var_os(var).unwrap_or_default()) }

/// The desktop folder (OneDrive may have moved it).
pub fn desktop_dir() -> PathBuf {
    unsafe {
        match SHGetKnownFolderPath(&FOLDERID_Desktop, KNOWN_FOLDER_FLAG(0), None) {
            Ok(p) => { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); PathBuf::from(s) }
            Err(_) => env_dir("USERPROFILE").join("Desktop"),
        }
    }
}

pub fn start_menu_dir() -> PathBuf { env_dir("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs\Cosmos Suite") }
/// Where the shortcuts were before the suite was called Cosmos, newest first.
pub fn old_start_menu_dirs() -> [PathBuf; 2] { ["Galaxy Suite", "Galaxy Studio"].map(|n| start_menu_dir().with_file_name(n)) } // COSMOS-KEEP

/// Case-insensitive "is `p` inside `root`".
pub fn inside(p: &str, root: &Path) -> bool {
    let r = root.display().to_string().trim_end_matches('\\').to_lowercase();
    let p = p.trim_matches('"').trim_start_matches(r"\\?\").to_lowercase();
    !r.is_empty() && (p == r || p.starts_with(&format!("{r}\\")) || p.contains(&format!("{r}\\")))
}

// ---------------------------------------------------------------- shortcuts

/// PKEY_AppUserModel_ID
const PKEY_AUMID: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

/// Write `lnk` → `exe` (working folder and icon = the exe), with the app's AppUserModelID so the
/// taskbar groups its windows with the pinned shortcut (the same as Cosmos Update's startmenu.rs).
pub fn shortcut(lnk: &Path, exe: &Path, description: &str, aumid: Option<&str>, hotkey: u16) -> Result<(), String> {
    unsafe {
        let r = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe.as_os_str()))?;
            if let Some(d) = exe.parent() { link.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?; }
            link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
            link.SetDescription(&HSTRING::from(description))?;
            if let Some(id) = aumid {
                let store: IPropertyStore = link.cast()?;
                store.SetValue(&PKEY_AUMID, &PROPVARIANT::from(id))?;
                store.Commit()?;
            }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk.as_os_str()), true)?;
            // Windows only starts listening for a key that is added to a shortcut already in its place
            if hotkey != 0 {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                let file = link.cast::<IPersistFile>()?;
                file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READWRITE)?;
                link.SetHotkey(hotkey)?;
                file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
            }
            Ok(())
        })();
        r.map_err(|e| format!("{}: {}", lnk.display(), e.message()))?;
        let h = HSTRING::from(lnk.as_os_str());
        SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, Some(h.as_ptr() as _), None);
        Ok(())
    }
}

/// The keyboard shortcut stored in a .lnk (0 = none, or it isn't one).
pub fn shortcut_hotkey(lnk: &Path) -> u16 {
    unsafe {
        (|| -> windows::core::Result<u16> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)?;
            link.GetHotkey()
        })().unwrap_or(0)
    }
}

/// Where a shortcut points (empty if it isn't one).
pub fn shortcut_target(lnk: &Path) -> String {
    unsafe {
        let r = (|| -> windows::core::Result<String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ)?;
            let mut t = [0u16; 520];
            link.GetPath(&mut t, std::ptr::null_mut(), 0)?;
            Ok(String::from_utf16_lossy(&t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())]))
        })();
        r.unwrap_or_default()
    }
}

pub fn remove_file_notify(p: &Path) {
    if std::fs::remove_file(p).is_ok() {
        let h = HSTRING::from(p.as_os_str());
        unsafe { SHChangeNotify(SHCNE_DELETE, SHCNF_PATHW, Some(h.as_ptr() as _), None); }
    }
}

pub fn assoc_changed() { unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); } }

// ---------------------------------------------------------------- processes

fn image_path(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::*;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok().map(|_| String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// Our processes: everything running from below `root` (except this setup).
pub fn processes_in(root: &Path) -> Vec<(u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let me = std::process::id();
    let mut out = vec![];
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            if e.th32ProcessID != me && let Some(p) = image_path(e.th32ProcessID) && inside(&p, root) { out.push((e.th32ProcessID, p)); }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// The processes in `root` with a window the user is working in: visible, with a title, not a tool
/// window, and still answering.
pub fn apps_with_windows(root: &Path) -> Vec<(u32, String)> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
        unsafe {
            let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if !tool && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 && !IsHungAppWindow(h).as_bool() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                (*(l.0 as *mut Vec<u32>)).push(pid);
            }
        }
        true.into()
    }
    let mut pids: Vec<u32> = vec![];
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut pids as *mut _ as isize)); }
    processes_in(root).into_iter().filter(|(pid, _)| pids.contains(pid)).collect()
}

/// Ask a program to close: WM_CLOSE to its windows, as the X does.
pub fn ask_to_close(pid: u32) {
    unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(close_windows_of), LPARAM(pid as isize)); }
}

unsafe extern "system" fn close_windows_of(h: HWND, l: LPARAM) -> windows::core::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == l.0 as u32 { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    true.into()
}

/// Ask every app running from `root` to close (WM_CLOSE to its windows), wait up to `grace`,
/// then end what's left. Returns the names that had to be ended.
pub fn close_apps(root: &Path, grace: Duration) -> Vec<String> {
    use windows::Win32::System::Threading::*;
    for (pid, _) in processes_in(root) { ask_to_close(pid); }
    let t = Instant::now();
    while t.elapsed() < grace && !processes_in(root).is_empty() { std::thread::sleep(Duration::from_millis(200)); }
    let mut ended = vec![];
    for (pid, path) in processes_in(root) {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                // (code 1: for 0, Windows would start its shell again at once, and that may be ours)
                if TerminateProcess(h, 1).is_ok() { let _ = WaitForSingleObject(h, 3000); ended.push(Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or(path.clone())); }
                let _ = CloseHandle(h);
            }
        }
    }
    ended
}

unsafe extern "system" fn close_dialogs_of(h: HWND, l: LPARAM) -> windows::core::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut class = [0u16; 16];
        let n = GetClassNameW(h, &mut class) as usize;
        if pid == l.0 as u32 && String::from_utf16_lossy(&class[..n]) == "#32770" { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    true.into()
}

/// Is Explorer this session's shell? (Its taskbar exists; Cosmos Shell has a window of the same class.)
pub fn explorer_is_shell() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut h: Option<HWND> = None;
    while let Ok(w) = unsafe { FindWindowExW(None, h, &HSTRING::from("Shell_TrayWnd"), None) } {
        if w.is_invalid() { break; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(w, Some(&mut pid)); }
        if image_path(pid).is_some_and(|p| p.to_lowercase().ends_with(r"\explorer.exe")) { return true; }
        h = Some(w);
    }
    false
}

fn wait_for(limit: Duration, f: impl Fn() -> bool) -> bool {
    let t = Instant::now();
    while !f() { if t.elapsed() > limit { return false; } std::thread::sleep(Duration::from_millis(100)); }
    true
}

/// Make Explorer the shell of this session if it isn't. Cosmos Shell runs next to Windows'
/// ShellAppRuntime.exe, which holds the shell window: while it does, explorer.exe would only open a
/// folder. Call this after Cosmos Taskbar has closed.
pub fn start_explorer_shell() -> bool {
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
    if wait_for(Duration::from_secs(3), explorer_is_shell) { return true; }
    let mut pid = 0u32;
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)); }
    if pid != 0 && image_path(pid).is_some_and(|p| p.to_lowercase().ends_with(r"\shellappruntime.exe")) {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) { let _ = TerminateProcess(h, 1); let _ = CloseHandle(h); }
        }
        wait_for(Duration::from_secs(3), || unsafe { GetShellWindow() }.is_invalid());
    }
    launch(&env_dir("SystemRoot").join("explorer.exe"), &[]);
    wait_for(Duration::from_secs(10), explorer_is_shell)
}

/// Run a program without a console window and wait for it (at most `timeout`). Its message boxes
/// (`--restore` says "back to normal" in one) are closed: the setup shows its own progress.
pub fn run_wait(exe: &Path, args: &[&str], timeout: Duration) -> bool {
    let Ok(mut c) = std::process::Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).spawn() else { return false };
    let t = Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) if t.elapsed() < timeout => {
                unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(close_dialogs_of), LPARAM(c.id() as isize)); }
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => return false,
        }
    }
}

/// Runs a program that reads one line from its standard input. Gives its exit code, or None if it
/// didn't start or didn't finish in time (then it's ended). For secrets: arguments can be seen by
/// other programs, standard input can't.
pub fn run_with_input(exe: &Path, args: &[&str], input: &str, timeout: Duration) -> Option<i32> {
    use std::io::Write;
    use std::process::Stdio;
    let mut c = std::process::Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
    // (dropping stdin closes it, so a program that reads to the end gets its end)
    if let Some(mut i) = c.stdin.take() { let _ = i.write_all(input.as_bytes()).and_then(|_| i.write_all(b"\r\n")); }
    let t = Instant::now();
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return s.code(),
            Ok(None) if t.elapsed() < timeout => std::thread::sleep(Duration::from_millis(50)),
            _ => { let _ = c.kill(); let _ = c.wait(); return None; }
        }
    }
}

pub fn launch(exe: &Path, args: &[&str]) {
    let mut c = std::process::Command::new(exe);
    c.args(args);
    if let Some(d) = exe.parent() { c.current_dir(d); }
    let _ = c.spawn();
}

// ---------------------------------------------------------------- this PC

/// Is this a PC with an ARM processor? Windows runs this x64 setup there too, but only emulated.
pub fn is_arm_pc() -> bool {
    use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_ARM64};
    use windows::Win32::System::Threading::{GetCurrentProcess, IsWow64Process2};
    #[cfg(feature = "selftest")]
    if std::env::var_os("GALAXY_SETUP_FAKE_ARM").is_some() { return true; }
    let (mut process, mut native) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)).is_ok() && native == IMAGE_FILE_MACHINE_ARM64 }
}

pub struct ThisPc { pub cpu: String, pub gpu: String, pub ram_gb: u64, pub screens: Vec<String>, pub threads: usize }

pub fn this_pc() -> ThisPc {
    let cpu = {
        let k = HSTRING::from(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let n = HSTRING::from("ProcessorNameString");
        let mut buf = [0u16; 256];
        let mut len = (buf.len() * 2) as u32;
        let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &k, &n, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).is_ok() };
        if ok { String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]).trim().to_string() } else { String::new() }
    };
    let gpu = unsafe {
        use windows::Win32::Graphics::Dxgi::*;
        let mut best = String::new();
        if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut vram = 0usize;
            for i in 0.. {
                let Ok(a) = f.EnumAdapters1(i) else { break };
                let Ok(d) = a.GetDesc1() else { continue };
                // skip the software adapter (Microsoft Basic Render Driver)
                if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 { continue; }
                if d.DedicatedVideoMemory >= vram {
                    vram = d.DedicatedVideoMemory;
                    best = String::from_utf16_lossy(&d.Description[..d.Description.iter().position(|&c| c == 0).unwrap_or(0)]);
                    if vram >= 1 << 30 { best = format!("{best} · {} GB", (vram + (1 << 29)) >> 30); }
                }
            }
        }
        best
    };
    let ram_gb = unsafe {
        use windows::Win32::System::SystemInformation::*;
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut m).is_ok() { (m.ullTotalPhys + (1 << 29)) >> 30 } else { 0 }
    };
    let mut screens: Vec<String> = vec![];
    unsafe extern "system" fn each(hm: windows::Win32::Graphics::Gdi::HMONITOR, _: windows::Win32::Graphics::Gdi::HDC, _: *mut RECT, l: LPARAM) -> windows::core::BOOL {
        use windows::Win32::Graphics::Gdi::*;
        let v = unsafe { &mut *(l.0 as *mut Vec<String>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hm, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() {
            let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
            let hz = if unsafe { EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm) }.as_bool() { format!(" @ {} Hz", dm.dmDisplayFrequency) } else { String::new() };
            let r = mi.monitorInfo.rcMonitor;
            let (w, h) = if dm.dmPelsWidth > 0 { (dm.dmPelsWidth as i32, dm.dmPelsHeight as i32) } else { (r.right - r.left, r.bottom - r.top) };
            let main = if mi.monitorInfo.dwFlags & 1 != 0 { " (main)" } else { "" };
            v.push(format!("{w}×{h}{hz}{main}"));
        }
        true.into()
    }
    unsafe { let _ = windows::Win32::Graphics::Gdi::EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut screens as *mut _ as isize)); }
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    ThisPc { cpu, gpu, ram_gb, screens, threads }
}

// ---------------------------------------------------------------- misc

/// "Choose folder" dialog (IFileOpenDialog in folder mode).
pub fn pick_folder(start: &Path) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = d.SetTitle(&HSTRING::from("Install Cosmos Suite in"));
        let existing = start.ancestors().find(|p| p.is_dir());
        if let Some(e) = existing && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(e.as_os_str()), None) { let _ = d.SetFolder(&item); }
        d.Show(None).ok()?;
        let r = d.GetResult().ok()?;
        let p = r.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Free bytes for this user on the drive that holds `p` (which may not exist yet).
pub fn free_bytes(p: &Path) -> Option<u64> {
    let dir = p.ancestors().find(|d| d.is_dir())?;
    let mut free = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&HSTRING::from(dir.as_os_str()), Some(&mut free), None, None).ok()?; }
    Some(free)
}

/// Today as YYYYMMDD (InstallDate in the uninstall entry).
pub fn today() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay)
}

pub fn message(text: &str, error: bool) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Cosmos Suite Setup"), if error { MB_OK | MB_ICONERROR } else { MB_OK | MB_ICONINFORMATION }); }
}

/// Only one setup at a time (a second one would fight over the same files). Waits up to `patience`
/// for one that is just closing.
pub fn single_instance(patience: Duration) -> bool {
    wait_for(patience, || unsafe {
        let Ok(h) = windows::Win32::System::Threading::CreateMutexW(None, false, &HSTRING::from("GalaxyStudio.Setup")) else { return true };
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        // (kept open for as long as this setup runs)
        if taken { let _ = CloseHandle(h); }
        !taken
    })
}
