//! Spotify's own "Add to Liked Songs" (the heart on the Now Bar card) through the Spotify Web API.
//!
//! - the user registers their own app at developer.spotify.com and paste its Client ID in Settings
//!   ("Spotify Client ID" + "Connect Spotify"). No client secret: OAuth 2.0 Authorization Code
//!   with PKCE, redirect to a loopback listener `http://127.0.0.1:47833/callback` (with PKCE Spotify
//!   accepts another loopback port if 47833 is taken).
//! - Tokens are stored encrypted for this Windows user (DPAPI, CryptProtectData) in
//!   `%LOCALAPPDATA%\GalaxyStudio\Taskbar\spotify.bin`. Tokens, the code and the verifier are never
//!   logged; the log only gets HTTP status codes.
//! - Scopes: user-library-read user-library-modify user-read-playback-state user-modify-playback-state.
//! - The track is matched through `GET /v1/me/player/currently-playing` (not a title search), checked
//!   with `GET /v1/me/library/contains`, saved / removed with `PUT` / `DELETE /v1/me/library`
//!   (the February 2026 replacements of /me/tracks). Only on a track change (debounced) and a tap;
//!   429 → wait for Retry-After (at least 30 s) before the next call.
//! - HTTPS through WinHTTP (Windows' own stack: system proxy and certificate store).

use std::ffi::c_void;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

pub const PORT: u16 = 47833;
pub const REDIRECT_URI: &str = "http://127.0.0.1:47833/callback";
const SCOPES: &str = "user-library-read user-library-modify user-read-playback-state user-modify-playback-state";

#[derive(Clone, Debug, PartialEq)]
pub struct Track { pub title: String, pub uri: String, pub liked: bool }

#[derive(Default)]
pub struct Shared {
    pub connected: bool,
    /// Settings line: "Waiting for the browser…", "Connected", an error.
    pub status: String,
    /// The playing Spotify track as the Web API sees it.
    pub track: Option<Track>,
}

enum Job { Connect(String), Disconnect, Track(String), Toggle }

pub struct Spotify { pub shared: Arc<Mutex<Shared>>, tx: Sender<Job> }

impl Spotify {
    pub fn start(notify: HWND, msg: u32) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = channel();
        let sh = shared.clone();
        let target = notify.0 as isize;
        std::thread::Builder::new().name("spotify".into()).spawn(move || worker(rx, sh, target, msg)).ok();
        Spotify { shared, tx }
    }
    /// Start the browser sign-in (Settings button).
    pub fn connect(&self, client_id: &str) { let _ = self.tx.send(Job::Connect(client_id.trim().to_string())); }
    pub fn disconnect(&self) { let _ = self.tx.send(Job::Disconnect); }
    /// The Spotify track on the card changed (title): look it up (debounced on the worker).
    pub fn track_changed(&self, title: &str) { let _ = self.tx.send(Job::Track(title.to_string())); }
    /// The heart was tapped.
    pub fn toggle(&self) { let _ = self.tx.send(Job::Toggle); }
    pub fn connected(&self) -> bool { self.shared.lock().unwrap().connected }
}

// ------------------------------------------------------------------ token storage (DPAPI)

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Tokens { client_id: String, access: String, refresh: String, expires_unix: i64 }

fn store_path() -> std::path::PathBuf { crate::config::suite_dir().join("Taskbar").join("spotify.bin") }

#[repr(C)]
struct Blob { cb: u32, pb: *mut u8 }

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(data: *const Blob, desc: PCWSTR, entropy: *const Blob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut Blob) -> BOOL;
    fn CryptUnprotectData(data: *const Blob, desc: *mut PWSTR, entropy: *const Blob, reserved: *mut c_void, prompt: *const c_void, flags: u32, out: *mut Blob) -> BOOL;
}
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;

fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let inp = Blob { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
    let mut out = Blob { cb: 0, pb: std::ptr::null_mut() };
    let ok = unsafe {
        if protect { CryptProtectData(&inp, PCWSTR::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
        else { CryptUnprotectData(&inp, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
    }.as_bool();
    if !ok || out.pb.is_null() { return None; }
    let v = unsafe { std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec() };
    unsafe { let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(out.pb as _))); }
    Some(v)
}

fn load() -> Option<Tokens> {
    let b = std::fs::read(store_path()).ok()?;
    serde_json::from_slice(&dpapi(&b, false)?).ok()
}

fn save(t: &Tokens) {
    let p = store_path();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let Some(enc) = serde_json::to_vec(t).ok().and_then(|j| dpapi(&j, true)) else { crate::modules::log("spotify: couldn't encrypt the sign-in; not saved"); return };
    let tmp = p.with_extension("bin.tmp");
    if crate::config::replace_file(&tmp, &p, &enc).is_err() { crate::modules::log("spotify: couldn't save the sign-in"); }
}

// ------------------------------------------------------------------ HTTPS (WinHTTP)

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
}

struct H(*mut c_void);
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

struct Resp { status: u32, body: Vec<u8>, retry_after: Option<u64> }

/// One HTTPS request with extra `headers` ("Name: value\r\n" lines) and a raw `body`.
fn https(host: &str, method: &str, path: &str, headers: &str, body: &[u8]) -> Result<Resp, String> {
    unsafe {
        // WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY (the system's proxy settings)
        let (agent, hs, verb, obj, ra_name) = (HSTRING::from("GalaxyTaskbar"), HSTRING::from(host), HSTRING::from(method), HSTRING::from(path), HSTRING::from("Retry-After"));
        let p = |h: &HSTRING| PCWSTR(h.as_ptr());
        let s = H(WinHttpOpen(p(&agent), 4, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() { return Err("WinHttpOpen".into()); }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 15_000);
        let c = H(WinHttpConnect(s.0, p(&hs), 443, 0));
        if c.0.is_null() { return Err("connect".into()); }
        const SECURE: u32 = 0x0080_0000;
        let r = H(WinHttpOpenRequest(c.0, p(&verb), p(&obj), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), SECURE));
        if r.0.is_null() { return Err("request".into()); }
        let hw: Vec<u16> = headers.encode_utf16().collect();
        let hp = if hw.is_empty() { PCWSTR::null() } else { PCWSTR(hw.as_ptr()) };
        if !WinHttpSendRequest(r.0, hp, hw.len() as u32, body.as_ptr() as _, body.len() as u32, body.len() as u32, 0).as_bool() { return Err("send failed (offline?)".into()); }
        if !WinHttpReceiveResponse(r.0, std::ptr::null_mut()).as_bool() { return Err("no response".into()); }
        let mut status = 0u32;
        let mut n = 4u32;
        // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
        let _ = WinHttpQueryHeaders(r.0, 19 | 0x2000_0000, PCWSTR::null(), &mut status as *mut u32 as _, &mut n, std::ptr::null_mut());
        let mut ra = [0u16; 32];
        let mut rn = (ra.len() * 2) as u32;
        // WINHTTP_QUERY_CUSTOM with the header's name
        let retry_after = WinHttpQueryHeaders(r.0, 65535, p(&ra_name), ra.as_mut_ptr() as _, &mut rn, std::ptr::null_mut()).as_bool()
            .then(|| String::from_utf16_lossy(&ra[..(rn as usize / 2).min(ra.len())]).trim().parse::<u64>().ok()).flatten();
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut got = 0u32;
            if !WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut got).as_bool() || got == 0 { break; }
            out.extend_from_slice(&buf[..got as usize]);
            if out.len() > 4 << 20 { break; }
        }
        Ok(Resp { status, body: out, retry_after })
    }
}

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{b:02X}")) }
    }
    o
}

fn b64url(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        if c.len() > 1 { s.push(T[(n >> 6) as usize & 63] as char); }
        if c.len() > 2 { s.push(T[n as usize & 63] as char); }
    }
    s
}

fn random(n: usize) -> Option<Vec<u8>> {
    let mut v = vec![0u8; n];
    getrandom::fill(&mut v).ok()?;
    Some(v)
}

fn now_unix() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

// ------------------------------------------------------------------ the worker

struct W { tokens: Option<Tokens>, sh: Arc<Mutex<Shared>>, target: isize, msg: u32, quiet_until: Option<Instant> }

impl W {
    fn post(&self) { unsafe { let _ = PostMessageW(Some(HWND(self.target as _)), self.msg, WPARAM(0), LPARAM(0)); } }
    fn status(&self, s: &str) { self.sh.lock().unwrap().status = s.to_string(); self.post(); }

