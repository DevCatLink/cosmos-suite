//! OAuth 2.0 for installed apps (RFC 8252): authorization code + PKCE (S256), the system browser and a
//! loopback redirect. Cosmos Mail ships no client ID: the user pastes their own (Google Cloud / Azure app
//! registration) in Settings → Sign-in apps. Refresh tokens go to Credential Manager; access tokens
//! stay in memory only.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::util::{b64url, now, parse_query, pct, rand_id, random, sha256};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Provider { Google, Microsoft }

impl Provider {
    pub fn name(self) -> &'static str { match self { Provider::Google => "Google", Provider::Microsoft => "Microsoft" } }
    fn auth_url(self) -> &'static str {
        match self {
            Provider::Google => "https://accounts.google.com/o/oauth2/v2/auth",
            Provider::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        }
    }
    fn token_url(self) -> &'static str {
        match self {
            Provider::Google => "https://oauth2.googleapis.com/token",
            Provider::Microsoft => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        }
    }
    fn scope(self) -> &'static str {
        match self {
            Provider::Google => "https://mail.google.com/",
            Provider::Microsoft => "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send offline_access",
        }
    }
    /// Google desktop clients accept any loopback port on 127.0.0.1; Azure "Mobile and desktop"
    /// registrations match `http://localhost` with any port.
    fn redirect(self, port: u16) -> String {
        match self { Provider::Google => format!("http://127.0.0.1:{port}"), Provider::Microsoft => format!("http://localhost:{port}") }
    }
}

/// Client registration typed in Settings (the Google client secret comes from Credential Manager).
#[derive(Clone, Default)]
pub struct Client { pub id: String, pub secret: Option<String> }

pub struct Tokens { pub access: String, pub refresh: Option<String>, pub expires_in: i64 }

/// Result channel of a browser sign-in in progress; dropping it cancels the sign-in and closes its listener.
pub struct Pending { pub rx: mpsc::Receiver<Result<Tokens, String>>, cancel: std::sync::Arc<std::sync::atomic::AtomicBool> }

impl Drop for Pending { fn drop(&mut self) { self.cancel.store(true, std::sync::atomic::Ordering::Relaxed); } }

/// Start the browser sign-in on a background thread.
pub fn begin(p: Provider, client: Client, login_hint: String, open_browser: impl Fn(&str) + Send + 'static) -> Pending {
    let (tx, rx) = mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let c2 = cancel.clone();
    std::thread::spawn(move || { let _ = tx.send(run(p, &client, &login_hint, &open_browser, &c2)); });
    Pending { rx, cancel }
}

fn run(p: Provider, client: &Client, hint: &str, open_browser: &dyn Fn(&str), cancel: &std::sync::atomic::AtomicBool) -> Result<Tokens, String> {
    if client.id.trim().is_empty() {
        return Err(format!("Add your own {} client ID first (Settings → Sign-in apps). HOW TO USE.md explains the steps.", p.name()));
    }
    // loopback listeners: IPv4, plus IPv6 on the same port for "localhost" (browsers may try ::1 first)
    let v4 = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Couldn't open a local port for the sign-in: {e}"))?;
    let port = v4.local_addr().map_err(|e| e.to_string())?.port();
    let v6 = TcpListener::bind(("::1", port)).ok();
    let verifier = b64url(&random(48));
    let challenge = b64url(&sha256(verifier.as_bytes()));
    let state = rand_id(16);
    let redirect = p.redirect(port);
    let mut url = format!(
        "{}?client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge={challenge}&code_challenge_method=S256&state={state}",
        p.auth_url(), pct(client.id.trim()), pct(&redirect), pct(p.scope()));
    if !hint.is_empty() { url += &format!("&login_hint={}", pct(hint)); }
    url += match p { Provider::Google => "&access_type=offline&prompt=consent", Provider::Microsoft => "&prompt=select_account" };

    // declared before the channel so it drops after it: then its connection ends the listener threads
    let _unblock = Unblock(port);
    let (tx, rx) = mpsc::channel::<TcpStream>();
    for l in std::iter::once(v4).chain(v6) {
        let tx = tx.clone();
        std::thread::spawn(move || { for s in l.incoming().flatten() { if tx.send(s).is_err() { break; } } });
    }
    open_browser(&url);
    let deadline = Instant::now() + Duration::from_secs(600);
    let code = loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) { return Err("Sign-in cancelled.".into()); }
        if Instant::now() > deadline { return Err("The browser sign-in timed out.".into()); }
        let Ok(mut s) = rx.recv_timeout(Duration::from_millis(500)) else { continue };
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let mut req = Vec::new();
        let mut buf = [0u8; 4096];
        while !req.windows(4).any(|w| w == b"\r\n\r\n") && req.len() < 65536 {
            match s.read(&mut buf) { Ok(0) | Err(_) => break, Ok(n) => req.extend_from_slice(&buf[..n]) }
        }
        let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
        let target = line.split_whitespace().nth(1).unwrap_or("");
        let q = parse_query(target.split_once('?').map(|x| x.1).unwrap_or(""));
        let get = |k: &str| q.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
        if get("state").as_deref() != Some(state.as_str()) {
            respond(&mut s, 404, "Not found", "");
            continue;
        }
        if let Some(err) = get("error") {
            let d = get("error_description").unwrap_or_default();
            respond(&mut s, 200, "Sign-in didn't finish", "You can close this tab and try again in Cosmos Mail.");
            return Err(format!("{} sign-in: {err} {d}", p.name()));
        }
        match get("code") {
            Some(c) => { respond(&mut s, 200, "Cosmos Mail is signed in", "You can close this tab and go back to Cosmos Mail."); break c; }
            None => respond(&mut s, 400, "Missing code", ""),
        }
    };
    let mut form = vec![("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", redirect.as_str()),
        ("client_id", client.id.trim()), ("code_verifier", verifier.as_str())];
    if let Some(sec) = client.secret.as_deref().filter(|s| !s.is_empty()) { form.push(("client_secret", sec)); }
    if p == Provider::Microsoft { form.push(("scope", p.scope())); }
    let v = super::net::post_form(p.token_url(), &form).map_err(|e| e.0)?;
    tokens_of(&v)
}

