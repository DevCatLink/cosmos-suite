//! Small Windows helpers: power + idle state, EcoQoS, metered network, single instance, memory.

use std::time::Duration;

use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR};

pub use galaxy_index_client::pipe_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    /// Plugged in (or no battery).
    pub ac: bool,
    /// 0–100, None = no battery / unknown.
    pub percent: Option<u8>,
    pub saver: bool,
}

pub fn power() -> Power {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return Power { ac: true, percent: None, saver: false }; }
    Power {
        // ACLineStatus 0 = battery, 1 = AC, 255 = unknown (treated as AC). BatteryFlag 128 = no battery.
        ac: s.ACLineStatus != 0,
        percent: (s.BatteryFlag != 128 && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        saver: s.SystemStatusFlag & 1 != 0,
    }
}

/// No system battery (a desktop PC).
pub fn no_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.BatteryFlag == 128
}

/// A discrete GPU: a hardware DXGI adapter with more than 2 GB of dedicated video memory
/// (e.g. the desktop's RX 7900 GRE; graphics inside a Snapdragon have none). Checked once.
pub fn discrete_gpu() -> bool {
    static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *D.get_or_init(|| unsafe {
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return false };
        (0..16).map_while(|i| f.EnumAdapters1(i).ok()).filter_map(|a| a.GetDesc1().ok())
            .any(|d| d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 && d.DedicatedVideoMemory > 2 << 30)
    })
}

/// Processor name as Windows shows it. A measurement belongs to the processor it was made on.
pub fn cpu_name() -> &'static str { &galaxy_device_info::device().cpu }

/// A Snapdragon X or newer: its AI chip takes ONNX Runtime's QNN models (Hexagon v73). Told by the 8-bit
/// matrix instructions, which the older Snapdragons for Windows don't have; their DSP can't be used.
pub fn new_npu() -> bool { galaxy_device_info::i8mm() }

/// Time since the last keyboard, mouse, pen or touch input in this session.
pub fn idle_time() -> Duration {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut li).as_bool() { return Duration::ZERO; }
        Duration::from_millis(GetTickCount().wrapping_sub(li.dwTime) as u64)
    }
}

/// A full-screen game, film or presentation is on, or Cosmos Play streams a game.
pub fn full_screen() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetWindowRect};
    if streaming() { return true; }
    unsafe {
        if SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE) { return true; }
        // a window over the whole screen, taskbar included; not the desktop itself (Explorer's or Cosmos Shell's)
        let h = GetForegroundWindow();
        if h.is_invalid() { return false; }
        let mut c = [0u16; 64];
        let n = GetClassNameW(h, &mut c).max(0) as usize;
        let class = String::from_utf16_lossy(&c[..n]);
        if ["Progman", "WorkerW", "Windows.UI.Core.CoreWindow"].contains(&class.as_str()) || class.starts_with("GalaxyStudio.") { return false; }
        let mut r = RECT::default();
        let mut m = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() && r == m.rcMonitor
    }
}

/// Cosmos Play's note that a stream runs; one left behind by a crash doesn't count.
fn streaming() -> bool {
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let Ok(b) = std::fs::read(crate::paths::suite_dir().join("gaming.flag")) else { return false };
    let pid = serde_json::from_slice::<serde_json::Value>(&b).ok().and_then(|v| v["pid"].as_u64()).unwrap_or(0) as u32;
    if pid == 0 { return false; }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == 259;
        let _ = windows::Win32::Foundation::CloseHandle(h);
        alive
    }
}

/// Whole process in "efficiency mode": EcoQoS (Windows prefers slow cores and low clocks) and
/// below-normal priority, so indexing never competes with what the user is doing.
pub fn eco_process() {
    unsafe {
        let p = GetCurrentProcess();
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetProcessInformation(p, ProcessPowerThrottling, &state as *const _ as _, std::mem::size_of_val(&state) as u32);
        let _ = SetPriorityClass(p, BELOW_NORMAL_PRIORITY_CLASS);
        // Low memory priority: our pages are the first to be trimmed when apps need RAM.
        let mp = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_LOW };
        let _ = SetProcessInformation(p, ProcessMemoryPriority, &mp as *const _ as _, std::mem::size_of_val(&mp) as u32);
    }
}

