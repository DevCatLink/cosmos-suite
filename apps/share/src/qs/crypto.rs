//! UKEY2 key agreement (P-256 + SHA-512 commitment) and the D2D secure channel
//! (AES-256-CBC + HMAC-SHA256 SecureMessage with sequence numbers), as used by Quick Share.

use aes::Aes256;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyIvInit};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use p256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use p256::{EncodedPoint, PublicKey, SecretKey};
use prost::Message;
use sha2::{Digest, Sha256};

use super::proto::securegcm::{DeviceToDeviceMessage, GcmMetadata, Type as GcmType};
use super::proto::securemessage::{EcP256PublicKey, EncScheme, GenericPublicKey, Header, HeaderAndBody, PublicKeyType, SecureMessage, SigScheme};

type HmacSha256 = Hmac<Sha256>;

pub const NEXT_PROTOCOL: &str = "AES_256_CBC-HMAC_SHA256";
const D2D_SALT: [u8; 32] = hex32("82AA55A0D397F88346CA1CEE8D3909B95F13FA7DEB1D4AB38376B8256DA85510");
const KEY_SALT: [u8; 32] = hex32("BF9D2A53C63616D75DB0A7165B91C1EF73E537F2427405FA23610A4BE657642E");

const fn hex32(s: &str) -> [u8; 32] {
    const fn nib(c: u8) -> u8 { if c <= b'9' { c - b'0' } else { c - b'A' + 10 } }
    let b = s.as_bytes();
    let mut o = [0u8; 32];
    let mut i = 0;
    while i < 32 { o[i] = nib(b[2 * i]) << 4 | nib(b[2 * i + 1]); i += 1; }
    o
}

pub fn new_secret() -> SecretKey {
    loop {
        if let Ok(k) = SecretKey::from_slice(&super::random_bytes::<32>()) { return k; }
    }
}

/// Coordinates as Java BigInteger bytes (two's complement, minimal, leading 0 when the top bit is set).
fn signed_be(v: &[u8]) -> Vec<u8> {
    let first = v.iter().position(|&b| b != 0).unwrap_or(v.len());
    let mut o = v[first..].to_vec();
    if o.is_empty() || o[0] & 0x80 != 0 { o.insert(0, 0); }
    o
}

/// Back to a fixed 32-byte coordinate (strip sign byte, left-pad short values).
fn fixed32(v: &[u8]) -> [u8; 32] {
    let mut o = [0u8; 32];
    let v = if v.len() > 32 { &v[v.len() - 32..] } else { v };
    o[32 - v.len()..].copy_from_slice(v);
    o
}

pub fn public_key_proto(sk: &SecretKey) -> GenericPublicKey {
    let p = sk.public_key().to_encoded_point(false);
    GenericPublicKey {
        r#type: PublicKeyType::EcP256.into(),
        ec_p256_public_key: Some(EcP256PublicKey { x: signed_be(p.x().unwrap()), y: signed_be(p.y().unwrap()) }),
        ..Default::default()
    }
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let mut o = [0u8; 32];
    Hkdf::<Sha256>::new(Some(salt), ikm).expand(info, &mut o).expect("32 bytes is a valid HKDF length");
    o
}

/// Session keys from one side's point of view, plus the 4-digit PIN both screens show.
pub struct Keys {
    enc: [u8; 32],
    dec: [u8; 32],
    send_mac: [u8; 32],
    recv_mac: [u8; 32],
    pub pin: String,
}

/// `client_init` / `server_init` are the raw Ukey2Message bytes exactly as sent on the wire.
pub fn derive(sk: &SecretKey, peer: &GenericPublicKey, client_init: &[u8], server_init: &[u8], we_are_server: bool) -> Result<Keys, String> {
    let ec = peer.ec_p256_public_key.as_ref().ok_or("peer key is not P-256")?;
    let pt = EncodedPoint::from_affine_coordinates(&fixed32(&ec.x).into(), &fixed32(&ec.y).into(), false);
    let pk = Option::<PublicKey>::from(PublicKey::from_encoded_point(&pt)).ok_or("invalid peer public key")?;
    let shared = p256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), pk.as_affine());
    let secret = Sha256::digest(shared.raw_secret_bytes());
    let mut info = client_init.to_vec();
    info.extend_from_slice(server_init);
    let auth = hkdf(b"UKEY2 v1 auth", &secret, &info);
    let next = hkdf(b"UKEY2 v1 next", &secret, &info);
    let d2d_client = hkdf(&D2D_SALT, &next, b"client");
    let d2d_server = hkdf(&D2D_SALT, &next, b"server");
    let (c_key, c_mac) = (hkdf(&KEY_SALT, &d2d_client, b"ENC:2"), hkdf(&KEY_SALT, &d2d_client, b"SIG:1"));
    let (s_key, s_mac) = (hkdf(&KEY_SALT, &d2d_server, b"ENC:2"), hkdf(&KEY_SALT, &d2d_server, b"SIG:1"));
    let pin = four_digits(&auth);
    Ok(if we_are_server {
        Keys { enc: s_key, dec: c_key, send_mac: s_mac, recv_mac: c_mac, pin }
    } else {
        Keys { enc: c_key, dec: s_key, send_mac: c_mac, recv_mac: s_mac, pin }
    })
}

