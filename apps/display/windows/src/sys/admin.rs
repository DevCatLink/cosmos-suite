//! One UAC prompt per admin action: Cosmos Display starts itself elevated with
//! `--admin <install|uninstall|firewall> <result pipe> <user SID>`, waits, and reads the result.
//! The elevated copy does only that one action and exits (no window, no network).

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
use crate::sys::ffi::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

#[derive(serde::Serialize, serde::Deserialize)]
struct Outcome { ok: bool, msg: String }

/// String SID of the user running this process (e.g. "S-1-5-21-…").
pub fn user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let r = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), len, &mut len);
        let _ = CloseHandle(tok);
        r.ok()?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(Some(HLOCAL(s.0 as _)));
        out
    }
}

/// Run `op` elevated (blocks until the elevated copy exits; call it off the UI thread).
///
/// The result comes back over a named pipe this process creates, not a file: an elevated
/// process writing to a path inside the user's profile could be redirected by a junction.
pub fn run(op: &str) -> Result<String, String> {
    use crate::sys::ffi::{ConnectNamedPipe, ReadFile};
    use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, CreateFileW, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES};
    use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};
    let name = format!("\\\\.\\pipe\\GalaxyDisplay-admin-{}", galaxy_display_proto::pair::gen_code());
    let hname = HSTRING::from(name.as_str());
    let server = unsafe { CreateNamedPipeW(&hname, PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 0, 64 * 1024, 0, None) };
    if server.is_invalid() { return Err("Couldn't prepare the admin step.".into()); }
    let srv = server.0 as isize;
    let reader = std::thread::spawn(move || -> Vec<u8> {
        let h = HANDLE(srv as _);
        let mut out = vec![];
        unsafe {
            let _ = ConnectNamedPipe(h, std::ptr::null_mut());
            let mut buf = [0u8; 4096];
            loop {
                let mut n = 0;
                if !ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()).as_bool() || n == 0 { break; }
                out.extend_from_slice(&buf[..n as usize]);
            }
        }
        out
    });
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let params = format!("--admin {op} {name} {}", user_sid().unwrap_or_else(|| "-".into()));
    let (verb, file, params) = (HSTRING::from("runas"), HSTRING::from(exe.as_os_str()), HSTRING::from(params));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let launched = unsafe { ShellExecuteExW(&mut info) }.as_bool();
    unsafe {
        if launched && !info.hProcess.is_invalid() {
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
            let _ = CloseHandle(info.hProcess);
        }
        // unblock the reader if the elevated copy never connected: connect to our own pipe
        if let Ok(h) = CreateFileW(&hname, FILE_GENERIC_WRITE.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) {
            let _ = CloseHandle(h);
        }
    }
    let bytes = reader.join().unwrap_or_default();
    unsafe { let _ = CloseHandle(server); }
    if !launched { return Err("The Windows admin prompt was declined, nothing was changed.".into()); }
    let o: Outcome = serde_json::from_slice(&bytes).map_err(|_| "The admin step ended without a result.".to_string())?;
    if o.ok { Ok(o.msg) } else { Err(o.msg) }
}

/// Entry point of the elevated copy. Returns the process exit code.
pub fn main(args: &[String]) -> i32 {
    let (op, result, sid) = (args.first().map(String::as_str).unwrap_or(""), args.get(1), args.get(2).map(String::as_str).unwrap_or("-"));
    let r = match op {
        "install" => crate::driver::install(sid),
        "cleanup" => crate::driver::remove_leftovers(),
        "uninstall" => crate::driver::uninstall(),
        "firewall" => crate::driver::firewall(true).map(|_| "Firewall rule added.".to_string()),
        _ => Err(format!("unknown admin action {op}")),
    };
    let ok = r.is_ok();
    let o = Outcome { ok, msg: r.unwrap_or_else(|e| e) };
    if let Some(p) = result.filter(|p| p.starts_with("\\\\.\\pipe\\GalaxyDisplay-admin-")) {
        use crate::sys::ffi::WriteFile;
        use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_GENERIC_WRITE, FILE_SHARE_NONE, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES};
        unsafe {
            if let Ok(h) = CreateFileW(&HSTRING::from(p.as_str()), FILE_GENERIC_WRITE.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) {
                let b = serde_json::to_vec(&o).unwrap_or_default();
                let mut n = 0;
                let _ = WriteFile(h, b.as_ptr(), b.len() as u32, &mut n, std::ptr::null_mut());
                let _ = CloseHandle(h);
            }
        }
    }
    if ok { 0 } else { 1 }
}
