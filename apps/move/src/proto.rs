//! The connection between the two laptops: SPAKE2 turns the move code into a shared key (a wrong
//! code or somebody in between never gets one), then every frame is AES-256-GCM with a counter.
//! Frame: u32 length + sealed (type byte + body).

use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};

pub const PORT: u16 = 47845;
pub const FIND_PORT: u16 = 47846;
pub const CHUNK: usize = 256 * 1024;
const MAX_FRAME: usize = 8 * 1024 * 1024;
const MAGIC: &[u8; 8] = b"GMOVE\x001\n";

pub const PING: u8 = 0;
pub const HELLO: u8 = 1;
pub const SCANNING: u8 = 2;
pub const ITEMS: u8 = 3;
pub const SCAN_DONE: u8 = 4;
pub const WANT: u8 = 5;
pub const WANT_END: u8 = 6;
pub const FILE: u8 = 7;
pub const DATA: u8 = 8;
pub const FILE_END: u8 = 9;
pub const FILE_ERR: u8 = 10;
pub const GET_EXTRAS: u8 = 11;
pub const EXTRAS: u8 = 12;
pub const ALL_SENT: u8 = 13;
pub const FINISHED: u8 = 14;
/// Old side, now and then: the wireless link as it sees it (channel, kbit/s).
pub const LINK: u8 = 15;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Hello {
    pub version: String,
    pub computer: String,
    pub model: String,
    /// Old side: which scan its file numbers belong to. New side: the scan it already holds.
    pub scan: u64,
}

fn broken(t: &str) -> Error { Error::new(ErrorKind::InvalidData, t.to_string()) }

struct Half { key: LessSafeKey, n: u64 }
impl Half {
    fn nonce(&mut self) -> Nonce {
        let mut b = [0u8; 12];
        b[4..].copy_from_slice(&self.n.to_be_bytes());
        self.n += 1;
        Nonce::assume_unique_for_key(b)
    }
}

pub struct Reader { s: TcpStream, half: Half, buf: Vec<u8> }
/// Frames collect in `buf` between `hold` calls, so that small files don't each cost their own packets.
pub struct Writer { s: TcpStream, half: Half, buf: Vec<u8>, hold: bool }
pub type SharedWriter = Arc<Mutex<Writer>>;

struct L32;
impl hkdf::KeyType for L32 { fn len(&self) -> usize { 32 } }

fn key(secret: &[u8], info: &[u8]) -> LessSafeKey {
    let mut k = [0u8; 32];
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"galaxy-move v1").extract(secret);
    prk.expand(&[info], L32).and_then(|o| o.fill(&mut k)).expect("32 bytes");
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &k).expect("32 bytes"))
}

/// Shakes hands and swaps greetings. `PermissionDenied` = the codes don't match.
pub fn connect(mut s: TcpStream, code: &[u8], is_old: bool, hello: &Hello) -> Result<(Reader, Writer, Hello)> {
    let _ = s.set_nodelay(true);
    crate::sys::big_send_buffer(&s);
    // on the socket that is read, before cloning: a clone doesn't pass timeouts on (Windows)
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(120)))?;
    let (pw, a, b) = (Password::new(code), Identity::new(b"galaxy-move old"), Identity::new(b"galaxy-move new"));
    let (state, mine) = if is_old { Spake2::<Ed25519Group>::start_a(&pw, &a, &b) } else { Spake2::<Ed25519Group>::start_b(&pw, &a, &b) };
    s.write_all(MAGIC)?;
    s.write_all(&mine)?;
    let mut theirs = [0u8; 8 + 33];
    s.read_exact(&mut theirs)?;
    if &theirs[..8] != MAGIC { return Err(broken("the other side isn't Cosmos Move, or another version")); }
    let shared = state.finish(&theirs[8..]).map_err(|_| broken("handshake"))?;
    let (old, new) = (key(&shared, b"old to new"), key(&shared, b"new to old"));
    let (tx, rx) = if is_old { (old, new) } else { (new, old) };
    let mut w = Writer { s: s.try_clone()?, half: Half { key: tx, n: 0 }, buf: vec![], hold: false };
    let mut r = Reader { s, half: Half { key: rx, n: 0 }, buf: vec![] };
    w.json(HELLO, hello)?;
    let (t, body) = r.next()?;
    if t != HELLO { return Err(broken("greeting")); }
    let peer = serde_json::from_slice(body)?;
    r.s.set_read_timeout(Some(Duration::from_secs(45)))?;
    Ok((r, w, peer))
}