/// Undo [`eco_process`] (the server answers the user's searches; it must not crawl).
pub fn normal_process() {
    unsafe {
        let p = GetCurrentProcess();
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: 0,
        };
        let _ = SetProcessInformation(p, ProcessPowerThrottling, &state as *const _ as _, std::mem::size_of_val(&state) as u32);
        let _ = SetPriorityClass(p, NORMAL_PRIORITY_CLASS);
    }
}

/// Is the internet connection metered (phone hotspot, mobile data, data limit)? SUITE.md metered rule.
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    p.GetConnectionCost().map(|c| {
        c.NetworkCostType().map(|t| t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown).unwrap_or(false)
            || c.Roaming().unwrap_or(false) || c.OverDataLimit().unwrap_or(false)
    }).unwrap_or(false)
}

/// A named kernel object that lives as long as the process: single-instance guard.
pub struct Instance(HANDLE);
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}
impl Drop for Instance { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

/// Ok(guard) if this is the only process holding `name` (per session, `Local\`).
pub fn single_instance(name: &str) -> Option<Instance> {
    unsafe {
        let h = CreateMutexW(None, true, &HSTRING::from(format!("Local\\{name}"))).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS { let _ = CloseHandle(h); return None; }
        Some(Instance(h))
    }
}

/// Is a `single_instance(name)` owner alive? Only opens the mutex (never creates it), so asking
/// can't make a starting worker believe another one is already running.
pub fn instance_exists(name: &str) -> bool {
    unsafe {
        match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(format!("Local\\{name}"))) {
            Ok(h) => { let _ = CloseHandle(h); true }
            Err(_) => false,
        }
    }
}

/// Auto-reset event other processes can signal ("index now").
pub struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
impl Event {
    pub fn named(name: &str) -> Option<Event> {
        unsafe { CreateEventW(None, false, false, &HSTRING::from(format!("Local\\{name}"))).ok().map(Event) }
    }
    pub fn set(&self) { unsafe { let _ = SetEvent(self.0); } }
    /// True if signalled within `d`.
    pub fn wait(&self, d: Duration) -> bool { unsafe { WaitForSingleObject(self.0, d.as_millis() as u32) == WAIT_OBJECT_0 } }
}

/// Wait until one of the events is signalled (its number) or `d` has passed (None).
pub fn wait_any(events: &[Option<&Event>], d: Duration) -> Option<usize> {
    let (n, h): (Vec<usize>, Vec<HANDLE>) = events.iter().enumerate().filter_map(|(i, e)| e.map(|e| (i, e.0))).unzip();
    if h.is_empty() { std::thread::sleep(d); return None; }
    n.get(unsafe { WaitForMultipleObjects(&h, false, d.as_millis() as u32) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize).copied()
}

pub fn event_exists(name: &str) -> bool {
    unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(format!("Local\\{name}"))).map(|h| { let _ = CloseHandle(h); }).is_ok() }
}

/// Signal an existing named event (false if nobody created it).
pub fn signal(name: &str) -> bool {
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(format!("Local\\{name}"))) {
            Ok(h) => { let _ = SetEvent(h); let _ = CloseHandle(h); true }
            Err(_) => false,
        }
    }
}

/// (working set MB, peak working set MB).
pub fn memory_mb() -> (f64, f64) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut c = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    unsafe {
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb).is_err() { return (0.0, 0.0); }
    }
    (c.WorkingSetSize as f64 / 1048576.0, c.PeakWorkingSetSize as f64 / 1048576.0)
}

/// Memory a child process has asked for, in bytes (0 = unknown).
pub fn child_memory(c: &std::process::Child) -> usize {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let mut m = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    if unsafe { GetProcessMemoryInfo(HANDLE(c.as_raw_handle()), &mut m, m.cb) }.is_ok() { m.PagefileUsage } else { 0 }
}

/// Process CPU time (kernel + user) so far.
pub fn cpu_time() -> Duration {
    let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        if GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u).is_err() { return Duration::ZERO; }
    }
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) * 100;
    Duration::from_nanos(t(k) + t(u))
}