struct Unblock(u16);
impl Drop for Unblock {
    fn drop(&mut self) {
        for a in [format!("127.0.0.1:{}", self.0), format!("[::1]:{}", self.0)] {
            if let Ok(a) = a.parse() { let _ = TcpStream::connect_timeout(&a, Duration::from_millis(300)); }
        }
    }
}

fn tokens_of(v: &serde_json::Value) -> Result<Tokens, String> {
    let access = v.get("access_token").and_then(|t| t.as_str()).ok_or("the sign-in server sent no access token")?.to_string();
    Ok(Tokens { access, refresh: v.get("refresh_token").and_then(|t| t.as_str()).map(String::from), expires_in: v.get("expires_in").and_then(|e| e.as_i64()).unwrap_or(3600) })
}

fn respond(s: &mut TcpStream, code: u16, title: &str, text: &str) {
    let html = format!("<!doctype html><meta charset=utf-8><title>{title}</title><body style=\"background:#000;color:#f3f3f5;font:16px 'Segoe UI',sans-serif;display:grid;place-items:center;height:90vh\"><div style=\"background:#17171A;border-radius:22px;padding:32px 40px;text-align:center\"><div style=\"font-size:24px;font-weight:600;color:#A9CCFF\">{title}</div><p>{text}</p></div>");
    let _ = write!(s, "HTTP/1.1 {code} OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}", html.len());
    let _ = s.flush();
}

/// Exchange a refresh token for a new access token (and maybe a rotated refresh token).
/// Error `.1` = the saved sign-in was refused (not just offline).
fn refresh(p: Provider, client: &Client, refresh_token: &str) -> Result<Tokens, (String, bool)> {
    let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", refresh_token), ("client_id", client.id.trim())];
    if let Some(sec) = client.secret.as_deref().filter(|s| !s.is_empty()) { form.push(("client_secret", sec)); }
    if p == Provider::Microsoft { form.push(("scope", p.scope())); }
    let v = super::net::post_form(p.token_url(), &form)?;
    tokens_of(&v).map_err(|e| (e, false))
}

/// In-memory access tokens per account: (token, expiry unix time).
fn cache() -> &'static Mutex<HashMap<String, (String, i64)>> {
    static C: OnceLock<Mutex<HashMap<String, (String, i64)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

pub fn remember(account: &str, access: &str, expires_in: i64) {
    cache().lock().unwrap().insert(account.to_string(), (access.to_string(), now() + expires_in - 120));
}

pub fn forget(account: &str) { cache().lock().unwrap().remove(account); }

/// A valid access token for the account, refreshing (and storing a rotated refresh token) when needed.
/// Error `.1` = the user has to sign in again; false when offline or the sign-in server has a problem.
pub fn access_token(account: &str, p: Provider, client: &Client) -> Result<String, (String, bool)> {
    if let Some((t, exp)) = cache().lock().unwrap().get(account) {
        if *exp > now() { return Ok(t.clone()); }
    }
    let target = super::creds::target(account, "refresh");
    let rt = super::creds::load(&target).ok_or(("Sign in again (no saved sign-in for this account).".to_string(), true))?;
    let t = refresh(p, client, &rt).map_err(|(e, refused)| (if refused { format!("Sign in again: {e}") } else { format!("Can't reach the {} sign-in: {e}", p.name()) }, refused))?;
    if let Some(new_rt) = &t.refresh { if new_rt != &rt { let _ = super::creds::store(&target, account, new_rt); } }
    remember(account, &t.access, t.expires_in);
    Ok(t.access)
}
