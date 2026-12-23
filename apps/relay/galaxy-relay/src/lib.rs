//! # Cosmos Relay
//!
//! Store-and-forward between the user's own devices (Galaxy Book S laptop, Galaxy Z Flip7 phone)
//! through their relay server, for when the two can't reach each other directly with Cosmos Link.
//!
//! ```text
//!  phone ──HTTPS──▶ relay server (galaxy-relay daemon) ──HTTPS──▶ laptop
//!        seal(file) to the laptop's key        stores ciphertext only      open(file) with its key
//! ```
//!
//! * **End-to-end encryption** ([`crypto`]): the sender seals every item to the recipient
//!   device's X25519 public key with HPKE (RFC 9180, Auth mode, so the recipient also knows which
//!   paired device sent it). The file name, type and content are encrypted; the server sees only
//!   who it is for, its size and when it expires. Data is cut into 4 MiB chunks, each with its own
//!   ChaCha20-Poly1305 tag, so uploads and downloads resume at any byte.
//! * **Device auth**: every device has a random 256-bit token; the server only keeps its SHA-256
//!   in `/etc/galaxy-relay/devices/devices.json`, which the laptop maintains over SSH
//!   ([`admin`], `galaxy-relay devices-put`).
//! * **Keys between phone and laptop** ride on the existing, already-paired Cosmos Link TLS
//!   connection (`relay_offer` / `relay_keys` / `relay_ready` in galaxy-link-proto).
//! * **Transport** ([`client`]): the server's LAN port first (self-signed TLS, pinned
//!   fingerprint; a public name often can't be reached from inside its own network), the public URL otherwise
//!   (nginx + Let's Encrypt, normal certificate validation).
//! * [`sync`]: a persistent outbox/inbox that both apps drive; [`host`]: the laptop service
//!   that Cosmos Share hosts.
//!
//! HTTP API: see [`api`].

pub mod api;
pub mod http;
#[cfg(feature = "client")]
pub mod crypto;
#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "client")]
pub mod sync;
#[cfg(feature = "client")]
pub mod admin;
#[cfg(feature = "client")]
pub mod host;

/// Plaintext bytes per sealed chunk (each adds a 16-byte tag).
pub const CHUNK: usize = 4 << 20;
/// Default port of the daemon's local (nginx-facing, plain HTTP on 127.0.0.1) listener.
pub const LOCAL_PORT: u16 = 47850;
/// Default port of the daemon's LAN listener (TLS with a self-signed, pinned certificate).
pub const LAN_PORT: u16 = 47851;

/// Replace a small state file so that a crash or power cut leaves the old or the new content.
pub fn write_state(p: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(".tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, p)
}

/// Read a JSON state file; the default if there is none. A damaged one is kept as `<name>.damaged`
/// instead of being overwritten by the next save.
pub fn read_state<T: serde::de::DeserializeOwned + Default>(p: &std::path::Path) -> T {
    let Ok(b) = std::fs::read(p) else { return T::default() };
    serde_json::from_slice(&b).unwrap_or_else(|_| {
        let mut old = p.as_os_str().to_owned();
        old.push(".damaged");
        let _ = std::fs::rename(p, old);
        T::default()
    })
}

/// Lower-case hex.
pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b { s.push(H[(x >> 4) as usize] as char); s.push(H[(x & 15) as usize] as char); }
    s
}

pub fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(b))
}

/// `n` random bytes from the OS.
pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).expect("OS random number generator");
    b
}

/// New random id: 32 lower-case hex characters (device ids and item ids).
pub fn new_id() -> String { hex(&random::<16>()) }

/// Ids on the wire are exactly 32 lower-case hex characters (checked before they touch a path).
pub fn valid_id(s: &str) -> bool { s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }

/// Constant-time comparison of two strings (token hashes).
pub fn ct_eq(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Base64url without padding (keys, tokens).
pub fn b64(b: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.trim()).ok()
}

/// SHA-256 fingerprint of a DER certificate as lower-case hex (same form as Cosmos Link).
pub fn cert_fingerprint(der: &[u8]) -> String { sha256_hex(der) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_and_ct_eq() {
        let id = new_id();
        assert!(valid_id(&id));
        assert!(!valid_id("../../etc/passwd000000000000000000"));
        assert!(!valid_id(&id.to_uppercase()));
        assert!(ct_eq("abc", "abc") && !ct_eq("abc", "abd") && !ct_eq("abc", "ab"));
        assert_eq!(unb64(&b64(b"hello")).unwrap(), b"hello");
    }
}
