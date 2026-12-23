//! Listeners, connections, routing, device auth and rate limiting.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use galaxy_relay::api::{self, ApiError, DeviceEntry, DevicesFile, NewItem, Status};
use galaxy_relay::http::{self, Head};
use galaxy_relay::{ct_eq, now_ms, sha256_hex, valid_id};

use crate::config::Config;
use crate::store::{Store, StoreError};

/// Failed logins from one address before it is blocked.
const MAX_FAILS: u32 = 10;
const FAIL_WINDOW: Duration = Duration::from_secs(600);
const BLOCK: Duration = Duration::from_secs(900);
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const IO_TIMEOUT: Duration = Duration::from_secs(60);
/// Largest body of a single PUT (clients send one 4 MiB chunk per request).
const MAX_PUT: u64 = 64 << 20;
const MAX_JSON_BODY: u64 = 16 * 1024;

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

/// Registered devices, re-read when the file changes (the laptop rewrites it over SSH).
pub struct Devices { path: PathBuf, state: Mutex<(Option<SystemTime>, Instant, Vec<DeviceEntry>)> }

impl Devices {
    pub fn new(path: PathBuf) -> Devices {
        let d = Devices { path, state: Mutex::new((None, Instant::now() - Duration::from_secs(10), Vec::new())) };
        d.refresh(true);
        d
    }

    /// Re-read at most every 2 s, and only when the modification time changed. Returns true when it changed.
    fn refresh(&self, force: bool) -> bool {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !force && g.1.elapsed() < Duration::from_secs(2) { return false; }
        g.1 = Instant::now();
        let mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if !force && mtime == g.0 { return false; }
        g.0 = mtime;
        let parsed = std::fs::read(&self.path).ok().and_then(|b| serde_json::from_slice::<DevicesFile>(&b).ok()).filter(|f| f.validate().is_ok());
        match parsed {
            Some(f) => { eprintln!("devices: {} registered", f.devices.len()); g.2 = f.devices; }
            None if mtime.is_some() => eprintln!("devices: {} is invalid, keeping the previous list", self.path.display()),
            None => g.2.clear(),
        }
        true
    }

    /// Re-read now if the file changed (no 2 s throttle; a stat is cheap and failed logins are rate-limited).
    fn refresh_now(&self) {
        let mtime = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        let changed = self.state.lock().unwrap_or_else(|e| e.into_inner()).0 != mtime;
        if changed { self.refresh(true); }
    }

    fn find(&self, id: &str) -> Option<DeviceEntry> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).2.iter().find(|d| d.id == id).cloned()
    }

    pub fn known(&self, id: &str) -> bool { self.find(id).is_some() }

    pub fn count(&self) -> usize { self.state.lock().unwrap_or_else(|e| e.into_inner()).2.len() }
}

#[derive(Default)]
struct Fails { by_ip: HashMap<IpAddr, (u32, Instant, Option<Instant>)> }

pub struct Server {
    pub cfg: Config,
    pub store: Store,
    pub devices: Devices,
    fails: Mutex<Fails>,
    conns: AtomicUsize,
}

impl Server {
    pub fn new(cfg: Config, store: Store) -> Arc<Server> {
        let devices = Devices::new(cfg.devices_file.clone());
        Arc::new(Server { cfg, store, devices, fails: Mutex::new(Fails::default()), conns: AtomicUsize::new(0) })
    }

    fn blocked(&self, ip: IpAddr) -> bool {
        let mut f = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        match f.by_ip.get(&ip) {
            Some((_, _, Some(until))) if Instant::now() < *until => true,
            Some((_, _, Some(_))) => { f.by_ip.remove(&ip); false }
            _ => false,
        }
    }

