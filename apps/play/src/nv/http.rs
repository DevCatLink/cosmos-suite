//! Minimal HTTP/1.1 GET client for the GameStream API: plain HTTP on 47989 (unpaired requests and
//! the first pairing stages) and HTTPS on 47984 with our client certificate, accepting only the
//! host certificate pinned at pairing time (hosts use self-signed certificates, so there is no
//! CA to check against — the pin is the trust).

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

use super::cert::Identity;

/// What a TLS request trusts and presents.
pub struct Tls<'a> { pub id: &'a Identity, pub server_cert: &'a [u8] }

#[derive(Debug)]
struct Pinned { cert: Vec<u8>, provider: Arc<CryptoProvider> }

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(&self, ee: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime)
        -> Result<ServerCertVerified, rustls::Error> {
        if ee.as_ref() == self.cert.as_slice() { Ok(ServerCertVerified::assertion()) }
        else { Err(rustls::Error::General("the host's certificate changed (pair again)".into())) }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.provider.signature_verification_algorithms.supported_schemes() }
}

#[allow(deprecated)] // ring provider: fine for TLS to a pinned LAN host
fn tls_config(t: &Tls) -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Pinned { cert: t.server_cert.to_vec(), provider: provider.clone() });
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12]).map_err(|e| e.to_string())?
        .dangerous().with_custom_certificate_verifier(verifier)
        .with_client_auth_cert(vec![CertificateDer::from(t.id.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(t.id.key_pkcs8.clone())))
        .map_err(|e| format!("client certificate: {e}"))?;
    Ok(Arc::new(cfg))
}

fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs: Vec<_> = (host.trim_matches(|c| c == '[' || c == ']'), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let mut last = format!("{host}: no address");
    for a in addrs {
        match TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(timeout));
                let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = format!("{host}:{port}: {e}"),
        }
    }
    Err(last)
}

/// GET `path` (with query) and return the body. Non-200 HTTP status is an error.
pub fn get(host: &str, port: u16, path: &str, tls: Option<Tls>, timeout: Duration) -> Result<Vec<u8>, String> {
    let tcp = connect(host, port, timeout)?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nUser-Agent: GalaxyPlay/1\r\nConnection: close\r\n\r\n");
    match tls {
        None => exchange(tcp, req.as_bytes()),
        Some(t) => {
            let ip_or_name = host.trim_matches(|c| c == '[' || c == ']').to_string();
            let name = ServerName::try_from(ip_or_name).map_err(|e| e.to_string())?;
            let conn = rustls::ClientConnection::new(tls_config(&t)?, name).map_err(|e| e.to_string())?;
            exchange(rustls::StreamOwned::new(conn, tcp), req.as_bytes())
        }
    }
}

fn exchange<S: Read + Write>(mut s: S, req: &[u8]) -> Result<Vec<u8>, String> {
    s.write_all(req).map_err(io_err)?;
    s.flush().map_err(io_err)?;
    // headers
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(p) = find(&buf, b"\r\n\r\n") { break p; }
        let n = s.read(&mut chunk).map_err(io_err)?;
        if n == 0 { return Err("the host closed the connection".into()); }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 1 << 20 { return Err("bad HTTP answer".into()); }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut body = buf[head_end + 4..].to_vec();
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let header = |name: &str| head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    });
    let chunked = header("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    if let Some(len) = header("content-length").and_then(|v| v.parse::<usize>().ok()) {
        while body.len() < len {
            let n = s.read(&mut chunk).map_err(io_err)?;
            if n == 0 { return Err("the host closed the connection".into()); }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len);
    } else {
        // until close (a missing TLS close_notify at the end is fine here)
        loop {
            match s.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => body.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(io_err(e)),
            }
        }
        if chunked { body = dechunk(&body); }
    }
    if status != 200 { return Err(format!("HTTP {status} from the host")); }
    Ok(body)
}

fn dechunk(b: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut p = 0;
    while let Some(e) = b.get(p..).and_then(|r| find(r, b"\r\n")) {
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[p..p + e]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        p += e + 2;
        if size == 0 || size > b.len() - p { break; }
        out.extend_from_slice(&b[p..p + size]);
        p += size + 2;
    }
    out
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> { h.windows(n.len()).position(|w| w == n) }

fn io_err(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => "the host didn't answer in time".into(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks() {
        assert_eq!(dechunk(b"3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n"), b"abcde");
        assert_eq!(dechunk(b"3\r\nabc"), b"abc"); // cut off right after the data
        assert_eq!(dechunk(b"ffffffffffffffff\r\nabc"), b""); // a length that would overflow
    }

    #[test]
    fn body_cut_short_is_an_error() {
        struct S(std::io::Cursor<&'static [u8]>);
        impl Read for S { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { self.0.read(b) } }
        impl Write for S { fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { Ok(b.len()) } fn flush(&mut self) -> std::io::Result<()> { Ok(()) } }
        let ask = |a: &'static [u8]| exchange(S(std::io::Cursor::new(a)), b"");
        assert_eq!(ask(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc").unwrap(), b"abc");
        assert!(ask(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc").is_err());
        assert!(ask(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").is_err());
    }
}