    /// Token endpoint (form POST).
    fn token(&self, form: &str, client_id: &str, old_refresh: Option<&str>) -> Result<Tokens, String> {
        let r = https("accounts.spotify.com", "POST", "/api/token", "Content-Type: application/x-www-form-urlencoded\r\n", form.as_bytes())?;
        if r.status != 200 { return Err(format!("sign-in refused (HTTP {})", r.status)); }
        let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|_| "unexpected answer".to_string())?;
        let access = v["access_token"].as_str().ok_or("no access token")?.to_string();
        let refresh = v["refresh_token"].as_str().map(str::to_string).or(old_refresh.map(str::to_string)).ok_or("no refresh token")?;
        Ok(Tokens { client_id: client_id.into(), access, refresh, expires_unix: now_unix() + v["expires_in"].as_i64().unwrap_or(3600) - 60 })
    }

    fn refresh(&mut self) -> bool {
        let Some(t) = self.tokens.clone() else { return false };
        let form = format!("grant_type=refresh_token&refresh_token={}&client_id={}", enc(&t.refresh), enc(&t.client_id));
        match self.token(&form, &t.client_id, Some(&t.refresh)) {
            Ok(n) => { save(&n); self.tokens = Some(n); true }
            Err(e) => {
                crate::modules::log(&format!("spotify: refreshing the sign-in failed ({e})"));
                if e.contains("HTTP 400") || e.contains("HTTP 401") {
                    // revoked: forget it, the heart hides until the user connects again
                    self.tokens = None;
                    let _ = std::fs::remove_file(store_path());
                    let mut s = self.sh.lock().unwrap();
                    s.connected = false;
                    s.track = None;
                    s.status = "Signed out by Spotify. Connect again.".into();
                    drop(s);
                    self.post();
                }
                false
            }
        }
    }

    /// An API call with the access token (refreshed when due or after a 401, once).
    fn api(&mut self, method: &str, path: &str) -> Option<Resp> {
        if self.quiet_until.is_some_and(|t| Instant::now() < t) { return None; }
        if self.tokens.as_ref().is_some_and(|t| now_unix() >= t.expires_unix) && !self.refresh() { return None; }
        let what = path.split('?').next().unwrap_or("").to_string();
        for attempt in 0..2 {
            let t = self.tokens.as_ref()?;
            let h = format!("Authorization: Bearer {}\r\n", t.access);
            let r = match https("api.spotify.com", method, path, &h, &[]) {
                Ok(r) => r,
                Err(e) => { crate::modules::log(&format!("spotify: {method} {what} failed ({e})")); return None; }
            };
            match r.status {
                401 if attempt == 0 => { if !self.refresh() { return None; } }
                429 => {
                    let s = r.retry_after.unwrap_or(30).max(30);
                    crate::modules::log(&format!("spotify: rate limited; waiting {s} s"));
                    self.quiet_until = Some(Instant::now() + Duration::from_secs(s));
                    return None;
                }
                200..=299 => return Some(r),
                s => { crate::modules::log(&format!("spotify: {method} {what} → HTTP {s}")); return None; }
            }
        }
        None
    }

    fn connect(&mut self, client_id: String) {
        if client_id.len() < 16 || !client_id.chars().all(|c| c.is_ascii_alphanumeric()) { return self.status("That doesn't look like a Client ID (32 letters and digits)."); }
        let (Some(v), Some(st)) = (random(48), random(16)) else { return self.status("No random numbers available.") };
        let verifier = b64url(&v);
        let state = b64url(&st);
        use sha2::Digest;
        let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
        // the registered port, or (PKCE allows it) any free loopback port
        let listener = std::net::TcpListener::bind(("127.0.0.1", PORT)).or_else(|_| std::net::TcpListener::bind(("127.0.0.1", 0)));
        let Ok(listener) = listener else { return self.status("Couldn't open the sign-in listener.") };
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(PORT);
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let url = format!("https://accounts.spotify.com/authorize?response_type=code&client_id={}&scope={}&redirect_uri={}&code_challenge_method=S256&code_challenge={}&state={}",
            enc(&client_id), enc(SCOPES), enc(&redirect), challenge, state);
        self.status("Waiting for you to allow access in the browser…");
        crate::shell::open_path(&url);
        let _ = listener.set_nonblocking(true);
        let deadline = Instant::now() + Duration::from_secs(300);
        let code = loop {
            if Instant::now() > deadline { break Err("Timed out. Try again.".to_string()); }
            match listener.accept() {
                Ok((mut sock, _)) => {
                    use std::io::{Read, Write};
                    let _ = sock.set_nonblocking(false);
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = [0u8; 4096];
                    let n = sock.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = req.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
                    if !target.starts_with("/callback") {
                        let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        continue;
                    }
                    let q = target.split_once('?').map(|x| x.1).unwrap_or("");
                    let get = |k: &str| q.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, b)| b.to_string()));
                    let (ok, page) = match (get("code"), get("state"), get("error")) {
                        (Some(c), Some(s), None) if s == state => (Ok(c), "Cosmos Taskbar is connected to Spotify. You can close this tab."),
                        (_, _, Some(_)) => (Err("Access wasn't allowed.".to_string()), "Spotify access wasn't allowed. You can close this tab."),
                        _ => (Err("The answer didn't match this sign-in. Try again.".to_string()), "Something didn't match. Please try again from Cosmos Taskbar."),
                    };
                    let html = format!("<!doctype html><meta charset=utf-8><title>Cosmos Taskbar</title><body style=\"background:#000;color:#fafafa;font:16px 'Segoe UI',sans-serif;display:grid;place-items:center;height:90vh\"><p>{page}</p>");
                    let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len()).as_bytes());
                    break ok;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(200)),
                Err(_) => break Err("The sign-in listener failed.".to_string()),
            }
        };
        drop(listener);
        let code = match code { Ok(c) => c, Err(e) => return self.status(&e) };
        let form = format!("grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}", enc(&code), enc(&redirect), enc(&client_id), verifier);
        match self.token(&form, &client_id, None) {
            Ok(t) => {
                save(&t);
                self.tokens = Some(t);
                { let mut s = self.sh.lock().unwrap(); s.connected = true; s.status = "Connected".into(); }
                crate::modules::log("spotify: connected");
                self.post();
            }
            Err(e) => { crate::modules::log(&format!("spotify: connecting failed ({e})")); self.status(&format!("Couldn't connect: {e}")); }
        }
    }

    fn set_track(&self, t: Option<Track>) { self.sh.lock().unwrap().track = t; self.post(); }

    /// Which track Spotify is playing (by the Web API), and whether it's in Liked Songs.
    fn lookup(&mut self, title: &str) {
        let Some(r) = self.api("GET", "/v1/me/player/currently-playing?additional_types=track") else { return };
        if r.status == 204 || r.body.is_empty() { return self.set_track(None); }
        let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let (Some(uri), Some(name)) = (v["item"]["uri"].as_str(), v["item"]["name"].as_str()) else { return self.set_track(None) };
        // the Web API can lag a second behind the app: accept only the same song
        let (a, b) = (name.to_lowercase(), title.to_lowercase());
        if !(a.contains(&b) || b.contains(&a)) { return self.set_track(None); }
        let Some(c) = self.api("GET", &format!("/v1/me/library/contains?uris={}", enc(uri))) else { return };
        let liked = serde_json::from_slice::<Vec<bool>>(&c.body).ok().and_then(|v| v.first().copied()).unwrap_or(false);
        self.set_track(Some(Track { title: title.to_string(), uri: uri.to_string(), liked }));
    }

    fn toggle(&mut self) {
        let Some(t) = self.sh.lock().unwrap().track.clone() else { return };
        let method = if t.liked { "DELETE" } else { "PUT" };
        if self.api(method, &format!("/v1/me/library?uris={}", enc(&t.uri))).is_some() {
            if let Some(x) = self.sh.lock().unwrap().track.as_mut().filter(|x| x.uri == t.uri) { x.liked = !t.liked; }
            self.post();
        }
    }
}