    fn failed(&self, ip: IpAddr) {
        let mut f = self.fails.lock().unwrap_or_else(|e| e.into_inner());
        if f.by_ip.len() > 10_000 { f.by_ip.retain(|_, v| v.1.elapsed() < FAIL_WINDOW || v.2.is_some()); }
        let e = f.by_ip.entry(ip).or_insert((0, Instant::now(), None));
        if e.1.elapsed() > FAIL_WINDOW { *e = (0, Instant::now(), None); }
        e.0 += 1;
        if e.0 >= MAX_FAILS && e.2.is_none() {
            e.2 = Some(Instant::now() + BLOCK);
            eprintln!("auth: blocking {ip} for {} min after {} failed logins", BLOCK.as_secs() / 60, e.0);
        }
    }

    /// `Authorization: Bearer <device id>.<token>` -> device id.
    fn auth(&self, h: &Head) -> Option<String> {
        let v = h.header("authorization")?.strip_prefix("Bearer ")?.trim();
        let (id, token) = v.split_once('.')?;
        if !valid_id(id) || token.len() < 32 || token.len() > 128 { return None; }
        self.devices.refresh(false);
        // A device the laptop registered a moment ago: look at the file again right away.
        let d = self.devices.find(id).or_else(|| { self.devices.refresh_now(); self.devices.find(id) });
        // Hash even for unknown ids so timing doesn't tell which ids exist.
        let got = sha256_hex(token.as_bytes());
        let want = d.as_ref().map(|d| d.token_sha256.to_ascii_lowercase()).unwrap_or_else(|| "0".repeat(64));
        (ct_eq(&got, &want) && d.is_some()).then(|| id.to_string())
    }

    // ------------------------------------------------------------------ listeners

    pub fn serve_local(self: &Arc<Self>, l: TcpListener) {
        for s in l.incoming() {
            let Ok(s) = s else { continue };
            let srv = self.clone();
            srv.spawn(move |srv| {
                let peer = s.peer_addr().ok();
                prep(&s);
                srv.connection(Box::new(s), peer, true);
            });
        }
    }

    pub fn serve_lan(self: &Arc<Self>, l: TcpListener, tls: Arc<rustls::ServerConfig>) {
        for s in l.incoming() {
            let Ok(s) = s else { continue };
            let (srv, tls) = (self.clone(), tls.clone());
            srv.spawn(move |srv| {
                let peer = s.peer_addr().ok();
                if peer.is_some_and(|p| srv.blocked(p.ip())) { return; }
                prep(&s);
                let Ok(conn) = rustls::ServerConnection::new(tls) else { return };
                srv.connection(Box::new(rustls::StreamOwned::new(conn, s)), peer, false);
            });
        }
    }