/// For command-line modes of this windows-subsystem exe: print into the terminal that started us.
pub fn attach_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    unsafe { let _ = AttachConsole(ATTACH_PARENT_PROCESS); }
}

/// Load a DLL by full path (dependencies resolved from its own folder too).
pub fn load_library(path: &std::path::Path) -> Option<HMODULE> {
    use windows::Win32::System::LibraryLoader::*;
    unsafe {
        LoadLibraryExW(&HSTRING::from(path.as_os_str()), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS).ok()
    }
}

pub fn proc_address(m: HMODULE, name: &str) -> Option<unsafe extern "system" fn() -> isize> {
    let c = std::ffi::CString::new(name).ok()?;
    unsafe { windows::Win32::System::LibraryLoader::GetProcAddress(m, windows::core::PCSTR(c.as_ptr() as _)) }
}

/// Write a file so that readers never see half of it. Another app may have the old one open for a moment.
pub fn write_atomic(p: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = p.as_os_str().to_os_string();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, data)?;
    let mut tries = 0;
    while let Err(e) = std::fs::rename(&tmp, p) {
        tries += 1;
        if tries == 5 { let _ = std::fs::remove_file(&tmp); return Err(e); }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// (identity, length) of a file; the identity changes when the file is replaced. (0, 0) = no file.
pub fn file_id(p: &std::path::Path) -> (u64, u64) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let Ok(f) = std::fs::File::open(p) else { return (0, 0) };
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut i) }.is_err() { return (0, 0); }
    ((i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64, (i.nFileSizeHigh as u64) << 32 | i.nFileSizeLow as u64)
}

/// End our own processes of an older version that is still running after an update (the index is
/// append-only, so nothing is lost), and wait until the old worker is gone.
pub fn end_other_instances() {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            if e.th32ProcessID != std::process::id() && String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("GalaxyIndex.exe")
                && let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, e.th32ProcessID) { let _ = TerminateProcess(h, 0); let _ = CloseHandle(h); }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    for _ in 0..50 { if !instance_exists("GalaxyIndex-Worker") { return; } std::thread::sleep(Duration::from_millis(100)); }
}

/// Is this file an online-only cloud placeholder (OneDrive)? Reading it would download it.
pub fn is_cloud_placeholder(attrs: u32) -> bool {
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x40000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
}

/// Start ourselves detached with `args` (worker from the server, etc.).
pub fn spawn_self(args: &[&str]) -> std::io::Result<()> {
    galaxy_index_client::spawn_detached(&std::env::current_exe()?, args)
}

pub fn com_init() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
}

/// HKCU Run entry so the worker starts with Windows (it idles at ~0 % CPU until AC + idle).
pub fn set_autostart(on: bool) -> Result<(), String> {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Run"), None, PCWSTR::null(),
            REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).ok().map_err(|e| e.to_string())?;
        let name = HSTRING::from("GalaxyIndex");
        let r = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --worker", exe.display());
            let w: Vec<u16> = cmd.encode_utf16().chain(Some(0)).collect();
            RegSetValueExW(key, &name, None, REG_SZ, Some(std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2)))
        } else {
            match RegDeleteValueW(key, &name) { e if e == ERROR_FILE_NOT_FOUND => ERROR_SUCCESS, e => e }
        };
        let _ = RegCloseKey(key);
        r.ok().map_err(|e| e.to_string())
    }
}

/// Tell the running Cosmos apps that `Index\\settings.json` changed (SUITE.md "Settings change contract", id 4).
pub fn settings_changed() {
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, PostMessageW, RegisterWindowMessageW};
    unsafe {
        let id = RegisterWindowMessageW(windows::core::w!("GalaxyStudio.SettingsChanged"));
        if id != 0 { let _ = PostMessageW(Some(HWND_BROADCAST), id, WPARAM(4), LPARAM(0)); }
    }
}

/// Append a line to worker.log (kept small: truncated at 1 MB).
pub fn log(msg: &str) {
    use std::io::Write;
    let p = crate::paths::log_file();
    if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(false) { let _ = std::fs::remove_file(&p); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{secs} {msg}");
    }
    eprintln!("{msg}");
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
