//! The private, per-user named pipe between the controls (Cosmos Taskbar or GalaxyRecord.exe) and
//! the recording engine process: `\\.\pipe\GalaxyRecord-<user SID>-<pid>-<n>`, current user only
//! (DACL from SDDL), local only, one client. Newline-delimited JSON both ways.
//!
//! Overlapped I/O, so one thread can block in a read while another writes (synchronous pipe
//! handles serialise those and would deadlock). The kernel32/advapi32 functions are declared here
//! instead of enabling the windows crate's FileSystem/Security modules (build memory, see shell.rs).

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, WaitForMultipleObjects};
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

#[repr(C)]
struct OVERLAPPED { internal: usize, internal_high: usize, offset: u32, offset_high: u32, event: HANDLE }

#[repr(C)]
struct SECURITY_ATTRIBUTES { len: u32, descriptor: *mut c_void, inherit: BOOL }

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(name: PCWSTR, open: u32, mode: u32, max: u32, out: u32, inb: u32, timeout: u32, sa: *const SECURITY_ATTRIBUTES) -> HANDLE;
    fn ConnectNamedPipe(h: HANDLE, ov: *mut OVERLAPPED) -> BOOL;
    fn CreateFileW(name: PCWSTR, access: u32, share: u32, sa: *const c_void, disp: u32, flags: u32, template: HANDLE) -> HANDLE;
    fn ReadFile(h: HANDLE, buf: *mut u8, n: u32, read: *mut u32, ov: *mut OVERLAPPED) -> BOOL;
    fn WriteFile(h: HANDLE, buf: *const u8, n: u32, written: *mut u32, ov: *mut OVERLAPPED) -> BOOL;
    fn GetOverlappedResult(h: HANDLE, ov: *mut OVERLAPPED, n: *mut u32, wait: BOOL) -> BOOL;
    fn CancelIoEx(h: HANDLE, ov: *mut OVERLAPPED) -> BOOL;
    fn LocalFree(p: *mut c_void) -> *mut c_void;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: HANDLE, access: u32, token: *mut HANDLE) -> BOOL;
    fn GetTokenInformation(token: HANDLE, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> BOOL;
    fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut PWSTR) -> BOOL;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl: PCWSTR, rev: u32, sd: *mut *mut c_void, len: *mut u32) -> BOOL;
}

const PIPE_ACCESS_DUPLEX: u32 = 3;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
const PIPE_REJECT_REMOTE_CLIENTS: u32 = 8;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const OPEN_EXISTING: u32 = 3;
const ERROR_IO_PENDING: u32 = 997;
const ERROR_PIPE_CONNECTED: u32 = 535;
const TOKEN_QUERY: u32 = 8;
const TOKEN_USER_CLASS: u32 = 1;

/// The current user's SID as a string ("S-1-5-21-…").
pub fn user_sid() -> Option<String> {
    unsafe {
        let mut tok = HANDLE::default();
        if !OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).as_bool() { return None; }
        let mut len = 0u32;
        let _ = GetTokenInformation(tok, TOKEN_USER_CLASS, std::ptr::null_mut(), 0, &mut len);
        let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(tok, TOKEN_USER_CLASS, buf.as_mut_ptr() as _, len, &mut len).as_bool();
        let _ = CloseHandle(tok);
        if !ok { return None; }
        // TOKEN_USER starts with SID_AND_ATTRIBUTES, whose first field is the SID pointer
        let sid = *(buf.as_ptr() as *const *mut c_void);
        let mut s = PWSTR::null();
        if !ConvertSidToStringSidW(sid, &mut s).as_bool() { return None; }
        let out = s.to_string().ok();
        LocalFree(s.0 as _);
        out
    }
}

pub struct Pipe {
    h: isize,
    /// Bytes read past the last newline.
    rest: Mutex<Vec<u8>>,
    write: Mutex<()>,
}

// The handle is used with overlapped I/O from two threads (one reader, writers serialised).
unsafe impl Send for Pipe {}
unsafe impl Sync for Pipe {}

impl Drop for Pipe {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(self.handle()); } }
}

