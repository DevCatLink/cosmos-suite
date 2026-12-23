//! Sealed item format (end-to-end encryption). The server never sees a key or a plaintext byte.
//!
//! ```text
//! 0        8 "GRELAY\0\x01"                       magic + format version
//! 8        4 u32 BE H
//! 12       H header JSON {"v":1,"from":"<id>","to":"<id>","enc":"<b64 X25519 share>","chunk":4194304}
//! 12+H     4 u32 BE M
//! 16+H     M meta = AEAD(nonce(META,last=1,0), {"name","size","mime","created_ms"})
//! P=16+H+M   chunk 0 = AEAD(nonce(DATA,last,0), plaintext[0..4 MiB]) (+16 tag)
//!            chunk 1 …                                   last chunk has last=1
//! ```
//!
//! * Key agreement: HPKE (RFC 9180) **Auth** mode, DHKEM(X25519, HKDF-SHA256), HKDF-SHA256,
//!   ChaCha20-Poly1305 (the audited `hpke` crate). `info` binds sender and recipient ids. Auth
//!   mode means only a holder of the sender device's private key can produce an item the
//!   recipient accepts as coming from it, so the server can't inject files.
//! * The 32-byte item key is the HPKE exporter output; every record uses ChaCha20-Poly1305 with
//!   AAD = SHA-256 of bytes [0, 12+H) (magic + header) and a nonce that encodes record kind,
//!   chunk index and a "last chunk" flag, so records can't be reordered, swapped between items,
//!   truncated or extended undetected.
//! * Deterministic per chunk: the sender keeps (prefix, key) and can regenerate the sealed bytes
//!   at any offset, which is what makes resumable uploads work without a spooled copy.

use std::io;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hpke::aead::ChaCha20Poly1305 as HpkeChaCha;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem as KemTrait, OpModeR, OpModeS, Serializable};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::{b64, unb64, CHUNK};

type Kem = X25519HkdfSha256;

pub const MAGIC: &[u8; 8] = b"GRELAY\0\x01";
const TAG: usize = 16;
const MAX_HEADER: usize = 4096;
const MAX_META: usize = 8192;
const EXPORT_LABEL: &[u8] = b"galaxy-relay chunk key v1";
const KIND_META: u8 = 0;
const KIND_DATA: u8 = 1;

fn err(m: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, m.to_string()) }

/// A device's long-term X25519 key pair (the secret never leaves the device).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keypair {
    /// base64url, 32 bytes
    pub sk: String,
    /// base64url, 32 bytes
    pub pk: String,
}

impl std::fmt::Debug for Keypair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Keypair {{ pk: {} }}", self.pk) }
}

impl Keypair {
    pub fn generate() -> Keypair {
        let ikm = crate::random::<32>();
        let (sk, pk) = Kem::derive_keypair(&ikm);
        Keypair { sk: b64(&sk.to_bytes()), pk: b64(&pk.to_bytes()) }
    }
    fn parts(&self) -> io::Result<(<Kem as KemTrait>::PrivateKey, <Kem as KemTrait>::PublicKey)> {
        Ok((private_key(&self.sk)?, public_key(&self.pk)?))
    }
}

pub fn public_key(s: &str) -> io::Result<<Kem as KemTrait>::PublicKey> {
    let b = unb64(s).ok_or_else(|| err("bad public key"))?;
    <Kem as KemTrait>::PublicKey::from_bytes(&b).map_err(|_| err("bad public key"))
}

fn private_key(s: &str) -> io::Result<<Kem as KemTrait>::PrivateKey> {
    let b = unb64(s).ok_or_else(|| err("bad private key"))?;
    <Kem as KemTrait>::PrivateKey::from_bytes(&b).map_err(|_| err("bad private key"))
}

/// Encrypted description of the item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Header { v: u32, from: String, to: String, enc: String, chunk: u32 }

fn info(from: &str, to: &str) -> Vec<u8> {
    let mut v = b"galaxy-relay/v1".to_vec();
    v.push(0); v.extend_from_slice(from.as_bytes());
    v.push(0); v.extend_from_slice(to.as_bytes());
    v
}

fn nonce(kind: u8, last: bool, idx: u64) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[0] = kind;
    n[1] = last as u8;
    n[4..].copy_from_slice(&idx.to_be_bytes());
    n
}

/// Number of data chunks for a plaintext size (an empty file still has one, empty, last chunk).
pub fn chunk_count(size: u64) -> u64 { size.div_ceil(CHUNK as u64).max(1) }

fn plain_len(size: u64, k: u64) -> usize { size.saturating_sub(k * CHUNK as u64).min(CHUNK as u64) as usize }

/// Sealed size of an item whose prefix is `prefix_len` bytes.
pub fn sealed_len(prefix_len: u64, size: u64) -> u64 { prefix_len + size + chunk_count(size) * TAG as u64 }

