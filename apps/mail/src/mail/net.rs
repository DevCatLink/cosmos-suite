//! Network plumbing: TCP + TLS (rustls with ring; certificate and host-name validation always on)
//! and a tiny HTTPS client for OAuth token requests and (opt-in) remote images.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::ServerName;

/// How a server expects encryption: implicit TLS (993/465) or plain + STARTTLS (143/587).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Security { #[default] Tls, StartTls }

impl Security {
    pub fn label(self) -> &'static str { match self { Security::Tls => "SSL/TLS", Security::StartTls => "STARTTLS" } }
}

static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();

/// One TLS configuration for the whole app. Roots: the Windows certificate store plus the Mozilla
/// set (Windows fills its root store lazily, so a fresh PC may not list every common root yet).
pub fn tls_config() -> Arc<rustls::ClientConfig> {
    CONFIG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        for c in rustls_native_certs::load_native_certs().certs { let _ = roots.add(c); }
        // ring has no post-quantum key exchange; aws-lc-rs would need CMake/NASM for ARM64 Windows
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    }).clone()
}

/// A connection that may start plain and be upgraded with STARTTLS.
pub enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Conn {
    pub fn is_tls(&self) -> bool { matches!(self, Conn::Tls(_)) }

    pub fn tcp(&self) -> &TcpStream {
        match self { Conn::Plain(s) => s, Conn::Tls(t) => &t.sock }
    }

    /// Wrap the socket in TLS (after STARTTLS, or right away for implicit TLS).
    pub fn upgrade(self, host: &str) -> io::Result<Conn> {
        let sock = match self { Conn::Plain(s) => s, t @ Conn::Tls(_) => return Ok(t) };
        let name = ServerName::try_from(host.to_string()).map_err(|_| io::Error::other("invalid server name"))?;
        let conn = rustls::ClientConnection::new(tls_config(), name).map_err(io::Error::other)?;
        let mut s = rustls::StreamOwned::new(conn, sock);
        // finish the handshake now so certificate errors surface here with a clear message
        while s.conn.is_handshaking() {
            s.conn.complete_io(&mut s.sock).map_err(|e| io::Error::new(e.kind(), format!("TLS: {e}")))?;
        }
        Ok(Conn::Tls(Box::new(s)))
    }

    pub fn set_timeout(&self, d: Option<Duration>) {
        let _ = self.tcp().set_read_timeout(d);
        let _ = self.tcp().set_write_timeout(d.map(|d| d.max(Duration::from_secs(30))));
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self { Conn::Plain(s) => s.read(buf), Conn::Tls(t) => t.read(buf) }
    }
}

impl Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self { Conn::Plain(s) => s.write(buf), Conn::Tls(t) => t.write(buf) }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self { Conn::Plain(s) => s.flush(), Conn::Tls(t) => t.flush() }
    }
}

/// Open a TCP connection (tries every resolved address) with a connect timeout.
pub fn connect_tcp(host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let mut last = io::Error::other(format!("can't resolve {host}"));
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Connect and (for implicit TLS) do the handshake.
pub fn connect(host: &str, port: u16, sec: Security) -> io::Result<Conn> {
    let tcp = connect_tcp(host, port, Duration::from_secs(15))?;
    let c = Conn::Plain(tcp);
    match sec { Security::Tls => c.upgrade(host), Security::StartTls => Ok(c) }
}

// ---------------------------------------------------------------- HTTP(S)

pub struct Response { pub status: u16, pub headers: Vec<(String, String)>, pub body: Vec<u8> }

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

struct Url { tls: bool, host: String, port: u16, path: String }

fn parse_url(url: &str) -> Option<Url> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") { (true, r) } else { (false, url.strip_prefix("http://")?) };
    let (hostport, path) = match rest.find(['/', '?', '#']) { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
    let path = path.split('#').next().unwrap_or("/");
    let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
    // a space or line break in a link from a mail must not end up in the request line as it is
    let path: String = path.chars().map(|c| if c <= ' ' || c == '\u{7f}' || !c.is_ascii() { super::util::pct(&c.to_string()) } else { c.to_string() }).collect();
    let hostport = hostport.rsplit('@').next()?; // never send userinfo
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') || h.ends_with(']') => match p.parse() { Ok(p) => (h, p), Err(_) => (hostport, 0) },
        _ => (hostport, 0),
    };
    let port = if port == 0 { if tls { 443 } else { 80 } } else { port };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() || host.contains(|c: char| c.is_control() || c.is_whitespace()) { return None; }
    Some(Url { tls, host, port, path })
}

impl Url {
    /// Host header: brackets for IPv6, the port only when it isn't the usual one.
    fn host_header(&self) -> String {
        let h = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        if self.port == if self.tls { 443 } else { 80 } { h } else { format!("{h}:{}", self.port) }
    }

    /// Where a redirect from here leads.
    fn join(&self, loc: &str) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        let low = loc.get(..8).unwrap_or(loc).to_ascii_lowercase();
        if low.starts_with("https://") { return format!("https://{}", &loc[8..]); }
        if low.starts_with("http://") { return format!("http://{}", &loc[7..]); }
        if loc.starts_with("//") { return format!("{scheme}:{loc}"); }
        let base = format!("{scheme}://{}", self.host_header());
        if loc.starts_with('/') { return format!("{base}{loc}"); }
        let path = self.path.split('?').next().unwrap_or("/");
        if loc.starts_with('?') { return format!("{base}{path}{loc}"); }
        format!("{base}{}{loc}", &path[..path.rfind('/').map_or(0, |i| i + 1)])
    }
}