/// Wait for an overlapped operation; `also`: another handle that ends the wait (e.g. the engine
/// process exiting before it connected). Returns the byte count, or None.
unsafe fn complete(h: HANDLE, ov: &mut OVERLAPPED, started: bool, also: Option<HANDLE>) -> Option<u32> {
    unsafe {
        let mut n = 0u32;
        if !started {
            let e = GetLastError().0;
            if e == ERROR_PIPE_CONNECTED { return Some(0); }
            if e != ERROR_IO_PENDING { return None; }
        }
        if let Some(other) = also {
            let r = WaitForMultipleObjects(&[ov.event, other], false, 20_000);
            if r != WAIT_OBJECT_0 { let _ = CancelIoEx(h, ov); let _ = GetOverlappedResult(h, ov, &mut n, BOOL(1)); return None; }
        }
        GetOverlappedResult(h, ov, &mut n, BOOL(1)).as_bool().then_some(n)
    }
}

fn event() -> HANDLE { unsafe { CreateEventW(None, true, false, None).unwrap_or_default() } }

impl Pipe {
    fn handle(&self) -> HANDLE { HANDLE(self.h as _) }

    /// A new pipe for one engine, readable and writable by the current user only.
    pub fn server(name: &str) -> Option<Pipe> {
        let sid = user_sid()?;
        unsafe {
            let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
            let mut sd = std::ptr::null_mut();
            if !ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl.as_ptr()), 1, &mut sd, std::ptr::null_mut()).as_bool() { return None; }
            let sa = SECURITY_ATTRIBUTES { len: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, descriptor: sd, inherit: BOOL(0) };
            let n = HSTRING::from(name);
            let h = CreateNamedPipeW(PCWSTR(n.as_ptr()), PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_REJECT_REMOTE_CLIENTS, 1, 64 * 1024, 64 * 1024, 0, &sa);
            LocalFree(sd);
            if h.is_invalid() { return None; }
            Some(Pipe { h: h.0 as isize, rest: Mutex::new(Vec::new()), write: Mutex::new(()) })
        }
    }

    /// Wait (≤ 20 s) for the engine to connect; gives up early if `process` exits.
    pub fn accept(&self, process: HANDLE) -> bool {
        unsafe {
            let ev = event();
            let mut ov = OVERLAPPED { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: ev };
            let started = ConnectNamedPipe(self.handle(), &mut ov).as_bool();
            let r = complete(self.handle(), &mut ov, started, Some(process)).is_some();
            let _ = CloseHandle(ev);
            r
        }
    }

    pub fn client(name: &str) -> Option<Pipe> {
        let n = HSTRING::from(name);
        let h = unsafe { CreateFileW(PCWSTR(n.as_ptr()), GENERIC_READ | GENERIC_WRITE, 0, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_OVERLAPPED, HANDLE::default()) };
        if h.is_invalid() { return None; }
        Some(Pipe { h: h.0 as isize, rest: Mutex::new(Vec::new()), write: Mutex::new(()) })
    }

    /// The next line (without the newline); None when the other side is gone.
    pub fn read_line(&self) -> Option<String> {
        let mut rest = self.rest.lock().unwrap();
        loop {
            if let Some(i) = rest.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = rest.drain(..=i).collect();
                return Some(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
            }
            let mut buf = [0u8; 16 * 1024];
            let n = unsafe {
                let ev = event();
                let mut ov = OVERLAPPED { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: ev };
                let started = ReadFile(self.handle(), buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut(), &mut ov).as_bool();
                let n = complete(self.handle(), &mut ov, started, None);
                let _ = CloseHandle(ev);
                n
            };
            match n { Some(n) if n > 0 => rest.extend_from_slice(&buf[..n as usize]), _ => return None }
        }
    }

    pub fn write_line(&self, line: &str) -> bool {
        let _g = self.write.lock().unwrap();
        let mut data = line.as_bytes().to_vec();
        data.push(b'\n');
        unsafe {
            let ev = event();
            let mut ov = OVERLAPPED { internal: 0, internal_high: 0, offset: 0, offset_high: 0, event: ev };
            let started = WriteFile(self.handle(), data.as_ptr(), data.len() as u32, std::ptr::null_mut(), &mut ov).as_bool();
            let n = complete(self.handle(), &mut ov, started, None);
            let _ = CloseHandle(ev);
            n == Some(data.len() as u32)
        }
    }
}
