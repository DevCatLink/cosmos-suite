//! Network plumbing: TCP + TLS (rustls with ring; certificate and host-name validation always on)
//! (Phone: no HTTP client; remote content is never fetched by the engine.)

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

/// One TLS configuration for the whole app. Roots: Android's system CA store (incl. the updatable
/// Conscrypt APEX store on Android 14+) plus the Mozilla set as a fallback.
pub fn tls_config() -> Arc<rustls::ClientConfig> {
    CONFIG.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        for dir in ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"] {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                if let Some(der) = std::fs::read_to_string(e.path()).ok().and_then(|t| pem_der(&t)) {
                    let _ = roots.add(rustls::pki_types::CertificateDer::from(der));
                }
            }
        }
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

/// The DER bytes of the first PEM certificate in an Android cacerts file.
fn pem_der(text: &str) -> Option<Vec<u8>> {
    let start = text.find("-----BEGIN CERTIFICATE-----")? + 27;
    let end = text[start..].find("-----END CERTIFICATE-----")? + start;
    let b64: String = text[start..end].chars().filter(|c| !c.is_whitespace()).collect();
    super::util::b64_decode(&b64)
}
