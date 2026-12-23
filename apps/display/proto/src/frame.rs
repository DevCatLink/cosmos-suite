//! Framing on the TLS channel: `u32 BE header length` + JSON header + `header.len` payload bytes
//! (the same wire format as Cosmos Link, with Cosmos Display's own message set).

use std::fmt;
use std::io;

use crate::{Msg, MAX_HEADER, MAX_PAYLOAD};

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub msg: Msg,
    pub payload: Vec<u8>,
}

#[derive(Debug)]
pub enum FrameError {
    Io(io::Error),
    /// Header or payload over the limits: the stream can't be trusted any more.
    TooLarge(usize),
    /// A known message type with bad fields. The frame was consumed; the stream is still in sync.
    BadHeader(String),
    PayloadMismatch,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::Io(e) => write!(f, "{e}"),
            FrameError::TooLarge(n) => write!(f, "frame too large ({n} bytes)"),
            FrameError::BadHeader(e) => write!(f, "bad header: {e}"),
            FrameError::PayloadMismatch => write!(f, "payload size doesn't match the header"),
        }
    }
}
impl std::error::Error for FrameError {}

/// Serialize one frame. `payload.len()` must equal `msg.payload_len()`.
pub fn encode(msg: &Msg, payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if msg.payload_len() != payload.len() as u64 { return Err(FrameError::PayloadMismatch); }
    let header = serde_json::to_vec(msg).map_err(|e| FrameError::BadHeader(e.to_string()))?;
    if header.len() > MAX_HEADER { return Err(FrameError::TooLarge(header.len())); }
    let mut out = Vec::with_capacity(4 + header.len() + payload.len());
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Incremental decoder: `push` bytes as they arrive, then call `next` until it returns `Ok(None)`.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    /// Consumed bytes at the front of `buf` (compacted lazily: no memmove per frame).
    start: usize,
}

impl Decoder {
    pub fn new() -> Self { Self::default() }

    pub fn push(&mut self, data: &[u8]) {
        if self.start > 0 && self.start >= self.buf.len() / 2 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(data);
    }

    pub fn next(&mut self) -> Result<Option<Frame>, FrameError> {
        let b = &self.buf[self.start..];
        if b.len() < 4 { return Ok(None); }
        let hl = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
        if hl > MAX_HEADER { return Err(FrameError::TooLarge(hl)); }
        if b.len() < 4 + hl { return Ok(None); }
        // payload size from the raw JSON, so unknown message types stay in sync too
        let v: serde_json::Value = serde_json::from_slice(&b[4..4 + hl])
            .map_err(|e| FrameError::Io(io::Error::new(io::ErrorKind::InvalidData, format!("bad header, stream lost: {e}"))))?;
        let n = match v.get("len") {
            None | Some(serde_json::Value::Null) => 0,
            Some(l) => l.as_u64().ok_or_else(|| FrameError::Io(io::Error::new(io::ErrorKind::InvalidData, "len is not a number")))? as usize,
        };
        if n > MAX_PAYLOAD { return Err(FrameError::TooLarge(n)); }
        if b.len() < 4 + hl + n { return Ok(None); }
        let payload = b[4 + hl..4 + hl + n].to_vec();
        self.start += 4 + hl + n;
        let msg = serde_json::from_value(v).map_err(|e| FrameError::BadHeader(e.to_string()))?;
        Ok(Some(Frame { msg, payload }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<(Msg, Vec<u8>)> {
        vec![
            (Msg::Ping { ts: 5 }, vec![]),
            (Msg::Video { sid: 1, id: 7, ts: 99, key: true, len: 5 }, b"\0\0\0\x01e".to_vec()),
            (Msg::Text { s: "Grüße".into() }, vec![]),
            (Msg::CursorShape { w: 1, h: 1, hx: 0, hy: 0, len: 4 }, vec![1, 2, 3, 4]),
        ]
    }

    #[test]
    fn any_split() {
        let mut wire = Vec::new();
        for (m, p) in sample() { wire.extend(encode(&m, &p).unwrap()); }
        for step in 1..=wire.len() {
            let mut d = Decoder::new();
            let mut out = Vec::new();
            for piece in wire.chunks(step) {
                d.push(piece);
                while let Some(f) = d.next().unwrap() { out.push((f.msg, f.payload)); }
            }
            assert_eq!(out, sample(), "split {step}");
        }
    }

    #[test]
    fn mismatch_and_unknown() {
        assert!(matches!(encode(&Msg::Video { sid: 0, id: 0, ts: 0, key: false, len: 3 }, b"ab"), Err(FrameError::PayloadMismatch)));
        let hdr = br#"{"t":"future","len":2}"#;
        let mut wire = (hdr.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(hdr);
        wire.extend_from_slice(b"xy");
        wire.extend(encode(&Msg::KeyReq, &[]).unwrap());
        let mut d = Decoder::new();
        d.push(&wire);
        assert_eq!(d.next().unwrap().unwrap().msg, Msg::Unknown);
        assert_eq!(d.next().unwrap().unwrap().msg, Msg::KeyReq);
    }
}
