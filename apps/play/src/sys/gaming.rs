//! "Game mode" while a stream runs:
//!  - %LOCALAPPDATA%\GalaxyStudio\gaming.flag tells the other Cosmos apps to pause background work
//!    (indexing, thumbnails, syncs) and hold their banners;
//!  - the process runs above normal priority with Windows' power throttling (EcoQoS) explicitly
//!    off, and the render thread is registered with MMCSS ("Games");
//!  - the display stays on;
//! everything is undone when the stream ends (and a stale flag from a crash is cleaned at start).

use windows::Win32::System::Threading::*;
use windows::core::w;

fn flag_path() -> std::path::PathBuf { crate::sys::shell::suite_dir().join("gaming.flag") }

/// Write the flag (JSON with our pid, so readers can ignore a stale one).
pub fn flag_on(host: &str, app: &str) {
    let _ = std::fs::create_dir_all(crate::sys::shell::suite_dir());
    let v = serde_json::json!({ "app": "Cosmos Play", "pid": std::process::id(), "host": host, "title": app,
        "since": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) });
    let _ = std::fs::write(flag_path(), v.to_string());
}

pub fn flag_off() { let _ = std::fs::remove_file(flag_path()); }

/// Remove a flag left behind by a Cosmos Play that crashed.
pub fn clean_stale_flag() {
    let Ok(b) = std::fs::read(flag_path()) else { return };
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
    if v.get("app").and_then(|a| a.as_str()) != Some("Cosmos Play") { return; }
    let pid = v.get("pid").and_then(|p| p.as_u64()).unwrap_or(0) as u32;
    let alive = pid != 0 && unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        .map(|h| { let mut code = 0u32; let r = unsafe { GetExitCodeProcess(h, &mut code) }.is_ok() && code == 259; unsafe { let _ = windows::Win32::Foundation::CloseHandle(h); } r })
        .unwrap_or(false);
    if !alive || pid == std::process::id() { flag_off(); }
}

/// Process priority + power throttling for streaming (true) or normal use (false).
pub fn process_boost(on: bool) {
    unsafe {
        let p = GetCurrentProcess();
        let _ = SetPriorityClass(p, if on { ABOVE_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
        // ControlMask = execution speed; StateMask 0 = never throttle (HighQoS), else let Windows decide
        let st = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
            StateMask: 0,
        };
        let _ = SetProcessInformation(p, ProcessPowerThrottling, &st as *const _ as _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
    }
}

/// MMCSS registration of the calling thread; dropping it reverts.
pub struct Mmcss(windows::Win32::Foundation::HANDLE);

impl Mmcss {
    pub fn games() -> Option<Mmcss> {
        let mut idx = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(w!("Games"), &mut idx) }.ok().map(Mmcss)
    }
    pub fn pro_audio() -> Option<Mmcss> {
        let mut idx = 0u32;
        unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut idx) }.ok().map(Mmcss)
    }
}

impl Drop for Mmcss { fn drop(&mut self) { unsafe { let _ = AvRevertMmThreadCharacteristics(self.0); } } }

/// The calling thread's priority: highest while it serves a stream, else normal.
pub fn thread_priority(highest: bool) {
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), if highest { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_NORMAL }); }
}

/// Keep the display on and the device awake during a stream: a controller doesn't count as activity
/// for Windows, so the screen would switch off in the middle of a game. Call on the UI thread.
pub fn keep_awake(on: bool) {
    use windows::Win32::System::Power::*;
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }); }
}
