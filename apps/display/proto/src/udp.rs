//! UDP video: AES-128-GCM packets keyed from the TLS session, with one XOR parity chunk per
//! group of [`GROUP`] data chunks (repairs any single loss in a group, no retransmit round trip).
//!
//! Wire packet: `ver u8 | dir u8 | counter u64 BE | AEAD(plain)`; the 10-byte prefix is the
//! associated data and (with 2 zero bytes) the nonce. The counter runs on for the life of the
//! process, over every stream: several streams of one TLS session share its key, and a nonce
//! must never be used twice under one key. Each direction has its own number in the prefix.
//!
//! Plain chunk: `kind=1 | sid u32 | id u32 | ts i64 | total u32 | n_data u16 | idx u16 | flags u8 | data`.
//! `idx` >= 0x8000 marks the parity chunk of group `idx & 0x7fff`.
//! `kind=2` is the tablet's hello/keep-alive (tells the laptop where to send, through NATs and
//! the phone hotspot's routing alike).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};

/// Data bytes per chunk: a packet stays under 1200 bytes (no IP fragmentation on any link).
pub const CHUNK: usize = 1100;
/// Data chunks per parity chunk.
pub const GROUP: usize = 8;
const HDR: usize = 26;
const PREFIX: usize = 10;
pub const DIR_LAPTOP: u8 = 1;
pub const DIR_TABLET: u8 = 2;
const KIND_CHUNK: u8 = 1;
pub const KIND_HELLO: u8 = 2;

pub struct Crypt {
    key: LessSafeKey,
    tx_dir: u8,
}

/// Packets sealed by this process so far (see the nonce note above).
static COUNTER: AtomicU64 = AtomicU64::new(0);

impl Crypt {
    /// `tx_dir` = [`DIR_LAPTOP`] on the laptop, [`DIR_TABLET`] on the tablet.
    pub fn new(key: &[u8; 16], tx_dir: u8) -> Crypt {
        Crypt { key: LessSafeKey::new(UnboundKey::new(&AES_128_GCM, key).expect("16-byte key")), tx_dir }
    }

    fn nonce(prefix: &[u8]) -> Nonce {
        let mut n = [0u8; 12];
        n[2..].copy_from_slice(&prefix[..PREFIX]);
        Nonce::assume_unique_for_key(n)
    }

    pub fn seal(&self, plain: &[u8]) -> Vec<u8> {
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
        let mut out = Vec::with_capacity(PREFIX + plain.len() + 16);
        out.push(1);
        out.push(self.tx_dir);
        out.extend_from_slice(&counter.to_be_bytes());
        let mut body = plain.to_vec();
        let prefix: [u8; PREFIX] = out[..PREFIX].try_into().unwrap();
        self.key.seal_in_place_append_tag(Self::nonce(&prefix), Aad::from(prefix), &mut body).expect("seal");
        out.extend_from_slice(&body);
        out
    }

    /// Decrypt a packet sent by the other side. None = forged, corrupted or our own reflection.
    pub fn open(&self, pkt: &[u8]) -> Option<Vec<u8>> {
        if pkt.len() < PREFIX + 16 || pkt[0] != 1 || pkt[1] == self.tx_dir { return None; }
        let prefix: [u8; PREFIX] = pkt[..PREFIX].try_into().ok()?;
        let mut body = pkt[PREFIX..].to_vec();
        let n = self.key.open_in_place(Self::nonce(&prefix), Aad::from(prefix), &mut body).ok()?.len();
        body.truncate(n);
        Some(body)
    }
}

/// Split one access unit into plain chunks (data + parity), ready to `seal`.
pub fn packetize(sid: u32, id: u32, ts: i64, key: bool, data: &[u8]) -> Vec<Vec<u8>> {
    let n_data = data.len().div_ceil(CHUNK).max(1);
    let total = data.len() as u32;
    let head = |idx: u16, len: usize| {
        let mut p = Vec::with_capacity(HDR + len);
        p.push(KIND_CHUNK);
        p.extend_from_slice(&sid.to_be_bytes());
        p.extend_from_slice(&id.to_be_bytes());
        p.extend_from_slice(&ts.to_be_bytes());
        p.extend_from_slice(&total.to_be_bytes());
        p.extend_from_slice(&(n_data as u16).to_be_bytes());
        p.extend_from_slice(&idx.to_be_bytes());
        p.push(key as u8);
        p
    };
    let mut out = Vec::with_capacity(n_data + n_data.div_ceil(GROUP));
    for g in 0..n_data.div_ceil(GROUP) {
        let mut parity = vec![0u8; CHUNK];
        let first = g * GROUP;
        let last = (first + GROUP).min(n_data);
        for i in first..last {
            let c = &data[i * CHUNK..((i + 1) * CHUNK).min(data.len())];
            for (p, b) in parity.iter_mut().zip(c) { *p ^= b; }
            let mut pkt = head(i as u16, c.len());
            pkt.extend_from_slice(c);
            out.push(pkt);
        }
        // a lone chunk gains nothing from parity except on single-packet frames, where it
        // doubles as a duplicate: keep it (frames are tiny then, so it costs nothing)
        let mut pkt = head(0x8000 | g as u16, CHUNK);
        pkt.extend_from_slice(&parity);
        out.push(pkt);
    }
    out
}