/// One HTTP/1.1 request with `Connection: close`. Follows up to 4 redirects for GET.
/// `max` caps the body size. Plain http is only allowed when `allow_http` (remote images).
pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<(&str, &[u8])>, max: usize, allow_http: bool) -> Result<Response, String> {
    let mut url = url.to_string();
    // the socket timeouts only cover one read each: a server that drips bytes ends here
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    for _ in 0..5 {
        let u = parse_url(&url).ok_or("bad URL")?;
        if !u.tls && !allow_http { return Err("only https is allowed here".into()); }
        let mut conn = connect(&u.host, u.port, if u.tls { Security::Tls } else { Security::StartTls }).map_err(|e| e.to_string())?;
        conn.set_timeout(Some(Duration::from_secs(30)));
        let mut req = format!("{method} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: GalaxyMail/1.0\r\nAccept: */*\r\n", u.path, u.host_header());
        for (k, v) in headers { req += &format!("{k}: {v}\r\n"); }
        if let Some((ct, b)) = body { req += &format!("Content-Type: {ct}\r\nContent-Length: {}\r\n", b.len()); }
        req += "\r\n";
        let mut out = req.into_bytes();
        if let Some((_, b)) = body { out.extend_from_slice(b); }
        conn.write_all(&out).and_then(|_| conn.flush()).map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            if std::time::Instant::now() > deadline { return Err("the server is too slow".into()); }
            match conn.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => { raw.extend_from_slice(&buf[..n]); if raw.len() > max + 65536 { return Err("response too large".into()); } }
                // servers that close without TLS close_notify: keep what arrived
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        let resp = parse_response(&raw)?;
        if method == "GET" && matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = resp.header("location") {
                url = u.join(loc);
                continue;
            }
        }
        if resp.body.len() > max { return Err("response too large".into()); }
        return Ok(resp);
    }
    Err("too many redirects".into())
}

fn parse_response(raw: &[u8]) -> Result<Response, String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("incomplete HTTP response")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or("bad HTTP status")?;
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
    let mut body = raw[end + 4..].to_vec();
    let chunked = headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    if chunked { body = dechunk(&body); }
    Ok(Response { status, headers, body })
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let Some(le) = b[i..].windows(2).position(|w| w == b"\r\n") else { break };
        let line = String::from_utf8_lossy(&b[i..i + le]);
        let n = usize::from_str_radix(line.split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        i += le + 2;
        // (the size comes from the server: it may be anything up to usize::MAX)
        if n == 0 || n > b.len() - i { break; }
        out.extend_from_slice(&b[i..i + n]);
        i += n + 2;
    }
    out
}

/// POST an urlencoded form and parse the JSON answer (OAuth token endpoint).
/// Error `.1` = the server looked at the request and refused it (not a network or server problem).
pub fn post_form(url: &str, form: &[(&str, &str)]) -> Result<serde_json::Value, (String, bool)> {
    let body: String = form.iter().map(|(k, v)| format!("{}={}", super::util::pct(k), super::util::pct(v))).collect::<Vec<_>>().join("&");
    let r = request("POST", url, &[("Accept", "application/json")], Some(("application/x-www-form-urlencoded", body.as_bytes())), 1 << 20, false).map_err(|e| (e, false))?;
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|_| (format!("HTTP {} from the sign-in server", r.status), false))?;
    if r.status >= 400 {
        let msg = v.get("error_description").or_else(|| v.get("error")).and_then(|e| e.as_str()).unwrap_or("error");
        return Err((format!("{msg} (HTTP {})", r.status), matches!(r.status, 400 | 401 | 403)));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls() {
        let u = parse_url("https://example.com:8443/a/b?x=1#frag").unwrap();
        assert_eq!((u.tls, u.host.as_str(), u.port, u.path.as_str()), (true, "example.com", 8443, "/a/b?x=1"));
        let u = parse_url("http://img.example.org?x").unwrap();
        assert_eq!((u.port, u.path.as_str()), (80, "/?x"));
        assert_eq!(dechunk(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"), b"abcde");
        assert_eq!(dechunk(b"3\r\nabc\r\nffffffffffffffff\r\nde"), b"abc");
        assert_eq!(parse_url("http://x.y/a b\r\nEvil: 1").unwrap().path, "/a%20b%0D%0AEvil:%201");
        assert!(parse_url("http://x.y\r\nEvil/").is_none());
    }
    #[test]
    fn redirects() {
        let u = parse_url("https://example.com:8443/a/b?x=1").unwrap();
        assert_eq!(u.join("/c"), "https://example.com:8443/c");
        assert_eq!(u.join("c.png"), "https://example.com:8443/a/c.png");
        assert_eq!(u.join("//cdn.example.org/c"), "https://cdn.example.org/c");
        assert_eq!(u.join("HTTP://other.org/"), "http://other.org/");
        assert_eq!(parse_url("https://example.com/").unwrap().host_header(), "example.com");
    }
}
