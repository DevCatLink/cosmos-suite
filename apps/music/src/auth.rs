//! Sign-in to Spotify: OAuth 2.0 Authorization Code with PKCE in the user's own browser. The app never
//! sees a password and has no client secret. Tokens are stored encrypted for this Windows user (DPAPI)
//! in %LOCALAPPDATA%\GalaxyStudio\Music\spotify.bin; tokens, codes and verifiers are never logged.
//!
//! The taskbar has a sign-in of its own (other permissions, and Spotify replaces refresh tokens when they
//! are used, so two programs can't share one). Both use the same Client ID and redirect address.

use std::ffi::c_void;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::core::{BOOL, PCWSTR, PWSTR};

use crate::http;

pub const REDIRECT_URI: &str = "http://127.0.0.1:47833/callback";
const PORT: u16 = 47833;
const SCOPES: &str = "streaming user-read-email user-read-private user-read-playback-state user-modify-playback-state \
user-read-currently-playing user-read-recently-played user-top-read user-library-read user-library-modify user-follow-read \
user-follow-modify playlist-read-private playlist-read-collaborative playlist-modify-private playlist-modify-public";

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Tokens { pub client_id: String, pub access: String, refresh: String, expires_unix: i64 }

impl Tokens {
    /// Still valid for so many seconds?
    pub fn lasts(&self, s: i64) -> bool { now_unix() + s < self.expires_unix }
    pub fn minutes_left(&self) -> i64 { (self.expires_unix - now_unix()) / 60 }
    pub fn same_sign_in(&self, o: &Tokens) -> bool { self.refresh == o.refresh }
}

/// Why a token request failed: `Denied` = the sign-in isn't valid any more, `Later` = try again.
pub enum Fail { Denied(String), Later(String) }
impl Fail { pub fn text(self) -> String { match self { Fail::Denied(s) | Fail::Later(s) => s } } }

fn now_unix() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }
fn store_path() -> std::path::PathBuf { crate::sys::data_dir().join("spotify.bin") }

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

pub fn load() -> Option<Tokens> {
    #[cfg(feature = "selftest")]
    if std::env::var_os("GALAXY_MUSIC_TEST").is_some() { return Some(Tokens { client_id: "test".into(), access: "test".into(), refresh: "test".into(), expires_unix: i64::MAX }); }
    serde_json::from_slice(&dpapi(&std::fs::read(store_path()).ok()?, false)?).ok()
}

pub fn save(t: &Tokens) {
    let _ = std::fs::create_dir_all(crate::sys::data_dir());
    let Some(enc) = serde_json::to_vec(t).ok().and_then(|j| dpapi(&j, true)) else { return crate::log::write("sign-in: couldn't encrypt it; not saved") };
    let tmp = store_path().with_extension("bin.tmp");
    if std::fs::write(&tmp, enc).and_then(|_| std::fs::rename(&tmp, store_path())).is_err() { crate::log::write("sign-in: couldn't save it"); }
}

pub fn forget() { let _ = std::fs::remove_file(store_path()); }

fn b64url(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() { s.push(T[(n >> (18 - 6 * i)) as usize & 63] as char); }
    }
    s
}

fn random(n: usize) -> Result<String, String> {
    let mut v = vec![0u8; n];
    getrandom::fill(&mut v).map_err(|_| "Windows gave no random numbers".to_string())?;
    Ok(b64url(&v))
}

fn token(form: &str, client_id: &str, old_refresh: Option<&str>) -> Result<Tokens, Fail> {
    let r = http::request("accounts.spotify.com", "POST", "/api/token", "Content-Type: application/x-www-form-urlencoded\r\n", form.as_bytes(), 1 << 20).map_err(Fail::Later)?;
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
    match r.status {
        200 => {}
        400 | 401 => return Err(Fail::Denied(match v["error"].as_str() {
            Some("invalid_client") => "Spotify doesn't know this Client ID.".into(),
            _ => "Spotify ended the sign-in. Sign in again.".into(),
        })),
        s => return Err(Fail::Later(format!("Spotify's sign-in isn't available (HTTP {s})"))),
    }
    let bad = || Fail::Later("Spotify's sign-in gave an unexpected answer".into());
    Ok(Tokens {
        client_id: client_id.into(),
        access: v["access_token"].as_str().ok_or_else(bad)?.into(),
        refresh: v["refresh_token"].as_str().or(old_refresh).ok_or_else(bad)?.into(),
        expires_unix: now_unix() + v["expires_in"].as_i64().unwrap_or(3600) - 60,
    })
}

pub fn refresh(t: &Tokens) -> Result<Tokens, Fail> {
    let form = format!("grant_type=refresh_token&refresh_token={}&client_id={}", http::encode(&t.refresh), http::encode(&t.client_id));
    token(&form, &t.client_id, Some(&t.refresh))
}