/// Sender side. Persist [`SealState`] to resume an upload after a restart.
pub struct Sealer { prefix: Vec<u8>, aead: ChaCha20Poly1305, aad: [u8; 32], key: [u8; 32], size: u64 }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SealState { pub prefix: String, pub key: String, pub size: u64 }

impl std::fmt::Debug for SealState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "SealState {{ size: {} }}", self.size) }
}

impl Sealer {
    pub fn new(from_id: &str, from: &Keypair, to_id: &str, to_pk: &str, meta: &Meta) -> io::Result<Sealer> {
        let (sk, pk) = from.parts()?;
        let recip = public_key(to_pk)?;
        let mut rng = OsRng;
        let (enc, ctx) = hpke::setup_sender::<HpkeChaCha, HkdfSha256, Kem, _>(&OpModeS::Auth((sk, pk)), &recip, &info(from_id, to_id), &mut rng)
            .map_err(|e| err(&format!("hpke: {e:?}")))?;
        let mut key = [0u8; 32];
        ctx.export(EXPORT_LABEL, &mut key).map_err(|_| err("hpke export"))?;
        let header = serde_json::to_vec(&Header { v: 1, from: from_id.into(), to: to_id.into(), enc: b64(&enc.to_bytes()), chunk: CHUNK as u32 })?;
        let mut prefix = MAGIC.to_vec();
        prefix.extend_from_slice(&(header.len() as u32).to_be_bytes());
        prefix.extend_from_slice(&header);
        let aad: [u8; 32] = sha2::Sha256::digest(&prefix).into();
        let aead = ChaCha20Poly1305::new(Key::from_slice(&key));
        let meta_ct = aead.encrypt(Nonce::from_slice(&nonce(KIND_META, true, 0)), Payload { msg: &serde_json::to_vec(meta)?, aad: &aad })
            .map_err(|_| err("seal meta"))?;
        prefix.extend_from_slice(&(meta_ct.len() as u32).to_be_bytes());
        prefix.extend_from_slice(&meta_ct);
        Ok(Sealer { prefix, aead, aad, key, size: meta.size })
    }

    pub fn state(&self) -> SealState { SealState { prefix: b64(&self.prefix), key: b64(&self.key), size: self.size } }

    pub fn from_state(s: &SealState) -> io::Result<Sealer> {
        let prefix = unb64(&s.prefix).ok_or_else(|| err("bad state"))?;
        let key: [u8; 32] = unb64(&s.key).and_then(|k| k.try_into().ok()).ok_or_else(|| err("bad state"))?;
        let h = header_len(&prefix).ok_or_else(|| err("bad state"))?;
        let aad: [u8; 32] = sha2::Sha256::digest(&prefix[..12 + h]).into();
        Ok(Sealer { prefix, aead: ChaCha20Poly1305::new(Key::from_slice(&key)), aad, key, size: s.size })
    }

    pub fn total_len(&self) -> u64 { sealed_len(self.prefix.len() as u64, self.size) }
    pub fn prefix_len(&self) -> u64 { self.prefix.len() as u64 }

    /// Seal data chunk `k` (its plaintext must be exactly the chunk's length).
    pub fn seal_chunk(&self, k: u64, plain: &[u8]) -> io::Result<Vec<u8>> {
        let n = chunk_count(self.size);
        if k >= n || plain.len() != plain_len(self.size, k) { return Err(err("wrong chunk")); }
        self.aead.encrypt(Nonce::from_slice(&nonce(KIND_DATA, k + 1 == n, k)), Payload { msg: plain, aad: &self.aad })
            .map_err(|_| err("seal chunk"))
    }

    /// Sealed bytes from `offset` to the end of the record that contains it (the prefix or one
    /// chunk). `read_plain(off, buf)` fills `buf` with plaintext starting at `off`.
    pub fn bytes_at(&self, offset: u64, mut read_plain: impl FnMut(u64, &mut [u8]) -> io::Result<()>) -> io::Result<Vec<u8>> {
        let p = self.prefix.len() as u64;
        if offset < p { return Ok(self.prefix[offset as usize..].to_vec()); }
        if offset >= self.total_len() { return Ok(Vec::new()); }
        let unit = (CHUNK + TAG) as u64;
        let k = (offset - p) / unit;
        let mut plain = vec![0u8; plain_len(self.size, k)];
        read_plain(k * CHUNK as u64, &mut plain)?;
        let ct = self.seal_chunk(k, &plain)?;
        Ok(ct[((offset - p) - k * unit) as usize..].to_vec())
    }
}

fn header_len(buf: &[u8]) -> Option<usize> {
    if buf.len() < 12 || &buf[..8] != MAGIC { return None; }
    let h = u32::from_be_bytes(buf[8..12].try_into().ok()?) as usize;
    (h <= MAX_HEADER).then_some(h)
}

