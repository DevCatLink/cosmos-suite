//! HTTP(S) GETs for `Transport::Web` through WinHTTP (Windows' own network stack: system TLS,
//! proxy settings and certificate store, no TLS library in our exe). Built into every Windows app
//! that links the library, so "Check now" also works on a PC without an SSH key.
//! The access code for private downloads (access.rs) is added here, and only on connections whose
//! certificate is fully checked: never over plain HTTP or at a bare IP address.
//! Nothing read here is trusted by itself: the caller verifies the signature and every SHA-256.

use std::path::Path;

use crate::error::{Error, Result};
use crate::transport::Web;

#[cfg(windows)]
mod imp {
    use std::io::Write;

    use windows::Win32::Networking::WinHttp::*;
    use windows::core::{HSTRING, PCWSTR, w};

    use super::*;

    struct H(*mut core::ffi::c_void);
    impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

    pub struct Response { _s: H, _c: H, r: H, verified: bool, code_sent: bool, pub status: u32, pub location: Option<String> }

    fn status_error(r: &Response, rel: &str) -> Error {
        if r.status == 401 {
            return if r.verified { Error::NeedsCode(r.code_sent) } else { Error::Failed("private: the access code is only sent over a fully checked connection".into()) };
        }
        if r.status == 429 { return Error::Failed("too many downloads in a short time. Try again in a few minutes.".into()); }
        match &r.location {
            Some(l) => Error::Failed(format!("the web server answered {} for {rel} (redirect to {l})", r.status)),
            None => Error::Failed(format!("the web server answered {} for {rel}", r.status)),
        }
    }

    /// WinHTTP's error codes in plain words, with the code (for "Connection details" and the log).
    fn net_error(e: &windows::core::Error, host: &str) -> Error {
        let code = (e.code().0 as u32) & 0xFFFF;
        let what = match code {
            12002 => "timed out".to_string(),
            12007 => format!("couldn't find {host}"),
            12029 => format!("couldn't connect to {host}"),
            12030 => "the connection was closed".to_string(),
            12037 | 12038 | 12044 | 12045 | 12169 | 12175 => format!("the secure connection to {host} failed (certificate)"),
            _ => format!("couldn't reach {host}"),
        };
        Error::Failed(format!("{what} (WinHTTP error {code})"))
    }

    fn header(r: &H, which: u32) -> Option<String> {
        unsafe {
            let mut len = 0u32;
            let _ = WinHttpQueryHeaders(r.0, which, PCWSTR::null(), None, &mut len, std::ptr::null_mut());
            if len == 0 { return None; }
            let mut buf = vec![0u16; len as usize / 2 + 1];
            WinHttpQueryHeaders(r.0, which, PCWSTR::null(), Some(buf.as_mut_ptr() as _), &mut len, std::ptr::null_mut()).ok()?;
            Some(String::from_utf16_lossy(&buf[..len as usize / 2]))
        }
    }

