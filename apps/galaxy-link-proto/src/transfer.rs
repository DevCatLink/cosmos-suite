//! Resumable file transfer state machines (no I/O: the caller reads/writes files and sockets).
//!
//! Receiver: keeps an interrupted download as a partial file named after [`resume_key`]
//! (same sender certificate + same name + same size = same file). On the next offer it reports
//! the partial length via [`Incoming::new`], feeds those bytes to [`Incoming::hash_prefix`] (so the
//! final SHA-256 covers the whole file), answers `file_accept{offset}`, then checks every chunk with
//! [`Incoming::on_data`] and the final hash with [`Incoming::on_done`].
//!
//! Sender: [`Outgoing::offer`], then on `file_accept{offset}` [`Outgoing::on_accept`] says how many
//! leading bytes to hash, then loop [`Outgoing::next_chunk`] / [`Outgoing::on_sent`], then
//! [`Outgoing::done_msg`].

use std::fmt;

use sha2::{Digest, Sha256};

use crate::pair::hex;
use crate::{Msg, CHUNK};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    /// A chunk didn't start where the previous one ended.
    BadOffset { expected: u64, got: u64 },
    /// More bytes than the offered size.
    Overflow,
    ChunkTooLarge(usize),
    /// Data arrived before the resumed prefix was hashed (caller bug).
    PrefixNotHashed,
    /// `file_done` before all bytes arrived.
    Incomplete { have: u64, size: u64 },
    /// The whole file's SHA-256 doesn't match (e.g. the partial file came from a different version).
    HashMismatch,
    /// Receiver asked to resume past the end of the file.
    AcceptBeyondEnd,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransferError::BadOffset { expected, got } => write!(f, "chunk at {got}, expected {expected}"),
            TransferError::Overflow => write!(f, "more data than the announced size"),
            TransferError::ChunkTooLarge(n) => write!(f, "chunk of {n} bytes is too large"),
            TransferError::PrefixNotHashed => write!(f, "resume prefix not verified"),
            TransferError::Incomplete { have, size } => write!(f, "incomplete: {have} of {size} bytes"),
            TransferError::HashMismatch => write!(f, "checksum mismatch"),
            TransferError::AcceptBeyondEnd => write!(f, "resume offset beyond the end of the file"),
        }
    }
}
impl std::error::Error for TransferError {}

/// Stable name for a partial download: same peer + name + size => same key.
pub fn resume_key(peer_fp: &str, name: &str, size: u64) -> String {
    let mut h = Sha256::new();
    h.update(peer_fp.as_bytes());
    h.update([0]);
    h.update(name.as_bytes());
    h.update([0]);
    h.update(size.to_be_bytes());
    hex(&h.finalize()[..8])
}

/// Where to resume, given the length of an existing partial file.
/// A partial file longer than the offer can't be the same file: start over.
pub fn resume_offset(partial_len: Option<u64>, size: u64) -> u64 {
    match partial_len { Some(n) if n <= size => n, _ => 0 }
}

pub struct Incoming {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// Bytes on disk so far (prefix + received chunks).
    pub received: u64,
    offset: u64,
    prefix_hashed: u64,
    hasher: Sha256,
}

impl Incoming {
    pub fn new(id: &str, name: &str, size: u64, partial_len: Option<u64>) -> Self {
        let offset = resume_offset(partial_len, size);
        Incoming { id: id.into(), name: name.into(), size, received: offset, offset, prefix_hashed: 0, hasher: Sha256::new() }
    }

    /// Offset to put in `file_accept` (0 = fresh download; the partial file must then be truncated).
    pub fn accept_offset(&self) -> u64 { self.offset }

    pub fn accept_msg(&self) -> Msg { Msg::FileAccept { id: self.id.clone(), offset: self.offset } }

    /// Bytes of the existing partial file still to be fed to [`Self::hash_prefix`].
    pub fn prefix_missing(&self) -> u64 { self.offset - self.prefix_hashed }

    /// Feed the existing partial file (in order, any piece size) before data arrives.
    pub fn hash_prefix(&mut self, bytes: &[u8]) {
        let take = (bytes.len() as u64).min(self.prefix_missing()) as usize;
        self.hasher.update(&bytes[..take]);
        self.prefix_hashed += take as u64;
    }

