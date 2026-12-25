//! The few Windows calls the updater needs. Non-Windows builds (unit tests on the build box,
//! the Android library) get harmless stand-ins.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Spawned tools (ssh, scp, the helper) never flash a console window.
pub fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// For a helper that must outlive the app that starts it.
pub fn detached(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000 | 0x0000_0200); // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
    }
    cmd
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{CloseHandle, HLOCAL, LocalFree, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::*;
    use windows::core::{HSTRING, PWSTR};

    /// On mains power (or no battery at all).
    pub fn on_ac() -> bool {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut s = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return true; }
        s.ACLineStatus != 0 // 1 = AC, 255 = unknown (desktop)
    }

    /// Windows' connection cost says this network is metered (phone hotspot, capped plan, roaming).
    pub fn metered() -> bool {
        use windows::Win32::Networking::NetworkListManager::*;
        use windows::Win32::System::Com::*;
        unsafe {
            // may already be initialised in another mode on this thread: COM still works then
            let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let cost = (|| -> windows::core::Result<u32> {
                let m: INetworkCostManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
                let mut c = 0u32;
                m.GetCost(&mut c, std::ptr::null())?;
                Ok(c)
            })();
            if inited { CoUninitialize(); }
            match cost {
                Ok(c) if c != 0 => c & NLM_CONNECTION_COST_UNRESTRICTED.0 as u32 == 0
                    || c & (NLM_CONNECTION_COST_ROAMING.0 | NLM_CONNECTION_COST_OVERDATALIMIT.0) as u32 != 0,
                _ => false, // unknown: the connection itself will tell
            }
        }
    }

    /// EcoQoS + background priority for the calling thread: the 8cx's efficiency cores, low I/O priority.
    pub fn eco_thread() {
        unsafe {
            let st = THREAD_POWER_THROTTLING_STATE {
                Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            };
            let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as _, std::mem::size_of_val(&st) as u32);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
    }

    /// Every connected network is one Windows lists as private (or a company domain), none is public.
    pub fn private_network() -> bool {
        use windows::Win32::Networking::NetworkListManager::*;
        use windows::Win32::System::Com::*;
        unsafe {
            let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let private = (|| -> windows::core::Result<bool> {
                let m: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
                let all = m.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
                let mut any = false;
                loop {
                    let (mut one, mut n) = ([None], 0u32);
                    if all.Next(&mut one, Some(&mut n)).is_err() || n == 0 { return Ok(any); }
                    let Some(net) = &one[0] else { return Ok(any) };
                    if net.GetCategory()? == NLM_NETWORK_CATEGORY_PUBLIC { return Ok(false); }
                    any = true;
                }
            })();
            if inited { CoUninitialize(); }
            private.unwrap_or(false)
        }
    }

    pub fn sha1(data: &[u8]) -> std::io::Result<[u8; 20]> {
        use windows::Win32::Security::Cryptography::*;
        let mut out = [0u8; 20];
        let st = unsafe { BCryptHash(BCRYPT_SHA1_ALG_HANDLE, None, data, &mut out) };
        if st.is_ok() { Ok(out) } else { Err(std::io::Error::other("Windows couldn't compute the hash")) }
    }

    /// DPAPI: only the signed-in Windows user, on this PC, can read the result back.
    pub fn protect(data: &[u8]) -> std::io::Result<Vec<u8>> { dpapi(data, true) }
    pub fn unprotect(data: &[u8]) -> std::io::Result<Vec<u8>> { dpapi(data, false) }

    fn dpapi(data: &[u8], seal: bool) -> std::io::Result<Vec<u8>> {
        use windows::Win32::Security::Cryptography::*;
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            if seal { CryptProtectData(&input, windows::core::PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            else { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
                .map_err(|e| std::io::Error::other(e.message()))?;
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
            Ok(v)
        }
    }

    pub fn random(buf: &mut [u8]) -> std::io::Result<()> {
        use windows::Win32::Security::Cryptography::*;
        let st = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if st.is_ok() { Ok(()) } else { Err(std::io::Error::other("the system random generator failed")) }
    }

    /// Only the file's owner (the user) may open it: protected DACL with one "OWNER RIGHTS" full-access ACE.
    pub fn owner_only(path: &Path) -> std::io::Result<()> {
        use windows::Win32::Security::Authorization::*;
        use windows::Win32::Security::*;
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from("D:P(A;;FA;;;OW)"), SDDL_REVISION_1, &mut sd, None)
                .map_err(|e| std::io::Error::other(e.message()))?;
            let ok = SetFileSecurityW(&HSTRING::from(path.as_os_str()), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            if ok.as_bool() { Ok(()) } else { Err(std::io::Error::last_os_error()) }
        }
    }

    pub fn image_path(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut n = buf.len() as u32;
            let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n);
            let _ = CloseHandle(h);
            r.ok()?;
            Some(String::from_utf16_lossy(&buf[..n as usize]))
        }
    }

    /// Processes running this exact exe.
    /// One of the program's windows is on screen.
    pub fn has_window(exe: &Path) -> bool { window_of(exe, true) }
    /// Like `has_window`, without the small panels a background program draws over other apps.
    pub fn has_app_window(exe: &Path) -> bool { window_of(exe, false) }
    fn window_of(exe: &Path, panels: bool) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible, WS_EX_TOOLWINDOW};
        struct C { pids: Vec<u32>, panels: bool, found: bool }
        unsafe extern "system" fn f(h: windows::Win32::Foundation::HWND, l: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {
            let c = unsafe { &mut *(l.0 as *mut C) };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
            c.found |= c.pids.contains(&pid) && unsafe { IsWindowVisible(h) }.as_bool()
                && (c.panels || unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 == 0);
            true.into()
        }
        let mut c = C { pids: pids_of(exe), panels, found: false };
        if !c.pids.is_empty() { unsafe { let _ = EnumWindows(Some(f), windows::Win32::Foundation::LPARAM(&mut c as *mut _ as isize)); } }
        c.found
    }
    pub fn pids_of(exe: &Path) -> Vec<u32> {
        use windows::Win32::System::Diagnostics::ToolHelp::*;
        // Windows names a process by its real folder, also when it was started through a folder link
        let want = exe.to_string_lossy().to_lowercase();
        let real = std::fs::canonicalize(exe).map(|p| p.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase()).unwrap_or_default();
        let file = exe.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        let mut out = vec![];
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snap, &mut e).is_ok();
            while more {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                if String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase() == file
                    && e.th32ProcessID != std::process::id()
                    && image_path(e.th32ProcessID).is_some_and(|p| { let p = p.to_lowercase(); p == want || p == real }) {
                    out.push(e.th32ProcessID);
                }
                more = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    /// Wait for one process; true once it's gone (or never existed).
    pub fn wait_pid(pid: u32, timeout: Duration) -> bool {
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
            let r = WaitForSingleObject(h, timeout.as_millis().min(u32::MAX as u128 - 1) as u32);
            let _ = CloseHandle(h);
            r == WAIT_OBJECT_0
        }
    }

    /// Programs started from now on don't get this one's input and output handles: a started program
    /// inherits every inheritable handle, also when its own output goes elsewhere.
    pub fn keep_output_private() {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
        for h in [std::io::stdin().as_raw_handle(), std::io::stdout().as_raw_handle(), std::io::stderr().as_raw_handle()] {
            if !h.is_null() { unsafe { let _ = SetHandleInformation(HANDLE(h), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0)); } }
        }
    }

    /// No process with this id is running.
    pub fn gone(pid: u32) -> bool { wait_pid(pid, Duration::ZERO) }

    pub fn kill(pid: u32) {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn on_ac() -> bool { true }
    pub fn metered() -> bool { false }
    pub fn eco_thread() {}
    pub fn random(buf: &mut [u8]) -> std::io::Result<()> {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")?.read_exact(buf)
    }
    pub fn private_network() -> bool { false }
    // the access code is only stored on Windows, where DPAPI encrypts it
    fn windows_only() -> std::io::Error { std::io::Error::other("only available on Windows") }
    pub fn sha1(_data: &[u8]) -> std::io::Result<[u8; 20]> { Err(windows_only()) }
    pub fn protect(_data: &[u8]) -> std::io::Result<Vec<u8>> { Err(windows_only()) }
    pub fn unprotect(_data: &[u8]) -> std::io::Result<Vec<u8>> { Err(windows_only()) }
    pub fn owner_only(path: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }
    pub fn pids_of(_exe: &Path) -> Vec<u32> { vec![] }
    pub fn has_window(_exe: &Path) -> bool { false }
    pub fn has_app_window(_exe: &Path) -> bool { false }
    pub fn keep_output_private() {}
    pub fn wait_pid(_pid: u32, _timeout: Duration) -> bool { true }
    pub fn gone(pid: u32) -> bool { !Path::new(&format!("/proc/{pid}")).exists() }
    pub fn kill(_pid: u32) {}
}

pub use imp::*;

/// Wait until no process runs `exe` (and `pid`, if given, has exited). False after `timeout`.
pub fn wait_exit(exe: &Path, pid: Option<u32>, timeout: Duration) -> bool {
    let end = std::time::Instant::now() + timeout;
    if pid.is_some_and(|p| !wait_pid(p, timeout)) { return false; }
    loop {
        let pids = pids_of(exe);
        if pids.is_empty() { return true; }
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() { return false; }
        for p in pids { wait_pid(p, left.min(Duration::from_secs(5))); }
    }
}
