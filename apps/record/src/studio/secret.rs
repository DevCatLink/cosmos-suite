//! The stream keys. A key lets anyone go live on the channel, so it is encrypted for this Windows
//! account (DPAPI) before it touches the disk, never logged, and never shown again after saving.

use std::path::PathBuf;

use super::model::Service;
use crate::shell::{CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData, DATA_BLOB, LocalFree};

fn file(s: Service) -> PathBuf {
    let n = match s { Service::Twitch => "twitch", Service::YouTube => "youtube", Service::Custom => "own" };
    crate::config::dir().join(format!("stream-{n}.key"))
}

fn crypt(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = DATA_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = DATA_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    unsafe {
        let (no, none) = (std::ptr::null::<DATA_BLOB>(), std::ptr::null::<core::ffi::c_void>());
        let ok = if protect { CryptProtectData(&input, std::ptr::null(), no, none, none, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            else { CryptUnprotectData(&input, std::ptr::null_mut(), no, none, none, CRYPTPROTECT_UI_FORBIDDEN, &mut out) };
        if !ok.as_bool() || out.pbData.is_null() { return None; }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        LocalFree(out.pbData as _);
        Some(v)
    }
}

pub fn has(s: Service) -> bool { file(s).is_file() }

/// Returns false when it could not be stored (then nothing is on disk).
pub fn save(s: Service, key: &str) -> bool {
    let Some(b) = crypt(key.trim().as_bytes(), true) else { return false };
    let f = file(s);
    let _ = std::fs::create_dir_all(crate::config::dir());
    std::fs::write(f, b).is_ok()
}

pub fn load(s: Service) -> Option<String> { String::from_utf8(crypt(&std::fs::read(file(s)).ok()?, false)?).ok() }

pub fn forget(s: Service) { let _ = std::fs::remove_file(file(s)); }

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip_is_not_readable() {
        let c = super::crypt(b"live_test_key", true).unwrap();
        assert!(!c.windows(13).any(|w| w == b"live_test_key"));
        assert_eq!(super::crypt(&c, false).unwrap(), b"live_test_key");
    }
}
