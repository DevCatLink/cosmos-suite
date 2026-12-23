//! HTTPS through WinHTTP (Windows' own stack: system TLS, proxy settings and certificate store; no
//! TLS library in our binary). Used only by `--install-models`.

use std::io::Write;
use std::path::Path;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct H(*mut core::ffi::c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

/// An open response.
pub struct Response {
    _s: H,
    _c: H,
    r: H,
    pub status: u32,
    /// Content-Length of this response (None = chunked/unknown).
    pub length: Option<u64>,
    /// Total size from `Content-Range: bytes a-b/total`.
    pub range_total: Option<u64>,
}

fn split(url: &str) -> Result<(String, String), String> {
    let rest = url.strip_prefix("https://").ok_or("only https:// URLs are used")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    Ok((host.to_string(), path))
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

/// GET `url`, optionally with `Range: bytes=<from>-[<to>]`. Redirects (Hugging Face → CDN) are followed.
pub fn open(url: &str, range: Option<(u64, Option<u64>)>) -> Result<Response, String> {
    let (host, path) = split(url)?;
    unsafe {
        let s = H(WinHttpOpen(w!("GalaxyIndex/1.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() { return Err("WinHTTP isn't available".into()); }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 15_000, 30_000, 60_000);
        let c = H(WinHttpConnect(s.0, &HSTRING::from(host.as_str()), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if c.0.is_null() { return Err(format!("Can't reach {host}")); }
        let r = H(WinHttpOpenRequest(c.0, w!("GET"), &HSTRING::from(path.as_str()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() { return Err("Request failed".into()); }
        let hdr = match range {
            Some((a, Some(b))) => format!("Range: bytes={a}-{b}\r\n"),
            Some((a, None)) => format!("Range: bytes={a}-\r\n"),
            None => String::new(),
        };
        let hw: Vec<u16> = hdr.encode_utf16().collect();
        WinHttpSendRequest(r.0, if hw.is_empty() { None } else { Some(&hw) }, None, 0, 0, 0)
            .map_err(|_| "No internet connection".to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| format!("No answer from {host}"))?;
        let status = header(&r, WINHTTP_QUERY_STATUS_CODE).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
        let length = header(&r, WINHTTP_QUERY_CONTENT_LENGTH).and_then(|s| s.trim().parse().ok());
        let range_total = header(&r, WINHTTP_QUERY_CONTENT_RANGE).and_then(|s| s.rsplit('/').next().and_then(|t| t.trim().parse().ok()));
        Ok(Response { _s: s, _c: c, r, status, length, range_total })
    }
}

impl Response {
    /// Read the next chunk into `buf`; 0 = end.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut n) }.map_err(|_| "Download interrupted".to_string())?;
        Ok(n as usize)
    }

    pub fn body(mut self, max: usize) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = self.read(&mut buf)?;
            if n == 0 { break; }
            out.extend_from_slice(&buf[..n]);
            if out.len() > max { return Err("Answer too large".into()); }
        }
        Ok(out)
    }
}

/// Small GET (API JSON, config files).
pub fn get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let r = open(url, None)?;
    if r.status != 200 { return Err(format!("{url}: server answered {}", r.status)); }
    r.body(max)
}

/// Bytes `[from, to]` (inclusive) of a remote file.
pub fn get_range(url: &str, from: u64, to: u64) -> Result<Vec<u8>, String> {
    let r = open(url, Some((from, Some(to))))?;
    match r.status {
        206 => r.body((to - from + 1) as usize + 1),
        200 => Err("The server doesn't support partial downloads".into()),
        s => Err(format!("Server answered {s}")),
    }
}

/// Total size of a remote file (via a 1-byte range request).
pub fn remote_size(url: &str) -> Result<u64, String> {
    let r = open(url, Some((0, Some(0))))?;
    match r.status {
        206 => r.range_total.ok_or_else(|| "No size from server".to_string()),
        200 => r.length.ok_or_else(|| "No size from server".to_string()),
        s => Err(format!("Server answered {s}")),
    }
}

/// Download `url` to `dest`, resuming from `dest.part` if present. `progress(done, total)`.
pub fn download(url: &str, dest: &Path, expected_size: Option<u64>, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let part = dest.with_extension(format!("{}.part", dest.extension().and_then(|e| e.to_str()).unwrap_or("")));
    if let Some(d) = dest.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    let mut have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if let Some(sz) = expected_size && have > sz { have = 0; }
    let mut tries = 0;
    loop {
        let res = (|| -> Result<(), String> {
            let mut r = open(url, if have > 0 { Some((have, None)) } else { None })?;
            let total = match r.status {
                206 => r.range_total.or(expected_size).unwrap_or(0),
                200 => { have = 0; r.length.or(expected_size).unwrap_or(0) }
                416 if expected_size == Some(have) => return Ok(()), // already complete
                // the part doesn't fit the file (any more): start over
                416 if have > 0 => { std::fs::remove_file(&part).map_err(|e| e.to_string())?; return Err("Download restarted".into()) }
                s => return Err(format!("Server answered {s}")),
            };
            let mut f = std::fs::OpenOptions::new().create(true).write(true).append(have > 0).truncate(have == 0).open(&part).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 1 << 20];
            let mut last = std::time::Instant::now();
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 { break; }
                f.write_all(&buf[..n]).map_err(|e| format!("Couldn't write {}: {e}", part.display()))?;
                have += n as u64;
                if last.elapsed().as_millis() >= 500 { progress(have, total); last = std::time::Instant::now(); }
            }
            f.flush().map_err(|e| e.to_string())?;
            progress(have, total);
            if let Some(sz) = expected_size && have != sz { return Err(format!("Incomplete download ({have} of {sz} bytes)")); }
            Ok(())
        })();
        match res {
            Ok(()) => break,
            Err(e) if tries < 5 && !e.starts_with("Server answered 4") => {
                tries += 1;
                crate::sys::log(&format!("download retry {tries}: {e}"));
                std::thread::sleep(std::time::Duration::from_secs(2 * tries));
                have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            }
            Err(e) => return Err(e),
        }
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&part, dest).map_err(|e| e.to_string())
}
