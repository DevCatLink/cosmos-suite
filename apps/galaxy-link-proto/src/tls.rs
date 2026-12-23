//! TLS 1.3 with self-signed certificates and fingerprint pinning (rustls + ring).
//!
//! Both sides present a certificate. Chains and validity dates are irrelevant here: identity is
//! the certificate's SHA-256 fingerprint, checked against the pairing trust store. Handshake
//! signatures are still verified, so a peer must own the private key of the certificate it shows.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{CertificateError, DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};

use crate::pair::fingerprint;

/// SNI name used by clients (certificates are not checked against it).
pub const SERVER_NAME: &str = "galaxylink";

/// This device's certificate + private key.
#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Identity {
    /// New ECDSA P-256 self-signed certificate (generated once, on first start).
    pub fn generate(device_name: &str) -> Result<Identity, String> {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|e| e.to_string())?;
        let mut params = rcgen::CertificateParams::new(vec![SERVER_NAME.to_string()]).map_err(|e| e.to_string())?;
        params.distinguished_name.push(rcgen::DnType::CommonName, format!("Cosmos Link · {device_name}"));
        let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
        Ok(Identity { cert_der: cert.der().to_vec(), key_der: key.serialize_der() })
    }

    pub fn fingerprint(&self) -> String { fingerprint(&self.cert_der) }

    /// Compact storage form: `u32 BE cert length` + cert + key.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = (self.cert_der.len() as u32).to_be_bytes().to_vec();
        v.extend_from_slice(&self.cert_der);
        v.extend_from_slice(&self.key_der);
        v
    }

    pub fn from_bytes(b: &[u8]) -> Option<Identity> {
        let n = u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as usize;
        let cert = b.get(4..4 + n)?.to_vec();
        let key = b.get(4 + n..)?.to_vec();
        (!cert.is_empty() && !key.is_empty()).then_some(Identity { cert_der: cert, key_der: key })
    }

    fn chain(&self) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
        (vec![CertificateDer::from(self.cert_der.clone())], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.key_der.clone())))
    }
}

/// ring provider: builds everywhere we need (Windows ARM64 via llvm-mingw, Android NDK) without
/// cmake. rustls marks it deprecated only because it lacks post-quantum key exchange.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> { Arc::new(rustls::crypto::ring::default_provider()) }

/// Fingerprint of the peer's certificate on an established connection.
pub fn peer_fingerprint(certs: Option<&[CertificateDer<'_>]>) -> Option<String> {
    certs.and_then(|c| c.first()).map(|c| fingerprint(c.as_ref()))
}

/// Accepts any client certificate that proves key possession. Whether that fingerprint is trusted
/// (or may pair) is decided by the application right after the handshake.
#[derive(Debug)]
struct AnyClientCert(Arc<CryptoProvider>);

impl ClientCertVerifier for AnyClientCert {
    fn root_hint_subjects(&self) -> &[DistinguishedName] { &[] }
    fn verify_client_cert(&self, _end: &CertificateDer<'_>, _im: &[CertificateDer<'_>], _now: UnixTime) -> Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.0.signature_verification_algorithms.supported_schemes() }
}

/// Server certificate check for the phone: pinned fingerprint, or trust-on-first-use while pairing by code.
#[derive(Debug)]
struct PinnedServer { pin: Option<String>, p: Arc<CryptoProvider> }

impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(&self, end: &CertificateDer<'_>, _im: &[CertificateDer<'_>], _sn: &ServerName<'_>, _ocsp: &[u8], _now: UnixTime)
        -> Result<ServerCertVerified, Error>
    {
        match &self.pin {
            Some(fp) if !fingerprint(end.as_ref()).eq_ignore_ascii_case(fp) =>
                Err(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.p.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.p.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> { self.p.signature_verification_algorithms.supported_schemes() }
}

/// TLS 1.3 server (laptop) requiring a client certificate.
pub fn server_config(id: &Identity) -> Result<Arc<rustls::ServerConfig>, String> {
    let p = provider();
    let (chain, key) = id.chain();
    let cfg = rustls::ServerConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13]).map_err(|e| e.to_string())?
        .with_client_cert_verifier(Arc::new(AnyClientCert(p)))
        .with_single_cert(chain, key).map_err(|e| e.to_string())?;
    Ok(Arc::new(cfg))
}

/// TLS 1.3 client (phone, or laptop dialing a phone) presenting its certificate.
/// `pin` = expected server fingerprint; `None` only while pairing by typed code.
pub fn client_config(id: &Identity, pin: Option<&str>) -> Result<Arc<rustls::ClientConfig>, String> {
    let p = provider();
    let (chain, key) = id.chain();
    let cfg = rustls::ClientConfig::builder_with_provider(p.clone())
        .with_protocol_versions(&[&rustls::version::TLS13]).map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedServer { pin: pin.map(str::to_owned), p }))
        .with_client_auth_cert(chain, key).map_err(|e| e.to_string())?;
    Ok(Arc::new(cfg))
}

pub fn server_name() -> ServerName<'static> { ServerName::try_from(SERVER_NAME).expect("valid DNS name") }

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};

    fn connect(server: &Identity, client: &Identity, pin: Option<String>) -> Result<(String, String), String> {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let scfg = server_config(server).unwrap();
        let t = std::thread::spawn(move || -> Option<String> {
            let (s, _) = l.accept().ok()?;
            let conn = rustls::ServerConnection::new(scfg).ok()?;
            let mut tls = rustls::StreamOwned::new(conn, s);
            let mut b = [0u8; 4];
            tls.read_exact(&mut b).ok()?;
            tls.write_all(b"pong").ok()?;
            peer_fingerprint(tls.conn.peer_certificates())
        });
        let ccfg = client_config(client, pin.as_deref())?;
        let conn = rustls::ClientConnection::new(ccfg, server_name()).map_err(|e| e.to_string())?;
        let mut tls = rustls::StreamOwned::new(conn, TcpStream::connect(addr).unwrap());
        tls.write_all(b"ping").map_err(|e| e.to_string())?;
        let mut b = [0u8; 4];
        tls.read_exact(&mut b).map_err(|e| e.to_string())?;
        let server_seen = peer_fingerprint(tls.conn.peer_certificates()).unwrap();
        let client_seen = t.join().unwrap().ok_or("server side failed")?;
        Ok((server_seen, client_seen))
    }

    #[test]
    fn mutual_tls_with_pinning() {
        let laptop = Identity::generate("Galaxy Book S").unwrap();
        let phone = Identity::generate("Z Fold").unwrap();
        let (srv, cli) = connect(&laptop, &phone, Some(laptop.fingerprint())).unwrap();
        assert_eq!(srv, laptop.fingerprint());
        assert_eq!(cli, phone.fingerprint(), "laptop sees the phone certificate");
        // trust on first use (pairing by typed code)
        assert!(connect(&laptop, &phone, None).is_ok());
        // wrong pin: refused
        let other = Identity::generate("Imposter").unwrap();
        assert!(connect(&other, &phone, Some(laptop.fingerprint())).is_err());
    }

    #[test]
    fn identity_storage() {
        let a = Identity::generate("x").unwrap();
        let b = Identity::from_bytes(&a.to_bytes()).unwrap();
        assert_eq!(a.fingerprint(), b.fingerprint());
        assert_eq!(a.key_der, b.key_der);
        assert!(Identity::from_bytes(&[0, 0, 0, 9, 1]).is_none());
    }
}