/// Recipient side.
pub struct Opener { aead: ChaCha20Poly1305, aad: [u8; 32], pub meta: Meta, pub from: String, pub prefix_len: u64 }

impl Opener {
    /// How many bytes the prefix has, once `buf` (the start of the item) is long enough to tell.
    /// `Err` = not a Cosmos Relay item.
    pub fn prefix_needed(buf: &[u8]) -> io::Result<Option<usize>> {
        if buf.len() < 12 { return Ok(None); }
        let h = header_len(buf).ok_or_else(|| err("not a Cosmos Relay item"))?;
        if buf.len() < 16 + h { return Ok(None); }
        let m = u32::from_be_bytes(buf[12 + h..16 + h].try_into().unwrap()) as usize;
        if m > MAX_META { return Err(err("meta too large")); }
        Ok(Some(16 + h + m))
    }

    /// Open the prefix. `sender_pk(id)` returns the public key of a paired device (None = unknown sender).
    pub fn open(prefix: &[u8], my_id: &str, me: &Keypair, sender_pk: impl Fn(&str) -> Option<String>) -> io::Result<Opener> {
        let total = Self::prefix_needed(prefix)?.ok_or_else(|| err("short item"))?;
        if prefix.len() < total { return Err(err("short item")); }
        let h = header_len(prefix).unwrap();
        let hdr: Header = serde_json::from_slice(&prefix[12..12 + h]).map_err(|_| err("bad header"))?;
        if hdr.v != 1 || hdr.chunk as usize != CHUNK { return Err(err("unsupported item version")); }
        if hdr.to != my_id { return Err(err("item is for another device")); }
        let spk = public_key(&sender_pk(&hdr.from).ok_or_else(|| err("item from an unknown device"))?)?;
        let enc = <Kem as KemTrait>::EncappedKey::from_bytes(&unb64(&hdr.enc).ok_or_else(|| err("bad header"))?).map_err(|_| err("bad header"))?;
        let (sk, _) = me.parts()?;
        let ctx = hpke::setup_receiver::<HpkeChaCha, HkdfSha256, Kem>(&OpModeR::Auth(spk), &sk, &enc, &info(&hdr.from, &hdr.to))
            .map_err(|_| err("key agreement failed"))?;
        let mut key = [0u8; 32];
        ctx.export(EXPORT_LABEL, &mut key).map_err(|_| err("hpke export"))?;
        let aad: [u8; 32] = sha2::Sha256::digest(&prefix[..12 + h]).into();
        let aead = ChaCha20Poly1305::new(Key::from_slice(&key));
        let meta_pt = aead.decrypt(Nonce::from_slice(&nonce(KIND_META, true, 0)), Payload { msg: &prefix[16 + h..total], aad: &aad })
            .map_err(|_| err("item was not sealed by the paired device (or was changed)"))?;
        let meta: Meta = serde_json::from_slice(&meta_pt).map_err(|_| err("bad meta"))?;
        Ok(Opener { aead, aad, meta, from: hdr.from, prefix_len: total as u64 })
    }

    pub fn chunks(&self) -> u64 { chunk_count(self.meta.size) }
    pub fn total_len(&self) -> u64 { sealed_len(self.prefix_len, self.meta.size) }

    /// (offset in the sealed item, sealed length) of chunk `k`.
    pub fn chunk_range(&self, k: u64) -> (u64, usize) {
        (self.prefix_len + k * (CHUNK + TAG) as u64, plain_len(self.meta.size, k) + TAG)
    }

    pub fn open_chunk(&self, k: u64, ct: &[u8]) -> io::Result<Vec<u8>> {
        let n = self.chunks();
        if k >= n || ct.len() != plain_len(self.meta.size, k) + TAG { return Err(err("wrong chunk length")); }
        self.aead.decrypt(Nonce::from_slice(&nonce(KIND_DATA, k + 1 == n, k)), Payload { msg: ct, aad: &self.aad })
            .map_err(|_| err("chunk failed authentication"))
    }
}

/// rand_core 0.9 adapter over the OS generator (for HPKE's ephemeral key).
struct OsRng;
impl hpke::rand_core::RngCore for OsRng {
    fn next_u32(&mut self) -> u32 { u32::from_le_bytes(crate::random::<4>()) }
    fn next_u64(&mut self) -> u64 { u64::from_le_bytes(crate::random::<8>()) }
    fn fill_bytes(&mut self, dst: &mut [u8]) { getrandom::getrandom(dst).expect("OS random number generator") }
}
impl hpke::rand_core::CryptoRng for OsRng {}

#[cfg(test)]
mod tests {
    use super::*;