/// The tablet's hello / keep-alive (plain, seal it before sending).
pub fn hello_plain(sid: u32) -> Vec<u8> {
    let mut p = vec![KIND_HELLO];
    p.extend_from_slice(&sid.to_be_bytes());
    p
}

#[derive(Debug, PartialEq)]
pub enum Out {
    Frame { sid: u32, id: u32, ts: i64, key: bool, data: Vec<u8> },
    /// A frame was lost for good: the decoder must wait for a key frame (ask for one).
    Lost,
}

struct Partial {
    sid: u32,
    id: u32,
    ts: i64,
    total: usize,
    key: bool,
    data: Vec<Option<Vec<u8>>>,
    parity: Vec<Option<Vec<u8>>>,
}

impl Partial {
    fn chunk_len(&self, i: usize) -> usize { if i + 1 == self.data.len() { self.total - i * CHUNK } else { CHUNK } }

    /// Fill single gaps from parity. Returns how many chunks were repaired.
    fn repair(&mut self) -> u32 {
        let mut fixed = 0;
        for g in 0..self.parity.len() {
            let (first, last) = (g * GROUP, ((g + 1) * GROUP).min(self.data.len()));
            let missing: Vec<usize> = (first..last).filter(|&i| self.data[i].is_none()).collect();
            if missing.len() != 1 { continue; }
            let Some(par) = &self.parity[g] else { continue };
            let mut x = par.clone();
            for i in first..last {
                if let Some(c) = &self.data[i] { for (p, b) in x.iter_mut().zip(c) { *p ^= b; } }
            }
            let m = missing[0];
            x.truncate(self.chunk_len(m));
            self.data[m] = Some(x);
            fixed += 1;
        }
        fixed
    }

    fn complete(&self) -> bool { self.data.iter().all(Option::is_some) }
}

/// Tablet side: chunks in, whole access units out (in order; late frames are dropped).
#[derive(Default)]
pub struct Reassembler {
    partial: VecDeque<Partial>,
    /// Last delivered (sid, id).
    last: Option<(u32, u32)>,
    pub repaired: u32,
    pub lost: u32,
}

fn be16(b: &[u8]) -> u16 { u16::from_be_bytes([b[0], b[1]]) }
fn be32(b: &[u8]) -> u32 { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }

impl Reassembler {
    pub fn new() -> Self { Self::default() }

    /// Feed one decrypted plain packet.
    pub fn push(&mut self, p: &[u8]) -> Vec<Out> {
        let mut out = Vec::new();
        if p.len() < HDR || p[0] != KIND_CHUNK { return out; }
        let (sid, id) = (be32(&p[1..]), be32(&p[5..]));
        let ts = i64::from_be_bytes(p[9..17].try_into().unwrap());
        let (total, n_data, idx, key) = (be32(&p[17..]) as usize, be16(&p[21..]) as usize, be16(&p[23..]), p[25] & 1 != 0);
        let body = &p[HDR..];
        if n_data == 0 || n_data > 4096 || total.div_ceil(CHUNK).max(1) != n_data { return out; }
        if let Some((ls, li)) = self.last {
            if sid < ls || (sid == ls && id <= li) { return out; } // stale or duplicate
        }
        let pos = match self.partial.iter().position(|f| f.sid == sid && f.id == id) {
            Some(i) => i,
            None => {
                self.partial.push_back(Partial {
                    sid, id, ts, total, key, data: vec![None; n_data], parity: vec![None; n_data.div_ceil(GROUP)],
                });
                if self.partial.len() > 6 { self.partial.pop_front(); self.lost += 1; out.push(Out::Lost); }
                self.partial.len() - 1
            }
        };
        let f = &mut self.partial[pos];
        if idx & 0x8000 != 0 {
            let g = (idx & 0x7fff) as usize;
            if g < f.parity.len() && body.len() == CHUNK { f.parity[g] = Some(body.to_vec()); }
        } else {
            let i = idx as usize;
            if i < f.data.len() && body.len() == f.chunk_len(i) { f.data[i] = Some(body.to_vec()); }
        }
        if !f.complete() { let r = f.repair(); self.repaired += r; }
        if !f.complete() { return out; }
        let f = self.partial.remove(pos).unwrap();
        // everything older than this frame can no longer be shown
        let before = self.partial.len();
        self.partial.retain(|o| o.sid > f.sid || (o.sid == f.sid && o.id > f.id));
        let dropped = before - self.partial.len();
        // a gap in ids also means loss (a frame whose packets all vanished)
        let gap = matches!(self.last, Some((s, i)) if s == f.sid && f.id > i + 1);
        if dropped > 0 || gap { self.lost += dropped.max(1) as u32; if !f.key { out.push(Out::Lost); } }
        self.last = Some((f.sid, f.id));
        let mut data = Vec::with_capacity(f.total);
        for c in f.data.into_iter().flatten() { data.extend_from_slice(&c); }
        out.push(Out::Frame { sid: f.sid, id: f.id, ts: f.ts, key: f.key, data });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: usize, seed: u8) -> Vec<u8> { (0..n).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect() }

