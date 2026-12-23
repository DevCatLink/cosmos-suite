//! Blocking HTTPS client for the daemon. One keep-alive connection; LAN first, public URL second.
//!
//! * LAN (`Access::lan`): TLS 1.3 to the server's self-signed certificate, accepted only if its
//!   SHA-256 equals `Access::lan_fp` (learned over SSH, so it can't be spoofed).
//! * Public (`Access::public_url`): normal Web PKI validation (Let's Encrypt via nginx) with
//!   Mozilla's root list compiled in, so it works the same on Windows and Android.
//! * Plain `http://` is accepted only for loopback hosts (tests).

use std::io::{self, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::api::{ApiError, NewItem, Poll, Status, UploadState};
use crate::http::{self, Head};

/// What a device needs to talk to the relay. The token is secret (stored in the app's private data).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Access {
    pub device_id: String,
    pub token: String,
    /// "192.168.1.10:47851" or "" (no LAN listener).
    #[serde(default)]
    pub lan: String,
    #[serde(default)]
    pub lan_fp: String,
    /// "https://relay.example.org" (may carry a path prefix, e.g. ".../relay").
    #[serde(default)]
    pub public_url: String,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Access {{ device_id: {}, lan: {}, public_url: {} }}", self.device_id, self.lan, self.public_url)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Route { Lan, Public }

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Couldn't reach the server (offline, DNS, TLS, timeout).
    Net(String),
    /// The server answered with an error.
    Api(u16, String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Net(m) => write!(f, "relay server not reachable ({m})"),
            Error::Api(401, _) => write!(f, "the relay server doesn't know this device yet"),
            Error::Api(c, m) => write!(f, "relay server: {m} ({c})"),
        }
    }
}

impl From<io::Error> for Error { fn from(e: io::Error) -> Self { Error::Net(e.to_string()) } }

pub type Result<T> = std::result::Result<T, Error>;

trait Stream: Read + Write + Send {
    /// The socket that is actually read. Read timeouts must be set here: on Windows a timeout set
    /// on a clone doesn't reach it, and the long-poll would end after the connect timeout.
    fn sock(&self) -> &TcpStream;
}
impl Stream for TcpStream { fn sock(&self) -> &TcpStream { self } }
impl Stream for rustls::StreamOwned<rustls::ClientConnection, TcpStream> { fn sock(&self) -> &TcpStream { &self.sock } }

struct Conn { r: BufReader<Box<dyn Stream>>, tcp: TcpStream, host: String, prefix: String, route: Route, used: bool }

pub struct Client {
    pub access: Access,
    /// Allowed to use the public URL (false = home network only).
    pub allow_public: bool,
    conn: Option<Conn>,
    /// Route of the last successful request.
    pub route: Option<Route>,
    pub lan_timeout: Duration,
}

/// Parsed `https://host[:port][/prefix]`.
fn parse_url(u: &str) -> Option<(bool, String, u16, String)> {
    let (tls, rest) = if let Some(r) = u.strip_prefix("https://") { (true, r) } else { (false, u.strip_prefix("http://")?) };
    let (hostport, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{}", p.trim_end_matches('/')))).unwrap_or((rest, String::new()));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') || h.ends_with(']') => (h.to_string(), p.parse().ok()?),
        _ => (hostport.to_string(), if tls { 443 } else { 80 }),
    };
    if host.is_empty() { return None; }
    let path = if path == "/" { String::new() } else { path };
    Some((tls, host, port, path))
}

#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> { Arc::new(rustls::crypto::ring::default_provider()) }

/// The LAN certificate is self-signed: identity = its pinned SHA-256.
#[derive(Debug)]
struct Pinned { fp: String, p: Arc<CryptoProvider> }

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, end: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if crate::ct_eq(&crate::cert_fingerprint(end.as_ref()), &self.fp.to_ascii_lowercase()) { Ok(ServerCertVerified::assertion()) }
        else { Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure)) }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.p.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.p.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.p.signature_verification_algorithms.supported_schemes() }
}