    fn seal_all(s: &Sealer, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while (out.len() as u64) < s.total_len() {
            let b = s.bytes_at(out.len() as u64, |off, buf| { buf.copy_from_slice(&data[off as usize..off as usize + buf.len()]); Ok(()) }).unwrap();
            assert!(!b.is_empty());
            out.extend_from_slice(&b);
        }
        out
    }

    fn open_all(item: &[u8], my_id: &str, me: &Keypair, peers: &[(&str, &Keypair)]) -> io::Result<(Meta, Vec<u8>)> {
        let need = Opener::prefix_needed(item)?.unwrap();
        let o = Opener::open(&item[..need], my_id, me, |id| peers.iter().find(|p| p.0 == id).map(|p| p.1.pk.clone()))?;
        let mut out = Vec::new();
        for k in 0..o.chunks() {
            let (off, len) = o.chunk_range(k);
            let ct = item.get(off as usize..off as usize + len).ok_or_else(|| err("truncated"))?;
            out.extend_from_slice(&o.open_chunk(k, ct)?);
        }
        if o.total_len() != item.len() as u64 { return Err(err("trailing data")); }
        Ok((o.meta, out))
    }

    #[test]
    fn roundtrip_sizes_and_resume() {
        let (phone, laptop) = (Keypair::generate(), Keypair::generate());
        let (pid, lid) = (crate::new_id(), crate::new_id());
        for size in [0usize, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK + 777] {
            let data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let meta = Meta { name: "Präsentation.mp4".into(), size: size as u64, mime: "video/mp4".into(), created_ms: 1 };
            let s = Sealer::new(&pid, &phone, &lid, &laptop.pk, &meta).unwrap();
            let item = seal_all(&s, &data);
            assert_eq!(item.len() as u64, s.total_len());
            // resume from an arbitrary byte after a "restart" gives identical bytes
            let s2 = Sealer::from_state(&s.state()).unwrap();
            let mid = item.len() as u64 / 2 + 3;
            let tail = s2.bytes_at(mid, |off, buf| { buf.copy_from_slice(&data[off as usize..off as usize + buf.len()]); Ok(()) }).unwrap();
            assert_eq!(&item[mid as usize..mid as usize + tail.len()], &tail[..]);
            let (m, out) = open_all(&item, &lid, &laptop, &[(&pid, &phone)]).unwrap();
            assert_eq!(m, meta);
            assert_eq!(out, data);
            // the plaintext name is nowhere in the sealed bytes
            assert!(!item.windows(5).any(|w| w == b"Pr\xc3\xa4s"));
        }
    }

    #[test]
    fn tampering_is_detected() {
        let (phone, laptop, evil) = (Keypair::generate(), Keypair::generate(), Keypair::generate());
        let (pid, lid) = (crate::new_id(), crate::new_id());
        let data = vec![7u8; CHUNK + 100];
        let meta = Meta { name: "a.bin".into(), size: data.len() as u64, mime: String::new(), created_ms: 0 };
        let item = seal_all(&Sealer::new(&pid, &phone, &lid, &laptop.pk, &meta).unwrap(), &data);
        let peers = [(pid.as_str(), &phone)];
        assert!(open_all(&item, &lid, &laptop, &peers).is_ok());
        // flipped bit in a chunk
        let mut bad = item.clone(); let n = bad.len(); bad[n - 5] ^= 1;
        assert!(open_all(&bad, &lid, &laptop, &peers).is_err());
        // truncated to the first chunk only (drops the "last" chunk)
        let o = Opener::open(&item[..Opener::prefix_needed(&item).unwrap().unwrap()], &lid, &laptop, |_| Some(phone.pk.clone())).unwrap();
        let (off, len) = o.chunk_range(0);
        assert!(o.open_chunk(1, &item[off as usize..off as usize + len]).is_err(), "chunk 0 can't stand in for chunk 1");
        // wrong recipient key
        assert!(open_all(&item, &lid, &evil, &peers).is_err());
        // someone else (e.g. the server) sealing as the phone without its private key
        let forged = seal_all(&Sealer::new(&pid, &evil, &lid, &laptop.pk, &meta).unwrap(), &data);
        assert!(open_all(&forged, &lid, &laptop, &peers).is_err());
        // unknown sender id
        assert!(open_all(&item, &lid, &laptop, &[]).is_err());
        // item addressed to another device
        assert!(open_all(&item, &crate::new_id(), &laptop, &peers).is_err());
        // header swapped (sender id changed) breaks the AAD/HPKE info
        let mut swapped = item.clone();
        let pos = swapped.windows(pid.len()).position(|w| w == pid.as_bytes()).unwrap();
        swapped[pos] = if swapped[pos] == b'a' { b'b' } else { b'a' };
        let other = String::from_utf8(swapped[pos..pos + 32].to_vec()).unwrap();
        assert!(open_all(&swapped, &lid, &laptop, &[(&other, &phone), (&pid, &phone)]).is_err());
    }
}