pub fn valid_client_id(s: &str) -> bool { s.len() == 32 && s.bytes().all(|b| b.is_ascii_alphanumeric()) }

/// Raised by a newer attempt or by "Cancel": the running attempt stops listening.
static ATTEMPT: AtomicU32 = AtomicU32::new(0);
pub fn cancel() { ATTEMPT.fetch_add(1, Ordering::Relaxed); }

/// The whole sign-in; blocks its own thread until the browser comes back (5 minutes at most).
/// Ok(None) = cancelled.
pub fn sign_in(client_id: &str) -> Result<Option<Tokens>, String> {
    let me = ATTEMPT.fetch_add(1, Ordering::Relaxed) + 1;
    let (verifier, state) = (random(48)?, random(16)?);
    let challenge = { use sha2::Digest; b64url(&sha2::Sha256::digest(verifier.as_bytes())) };
    // a cancelled attempt may still hold the port for a moment
    let listener = (0..10).find_map(|i| {
        if i > 0 { std::thread::sleep(Duration::from_millis(100)); }
        std::net::TcpListener::bind(("127.0.0.1", PORT)).ok()
    }).ok_or("Another program is using the sign-in address. Close it and try again.")?;
    let _ = listener.set_nonblocking(true);
    crate::sys::open_uri(&format!("https://accounts.spotify.com/authorize?response_type=code&client_id={}&scope={}&redirect_uri={}&code_challenge_method=S256&code_challenge={challenge}&state={state}",
        http::encode(client_id), http::encode(SCOPES), http::encode(REDIRECT_URI)));
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if ATTEMPT.load(Ordering::Relaxed) != me { return Ok(None); }
        if Instant::now() > deadline { return Err("The sign-in took too long. Try again.".into()); }
        match listener.accept() {
            Ok((sock, _)) => if let Some(r) = answer(sock, &state) { break r?; },
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(150)),
            Err(_) => return Err("The sign-in address stopped working. Try again.".into()),
        }
    };
    drop(listener);
    let form = format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={verifier}", http::encode(&code), http::encode(REDIRECT_URI), http::encode(client_id));
    let t = token(&form, client_id, None).map_err(Fail::text)?;
    save(&t);
    Ok(Some(t))
}

/// Read the browser's request. None = not the callback (favicon, or another program): keep listening.
fn answer(mut sock: std::net::TcpStream, state: &str) -> Option<Result<String, String>> {
    let _ = sock.set_nonblocking(false);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(3)));
    let mut req = Vec::new();
    let mut buf = [0u8; 2048];
    while !req.windows(2).any(|w| w == b"\r\n") && req.len() < 16 << 10 {
        match sock.read(&mut buf) { Ok(n) if n > 0 => req.extend_from_slice(&buf[..n]), _ => break }
    }
    let req = String::from_utf8_lossy(&req).into_owned();
    let result = callback(req.lines().next().unwrap_or(""), state);
    let page = match &result {
        None => { let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); return None; }
        Some(Ok(_)) => "Cosmos Music is signed in. You can close this tab.",
        Some(Err(_)) => "The sign-in didn't work. Go back to Cosmos Music to try again.",
    };
    let html = format!("<!doctype html><meta charset=utf-8><title>Cosmos Music</title><body style=\"background:#000;color:#fafafa;font:16px 'Segoe UI',sans-serif;display:grid;place-items:center;height:90vh\"><p>{page}</p>");
    let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).as_bytes());
    result
}

fn callback(line: &str, state: &str) -> Option<Result<String, String>> {
    let q = line.split(' ').nth(1)?.strip_prefix("/callback?")?;
    let get = |k: &str| q.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, b)| b.to_string()));
    // an answer that isn't for this attempt is ignored, so nobody can end or replace it
    if get("state").as_deref() != Some(state) { return None; }
    Some(match (get("code"), get("error")) { (Some(c), None) => Ok(c), _ => Err("Access wasn't allowed.".into()) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn callback_needs_our_state() {
        assert_eq!(callback("GET /callback?code=abc&state=s1 HTTP/1.1", "s1"), Some(Ok("abc".into())));
        assert_eq!(callback("GET /callback?code=abc&state=other HTTP/1.1", "s1"), None);
        assert!(callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1").unwrap().is_err());
        assert_eq!(callback("GET /favicon.ico HTTP/1.1", "s1"), None);
    }
    #[test] fn b64() { assert_eq!(b64url(b"\xfb\xff"), "-_8"); assert_eq!(b64url(b"Man"), "TWFu"); }
    #[test] fn sealed() { let d = dpapi(b"secret", true).unwrap(); assert!(!d.windows(6).any(|w| w == b"secret")); assert_eq!(dpapi(&d, false).unwrap(), b"secret"); }
}
