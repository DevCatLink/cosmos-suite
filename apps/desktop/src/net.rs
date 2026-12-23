//! HTTPS GET through WinHTTP (Windows' own HTTP stack: system TLS, proxy settings and certificate
//! store, no TLS library in our binary). Only used on worker threads.

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct H(*mut core::ffi::c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

/// GET `https://<host><path>` and return the body (max 4 MiB).
pub fn get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    unsafe {
        let s = H(WinHttpOpen(w!("GalaxyDesktop/1.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() { return Err("WinHTTP unavailable".into()); }
        let _ = WinHttpSetTimeouts(s.0, 5000, 8000, 8000, 10000);
        let c = H(WinHttpConnect(s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if c.0.is_null() { return Err("Can't reach the server".into()); }
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() { return Err("Request failed".into()); }
        WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(|_| "No internet connection".to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| "No answer from the server".to_string())?;
        let mut status = 0u32;
        let mut len = 4u32;
        let _ = WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some(&mut status as *mut _ as _), &mut len, std::ptr::null_mut());
        let mut body = Vec::new();
        let mut buf = vec![0u8; 16384];
        loop {
            let mut n = 0u32;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n).map_err(|_| "Download interrupted".to_string())?;
            if n == 0 { break; }
            body.extend_from_slice(&buf[..n as usize]);
            if body.len() > 4 << 20 { return Err("Answer too large".into()); }
        }
        if status != 200 { return Err(format!("Server answered {status}")); }
        Ok(body)
    }
}

/// Percent-encode a query value (UTF-8).
pub fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { o.push(b as char); } else { o.push_str(&format!("%{b:02X}")); }
    }
    o
}
