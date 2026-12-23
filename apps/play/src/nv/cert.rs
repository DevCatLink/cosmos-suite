//! Cosmos Play's client identity for GameStream/Sunshine: an RSA-2048 key and a self-signed
//! X.509 certificate (SHA-256), created once and kept in %LOCALAPPDATA%\GalaxyStudio\Play\.
//! The host remembers this certificate when pairing; every HTTPS request presents it.
//! Also: the small DER helpers pairing needs (a certificate's signature bytes, RSA sign/verify).

use std::path::Path;
use std::sync::Arc;

use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

use crate::sys::shell::write_file;

pub struct Identity {
    pub cert_pem: String,
    pub cert_der: Vec<u8>,
    /// PKCS#8 DER of the RSA private key.
    pub key_pkcs8: Vec<u8>,
}

impl Identity {
    /// Load the saved identity or make a new one (can take about a second).
    pub fn load_or_create(dir: &Path) -> Result<Arc<Identity>, String> {
        let (cp, kp) = (dir.join("client.pem"), dir.join("client.key"));
        let (c, k) = (std::fs::read(&cp), std::fs::read(&kp));
        // there but unreadable right now (locked, no access): a new identity would undo every pairing
        for r in [&c, &k] {
            if let Err(e) = r { if e.kind() != std::io::ErrorKind::NotFound { return Err(format!("reading the client certificate: {e}")); } }
        }
        if let (Ok(c), Ok(k)) = (c, k) {
            let (c, k) = (String::from_utf8_lossy(&c).into_owned(), String::from_utf8_lossy(&k).into_owned());
            if let (Ok(cd), Ok(kd)) = (pem::parse(&c), pem::parse(&k)) {
                return Ok(Arc::new(Identity { cert_pem: c, cert_der: cd.contents().to_vec(), key_pkcs8: kd.contents().to_vec() }));
            }
        }
        let id = Self::generate()?;
        let _ = std::fs::create_dir_all(dir);
        let key_pem = pem::encode(&pem::Pem::new("PRIVATE KEY", id.key_pkcs8.clone()));
        write_file(&kp, key_pem.as_bytes()).map_err(|e| format!("saving the client key: {e}"))?;
        write_file(&cp, id.cert_pem.as_bytes()).map_err(|e| format!("saving the client certificate: {e}"))?;
        Ok(Arc::new(id))
    }

    fn generate() -> Result<Identity, String> {
        use rsa::pkcs8::EncodePrivateKey;
        let key = rsa::RsaPrivateKey::new(&mut rand_core::OsRng, 2048).map_err(|e| format!("RSA key: {e}"))?;
        let der = key.to_pkcs8_der().map_err(|e| format!("RSA key: {e}"))?.as_bytes().to_vec();
        let kp = rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&PrivatePkcs8KeyDer::from(der.as_slice()), &rcgen::PKCS_RSA_SHA256)
            .map_err(|e| format!("key pair: {e}"))?;
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).map_err(|e| e.to_string())?;
        let mut dn = rcgen::DistinguishedName::new();
        dn.push(rcgen::DnType::CommonName, "NVIDIA GameStream Client");
        params.distinguished_name = dn;
        params.not_before = rcgen::date_time_ymd(2024, 1, 1);
        params.not_after = rcgen::date_time_ymd(2049, 12, 31);
        let mut serial = [0u8; 8];
        getrandom::getrandom(&mut serial).map_err(|e| e.to_string())?;
        serial[0] &= 0x7F;
        params.serial_number = Some(rcgen::SerialNumber::from(serial.to_vec()));
        let cert = params.self_signed(&kp).map_err(|e| format!("certificate: {e}"))?;
        Ok(Identity { cert_pem: cert.pem(), cert_der: cert.der().to_vec(), key_pkcs8: der })
    }

    /// RSA PKCS#1 v1.5 SHA-256 signature with our key.
    pub fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, String> {
        let kp = ring::signature::RsaKeyPair::from_pkcs8(&self.key_pkcs8).map_err(|e| format!("client key: {e}"))?;
        let mut sig = vec![0u8; kp.public().modulus_len()];
        kp.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), msg, &mut sig).map_err(|_| "signing failed".to_string())?;
        Ok(sig)
    }
}

/// Verify an RSA/SHA-256 signature made by the owner of `cert_der` (the host).
pub fn verify(cert_der: &[u8], msg: &[u8], sig: &[u8]) -> bool {
    let c = CertificateDer::from(cert_der);
    let Ok(ee) = webpki::EndEntityCert::try_from(&c) else { return false };
    ee.verify_signature(webpki::ring::RSA_PKCS1_2048_8192_SHA256, msg, sig).is_ok()
}

/// PEM text → DER of the first certificate.
pub fn pem_to_der(pem_text: &[u8]) -> Option<Vec<u8>> {
    pem::parse(pem_text).ok().filter(|p| p.tag() == "CERTIFICATE").map(|p| p.contents().to_vec())
}

/// One DER TLV at `p`: (tag, header length, content length).
fn tlv(b: &[u8], p: usize) -> Option<(u8, usize, usize)> {
    let tag = *b.get(p)?;
    let l0 = *b.get(p + 1)? as usize;
    if l0 < 0x80 { return Some((tag, 2, l0)); }
    let n = l0 & 0x7F;
    if n == 0 || n > 4 { return None; }
    let mut len = 0usize;
    for i in 0..n { len = (len << 8) | *b.get(p + 2 + i)? as usize; }
    Some((tag, 2 + n, len))
}

/// The signatureValue bits of an X.509 certificate (what OpenSSL's X509_get0_signature returns);
/// pairing hashes it into the challenges so a man in the middle can't swap certificates.
pub fn signature_of(cert_der: &[u8]) -> Option<Vec<u8>> {
    let (t, h, _) = tlv(cert_der, 0)?; // Certificate SEQUENCE
    if t != 0x30 { return None; }
    let mut p = h;
    for _ in 0..2 { // tbsCertificate, signatureAlgorithm
        let (_, hh, l) = tlv(cert_der, p)?;
        p += hh + l;
    }
    let (t, hh, l) = tlv(cert_der, p)?;
    if t != 0x03 || l < 1 { return None; }
    cert_der.get(p + hh + 1..p + hh + l).map(<[u8]>::to_vec) // skip the "unused bits" byte
}