impl Writer {
    pub fn send(&mut self, t: u8, body: &[u8]) -> Result<()> { self.send2(t, body, &[]) }
    pub fn send2(&mut self, t: u8, a: &[u8], b: &[u8]) -> Result<()> {
        let len = (1 + a.len() + b.len() + 16) as u32;
        if len as usize > MAX_FRAME { return Err(broken("frame too long")); }
        let at = self.buf.len();
        self.buf.extend_from_slice(&len.to_be_bytes());
        self.buf.push(t);
        self.buf.extend_from_slice(a);
        self.buf.extend_from_slice(b);
        let nonce = self.half.nonce();
        let tag = self.half.key.seal_in_place_separate_tag(nonce, Aad::from(len.to_be_bytes()), &mut self.buf[at + 4..]).map_err(|_| broken("seal"))?;
        self.buf.extend_from_slice(tag.as_ref());
        if self.hold && self.buf.len() < CHUNK { return Ok(()); }
        self.flush()
    }
    /// While on, frames wait until there is enough for a good load. Off sends what is there.
    pub fn hold(&mut self, on: bool) -> Result<()> { self.hold = on; if on { Ok(()) } else { self.flush() } }
    fn flush(&mut self) -> Result<()> {
        if self.buf.is_empty() { return Ok(()); }
        let r = self.s.write_all(&self.buf);
        self.buf.clear();
        r
    }
    pub fn json(&mut self, t: u8, v: &impl Serialize) -> Result<()> { let b = serde_json::to_vec(v)?; self.send(t, &b) }
    pub fn close(&self) { let _ = self.s.shutdown(std::net::Shutdown::Both); }
}

impl Reader {
    /// The next frame, pings included. Its body stays valid until the next call.
    pub fn next(&mut self) -> Result<(u8, &[u8])> {
        let mut l = [0u8; 4];
        self.s.read_exact(&mut l)?;
        let len = u32::from_be_bytes(l) as usize;
        if !(17..=MAX_FRAME).contains(&len) { return Err(broken("frame length")); }
        self.buf.resize(len, 0);
        self.s.read_exact(&mut self.buf)?;
        let nonce = self.half.nonce();
        let plain = self.half.key.open_in_place(nonce, Aad::from(l), &mut self.buf)
            .map_err(|_| Error::new(ErrorKind::PermissionDenied, "the codes don't match"))?;
        Ok((plain[0], &plain[1..]))
    }
}

/// Keeps the connection known to be alive while nothing else is said. Ends with the connection.
pub fn keep_alive(w: &SharedWriter) {
    let w = Arc::downgrade(w);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(5));
        let Some(w) = w.upgrade() else { return };
        if w.lock().unwrap().send(PING, &[]).is_err() { return; }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pair(a: &'static [u8], b: &'static [u8]) -> (Result<(Reader, Writer, Hello)>, Result<(Reader, Writer, Hello)>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || connect(TcpStream::connect(addr).unwrap(), a, true, &Hello { computer: "old".into(), ..Default::default() }));
        let n = connect(l.accept().unwrap().0, b, false, &Hello { computer: "new".into(), ..Default::default() });
        (t.join().unwrap(), n)
    }
    #[test]
    fn same_code_talks_and_wrong_code_does_not() {
        let (o, n) = pair(b"ABCDEFGHJK", b"ABCDEFGHJK");
        let ((mut or, mut ow, oh), (mut nr, mut nw, nh)) = (o.unwrap(), n.unwrap());
        assert_eq!((oh.computer.as_str(), nh.computer.as_str()), ("new", "old"));
        let big = vec![7u8; 3_000_000];
        let t = std::thread::spawn(move || { ow.send(DATA, &big).unwrap(); ow.send(PING, &[]).unwrap(); });
        let (k, b) = nr.next().unwrap();
        assert!(k == DATA && b.len() == 3_000_000 && b.iter().all(|x| *x == 7));
        assert_eq!(nr.next().unwrap().0, PING);
        t.join().unwrap();
        nw.send(WANT_END, b"x").unwrap();
        assert_eq!(or.next().unwrap(), (WANT_END, &b"x"[..]));
        let (o, n) = pair(b"ABCDEFGHJK", b"ABCDEFGHJM");
        assert_eq!(o.err().unwrap().kind(), ErrorKind::PermissionDenied);
        assert_eq!(n.err().unwrap().kind(), ErrorKind::PermissionDenied);
    }
}