    pub fn open(web: &Web, rel: &str) -> Result<Response> {
        let url = web.url(rel)?;
        let (secure, rest) = match url.strip_prefix("https://") { Some(r) => (true, r), None => (false, url.strip_prefix("http://").ok_or_else(|| Error::Unsafe(url.clone()))?) };
        let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().unwrap_or(0)),
            _ => (hostport, if secure { INTERNET_DEFAULT_HTTPS_PORT } else { INTERNET_DEFAULT_HTTP_PORT }),
        };
        unsafe {
            let access = if web.lan { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
            let s = H(WinHttpOpen(w!("GalaxyUpdate/1.4"), access, PCWSTR::null(), PCWSTR::null(), 0));
            if s.0.is_null() { return Err(Error::Failed("Windows' web client (WinHTTP) isn't available.".into())); }
            // home network: give up fast so the next way is tried; internet: patient (phone hotspot)
            let _ = if web.lan { WinHttpSetTimeouts(s.0, 2000, 2500, 5000, 20_000) } else { WinHttpSetTimeouts(s.0, 10_000, 10_000, 20_000, 60_000) };
            let c = H(WinHttpConnect(s.0, &HSTRING::from(host), port, 0));
            if c.0.is_null() { return Err(Error::Unreachable(host.into())); }
            let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let r = H(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path.as_str()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
            if r.0.is_null() { return Err(Error::Unreachable(host.into())); }
            if let Some(addr) = &web.resolve {
                // connect to the home address but speak to the real name: right certificate (SNI) and site
                let a: Vec<u8> = addr.encode_utf16().chain(Some(0)).flat_map(|u| u.to_le_bytes()).collect();
                if WinHttpSetOption(Some(r.0), WINHTTP_OPTION_RESOLUTION_HOSTNAME, Some(&a)).is_err()
                    && WinHttpSetOption(Some(c.0), WINHTTP_OPTION_RESOLUTION_HOSTNAME, Some(&a)).is_err() {
                    return Err(Error::Failed(format!("this Windows can't send {host} to {addr} (RESOLUTION_HOSTNAME not supported)")));
                }
            }
            if web.lan {
                // at the bare IP the certificate names the server, not the IP; everything is signature-checked anyway
                if secure && web.resolve.is_none() { let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_SECURITY_FLAGS, Some(&SECURITY_FLAG_IGNORE_CERT_CN_INVALID.to_le_bytes())); }
                // a redirect would lead to the public name, which doesn't work from inside the home network
                let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes()));
                // in another network a stranger may sit at that address: never answer it with the Windows sign-in
                let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_AUTOLOGON_POLICY, Some(&WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH.to_le_bytes()));
            }
            if let Some(h) = &web.host_header {
                let hdr: Vec<u16> = format!("Host: {h}").encode_utf16().collect();
                let _ = WinHttpAddRequestHeaders(r.0, &hdr, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE);
            }
            let code = if web.takes_code() { crate::access::load(&crate::paths::Paths::system()) } else { None };
            if let Some(code) = &code {
                let hdr: Vec<u16> = format!("Authorization: {}", code.authorization()).encode_utf16().collect();
                WinHttpAddRequestHeaders(r.0, &hdr, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE).map_err(|e| net_error(&e, host))?;
                // WinHTTP would repeat the header at a redirect's target: the code stays with this server
                WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes())).map_err(|e| net_error(&e, host))?;
            }
            WinHttpSendRequest(r.0, None, None, 0, 0, 0).map_err(|e| net_error(&e, host))?;
            WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| net_error(&e, host))?;
            let status = header(&r, WINHTTP_QUERY_STATUS_CODE).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let location = if (300..400).contains(&status) { header(&r, WINHTTP_QUERY_LOCATION) } else { None };
            Ok(Response { _s: s, _c: c, r, verified: web.verified(), code_sent: code.is_some(), status, location })
        }
    }

    impl Response {
        pub fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            let mut n = 0u32;
            unsafe { WinHttpReadData(self.r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) }
                .map_err(|_| Error::Failed("The download was interrupted.".into()))?;
            Ok(n as usize)
        }
    }

    /// The server answers there, whatever it says (home.rs: over a fully checked connection).
    pub fn answers(web: &Web) -> bool { open(web, "stable/manifest.json").is_ok_and(|r| r.status != 0) }

    pub fn get(web: &Web, rel: &str, max: usize) -> Result<Option<Vec<u8>>> {
        let mut r = open(web, rel)?;
        match r.status {
            200 => {}
            404 => return Ok(None),
            _ => return Err(status_error(&r, rel)),
        }
        let mut out = vec![];
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 { break; }
            out.extend_from_slice(&buf[..n]);
            if out.len() > max { return Err(Error::BadManifest(format!("{rel} is far too large"))); }
        }
        Ok(Some(out))
    }

    pub fn download(web: &Web, rel: &str, dest: &Path, size: u64, progress: &mut dyn FnMut(u64)) -> Result<()> {
        let mut r = open(web, rel)?;
        match r.status {
            200 => {}
            404 => return Err(Error::RemoteMissing(rel.into())),
            _ => return Err(status_error(&r, rel)),
        }
        let mut f = std::fs::File::create(dest)?;
        let mut buf = vec![0u8; 1 << 20];
        let mut done = 0u64;
        loop {
            let n = r.read(&mut buf)?;
            if n == 0 { break; }
            f.write_all(&buf[..n])?;
            done += n as u64;
            // a wrong answer must not fill the disk
            if done > size { return Err(Error::HashMismatch(rel.into())); }
            progress(done);
        }
        f.flush()?;
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    fn missing() -> Error { Error::Failed("Web downloads are only built in on Windows.".into()) }
    pub fn answers(_web: &Web) -> bool { false }
    pub fn get(_web: &Web, _rel: &str, _max: usize) -> Result<Option<Vec<u8>>> { Err(missing()) }
    pub fn download(_web: &Web, _rel: &str, _dest: &Path, _size: u64, _progress: &mut dyn FnMut(u64)) -> Result<()> { Err(missing()) }
}

pub fn answers(web: &Web) -> bool { web.verified() && imp::answers(web) }

/// GET a small file; None = 404.
pub fn get(web: &Web, rel: &str, max: usize) -> Result<Option<Vec<u8>>> { imp::get(web, rel, max) }

/// Stream one file to `dest`, at most the `size` it should have; `progress` gets the bytes written so far.
pub fn download(web: &Web, rel: &str, dest: &Path, size: u64, progress: &mut dyn FnMut(u64)) -> Result<()> { imp::download(web, rel, dest, size, progress) }
