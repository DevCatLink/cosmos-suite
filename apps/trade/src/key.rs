//! The free Alpaca key that prices of US shares need. Stored encrypted for this Windows user (DPAPI) in
//! %LOCALAPPDATA%\GalaxyStudio\Trade\alpaca.bin, sent only to Alpaca over HTTPS, never logged or shown again.

use std::ffi::c_void;

use windows::core::{BOOL, PCWSTR, PWSTR};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Key { id: String, secret: String }

impl Key {
    /// None when it can't be a key (a line break in it could smuggle in another header, too).
    pub fn new(id: &str, secret: &str) -> Option<Key> {
        let ok = |s: &str| (10..=100).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric());
        let (id, secret) = (id.trim(), secret.trim());
        (ok(id) && ok(secret)).then(|| Key { id: id.into(), secret: secret.into() })
    }
    pub fn headers(&self) -> String { format!("APCA-API-KEY-ID: {}\r\nAPCA-API-SECRET-KEY: {}\r\n", self.id, self.secret) }
    /// Keys of practice accounts begin with PK. Others belong to an account with real money.
    pub fn is_paper(&self) -> bool { self.id.starts_with("PK") }
}

#[repr(C)]
struct Blob { cb: u32, pb: *mut u8 }

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(data: *const Blob, desc: PCWSTR, entropy: *const Blob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut Blob) -> BOOL;
    fn CryptUnprotectData(data: *const Blob, desc: *mut PWSTR, entropy: *const Blob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut Blob) -> BOOL;
}

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    const UI_FORBIDDEN: u32 = 1;
    let inp = Blob { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
    let mut out = Blob { cb: 0, pb: std::ptr::null_mut() };
    let ok = unsafe {
        if protect { CryptProtectData(&inp, PCWSTR::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), UI_FORBIDDEN, &mut out) }
        else { CryptUnprotectData(&inp, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), UI_FORBIDDEN, &mut out) }
    }.as_bool();
    if !ok || out.pb.is_null() { return None; }
    let v = unsafe { std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec() };
    unsafe { let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(out.pb as _))); }
    Some(v)
}

fn path() -> std::path::PathBuf { crate::sys::data_dir().join("alpaca.bin") }
pub fn load() -> Option<Key> { serde_json::from_slice(&dpapi(&std::fs::read(path()).ok()?, false)?).ok() }
pub fn save(k: &Key) -> bool { serde_json::to_vec(k).ok().and_then(|j| dpapi(&j, true)).is_some_and(|e| galaxy_window_state::write_atomic(&path(), &e).is_ok()) }
pub fn forget() { let _ = std::fs::remove_file(path()); }
