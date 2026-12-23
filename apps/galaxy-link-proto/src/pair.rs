//! Pairing: QR/URL payload, 6-digit codes, proofs that bind the code to both certificates,
//! and the list of trusted (pinned) peers.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// SHA-256 of a DER certificate as 64 lowercase hex digits (the pinned identity of a device).
pub fn fingerprint(cert_der: &[u8]) -> String { hex(&Sha256::digest(cert_der)) }

pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b { s.push(H[(x >> 4) as usize] as char); s.push(H[(x & 15) as usize] as char); }
    s
}

/// Short form for the UI: first 4 groups, e.g. `3fa1 09c2 77de 1b04`.
pub fn short_fp(fp: &str) -> String {
    fp.as_bytes().chunks(4).take(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join(" ")
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).expect("OS random generator");
    u32::from_le_bytes(b)
}

/// A fresh 6-digit pairing code (uniform, no modulo bias).
pub fn gen_code() -> String {
    loop {
        let r = random_u32();
        // 4_294_000_000 is a multiple of 1_000_000: reject the tail to stay uniform
        if r < 4_294_000_000 { return format!("{:06}", r % 1_000_000); }
    }
}

/// A random UUID v4 string (device id).
pub fn gen_uuid() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS random generator");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Proof that the sender knows the pairing code, bound to the two certificates seen in TLS.
/// `role` is `"phone"` for `pair_req` and `"laptop"` for `pair_ok`, so one can't be replayed as the other.
pub fn proof(code: &str, laptop_fp: &str, phone_fp: &str, role: &str) -> String {
    let mut h = Sha256::new();
    for part in ["galaxylink-pair-v1", role, code, laptop_fp, phone_fp] {
        h.update((part.len() as u32).to_be_bytes());
        h.update(part.as_bytes());
    }
    hex(&h.finalize())
}

/// Constant-time string comparison for proofs.
pub fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Contents of the pairing QR code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairInfo {
    /// `ip:port` of the laptop.
    pub host: String,
    pub id: String,
    pub code: String,
    pub fp: String,
}

impl PairInfo {
    pub fn to_url(&self) -> String {
        format!("galaxylink://pair?host={}&id={}&code={}&fp={}", enc(&self.host), enc(&self.id), enc(&self.code), enc(&self.fp))
    }

    pub fn parse(url: &str) -> Option<PairInfo> {
        let q = url.strip_prefix("galaxylink://pair?")?;
        let (mut host, mut id, mut code, mut fp) = (None, None, None, None);
        for kv in q.split('&') {
            let (k, v) = kv.split_once('=')?;
            let v = dec(v)?;
            match k { "host" => host = Some(v), "id" => id = Some(v), "code" => code = Some(v), "fp" => fp = Some(v), _ => {} }
        }
        let p = PairInfo { host: host?, id: id?, code: code?, fp: fp?.to_ascii_lowercase() };
        let valid = p.code.len() == 6 && p.code.bytes().all(|b| b.is_ascii_digit())
            && p.fp.len() == 64 && p.fp.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then_some(p)
    }
}

/// Percent-encode everything outside the URL-safe set.
fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~:[]".contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{b:02X}")) }
    }
    o
}

fn dec(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                o.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => { o.push(b' '); i += 1; }
            c => { o.push(c); i += 1; }
        }
    }
    String::from_utf8(o).ok()
}

/// A paired device whose certificate fingerprint is pinned.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrustedPeer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub model: String,
    pub fp: String,
    #[serde(default)]
    pub paired_ms: i64,
}

/// The pinned peers (persisted by the caller, e.g. as JSON).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrustStore {
    pub peers: Vec<TrustedPeer>,
}

impl TrustStore {
    pub fn by_fp(&self, fp: &str) -> Option<&TrustedPeer> { self.peers.iter().find(|p| p.fp.eq_ignore_ascii_case(fp)) }

    /// Add or replace (same device id re-paired with a new certificate, or same certificate renamed).
    pub fn trust(&mut self, peer: TrustedPeer) {
        self.peers.retain(|p| p.id != peer.id && !p.fp.eq_ignore_ascii_case(&peer.fp));
        self.peers.push(peer);
    }

    /// Remove by device id or fingerprint. Returns true when something was removed.
    pub fn revoke(&mut self, id_or_fp: &str) -> bool {
        let n = self.peers.len();
        self.peers.retain(|p| p.id != id_or_fp && !p.fp.eq_ignore_ascii_case(id_or_fp));
        n != self.peers.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_roundtrip() {
        let p = PairInfo { host: "192.168.1.20:47820".into(), id: gen_uuid(), code: "012345".into(), fp: "ab".repeat(32) };
        let u = p.to_url();
        assert!(u.starts_with("galaxylink://pair?host=192.168.1.20:47820&id="));
        assert_eq!(PairInfo::parse(&u), Some(p));
        assert!(PairInfo::parse("galaxylink://pair?host=a&id=b&code=12&fp=00").is_none(), "short code / fp rejected");
        assert!(PairInfo::parse("https://evil/?host=a").is_none());
    }

    #[test]
    fn codes_and_ids() {
        for _ in 0..200 {
            let c = gen_code();
            assert_eq!(c.len(), 6);
            assert!(c.bytes().all(|b| b.is_ascii_digit()));
        }
        let u = gen_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
    }

    #[test]
    fn proofs_bind_everything() {
        let (l, p) = ("aa".repeat(32), "bb".repeat(32));
        let a = proof("123456", &l, &p, "phone");
        assert!(ct_eq(&a, &proof("123456", &l, &p, "phone")));
        assert!(!ct_eq(&a, &proof("123457", &l, &p, "phone")), "code");
        assert!(!ct_eq(&a, &proof("123456", &p, &l, "phone")), "swapped certs (MITM)");
        assert!(!ct_eq(&a, &proof("123456", &l, &p, "laptop")), "role");
    }

    #[test]
    fn trust_store() {
        let mut t = TrustStore::default();
        t.trust(TrustedPeer { id: "1".into(), name: "Fold".into(), model: String::new(), fp: "AA".into(), paired_ms: 0 });
        assert!(t.by_fp("aa").is_some());
        t.trust(TrustedPeer { id: "1".into(), name: "Fold".into(), model: String::new(), fp: "bb".into(), paired_ms: 1 });
        assert_eq!(t.peers.len(), 1, "re-pair replaces");
        assert!(t.by_fp("aa").is_none());
        assert!(t.revoke("bb"));
        assert!(!t.revoke("bb"));
        assert!(t.peers.is_empty());
    }
}