    #[test]
    fn crypt_roundtrip_and_tamper() {
        let k = [9u8; 16];
        let a = Crypt::new(&k, DIR_LAPTOP);
        let b = Crypt::new(&k, DIR_TABLET);
        let pkt = a.seal(b"hello");
        assert_eq!(b.open(&pkt).unwrap(), b"hello");
        assert!(a.open(&pkt).is_none(), "own direction is rejected");
        let mut bad = pkt.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(b.open(&bad).is_none());
        let pkt2 = a.seal(b"hello");
        assert_ne!(pkt, pkt2, "fresh nonce per packet");
        // a restarted stream makes a new Crypt from the same session key
        let again = Crypt::new(&k, DIR_LAPTOP).seal(b"hello");
        assert_ne!(again[..PREFIX], pkt[..PREFIX], "a nonce was used twice");
    }

    #[test]
    fn repair_single_loss_per_group() {
        let data = frame(CHUNK * 19 + 123, 3);
        let pk = packetize(1, 1, 77, true, &data);
        assert_eq!(pk.len(), 20 + 3);
        let mut r = Reassembler::new();
        let mut got = vec![];
        // drop chunk 2 (group 0), chunk 13 (group 1) and the last data chunk (group 2)
        for (i, p) in pk.iter().enumerate() {
            if [2, 14, 21].contains(&i) { continue; }
            got.extend(r.push(p));
        }
        assert_eq!(got, vec![Out::Frame { sid: 1, id: 1, ts: 77, key: true, data }]);
        assert_eq!(r.repaired, 3);
    }

    #[test]
    fn unrepairable_frame_reports_loss() {
        let a = frame(CHUNK * 4, 1);
        let b = frame(500, 2);
        let mut r = Reassembler::new();
        let pa = packetize(1, 1, 0, true, &a);
        for p in &pa[2..] { assert!(r.push(p).is_empty()); } // two losses in one group
        let out: Vec<_> = packetize(1, 2, 0, false, &b).iter().flat_map(|p| r.push(p)).collect();
        assert_eq!(out[0], Out::Lost);
        assert!(matches!(&out[1], Out::Frame { id: 2, .. }));
        // stale packets of frame 1 are ignored now
        assert!(r.push(&pa[0]).is_empty());
        // a whole frame vanishing (id gap) is noticed too
        let out: Vec<_> = packetize(1, 4, 0, false, &b).iter().flat_map(|p| r.push(p)).collect();
        assert_eq!(out[0], Out::Lost);
    }

    #[test]
    fn tiny_and_empty_frames() {
        let mut r = Reassembler::new();
        let out: Vec<_> = packetize(2, 1, 0, false, b"abc").iter().flat_map(|p| r.push(p)).collect();
        assert_eq!(out.len(), 1, "duplicate (parity) packet is ignored after delivery");
        assert!(matches!(&out[0], Out::Frame { data, .. } if data == b"abc"));
    }

    #[test]
    fn wrong_sizes_are_ignored() {
        let mut p = packetize(1, 1, 0, true, &frame(CHUNK * 3, 1)).remove(2);
        p[17..21].copy_from_slice(&(CHUNK as u32).to_be_bytes()); // total too small for three chunks
        let mut r = Reassembler::new();
        assert!(r.push(&p).is_empty());
        assert!(r.partial.is_empty());
    }
}