fn tls_stream(tcp: TcpStream, cfg: Arc<rustls::ClientConfig>, sni: &str) -> io::Result<Box<dyn Stream>> {
    let name = ServerName::try_from(sni.to_string()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad host name"))?;
    let conn = rustls::ClientConnection::new(cfg, name).map_err(io::Error::other)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    // Finish the handshake now so certificate errors surface as connect errors.
    while s.conn.is_handshaking() { s.conn.complete_io(&mut s.sock)?; }
    Ok(Box::new(s))
}

fn connect_any(addrs: &[SocketAddr], timeout: Duration) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for a in addrs {
        match TcpStream::connect_timeout(a, timeout) {
            Ok(s) => { let _ = s.set_nodelay(true); return Ok(s); }
            Err(e) => last = e,
        }
    }
    Err(last)
}

impl Client {
    pub fn new(access: Access) -> Client {
        Client { access, allow_public: true, conn: None, route: None, lan_timeout: Duration::from_millis(1500) }
    }

    /// Drop the connection (network changed).
    pub fn reset(&mut self) { self.conn = None; }

    /// Open the connection now (if there is none), so [`Client::interrupter`] has something to cut.
    pub fn connect(&mut self) -> Result<()> {
        if self.conn.is_none() { self.conn = Some(self.open()?); }
        Ok(())
    }

    /// A handle another thread can `shutdown()` to end a running long-poll at once.
    pub fn interrupter(&self) -> Option<TcpStream> { self.conn.as_ref().and_then(|c| c.tcp.try_clone().ok()) }

    fn open(&mut self) -> Result<Conn> {
        let mut why = Vec::new();
        if !self.access.lan.is_empty() && !self.access.lan_fp.is_empty() {
            match self.open_lan() { Ok(c) => return Ok(c), Err(e) => why.push(format!("home network: {e}")) }
        }
        if self.allow_public && !self.access.public_url.is_empty() {
            match self.open_public() { Ok(c) => return Ok(c), Err(e) => why.push(format!("internet: {e}")) }
        }
        if why.is_empty() { why.push("no route configured".into()); }
        Err(Error::Net(why.join("; ")))
    }

    fn open_lan(&self) -> io::Result<Conn> {
        let addr: SocketAddr = self.access.lan.parse().map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad LAN address"))?;
        let tcp = connect_any(&[addr], self.lan_timeout)?;
        tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
        let p = provider();
        let cfg = rustls::ClientConfig::builder_with_provider(p.clone())
            .with_protocol_versions(&[&rustls::version::TLS13]).map_err(io::Error::other)?
            .dangerous().with_custom_certificate_verifier(Arc::new(Pinned { fp: self.access.lan_fp.clone(), p }))
            .with_no_client_auth();
        let s = tls_stream(tcp.try_clone()?, Arc::new(cfg), "galaxy-relay")?;
        Ok(Conn { r: BufReader::with_capacity(64 * 1024, s), tcp, host: self.access.lan.clone(), prefix: String::new(), route: Route::Lan, used: false })
    }