fn worker(rx: Receiver<Job>, sh: Arc<Mutex<Shared>>, target: isize, msg: u32) {
    crate::power::eco_thread();
    let tokens = load();
    if tokens.is_some() { let mut s = sh.lock().unwrap(); s.connected = true; s.status = "Connected".into(); }
    let mut w = W { tokens, sh, target, msg, quiet_until: None };
    w.post();
    let mut waiting = std::collections::VecDeque::new();
    while let Some(job) = waiting.pop_front().or_else(|| rx.recv().ok()) {
        // track changes: wait a moment (skipping through songs) and keep only the newest
        if matches!(job, Job::Track(_)) {
            std::thread::sleep(Duration::from_millis(1200));
            waiting.extend(rx.try_iter());
            if waiting.iter().any(|j| matches!(j, Job::Track(_))) { continue; }
        }
        match job {
            Job::Connect(id) => w.connect(id),
            Job::Disconnect => {
                w.tokens = None;
                let _ = std::fs::remove_file(store_path());
                { let mut s = w.sh.lock().unwrap(); s.connected = false; s.track = None; s.status = "Not connected".into(); }
                w.post();
            }
            Job::Track(t) => { if w.tokens.is_some() { w.lookup(&t); } }
            Job::Toggle => { if w.tokens.is_some() { w.toggle(); } }
        }
    }
}