/// The confirmation PIN: Java-style hash of the auth string (signed bytes) mod 9973.
fn four_digits(b: &[u8]) -> String {
    let (mut hash, mut mul) = (0i32, 1i32);
    for &x in b {
        hash = (hash + (x as i8 as i32) * mul) % 9973;
        mul = (mul * 31) % 9973;
    }
    format!("{:04}", hash.abs())
}

/// Encrypted channel state (sequence numbers start at 1 in each direction).
pub struct Secure {
    keys: Keys,
    send_seq: i32,
    recv_seq: i32,
}

impl Secure {
    pub fn new(keys: Keys) -> Self { Secure { keys, send_seq: 0, recv_seq: 0 } }
    pub fn pin(&self) -> &str { &self.keys.pin }

    /// Wrap an OfflineFrame (encoded) into SecureMessage bytes.
    pub fn seal(&mut self, offline_frame: Vec<u8>) -> Vec<u8> {
        self.send_seq += 1;
        let d2d = DeviceToDeviceMessage { sequence_number: Some(self.send_seq), message: Some(offline_frame) }.encode_to_vec();
        let iv = super::random_bytes::<16>();
        let body = cbc::Encryptor::<Aes256>::new(&self.keys.enc.into(), &iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&d2d);
        let hb = HeaderAndBody {
            header: Header {
                encryption_scheme: EncScheme::Aes256Cbc.into(),
                signature_scheme: SigScheme::HmacSha256.into(),
                iv: Some(iv.to_vec()),
                public_metadata: Some(GcmMetadata { r#type: GcmType::DeviceToDeviceMessage.into(), version: Some(1) }.encode_to_vec()),
                ..Default::default()
            },
            body,
        }.encode_to_vec();
        let mut mac = HmacSha256::new_from_slice(&self.keys.send_mac).expect("any key length");
        mac.update(&hb);
        SecureMessage { header_and_body: hb, signature: mac.finalize().into_bytes().to_vec() }.encode_to_vec()
    }

    /// Verify + decrypt SecureMessage bytes into the inner OfflineFrame bytes.
    pub fn open(&mut self, data: &[u8]) -> Result<Vec<u8>, String> {
        let sm = SecureMessage::decode(data).map_err(|e| e.to_string())?;
        let mut mac = HmacSha256::new_from_slice(&self.keys.recv_mac).expect("any key length");
        mac.update(&sm.header_and_body);
        mac.verify_slice(&sm.signature).map_err(|_| "message signature check failed")?;
        let hb = HeaderAndBody::decode(&*sm.header_and_body).map_err(|e| e.to_string())?;
        let iv: [u8; 16] = hb.header.iv.as_deref().unwrap_or_default().try_into().map_err(|_| "bad IV")?;
        let plain = cbc::Decryptor::<Aes256>::new(&self.keys.dec.into(), &iv.into())
            .decrypt_padded_vec_mut::<Pkcs7>(&hb.body).map_err(|_| "decryption failed")?;
        let d2d = DeviceToDeviceMessage::decode(&*plain).map_err(|e| e.to_string())?;
        self.recv_seq += 1;
        if d2d.sequence_number() != self.recv_seq {
            return Err(format!("out-of-order message ({} vs {})", d2d.sequence_number(), self.recv_seq));
        }
        Ok(d2d.message.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree() {
        let (a, b) = (new_secret(), new_secret());
        let (ci, si) = (b"client-init".to_vec(), b"server-init".to_vec());
        let ka = derive(&a, &public_key_proto(&b), &ci, &si, false).unwrap();
        let kb = derive(&b, &public_key_proto(&a), &ci, &si, true).unwrap();
        assert_eq!(ka.pin, kb.pin);
        let (mut c, mut s) = (Secure::new(ka), Secure::new(kb));
        for i in 0..3 {
            let m = vec![i as u8; 100 + i];
            assert_eq!(s.open(&c.seal(m.clone())).unwrap(), m);
            assert_eq!(c.open(&s.seal(m.clone())).unwrap(), m);
        }
        // replay is refused
        let x = c.seal(vec![1]);
        s.open(&x).unwrap();
        assert!(s.open(&x).is_err());
    }

    #[test]
    fn bigint_encoding() {
        assert_eq!(signed_be(&[0x80, 1]), vec![0, 0x80, 1]);
        assert_eq!(signed_be(&[0, 0, 0x7f]), vec![0x7f]);
        assert_eq!(fixed32(&[0, 0x80]), { let mut o = [0u8; 32]; o[31] = 0x80; o });
    }
}
