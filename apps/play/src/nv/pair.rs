//! Pairing with a GameStream / Sunshine host, re-implemented from the protocol (as used by
//! moonlight-qt's NvPairingManager and moonlight-common-c; both GPL-3.0, credited in About).
//!
//! The user types the 4-digit PIN we show into the host (Sunshine: web UI → PIN). Steps:
//!  1. `getservercert`: send a random salt + our certificate; the host answers with its certificate
//!     once the PIN was entered. AES key = SHA-256(salt ‖ PIN)[..16].
//!  2. `clientchallenge`: AES-ECB(random challenge). The host answers AES-ECB(hash ‖ its challenge).
//!  3. `serverchallengeresp`: AES-ECB(SHA-256(its challenge ‖ our cert signature ‖ our secret)).
//!     The host answers with its secret + an RSA signature of it, which proves the host owns the
//!     certificate (no man in the middle), and its earlier hash proves it knew the PIN.
//!  4. `clientpairingsecret`: our secret + our RSA signature of it.
//!  5. `pairchallenge` over HTTPS with our certificate, which completes the pairing.
//! Any failure after step 1 sends `/unpair` so the host doesn't keep a half-paired client.

use std::time::Duration;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use sha2::{Digest, Sha256};

use super::cert::{self, Identity};
use super::http::{self, Tls};
use super::xml::{self, hex, tag, unhex};
use super::{HTTP_PORT, UNIQUE_ID, request_uuid};

/// Random 4-digit PIN for the user to type on the host.
pub fn new_pin() -> String {
    let mut b = [0u8; 4];
    let _ = getrandom::getrandom(&mut b);
    format!("{:04}", u32::from_le_bytes(b) % 10000)
}

fn ecb(key: &[u8; 16], data: &[u8], encrypt: bool) -> Vec<u8> {
    let c = Aes128::new(GenericArray::from_slice(key));
    let mut out = data.to_vec();
    for blk in out.chunks_exact_mut(16) {
        let g = GenericArray::from_mut_slice(blk);
        if encrypt { c.encrypt_block(g) } else { c.decrypt_block(g) }
    }
    out
}

fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts { h.update(p); }
    h.finalize().into()
}

/// Pair; returns the host's certificate (DER) to pin. `cancelled` is polled between stages.
pub fn pair(address: &str, https_port: u16, id: &Identity, pin: &str, device_name: &str, cancelled: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
    let name = xml::url_encode(device_name);
    let http_get = |args: String, timeout: Duration| -> Result<String, String> {
        let q = format!("/pair?uniqueid={UNIQUE_ID}&uuid={}&devicename={name}&updateState=1&{args}", request_uuid());
        let b = http::get(address, HTTP_PORT, &q, None, timeout)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    };
    let paired_ok = |x: &str, stage: u32| -> Result<(), String> {
        xml::check(x)?;
        match tag(x, "paired").as_deref() {
            Some("1") => Ok(()),
            _ => Err(format!("The host stopped pairing at step {stage}.")),
        }
    };
    let unpair = || {
        let q = format!("/unpair?uniqueid={UNIQUE_ID}&uuid={}", request_uuid());
        let _ = http::get(address, HTTP_PORT, &q, None, Duration::from_secs(5));
    };

    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|e| e.to_string())?;
    let key_full = sha256(&[&salt, pin.as_bytes()]);
    let mut key = [0u8; 16];
    key.copy_from_slice(&key_full[..16]);

    // 1. exchange certificates (waits until the PIN is typed on the host)
    let x = http_get(format!("phrase=getservercert&salt={}&clientcert={}", hex(&salt), hex(id.cert_pem.as_bytes())), Duration::from_secs(180))?;
    xml::check(&x)?;
    if tag(&x, "paired").as_deref() != Some("1") {
        return Err("The host refused pairing. Is another device pairing right now, or was the PIN not entered?".into());
    }
    let server_cert = tag(&x, "plaincert").and_then(|h| unhex(&h)).and_then(|pem| cert::pem_to_der(&pem))
        .ok_or("The host is already pairing with another device. Try again in a moment.")?;
    let server_sig = cert::signature_of(&server_cert).ok_or("The host's certificate can't be read.")?;
    let client_sig = cert::signature_of(&id.cert_der).ok_or("Our certificate can't be read.")?;
    let result = (|| -> Result<Vec<u8>, String> {
        if cancelled() { return Err("Cancelled".into()); }
        // 2. our challenge
        let mut challenge = [0u8; 16];
        getrandom::getrandom(&mut challenge).map_err(|e| e.to_string())?;
        let x = http_get(format!("clientchallenge={}", hex(&ecb(&key, &challenge, true))), Duration::from_secs(15))?;
        paired_ok(&x, 2)?;
        let enc = tag(&x, "challengeresponse").and_then(|h| unhex(&h)).filter(|v| v.len() >= 48 && v.len() % 16 == 0)
            .ok_or("The host sent a bad challenge response.")?;
        let plain = ecb(&key, &enc, false);
        let server_response = plain[..32].to_vec();
        let server_challenge = &plain[32..48];
        // 3. answer the host's challenge
        let mut client_secret = [0u8; 16];
        getrandom::getrandom(&mut client_secret).map_err(|e| e.to_string())?;
        let h = sha256(&[server_challenge, &client_sig, &client_secret]);
        if cancelled() { return Err("Cancelled".into()); }
        let x = http_get(format!("serverchallengeresp={}", hex(&ecb(&key, &h, true))), Duration::from_secs(15))?;
        paired_ok(&x, 3)?;
        let secret = tag(&x, "pairingsecret").and_then(|h| unhex(&h)).filter(|v| v.len() > 16).ok_or("The host sent a bad pairing secret.")?;
        let (server_secret, server_signature) = secret.split_at(16);
        if !cert::verify(&server_cert, server_secret, server_signature) {
            return Err("Security check failed: the answer didn't come from the host's certificate. Someone may be intercepting the connection.".into());
        }
        if sha256(&[&challenge, &server_sig, server_secret]).as_slice() != server_response.as_slice() {
            return Err("Wrong PIN. Type the PIN shown here exactly, then try again.".into());
        }
        // 4. our signed secret
        let mut cps = client_secret.to_vec();
        cps.extend(id.sign(&client_secret)?);
        let x = http_get(format!("clientpairingsecret={}", hex(&cps)), Duration::from_secs(15))?;
        paired_ok(&x, 4)?;
        // 5. confirm over HTTPS with our certificate
        let q = format!("/pair?uniqueid={UNIQUE_ID}&uuid={}&devicename={name}&updateState=1&phrase=pairchallenge", request_uuid());
        let b = http::get(address, https_port, &q, Some(Tls { id, server_cert: &server_cert }), Duration::from_secs(15))?;
        paired_ok(&String::from_utf8_lossy(&b), 5)?;
        Ok(server_cert.clone())
    })();
    if result.is_err() { unpair(); }
    result
}