    /// Validate a `file_data` chunk; on Ok the caller writes it at `offset`.
    pub fn on_data(&mut self, offset: u64, data: &[u8]) -> Result<(), TransferError> {
        if self.prefix_missing() != 0 { return Err(TransferError::PrefixNotHashed); }
        if data.len() > CHUNK { return Err(TransferError::ChunkTooLarge(data.len())); }
        if offset != self.received { return Err(TransferError::BadOffset { expected: self.received, got: offset }); }
        if self.received + data.len() as u64 > self.size { return Err(TransferError::Overflow); }
        self.hasher.update(data);
        self.received += data.len() as u64;
        Ok(())
    }

    /// Validate `file_done`. On Ok the caller renames the partial file to its final name and sends `file_ok`.
    pub fn on_done(&mut self, sha256_hex: &str) -> Result<(), TransferError> {
        if self.prefix_missing() != 0 { return Err(TransferError::PrefixNotHashed); }
        if self.received != self.size { return Err(TransferError::Incomplete { have: self.received, size: self.size }); }
        let got = hex(&self.hasher.clone().finalize());
        if got.eq_ignore_ascii_case(sha256_hex) { Ok(()) } else { Err(TransferError::HashMismatch) }
    }

    pub fn progress(&self) -> f32 { if self.size == 0 { 1.0 } else { self.received as f32 / self.size as f32 } }
}

pub struct Outgoing {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// Next byte to send (after acceptance).
    pub sent: u64,
    start: Option<u64>,
    prefix_hashed: u64,
    hasher: Sha256,
}

impl Outgoing {
    pub fn new(id: &str, name: &str, size: u64, mime: &str) -> Self {
        Outgoing { id: id.into(), name: name.into(), size, mime: mime.into(), sent: 0, start: None, prefix_hashed: 0, hasher: Sha256::new() }
    }

    pub fn offer(&self) -> Msg {
        Msg::FileOffer { id: self.id.clone(), name: self.name.clone(), size: self.size, mime: self.mime.clone() }
    }

    /// Receiver accepted at `offset`. Returns how many leading bytes the caller must feed to
    /// [`Self::hash_prefix`] (they are not re-sent, but the final checksum covers them).
    pub fn on_accept(&mut self, offset: u64) -> Result<u64, TransferError> {
        if offset > self.size { return Err(TransferError::AcceptBeyondEnd); }
        self.start = Some(offset);
        self.sent = offset;
        self.prefix_hashed = 0;
        self.hasher = Sha256::new();
        Ok(offset)
    }

    pub fn hash_prefix(&mut self, bytes: &[u8]) {
        let missing = self.start.unwrap_or(0) - self.prefix_hashed;
        let take = (bytes.len() as u64).min(missing) as usize;
        self.hasher.update(&bytes[..take]);
        self.prefix_hashed += take as u64;
    }

    /// `(offset, len)` of the next chunk to read from the file, or None when everything was sent.
    pub fn next_chunk(&self) -> Option<(u64, usize)> {
        self.start?;
        (self.sent < self.size).then(|| (self.sent, ((self.size - self.sent) as usize).min(CHUNK)))
    }

    /// Header for a chunk read at `offset` with `len` bytes.
    pub fn data_msg(&self, offset: u64, len: usize) -> Msg { Msg::FileData { id: self.id.clone(), offset, len: len as u64 } }

    /// Record a chunk that was just written to the socket (must be the one `next_chunk` returned).
    pub fn on_sent(&mut self, data: &[u8]) -> Result<(), TransferError> {
        if self.start.is_none() || self.prefix_hashed != self.start.unwrap() { return Err(TransferError::PrefixNotHashed); }
        if self.sent + data.len() as u64 > self.size { return Err(TransferError::Overflow); }
        self.hasher.update(data);
        self.sent += data.len() as u64;
        Ok(())
    }

    pub fn done_msg(&self) -> Msg { Msg::FileDone { id: self.id.clone(), sha256: hex(&self.hasher.clone().finalize()) } }