    fn spawn(self: Arc<Self>, f: impl FnOnce(&Arc<Server>) + Send + 'static) {
        if self.conns.fetch_add(1, Ordering::AcqRel) >= self.cfg.max_connections {
            self.conns.fetch_sub(1, Ordering::AcqRel);
            return; // dropping the socket closes it
        }
        let srv = self.clone();
        let ok = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            f(&srv);
            srv.conns.fetch_sub(1, Ordering::AcqRel);
        });
        if ok.is_err() { self.conns.fetch_sub(1, Ordering::AcqRel); }
    }

    /// One connection: requests until the client closes, an error, or the idle timeout.
    fn connection(&self, s: Box<dyn Stream>, peer: Option<SocketAddr>, behind_proxy: bool) {
        let mut r = BufReader::with_capacity(64 * 1024, s);
        loop {
            let head = match http::read_head(&mut r) {
                Ok(Some(h)) => h,
                Ok(None) => return,
                Err(_) => { let _ = respond_json(r.get_mut(), 400, &err("bad request"), true); return; }
            };
            // nginx sets X-Real-IP; only trusted on the loopback listener.
            let ip = if behind_proxy { head.header("x-real-ip").and_then(|v| v.parse().ok()).or(peer.map(|p| p.ip())) } else { peer.map(|p| p.ip()) }
                .unwrap_or(IpAddr::from([0, 0, 0, 0]));
            let close = head.wants_close(true);
            match self.request(&head, &mut r, ip) {
                Ok(keep) if keep && !close => continue,
                _ => return,
            }
        }
    }

    /// Handle one request. Ok(true) = the connection can be reused.
    fn request(&self, h: &Head, r: &mut BufReader<Box<dyn Stream>>, ip: IpAddr) -> io::Result<bool> {
        if h.chunked() { respond_json(r.get_mut(), 411, &err("send Content-Length"), true)?; return Ok(false); }
        let len = match h.content_length() { Ok(l) => l.unwrap_or(0), Err(_) => { respond_json(r.get_mut(), 400, &err("bad Content-Length"), true)?; return Ok(false) } };
        if self.blocked(ip) { respond_json(r.get_mut(), 429, &err("too many failed logins, try again later"), true)?; return Ok(false); }
        let (path, q) = http::split_target(&h.line.1);
        let method = h.line.0.as_str();
        let Some(rest) = path.strip_prefix(api::PREFIX) else {
            return self.reject(r, 404, "not found", len);
        };
        let Some(dev) = self.auth(h) else {
            self.failed(ip);
            return self.reject(r, 401, "unknown device or wrong token", len);
        };
        let parts: Vec<&str> = rest.trim_start_matches('/').split('/').collect();
        match (method, parts.as_slice()) {
            ("GET", ["status"]) => {
                let st = Status {
                    version: env!("CARGO_PKG_VERSION").into(), quota_bytes: self.cfg.quota(), used_bytes: self.store.used(),
                    max_item_bytes: self.cfg.max_item(), expiry_days: self.cfg.expiry_days, accepting: self.store.accepting(), now_ms: now_ms(),
                };
                self.drain(r, len)?;
                respond_json(r.get_mut(), 200, &st, false)
            }
            ("POST", ["items"]) => {
                let Some(body) = self.json_body::<NewItem>(r, len)? else { return Ok(false) };
                if !valid_id(&body.to) || !self.devices.known(&body.to) { return respond_json(r.get_mut(), 404, &err("unknown recipient device"), false); }
                match self.store.create(&dev, &body.to, body.size) {
                    Ok(st) => { eprintln!("item {} created: {} -> {}, {} bytes", st.id, self.name(&dev), self.name(&body.to), body.size); respond_json(r.get_mut(), 201, &st, false) }
                    Err(e) => self.store_err(r, e),
                }
            }
            ("GET", ["items", id]) if valid_id(id) => {
                self.drain(r, len)?;
                match self.store.upload_state(&dev, id) { Ok(st) => respond_json(r.get_mut(), 200, &st, false), Err(e) => self.store_err(r, e) }
            }
            ("PUT", ["items", id]) if valid_id(id) => {
                let Some(offset) = http::query(&q, "offset").and_then(|v| v.parse::<u64>().ok()) else { return self.reject(r, 400, "offset missing", len) };
                if len > MAX_PUT { return self.reject(r, 413, "send at most 64 MiB per request", len); }
                let mut body = r.by_ref().take(len);
                match self.store.put(&dev, id, offset, len, &mut body) {
                    Ok(st) => respond_json(r.get_mut(), 200, &st, false),
                    Err(StoreError::Io(m)) => { eprintln!("item {id}: upload interrupted: {m}"); Ok(false) }
                    Err(e) => { let (c, m) = e.status(); self.reject(r, c, &m, len) }
                }
            }
            ("POST", ["items", id, "done"]) if valid_id(id) => {
                self.drain(r, len)?;
                match self.store.done(&dev, id) {
                    Ok(st) => { eprintln!("item {id} ready for pickup"); respond_json(r.get_mut(), 200, &st, false) }
                    Err(e) => self.store_err(r, e),
                }
            }
            ("GET", ["items", id, "data"]) if valid_id(id) => {
                self.drain(r, len)?;
                let start = http::range_start(h).unwrap_or(0);
                match self.store.open_data(&dev, id, start) {
                    Ok((mut f, size)) => {
                        let n = size - start;
                        let (code, extra) = if http::range_start(h).is_some() {
                            (206, vec![("Content-Range", format!("bytes {start}-{}/{size}", size.saturating_sub(1)))])
                        } else { (200, vec![]) };
                        let w = r.get_mut();
                        http::write_response_head(w, code, "application/octet-stream", n, &extra, false)?;
                        let copied = io::copy(&mut Read::by_ref(&mut f).take(n), w)?;
                        w.flush()?;
                        Ok(copied == n)
                    }
                    Err(e) => self.store_err(r, e),
                }
            }
            ("DELETE", ["items", id]) if valid_id(id) => {
                self.drain(r, len)?;
                match self.store.delete(&dev, id) {
                    Ok(()) => { eprintln!("item {id} removed by {}", self.name(&dev)); http::write_response_head(r.get_mut(), 204, "", 0, &[], false)?; r.get_mut().flush()?; Ok(true) }
                    Err(e) => self.store_err(r, e),
                }
            }
            ("GET", ["poll"]) => {
                self.drain(r, len)?;
                let since = http::query(&q, "since").and_then(|v| v.parse().ok());
                let wait = http::query(&q, "wait").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0).min(api::MAX_WAIT_S);
                let p = self.store.poll(&dev, since, Duration::from_secs(wait));
                respond_json(r.get_mut(), 200, &p, false)
            }
            _ => self.reject(r, 404, "not found", len),
        }
    }

    fn name(&self, id: &str) -> String { self.devices.find(id).map(|d| d.name).unwrap_or_else(|| id[..8.min(id.len())].to_string()) }

    fn store_err(&self, r: &mut BufReader<Box<dyn Stream>>, e: StoreError) -> io::Result<bool> {
        let (c, m) = e.status();
        respond_json(r.get_mut(), c, &err(&m), false)
    }

    /// Error answer; a body we didn't read means the connection can't be reused.
    fn reject(&self, r: &mut BufReader<Box<dyn Stream>>, code: u16, msg: &str, unread: u64) -> io::Result<bool> {
        let small = unread <= MAX_JSON_BODY;
        if small { self.drain(r, unread)?; }
        respond_json(r.get_mut(), code, &err(msg), !small)?;
        Ok(small)
    }

    fn drain(&self, r: &mut BufReader<Box<dyn Stream>>, len: u64) -> io::Result<()> {
        if len > MAX_JSON_BODY { return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected body")); }
        io::copy(&mut r.by_ref().take(len), &mut io::sink())?;
        Ok(())
    }

    fn json_body<T: serde::de::DeserializeOwned>(&self, r: &mut BufReader<Box<dyn Stream>>, len: u64) -> io::Result<Option<T>> {
        if len > MAX_JSON_BODY { respond_json(r.get_mut(), 413, &err("body too large"), true)?; return Ok(None); }
        let mut b = vec![0u8; len as usize];
        r.read_exact(&mut b)?;
        match serde_json::from_slice(&b) {
            Ok(v) => Ok(Some(v)),
            Err(_) => { respond_json(r.get_mut(), 400, &err("bad JSON"), false)?; Ok(None) }
        }
    }
}

fn prep(s: &TcpStream) {
    let _ = s.set_nodelay(true);
    // Applies while waiting for the next request or for upload bytes; a long-poll only writes.
    let _ = s.set_read_timeout(Some(IDLE_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
}

fn err(m: &str) -> ApiError { ApiError { error: m.to_string() } }

fn respond_json<T: serde::Serialize>(w: &mut dyn Stream, code: u16, v: &T, close: bool) -> io::Result<bool> {
    let body = serde_json::to_vec(v)?;
    http::write_response_head(w, code, "application/json", body.len() as u64, &[], close)?;
    w.write_all(&body)?;
    w.flush()?;
    Ok(!close)
}

/// TLS 1.3 config of the LAN listener from the DER files `gen-cert` made (clients pin its fingerprint).
pub fn lan_tls(cfg: &Config) -> Result<Arc<rustls::ServerConfig>, String> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
    let cert = std::fs::read(&cfg.lan_cert).map_err(|e| format!("{}: {e}", cfg.lan_cert.display()))?;
    let key = std::fs::read(&cfg.lan_key).map_err(|e| format!("{}: {e}", cfg.lan_key.display()))?;
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let c = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13]).map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(cert)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(c))
}
