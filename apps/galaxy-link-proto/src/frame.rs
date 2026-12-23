//! Framing: `u32 BE header length` + JSON header + optional payload of `header.len` bytes.
//!
//! Two decoders: [`read_frame`] for blocking streams, and [`Decoder`] for callers that receive
//! bytes in arbitrary pieces (non-blocking sockets, Android `InputStream` wrappers).
//! The payload length is taken from the raw JSON `len` field, so the stream stays in sync even
//! for message types this build doesn't know.

use std::fmt;
use std::io::{self, Read, Write};

use crate::{Msg, MAX_HEADER, MAX_PAYLOAD};

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub msg: Msg,
    pub payload: Vec<u8>,
}

#[derive(Debug)]
pub enum FrameError {
    Io(io::Error),
    /// Header or payload larger than the limits: the stream can't be trusted any more.
    TooLarge(usize),
    /// The header was not valid JSON / not a valid message. The frame was consumed, so the
    /// stream is still in sync and the caller may continue.
    BadHeader(String),
    /// `len` in the header doesn't match the payload handed to [`encode`].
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
impl From<io::Error> for FrameError {
    fn from(e: io::Error) -> Self { FrameError::Io(e) }
}

/// Serialize one frame. `payload.len()` must equal `msg.payload_len()`.
pub fn encode(msg: &Msg, payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if msg.payload_len() != payload.len() as u64 {
        return Err(FrameError::PayloadMismatch);
    }
    let header = serde_json::to_vec(msg).map_err(|e| FrameError::BadHeader(e.to_string()))?;
    if header.len() > MAX_HEADER { return Err(FrameError::TooLarge(header.len())); }
    let mut out = Vec::with_capacity(4 + header.len() + payload.len());
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Write one frame (header and payload in a single write, so TLS records stay large).
pub fn write_frame<W: Write>(w: &mut W, msg: &Msg, payload: &[u8]) -> Result<(), FrameError> {
    w.write_all(&encode(msg, payload)?)?;
    Ok(())
}

/// Payload size announced by a raw header (any message type, known or not).
fn declared_len(v: &serde_json::Value) -> Result<usize, FrameError> {
    match v.get("len") {
        None | Some(serde_json::Value::Null) => Ok(0),
        Some(l) => {
            let n = l.as_u64().ok_or_else(|| FrameError::BadHeader("len is not a number".into()))? as usize;
            if n > MAX_PAYLOAD { Err(FrameError::TooLarge(n)) } else { Ok(n) }
        }
    }
}

fn parse_header(raw: &[u8]) -> Result<(serde_json::Value, usize), FrameError> {
    let v: serde_json::Value = serde_json::from_slice(raw).map_err(|e| FrameError::BadHeader(e.to_string()))?;
    let n = declared_len(&v)?;
    Ok((v, n))
}

/// Unparseable JSON: the payload length is unknown, so the stream can't be resynchronised.
fn lost(e: FrameError) -> FrameError {
    match e {
        FrameError::BadHeader(m) => FrameError::Io(io::Error::new(io::ErrorKind::InvalidData, format!("bad header, stream lost: {m}"))),
        o => o,
    }
}

fn to_msg(v: serde_json::Value) -> Result<Msg, FrameError> {
    serde_json::from_value(v).map_err(|e| FrameError::BadHeader(e.to_string()))
}

/// Blocking read of one frame. `Ok(None)` on a clean end of stream between frames.
pub fn read_frame<R: Read>(r: &mut R) -> Result<Option<Frame>, FrameError> {
    let mut lenb = [0u8; 4];
    // distinguish "closed between frames" from "closed in the middle of a frame"
    let mut got = 0;
    while got < 4 {
        match r.read(&mut lenb[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let hl = u32::from_be_bytes(lenb) as usize;
    if hl > MAX_HEADER { return Err(FrameError::TooLarge(hl)); }
    let mut raw = vec![0u8; hl];
    r.read_exact(&mut raw)?;
    let (v, n) = parse_header(&raw).map_err(lost)?;
    let mut payload = vec![0u8; n];
    r.read_exact(&mut payload)?;
    Ok(Some(Frame { msg: to_msg(v)?, payload }))
}

/// Incremental decoder: `push` bytes as they arrive, then call `next` until it returns `Ok(None)`.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    /// Bytes at the front of `buf` already consumed (compacted lazily to avoid memmoves per frame).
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

    /// Bytes received but not yet returned as frames.
    pub fn pending(&self) -> usize { self.buf.len() - self.start }

    pub fn next(&mut self) -> Result<Option<Frame>, FrameError> {
        let b = &self.buf[self.start..];
        if b.len() < 4 { return Ok(None); }
        let hl = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
        if hl > MAX_HEADER { return Err(FrameError::TooLarge(hl)); }
        if b.len() < 4 + hl { return Ok(None); }
        let (v, n) = parse_header(&b[4..4 + hl]).map_err(lost)?;
        if b.len() < 4 + hl + n { return Ok(None); }
        let payload = b[4 + hl..4 + hl + n].to_vec();
        self.start += 4 + hl + n;
        let msg = to_msg(v)?; // a known type with bad fields: frame consumed, stream still in sync
        Ok(Some(Frame { msg, payload }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample() -> Vec<(Msg, Vec<u8>)> {
        vec![
            (Msg::Ping, vec![]),
            (Msg::FileData { id: "f1".into(), offset: 1 << 20, len: 5 }, b"hello".to_vec()),
            (Msg::Clip { text: "Grüße 👋".into() }, vec![]),
            (Msg::ClipImg { mime: "image/png".into(), len: 3 }, vec![1, 2, 3]),
            (Msg::Battery { percent: 81, charging: true }, vec![]),
        ]
    }

    #[test]
    fn encode_layout() {
        let f = encode(&Msg::Ping, &[]).unwrap();
        assert_eq!(&f[..4], &(12u32).to_be_bytes());
        assert_eq!(&f[4..], br#"{"t":"ping"}"#);
        let j: serde_json::Value = serde_json::from_slice(&f[4..]).unwrap();
        assert_eq!(j["t"], "ping");
        assert_eq!(f.len(), 4 + u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize);
    }

    #[test]
    fn payload_must_match_header() {
        assert!(matches!(encode(&Msg::FileData { id: "x".into(), offset: 0, len: 4 }, b"abc"), Err(FrameError::PayloadMismatch)));
    }

    #[test]
    fn blocking_roundtrip() {
        let mut wire = Vec::new();
        for (m, p) in sample() { write_frame(&mut wire, &m, &p).unwrap(); }
        let mut c = Cursor::new(wire);
        for (m, p) in sample() {
            let f = read_frame(&mut c).unwrap().unwrap();
            assert_eq!(f.msg, m);
            assert_eq!(f.payload, p);
        }
        assert!(read_frame(&mut c).unwrap().is_none(), "clean EOF between frames");
    }

    #[test]
    fn eof_inside_frame_is_an_error() {
        let f = encode(&Msg::FileData { id: "x".into(), offset: 0, len: 4 }, b"abcd").unwrap();
        let mut c = Cursor::new(f[..f.len() - 2].to_vec());
        assert!(matches!(read_frame(&mut c), Err(FrameError::Io(_))));
        let mut c = Cursor::new(f[..2].to_vec());
        assert!(matches!(read_frame(&mut c), Err(FrameError::Io(_))));
    }

    #[test]
    fn incremental_any_split() {
        let mut wire = Vec::new();
        for (m, p) in sample() { wire.extend(encode(&m, &p).unwrap()); }
        // feed in every chunk size from 1 byte to the whole stream
        for step in 1..=wire.len() {
            let mut d = Decoder::new();
            let mut out = Vec::new();
            for piece in wire.chunks(step) {
                d.push(piece);
                while let Some(f) = d.next().unwrap() { out.push((f.msg, f.payload)); }
            }
            assert_eq!(out, sample(), "split size {step}");
            assert_eq!(d.pending(), 0);
        }
    }

    #[test]
    fn unknown_type_payload_is_skipped() {
        let hdr = br#"{"t":"future_thing","len":3}"#;
        let mut wire = (hdr.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(hdr);
        wire.extend_from_slice(b"xyz");
        wire.extend(encode(&Msg::Pong, &[]).unwrap());
        let mut d = Decoder::new();
        d.push(&wire);
        let f = d.next().unwrap().unwrap();
        assert_eq!(f.msg, Msg::Unknown);
        assert_eq!(f.payload, b"xyz");
        assert_eq!(d.next().unwrap().unwrap().msg, Msg::Pong);
    }

    #[test]
    fn bad_fields_keep_stream_in_sync() {
        let hdr = br#"{"t":"file_accept","id":"a"}"#; // missing offset
        let mut wire = (hdr.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(hdr);
        wire.extend(encode(&Msg::Ping, &[]).unwrap());
        let mut d = Decoder::new();
        d.push(&wire);
        assert!(matches!(d.next(), Err(FrameError::BadHeader(_))));
        assert_eq!(d.next().unwrap().unwrap().msg, Msg::Ping);
    }

    #[test]
    fn oversize_is_rejected() {
        let mut d = Decoder::new();
        d.push(&((MAX_HEADER as u32) + 1).to_be_bytes());
        assert!(matches!(d.next(), Err(FrameError::TooLarge(_))));
        let hdr = format!(r#"{{"t":"clip_img","mime":"image/png","len":{}}}"#, MAX_PAYLOAD + 1);
        let mut wire = (hdr.len() as u32).to_be_bytes().to_vec();
        wire.extend_from_slice(hdr.as_bytes());
        assert!(matches!(read_frame(&mut Cursor::new(wire)), Err(FrameError::TooLarge(_))));
    }
}