    pub fn progress(&self) -> f32 { if self.size == 0 { 1.0 } else { self.sent as f32 / self.size as f32 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: usize) -> Vec<u8> { (0..n).map(|i| (i * 31 % 251) as u8).collect() }

    /// Drive sender and receiver against each other; `partial` = bytes the receiver already has.
    fn run(data: &[u8], partial: Option<&[u8]>) -> Result<Vec<u8>, TransferError> {
        let mut tx = Outgoing::new("f", "a.bin", data.len() as u64, "application/octet-stream");
        let mut rx = Incoming::new("f", "a.bin", data.len() as u64, partial.map(|p| p.len() as u64));
        let mut disk: Vec<u8> = match partial { Some(p) if rx.accept_offset() > 0 => p.to_vec(), _ => vec![] };
        rx.hash_prefix(&disk.clone());
        let off = tx.on_accept(rx.accept_offset())?;
        tx.hash_prefix(&data[..off as usize]);
        while let Some((o, l)) = tx.next_chunk() {
            let chunk = &data[o as usize..o as usize + l];
            tx.on_sent(chunk)?;
            rx.on_data(o, chunk)?;
            disk.extend_from_slice(chunk);
        }
        let Msg::FileDone { sha256, .. } = tx.done_msg() else { unreachable!() };
        rx.on_done(&sha256)?;
        Ok(disk)
    }

    #[test]
    fn fresh_transfer_multi_chunk() {
        let d = file(CHUNK * 2 + 123);
        assert_eq!(run(&d, None).unwrap(), d);
    }

    #[test]
    fn empty_file() {
        assert_eq!(run(&[], None).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn resume_from_middle() {
        let d = file(CHUNK + 5000);
        let out = run(&d, Some(&d[..777_777])).unwrap();
        assert_eq!(out, d);
    }

    #[test]
    fn resume_when_already_complete() {
        let d = file(4096);
        assert_eq!(run(&d, Some(&d)).unwrap(), d);
    }

    #[test]
    fn partial_longer_than_offer_restarts() {
        assert_eq!(resume_offset(Some(10), 5), 0);
        assert_eq!(resume_offset(Some(5), 5), 5);
        assert_eq!(resume_offset(None, 5), 0);
        let d = file(1000);
        let mut longer = d.clone();
        longer.extend_from_slice(b"junk");
        assert_eq!(run(&d, Some(&longer)).unwrap(), d);
    }

    #[test]
    fn stale_partial_is_detected() {
        let d = file(10_000);
        let mut stale = d[..4000].to_vec();
        stale[100] ^= 0xff; // the file changed on the sender since the first attempt
        assert_eq!(run(&d, Some(&stale)), Err(TransferError::HashMismatch));
    }

    #[test]
    fn receiver_rejects_bad_chunks() {
        let mut rx = Incoming::new("f", "x", 10, None);
        assert_eq!(rx.on_data(3, b"abc"), Err(TransferError::BadOffset { expected: 0, got: 3 }));
        rx.on_data(0, b"0123456").unwrap();
        assert_eq!(rx.on_data(7, b"7890"), Err(TransferError::Overflow));
        assert_eq!(rx.on_done("00"), Err(TransferError::Incomplete { have: 7, size: 10 }));
        let mut rx = Incoming::new("f", "x", 10, Some(4));
        assert_eq!(rx.on_data(4, b"x"), Err(TransferError::PrefixNotHashed));
        let mut big = Incoming::new("f", "x", (CHUNK * 3) as u64, None);
        assert_eq!(big.on_data(0, &vec![0; CHUNK + 1]), Err(TransferError::ChunkTooLarge(CHUNK + 1)));
    }

    #[test]
    fn sender_rejects_bad_accept() {
        let mut tx = Outgoing::new("f", "x", 10, "");
        assert!(tx.next_chunk().is_none(), "nothing before acceptance");
        assert_eq!(tx.on_accept(11), Err(TransferError::AcceptBeyondEnd));
        assert_eq!(tx.on_accept(4), Ok(4));
        assert_eq!(tx.on_sent(b"x"), Err(TransferError::PrefixNotHashed));
        tx.hash_prefix(b"0123");
        assert_eq!(tx.next_chunk(), Some((4, 6)));
    }

    #[test]
    fn resume_keys() {
        let a = resume_key("fp1", "IMG_1.jpg", 100);
        assert_eq!(a.len(), 16);
        assert_eq!(a, resume_key("fp1", "IMG_1.jpg", 100));
        assert_ne!(a, resume_key("fp2", "IMG_1.jpg", 100));
        assert_ne!(a, resume_key("fp1", "IMG_1.jpg", 101));
    }
}