    fn open_public(&self) -> io::Result<Conn> {
        let (tls, host, port, prefix) = parse_url(&self.access.public_url).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "bad server URL"))?;
        let addrs: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs()?.collect();
        if !tls && !addrs.iter().all(|a| a.ip().is_loopback()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "the server URL must use https"));
        }
        let tcp = connect_any(&addrs, Duration::from_secs(8))?;
        tcp.set_read_timeout(Some(Duration::from_secs(20)))?;
        let s: Box<dyn Stream> = if tls {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let cfg = rustls::ClientConfig::builder_with_provider(provider())
                .with_safe_default_protocol_versions().map_err(io::Error::other)?
                .with_root_certificates(roots).with_no_client_auth();
            tls_stream(tcp.try_clone()?, Arc::new(cfg), &host)?
        } else { Box::new(tcp.try_clone()?) };
        let hosthdr = if (tls && port == 443) || (!tls && port == 80) { host } else { format!("{host}:{port}") };
        Ok(Conn { r: BufReader::with_capacity(64 * 1024, s), tcp, host: hosthdr, prefix, route: Route::Public, used: false })
    }

    /// Send one request and read the response head. A reused connection that fails before any
    /// answer (the server closed it while idle) is retried once on a fresh connection.
    fn exchange(&mut self, method: &str, path: &str, extra: &[(&str, String)], body: &[u8], read_timeout: Duration) -> Result<Head> {
        // A long-poll that fails is not retried here: it may have been cut on purpose (see `interrupter`).
        let attempts = if path.starts_with("/v1/poll") && path.contains("since=") { 1 } else { 2 };
        for attempt in 0..attempts {
            if self.conn.is_none() { self.conn = Some(self.open()?); }
            let c = self.conn.as_mut().unwrap();
            let reused = c.used;
            c.used = true;
            let _ = c.r.get_ref().sock().set_read_timeout(Some(read_timeout));
            let mut req = format!("{method} {}{path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {}.{}\r\nContent-Length: {}\r\nUser-Agent: galaxy-relay/{}\r\n",
                c.prefix, c.host, self.access.device_id, self.access.token, body.len(), env!("CARGO_PKG_VERSION"));
            for (k, v) in extra { req.push_str(&format!("{k}: {v}\r\n")); }
            req.push_str("\r\n");
            let sent = (|| -> io::Result<()> {
                let w = c.r.get_mut();
                w.write_all(req.as_bytes())?;
                w.write_all(body)?;
                w.flush()
            })();
            let head = sent.and_then(|_| http::read_head(&mut c.r)).and_then(|h| h.ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed")));
            match head {
                Ok(h) => { self.route = Some(c.route); return Ok(h); }
                Err(e) => {
                    self.conn = None;
                    if !(reused && attempt + 1 < attempts) { return Err(e.into()); }
                }
            }
        }
        Err(Error::Net("connection failed".into()))
    }

    fn body(&mut self, h: &Head, max: u64) -> Result<Vec<u8>> {
        let c = self.conn.as_mut().ok_or_else(|| Error::Net("no connection".into()))?;
        let mut out = Vec::new();
        let res = if h.chunked() {
            http::Chunked::new(&mut c.r).take(max + 1).read_to_end(&mut out).map(|_| ())
        } else {
            let n = h.content_length().map_err(Error::from)?.unwrap_or(0);
            if n > max { return Err(Error::Net("response too large".into())); }
            out.resize(n as usize, 0);
            c.r.read_exact(&mut out)
        };
        if let Err(e) = res { self.conn = None; return Err(e.into()); }
        if out.len() as u64 > max { self.conn = None; return Err(Error::Net("response too large".into())); }
        if h.wants_close(false) || h.chunked() { self.conn = None; }
        Ok(out)
    }

    fn call<T: DeserializeOwned>(&mut self, method: &str, path: &str, body: &[u8], wait: Duration) -> Result<T> {
        let h = self.exchange(method, path, &[("Content-Type", "application/json".into())], body, wait + Duration::from_secs(30))?;
        let code: u16 = h.line.1.parse().unwrap_or(0);
        let b = self.body(&h, 8 << 20)?;
        if !(200..300).contains(&code) {
            let msg = serde_json::from_slice::<ApiError>(&b).map(|e| e.error).unwrap_or_else(|_| http::reason(code).to_string());
            return Err(Error::Api(code, msg));
        }
        let b = if b.is_empty() { b"null".to_vec() } else { b };
        serde_json::from_slice(&b).map_err(|e| Error::Net(format!("bad answer: {e}")))
    }

    pub fn status(&mut self) -> Result<Status> { self.call("GET", "/v1/status", &[], Duration::ZERO) }

    pub fn create(&mut self, to: &str, size: u64) -> Result<UploadState> {
        let b = serde_json::to_vec(&NewItem { to: to.into(), size }).unwrap_or_default();
        self.call("POST", "/v1/items", &b, Duration::ZERO)
    }

    pub fn upload_state(&mut self, id: &str) -> Result<UploadState> { self.call("GET", &format!("/v1/items/{id}"), &[], Duration::ZERO) }

    pub fn put(&mut self, id: &str, offset: u64, data: &[u8]) -> Result<UploadState> {
        let h = self.exchange("PUT", &format!("/v1/items/{id}?offset={offset}"), &[("Content-Type", "application/octet-stream".into())], data, Duration::from_secs(60))?;
        let code: u16 = h.line.1.parse().unwrap_or(0);
        let b = self.body(&h, 1 << 20)?;
        if code != 200 {
            let msg = serde_json::from_slice::<ApiError>(&b).map(|e| e.error).unwrap_or_default();
            return Err(Error::Api(code, msg));
        }
        serde_json::from_slice(&b).map_err(|e| Error::Net(format!("bad answer: {e}")))
    }

    pub fn done(&mut self, id: &str) -> Result<UploadState> { self.call("POST", &format!("/v1/items/{id}/done"), &[], Duration::ZERO) }

    pub fn delete(&mut self, id: &str) -> Result<()> {
        let _: Option<serde_json::Value> = self.call("DELETE", &format!("/v1/items/{id}"), &[], Duration::ZERO)?;
        Ok(())
    }

    /// Long-poll (wait = 0: answer at once).
    pub fn poll(&mut self, since: Option<u64>, wait_s: u64) -> Result<Poll> {
        let q = match since { Some(s) => format!("/v1/poll?since={s}&wait={wait_s}"), None => format!("/v1/poll?wait={wait_s}") };
        self.call("GET", &q, &[], Duration::from_secs(wait_s))
    }

    /// Stream an item's sealed bytes from `start` into `sink` (in pieces of any size).
    /// Returns the number of bytes delivered; a dropped connection returns what arrived as an error.
    pub fn download(&mut self, id: &str, start: u64, sink: &mut dyn FnMut(&[u8]) -> io::Result<()>) -> Result<u64> {
        let range = [("Range", format!("bytes={start}-"))];
        let h = self.exchange("GET", &format!("/v1/items/{id}/data"), &range, &[], Duration::from_secs(60))?;
        let code: u16 = h.line.1.parse().unwrap_or(0);
        if code != 200 && code != 206 {
            let b = self.body(&h, 1 << 20)?;
            let msg = serde_json::from_slice::<ApiError>(&b).map(|e| e.error).unwrap_or_default();
            return Err(Error::Api(code, msg));
        }
        if code == 200 && start > 0 { self.conn = None; return Err(Error::Net("server ignored the resume point".into())); }
        let n = h.content_length().map_err(Error::from)?.ok_or_else(|| Error::Net("no length".into()))?;
        let c = self.conn.as_mut().unwrap();
        let mut left = n;
        let mut buf = vec![0u8; 256 * 1024];
        while left > 0 {
            let want = left.min(buf.len() as u64) as usize;
            let got = match c.r.read(&mut buf[..want]) {
                Ok(0) => { self.conn = None; return Err(Error::Net("download interrupted".into())); }
                Ok(g) => g,
                Err(e) => { self.conn = None; return Err(e.into()); }
            };
            if let Err(e) = sink(&buf[..got]) { self.conn = None; return Err(Error::Net(format!("saving failed: {e}"))); }
            left -= got as u64;
        }
        if h.wants_close(false) { self.conn = None; }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_url;
    #[test]
    fn urls() {
        assert_eq!(parse_url("https://relay.example.org"), Some((true, "relay.example.org".into(), 443, String::new())));
        assert_eq!(parse_url("https://www.example.org/relay/"), Some((true, "www.example.org".into(), 443, "/relay".into())));
        assert_eq!(parse_url("https://x.org:8443/r"), Some((true, "x.org".into(), 8443, "/r".into())));
        assert_eq!(parse_url("http://127.0.0.1:47850"), Some((false, "127.0.0.1".into(), 47850, String::new())));
        assert_eq!(parse_url("ftp://x"), None);
    }
}
