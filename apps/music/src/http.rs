//! HTTPS through WinHTTP, Windows' own stack: system proxy and certificate store, HTTP/2, gzip, and
//! connections that stay open between requests. Can be used from several threads at once.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::{BOOL, HSTRING, PCWSTR};

#[link(name = "winhttp")]
unsafe extern "system" {
    fn WinHttpOpen(agent: PCWSTR, access: u32, proxy: PCWSTR, bypass: PCWSTR, flags: u32) -> *mut c_void;
    fn WinHttpConnect(s: *mut c_void, server: PCWSTR, port: u16, reserved: u32) -> *mut c_void;
    fn WinHttpOpenRequest(c: *mut c_void, verb: PCWSTR, object: PCWSTR, version: PCWSTR, referrer: PCWSTR, accept: *const PCWSTR, flags: u32) -> *mut c_void;
    fn WinHttpSendRequest(r: *mut c_void, headers: PCWSTR, hlen: u32, opt: *const c_void, olen: u32, total: u32, ctx: usize) -> BOOL;
    fn WinHttpReceiveResponse(r: *mut c_void, reserved: *mut c_void) -> BOOL;
    fn WinHttpQueryHeaders(r: *mut c_void, level: u32, name: PCWSTR, buf: *mut c_void, len: *mut u32, index: *mut u32) -> BOOL;
    fn WinHttpReadData(r: *mut c_void, buf: *mut c_void, n: u32, read: *mut u32) -> BOOL;
    fn WinHttpCloseHandle(h: *mut c_void) -> BOOL;
    fn WinHttpSetTimeouts(h: *mut c_void, resolve: i32, connect: i32, send: i32, recv: i32) -> BOOL;
    fn WinHttpSetOption(h: *mut c_void, option: u32, buf: *const c_void, len: u32) -> BOOL;
}

struct Handle(*mut c_void);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

pub struct Resp { pub status: u32, pub body: Vec<u8>, pub retry_after: Option<u64> }

/// One session for the whole app: WinHTTP reuses its open connections across requests and threads.
fn session() -> Result<&'static Handle, String> {
    static S: OnceLock<Handle> = OnceLock::new();
    let s = S.get_or_init(|| unsafe {
        let agent = HSTRING::from("GalaxyMusic");
        // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY
        let s = Handle(WinHttpOpen(PCWSTR(agent.as_ptr()), 4, PCWSTR::null(), PCWSTR::null(), 0));
        let _ = WinHttpSetTimeouts(s.0, 8_000, 8_000, 15_000, 15_000);
        let set = |opt: u32, v: u32| { let _ = WinHttpSetOption(s.0, opt, &v as *const u32 as _, 4); };
        set(118, 3); // WINHTTP_OPTION_DECOMPRESSION: gzip + deflate
        set(133, 1); // WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL: HTTP/2
        s
    });
    if s.0.is_null() { Err("Windows' network service isn't available".into()) } else { Ok(s) }
}

/// Where a host really is: itself, or the stand-in server in test builds.
fn place(host: &str) -> (String, u16, bool) {
    #[cfg(feature = "selftest")]
    if let Some(p) = std::env::var("GALAXY_MUSIC_TEST").ok().and_then(|p| p.parse().ok()) { return ("127.0.0.1".into(), p, false); }
    (host.into(), 443, true)
}

/// One request. `headers` are "Name: value\r\n" lines. Answers over `max` bytes are an error.
pub fn request(host: &str, method: &str, path: &str, headers: &str, body: &[u8], max: usize) -> Result<Resp, String> {
    let (at, port, secure) = place(host);
    let p = |h: &HSTRING| PCWSTR(h.as_ptr());
    let (hs, verb, obj, ra_name) = (HSTRING::from(at), HSTRING::from(method), HSTRING::from(path), HSTRING::from("Retry-After"));
    unsafe {
        let c = Handle(WinHttpConnect(session()?.0, p(&hs), port, 0));
        if c.0.is_null() { return Err("no connection".into()); }
        const SECURE: u32 = 0x0080_0000;
        let r = Handle(WinHttpOpenRequest(c.0, p(&verb), p(&obj), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), if secure { SECURE } else { 0 }));
        if r.0.is_null() { return Err("the request couldn't be made".into()); }
        let hw: Vec<u16> = headers.encode_utf16().collect();
        let hp = if hw.is_empty() { PCWSTR::null() } else { PCWSTR(hw.as_ptr()) };
        if !WinHttpSendRequest(r.0, hp, hw.len() as u32, body.as_ptr() as _, body.len() as u32, body.len() as u32, 0).as_bool() { return Err("no internet connection".into()); }
        if !WinHttpReceiveResponse(r.0, std::ptr::null_mut()).as_bool() { return Err("no answer".into()); }
        let (mut status, mut n) = (0u32, 4u32);
        // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
        let _ = WinHttpQueryHeaders(r.0, 19 | 0x2000_0000, PCWSTR::null(), &mut status as *mut u32 as _, &mut n, std::ptr::null_mut());
        let mut ra = [0u16; 32];
        let mut rn = (ra.len() * 2) as u32;
        // WINHTTP_QUERY_CUSTOM with the header's name
        let retry_after = WinHttpQueryHeaders(r.0, 65535, p(&ra_name), ra.as_mut_ptr() as _, &mut rn, std::ptr::null_mut()).as_bool()
            .then(|| String::from_utf16_lossy(&ra[..(rn as usize / 2).min(ra.len())]).trim().parse::<u64>().ok()).flatten();
        let mut out = Vec::new();
        let mut buf = vec![0u8; 32 << 10];
        loop {
            let mut got = 0u32;
            // a broken-off answer must not pass as a complete one
            if !WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut got).as_bool() { return Err("the connection broke off".into()); }
            if got == 0 { break; }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() > max { return Err("the answer is too large".into()); }
        }
        Ok(Resp { status, body: out, retry_after })
    }
}

/// GET an https:// address (covers).
pub fn get(url: &str, max: usize) -> Result<Vec<u8>, String> {
    let rest = url.strip_prefix("https://").ok_or("not https")?;
    let (host, path) = rest.split_once('/').ok_or("bad address")?;
    let r = request(host, "GET", &format!("/{path}"), "", &[], max)?;
    if r.status == 200 { Ok(r.body) } else { Err(format!("HTTP {}", r.status)) }
}

pub fn encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{b:02X}")) }
    }
    o
}
