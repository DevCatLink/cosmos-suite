//! Live streaming: an RTMP publisher (RTMPS through rustls for Twitch and YouTube) on one network
//! thread of its own, so a slow connection never holds up the picture. The engine hands over
//! encoded packets; when the connection can't keep up, whole groups of pictures are dropped up to
//! the next keyframe, and a lost connection is opened again by itself.
//!
//! The stream key only goes into the publish command. No error text, log or status contains it.
//! Pure std + rustls (no Windows calls), so it is tested against a real server anywhere.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

// ---------- what the engine hands over ----------

/// Stream facts for the player (onMetaData).
#[derive(Clone, Debug)]
pub struct Meta { pub w: u32, pub h: u32, pub fps: u32, pub video_kbps: u32, pub audio_kbps: u32 }

/// Times in milliseconds since the stream began.
enum Item {
    Video { dts: u32, cts: u32, key: bool, data: Arc<Vec<u8>> },
    Audio { dts: u32, data: Arc<Vec<u8>> },
}
impl Item { fn dts(&self) -> u32 { match self { Item::Video { dts, .. } | Item::Audio { dts, .. } => *dts } } }

#[derive(Clone, PartialEq, Debug)]
pub enum Phase { Connecting, Live, Reconnecting(u32), Failed(String), Ended }

#[derive(Default)]
struct Queue {
    items: VecDeque<Item>,
    /// SPS and PPS as an AVCDecoderConfigurationRecord.
    avcc: Option<Vec<u8>>,
    /// Video is skipped until the next keyframe.
    wait_key: bool,
}

struct Inner {
    q: Mutex<Queue>,
    cv: Condvar,
    stop: AtomicBool,
    want_key: AtomicBool,
    phase: Mutex<Phase>,
    sent: AtomicU64,
    dropped: AtomicU64,
}

pub struct Publisher { inner: Arc<Inner>, thread: Option<JoinHandle<()>> }

/// More than this waiting to be sent means the connection can't keep up.
const MAX_LAG_MS: u32 = 2_500;
/// Tries to get a lost connection back before giving up (about two minutes).
const RETRIES: u32 = 12;

impl Publisher {
    /// `server`: rtmp(s)://host[:port]/app. Returns at once; `phase` tells how it goes.
    pub fn start(server: &str, key: String, meta: Meta) -> Result<Publisher, String> {
        let target = Target::parse(server)?;
        if key.trim().is_empty() { return Err("There is no stream key yet.".into()); }
        let inner = Arc::new(Inner {
            q: Mutex::new(Queue { wait_key: true, ..Default::default() }), cv: Condvar::new(), stop: AtomicBool::new(false),
            want_key: AtomicBool::new(false), phase: Mutex::new(Phase::Connecting), sent: AtomicU64::new(0), dropped: AtomicU64::new(0),
        });
        let i2 = inner.clone();
        let thread = std::thread::Builder::new().name("stream-net".into())
            .spawn(move || network(&i2, &target, key.trim(), &meta)).map_err(|e| e.to_string())?;
        Ok(Publisher { inner, thread: Some(thread) })
    }

    pub fn phase(&self) -> Phase { self.inner.phase.lock().unwrap().clone() }
    pub fn sent_bytes(&self) -> u64 { self.inner.sent.load(Ordering::Relaxed) }
    /// Pictures left out because the connection was too slow.
    pub fn dropped(&self) -> u64 { self.inner.dropped.load(Ordering::Relaxed) }
    /// The encoder should make a keyframe now (after a reconnect or a gap).
    pub fn take_want_key(&self) -> bool { self.inner.want_key.swap(false, Ordering::SeqCst) }

    /// An H.264 picture as the encoder made it (Annex B). `header`: SPS/PPS the encoder keeps
    /// outside the stream, if it does.
    pub fn video(&self, annexb: &[u8], header: Option<&[u8]>, pts: i64, dts: i64, key: bool) {
        let nals = split_nals(annexb);
        let mut q = self.inner.q.lock().unwrap();
        if key || q.avcc.is_none() {
            let extra = header.map(split_nals).unwrap_or_default();
            if let Some(c) = avcc(nals.iter().chain(&extra).copied()) { q.avcc = Some(c); }
        }
        if q.items.front().is_some_and(|f| (dts as u32).saturating_sub(f.dts()) > MAX_LAG_MS) {
            let before = q.items.len();
            q.items.retain(|i| matches!(i, Item::Audio { .. }));
            self.inner.dropped.fetch_add((before - q.items.len()) as u64, Ordering::Relaxed);
            // sound alone can't be behind this far unless nothing gets through
            while q.items.front().is_some_and(|f| (dts as u32).saturating_sub(f.dts()) > MAX_LAG_MS) { q.items.pop_front(); }
            if !q.wait_key { q.wait_key = true; self.inner.want_key.store(true, Ordering::SeqCst); }
        }
        if q.wait_key && !key {
            if *self.inner.phase.lock().unwrap() == Phase::Live { self.inner.dropped.fetch_add(1, Ordering::Relaxed); }
            return;
        }
        // parameter sets travel in the sequence header, access unit delimiters are not needed
        let mut data = Vec::with_capacity(annexb.len() + 16);
        for n in nals.iter().filter(|n| !matches!(n[0] & 0x1f, 7..=9)) {
            data.extend_from_slice(&(n.len() as u32).to_be_bytes());
            data.extend_from_slice(n);
        }
        if data.is_empty() { return; }
        q.wait_key = false;
        q.items.push_back(Item::Video { dts: dts.max(0) as u32, cts: (pts - dts).max(0) as u32, key, data: Arc::new(data) });
        self.inner.cv.notify_one();
    }

    /// One AAC frame without ADTS header.
    pub fn audio(&self, aac: Arc<Vec<u8>>, pts: i64) {
        if pts < 0 { return; }
        let mut q = self.inner.q.lock().unwrap();
        // the first thing a player gets is a picture
        if q.wait_key && q.items.is_empty() { return; }
        q.items.push_back(Item::Audio { dts: pts as u32, data: aac });
        self.inner.cv.notify_one();
    }

    pub fn stop(&self) { self.inner.stop.store(true, Ordering::SeqCst); self.inner.cv.notify_one(); }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        self.stop();
        // the goodbye takes a moment at most; a dead connection is left to its thread
        if let Some(t) = self.thread.take() {
            let until = Instant::now() + Duration::from_millis(1500);
            while !t.is_finished() && Instant::now() < until { std::thread::sleep(Duration::from_millis(10)); }
            if t.is_finished() { let _ = t.join(); }
        }
    }
}

// ---------- H.264 ----------

/// The NAL units of an Annex B buffer, without start codes and padding.
pub fn split_nals(b: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i + 2] > 1 { i += 3; }
        else if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 { starts.push(i + 3); i += 3; }
        else { i += 1; }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut e = starts.get(k + 1).map(|n| n - 3).unwrap_or(b.len());
        while e > s && b[e - 1] == 0 { e -= 1; }
        if e > s { out.push(&b[s..e]); }
    }
    out
}

pub fn avcc<'a>(nals: impl Iterator<Item = &'a [u8]> + Clone) -> Option<Vec<u8>> {
    let sps = nals.clone().find(|n| n[0] & 0x1f == 7 && n.len() >= 4)?;
    let pps = nals.clone().find(|n| n[0] & 0x1f == 8)?;
    let mut v = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    v.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    v.extend_from_slice(sps);
    v.push(1);
    v.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    v.extend_from_slice(pps);
    // High profile and up: chroma format 4:2:0, 8 bit, no extensions
    if matches!(sps[1], 100 | 110 | 122 | 144) { v.extend_from_slice(&[0xfd, 0xf8, 0xf8, 0]); }
    Some(v)
}

/// AudioSpecificConfig: AAC-LC, 48 kHz, stereo.
const ASC: [u8; 2] = [0x11, 0x90];
/// FLV audio tag header: AAC, 44 kHz flag (always set for AAC), 16 bit, stereo.
const AAC_TAG: u8 = 0xaf;

// ---------- AMF0 ----------

enum Amf<'a> { Num(f64), Str(&'a str), Bool(bool), Null, Obj(&'a [(&'a str, Amf<'a>)]), Array(&'a [(&'a str, Amf<'a>)]) }

fn amf(out: &mut Vec<u8>, v: &Amf) {
    let name = |out: &mut Vec<u8>, s: &str| { out.extend_from_slice(&(s.len() as u16).to_be_bytes()); out.extend_from_slice(s.as_bytes()); };
    match v {
        Amf::Num(n) => { out.push(0); out.extend_from_slice(&n.to_be_bytes()); }
        Amf::Bool(b) => out.extend_from_slice(&[1, *b as u8]),
        Amf::Str(s) => { out.push(2); name(out, s); }
        Amf::Null => out.push(5),
        Amf::Obj(p) | Amf::Array(p) => {
            if matches!(v, Amf::Obj(_)) { out.push(3); } else { out.push(8); out.extend_from_slice(&(p.len() as u32).to_be_bytes()); }
            for (k, x) in p.iter() { name(out, k); amf(out, x); }
            out.extend_from_slice(&[0, 0, 9]);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Val { Num(f64), Str(String), Obj(Vec<(String, Val)>), Other }

impl Val {
    fn get(&self, k: &str) -> Option<&str> {
        match self { Val::Obj(p) => p.iter().find(|(n, _)| n == k).and_then(|(_, v)| match v { Val::Str(s) => Some(s.as_str()), _ => None }), _ => None }
    }
}

/// Decode one value; None = damaged or an unknown type.
fn val(b: &mut &[u8], depth: u32) -> Option<Val> {
    fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> { let (a, r) = b.split_at_checked(n)?; *b = r; Some(a) }
    fn text(b: &mut &[u8]) -> Option<String> {
        let n = u16::from_be_bytes(take(b, 2)?.try_into().ok()?) as usize;
        Some(String::from_utf8_lossy(take(b, n)?).into_owned())
    }
    if depth > 8 { return None; }
    Some(match take(b, 1)?[0] {
        0 => Val::Num(f64::from_be_bytes(take(b, 8)?.try_into().ok()?)),
        1 => { take(b, 1)?; Val::Other }
        2 => Val::Str(text(b)?),
        t @ (3 | 8) => {
            if t == 8 { take(b, 4)?; }
            let mut p = Vec::new();
            loop {
                let k = text(b)?;
                if k.is_empty() && b.first() == Some(&9) { take(b, 1)?; break; }
                p.push((k, val(b, depth + 1)?));
            }
            Val::Obj(p)
        }
        5 | 6 => Val::Other,
        _ => return None,
    })
}

// ---------- connection ----------

struct Target { tls: bool, host: String, port: u16, app: String }

impl Target {
    fn parse(url: &str) -> Result<Target, String> {
        let bad = || "The server address should look like rtmps://server/app.".to_string();
        let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
        let tls = match scheme.to_ascii_lowercase().as_str() { "rtmps" => true, "rtmp" => false, _ => return Err(bad()) };
        let (host, app) = rest.split_once('/').ok_or_else(bad)?;
        let (host, port) = match host.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| bad())?),
            None => (host, if tls { 443 } else { 1935 }),
        };
        let app = app.trim_end_matches('/');
        if host.is_empty() || app.is_empty() { return Err(bad()); }
        Ok(Target { tls, host: host.into(), port, app: app.into() })
    }
    fn tc_url(&self) -> String { format!("{}://{}:{}/{}", if self.tls { "rtmps" } else { "rtmp" }, self.host, self.port, self.app) }
}

enum Io { Plain(TcpStream), Tls(Box<rustls::ClientConnection>, TcpStream) }

fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    #[cfg(test)]
    if let Some(der) = tests::extra_root() { let _ = roots.add(der.into()); }
    let _ = &mut roots;
    // ring, like the suite's other apps: aws-lc needs a C and assembler build for ARM64 Windows
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(Arc::new(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions().map_err(|e| e.to_string())?
        .with_root_certificates(roots).with_no_client_auth()))
}

impl Io {
    fn open(t: &Target) -> Result<Io, String> {
        let addrs: Vec<_> = (t.host.as_str(), t.port).to_socket_addrs().map_err(|_| format!("{} was not found. Is the internet connected?", t.host))?.collect();
        let mut last = "no address".to_string();
        for a in addrs {
            match TcpStream::connect_timeout(&a, Duration::from_secs(8)) {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
                    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                    if !t.tls { return Ok(Io::Plain(s)); }
                    let name = rustls::pki_types::ServerName::try_from(t.host.clone()).map_err(|_| "The server name is not valid.".to_string())?;
                    let c = rustls::ClientConnection::new(tls_config()?, name).map_err(|e| e.to_string())?;
                    return Ok(Io::Tls(Box::new(c), s));
                }
                Err(e) => last = e.to_string(),
            }
        }
        Err(format!("No connection to {}: {last}", t.host))
    }

    fn send(&mut self, b: &[u8]) -> std::io::Result<()> {
        match self {
            Io::Plain(s) => s.write_all(b),
            Io::Tls(c, s) => rustls::Stream::new(c.as_mut(), s).write_all(b),
        }
    }

    /// Blocking read (handshake).
    fn recv(&mut self, b: &mut [u8]) -> std::io::Result<()> {
        match self {
            Io::Plain(s) => s.read_exact(b),
            Io::Tls(c, s) => rustls::Stream::new(c.as_mut(), s).read_exact(b),
        }
    }

    /// Whatever has arrived, waiting at most `wait` (zero = not at all). Err = the server hung up.
    fn poll(&mut self, wait: Duration, out: &mut Vec<u8>) -> std::io::Result<()> {
        let s = match self { Io::Plain(s) | Io::Tls(_, s) => s };
        if wait.is_zero() { s.set_nonblocking(true)?; } else { s.set_read_timeout(Some(wait))?; }
        let mut buf = [0u8; 16 * 1024];
        let r = match self {
            Io::Plain(s) => s.read(&mut buf),
            Io::Tls(c, s) => rustls::Stream::new(c.as_mut(), s).read(&mut buf),
        };
        let s = match self { Io::Plain(s) | Io::Tls(_, s) => s };
        s.set_nonblocking(false)?;
        match r {
            Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => { out.extend_from_slice(&buf[..n]); Ok(()) }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

const OUT_CHUNK: usize = 60_000;

/// One message as chunks (full headers: simplest to get right, a few bytes per message).
fn chunks(out: &mut Vec<u8>, csid: u8, kind: u8, stream: u32, ts: u32, body: &[u8], chunk: usize) {
    let ext = ts >= 0xff_ffff;
    out.push(csid);
    out.extend_from_slice(&if ext { 0xff_ffff } else { ts }.to_be_bytes()[1..]);
    out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    out.push(kind);
    out.extend_from_slice(&stream.to_le_bytes());
    if ext { out.extend_from_slice(&ts.to_be_bytes()); }
    for (i, c) in body.chunks(chunk).enumerate() {
        if i > 0 {
            out.push(0xc0 | csid);
            if ext { out.extend_from_slice(&ts.to_be_bytes()); }
        }
        out.extend_from_slice(c);
    }
}

/// Incoming chunk stream → whole messages (type, body).
struct Reader { buf: Vec<u8>, chunk: usize, st: std::collections::HashMap<u32, ChunkState>, total: u64 }
#[derive(Default)]
struct ChunkState { len: usize, kind: u8, ext: bool, body: Vec<u8> }

impl Reader {
    fn new() -> Self { Reader { buf: Vec::new(), chunk: 128, st: Default::default(), total: 0 } }

    /// The next complete message, Ok(None) when more bytes are needed.
    fn next(&mut self) -> Result<Option<(u8, Vec<u8>)>, String> {
        loop {
            let b = &self.buf;
            let mut p = 0usize;
            let need = |p: usize, n: usize| b.len() >= p + n;
            if !need(0, 1) { return Ok(None); }
            let fmt = b[0] >> 6;
            let mut cs = (b[0] & 0x3f) as u32;
            p += 1;
            if cs == 0 { if !need(p, 1) { return Ok(None); } cs = 64 + b[p] as u32; p += 1; }
            else if cs == 1 { if !need(p, 2) { return Ok(None); } cs = 64 + b[p] as u32 + b[p + 1] as u32 * 256; p += 2; }
            let hl = [11, 7, 3, 0][fmt as usize];
            if !need(p, hl) { return Ok(None); }
            let h = b[p..p + hl].to_vec();
            p += hl;
            let known = self.st.get(&cs).map(|s| (s.len, s.kind, s.ext, s.body.len()));
            let (mut len, mut kind, mut ext, have) = known.unwrap_or_default();
            if hl >= 3 { ext = h[..3] == [0xff; 3]; }
            if hl >= 7 { len = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize; kind = h[6]; }
            if ext { if !need(p, 4) { return Ok(None); } p += 4; }
            if len > 1 << 20 { return Err("The server sent something that isn't RTMP.".into()); }
            let n = (len - have.min(len)).min(self.chunk);
            if !need(p, n) { return Ok(None); }
            let part = b[p..p + n].to_vec();
            self.buf.drain(..p + n);
            self.total += (p + n) as u64;
            let s = self.st.entry(cs).or_default();
            (s.len, s.kind, s.ext) = (len, kind, ext);
            s.body.extend(part);
            if s.body.len() >= s.len {
                let body = std::mem::take(&mut s.body);
                if kind == 1 && body.len() >= 4 {
                    self.chunk = (u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize).clamp(1, 1 << 20);
                }
                return Ok(Some((kind, body)));
            }
        }
    }
}

struct Conn { io: Io, rd: Reader, out: Vec<u8>, chunk: usize, stream: u32, acked: u64, window: u64,
    /// Every connection starts at time zero.
    base: u32 }

/// Why a connection ended.
enum Bad {
    /// Worth another try.
    Lost(String),
    /// The server said no (wrong key, already live elsewhere…).
    Refused(String),
}
fn lost(e: std::io::Error) -> Bad {
    Bad::Lost(match e.kind() {
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => "The server closed the connection.".into(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut => "The connection stopped answering.".into(),
        _ => e.to_string(),
    })
}

impl Conn {
    fn open(t: &Target, key: &str) -> Result<Conn, Bad> {
        let mut io = Io::open(t).map_err(Bad::Lost)?;
        // simple handshake: version and 1536 bytes, answered in kind
        let mut c = vec![3u8; 1537];
        c[1..9].fill(0);
        for (i, b) in c[9..].iter_mut().enumerate() { *b = (i as u32).wrapping_mul(2_654_435_761).to_be_bytes()[0]; }
        io.send(&c).map_err(lost)?;
        let mut s = vec![0u8; 1537];
        io.recv(&mut s).map_err(lost)?;
        if s[0] != 3 { return Err(Bad::Refused("This server does not speak RTMP.".into())); }
        io.send(&s[1..]).map_err(lost)?;
        io.recv(&mut vec![0u8; 1536]).map_err(lost)?;

        let mut c = Conn { io, rd: Reader::new(), out: Vec::new(), chunk: 128, stream: 0, acked: 0, window: 2_500_000, base: 0 };
        c.msg(2, 1, 0, 0, &(OUT_CHUNK as u32).to_be_bytes());
        c.chunk = OUT_CHUNK;
        let url = t.tc_url();
        c.cmd(0, &[Amf::Str("connect"), Amf::Num(1.0), Amf::Obj(&[
            ("app", Amf::Str(&t.app)), ("type", Amf::Str("nonprivate")), ("flashVer", Amf::Str("FMLE/3.0 (compatible; GalaxyRecord)")),
            ("swfUrl", Amf::Str(&url)), ("tcUrl", Amf::Str(&url)),
        ])]);
        c.flush()?;
        c.wait(|n, v| (n == "_result" && v.first() == Some(&Val::Num(1.0))).then_some(()))?;
        c.cmd(0, &[Amf::Str("releaseStream"), Amf::Num(2.0), Amf::Null, Amf::Str(key)]);
        c.cmd(0, &[Amf::Str("FCPublish"), Amf::Num(3.0), Amf::Null, Amf::Str(key)]);
        c.cmd(0, &[Amf::Str("createStream"), Amf::Num(4.0), Amf::Null]);
        c.flush()?;
        c.stream = c.wait(|n, v| match v { [Val::Num(id), _, Val::Num(s), ..] if n == "_result" && *id == 4.0 => Some(*s as u32), _ => None })?;
        c.cmd(c.stream, &[Amf::Str("publish"), Amf::Num(5.0), Amf::Null, Amf::Str(key), Amf::Str("live")]);
        c.flush()?;
        c.wait(|n, v| (n == "onStatus" && v.iter().any(|x| x.get("code") == Some("NetStream.Publish.Start"))).then_some(()))?;
        Ok(c)
    }

    fn msg(&mut self, csid: u8, kind: u8, stream: u32, ts: u32, body: &[u8]) { chunks(&mut self.out, csid, kind, stream, ts, body, self.chunk); }
    fn cmd(&mut self, stream: u32, v: &[Amf]) {
        let mut b = Vec::new();
        for x in v { amf(&mut b, x); }
        self.msg(3, 20, stream, 0, &b);
    }
    fn flush(&mut self) -> Result<(), Bad> {
        let r = self.io.send(&self.out).map_err(lost);
        self.out.clear();
        r
    }

    /// Read what arrived, answer housekeeping, and hand commands (name, arguments) to `f`.
    fn read(&mut self, wait: Duration, f: &mut dyn FnMut(&str, &[Val])) -> Result<(), Bad> {
        let mut buf = std::mem::take(&mut self.rd.buf);
        let r = self.io.poll(wait, &mut buf);
        self.rd.buf = buf;
        let mut refused = None;
        while let Some((kind, b)) = self.rd.next().map_err(Bad::Refused)? {
            match kind {
                4 if b.len() >= 6 && b[..2] == [0, 6] => { let mut a = vec![0, 7]; a.extend_from_slice(&b[2..6]); self.msg(2, 4, 0, 0, &a); }
                5 if b.len() >= 4 => self.window = u32::from_be_bytes([b[0], b[1], b[2], b[3]]).max(1024) as u64,
                20 | 17 => {
                    let mut p = &b[(kind == 17) as usize..];
                    let mut v = Vec::new();
                    while let Some(x) = val(&mut p, 0) { v.push(x); if p.is_empty() { break; } }
                    let Some(Val::Str(name)) = v.first().cloned() else { continue };
                    let code = v.iter().find_map(|x| x.get("code")).unwrap_or("").to_string();
                    let level = v.iter().find_map(|x| x.get("level")).unwrap_or("").to_string();
                    // answers to releaseStream / FCPublish may be errors; they don't matter
                    let optional = matches!(v.get(1), Some(Val::Num(n)) if *n == 2.0 || *n == 3.0);
                    if (name == "_error" && !optional) || (name == "onStatus" && level == "error") { refused = Some(refusal(&code)); }
                    f(&name, &v[1..]);
                }
                _ => {}
            }
        }
        if self.rd.total - self.acked > self.window / 2 {
            self.acked = self.rd.total;
            let n = (self.rd.total as u32).to_be_bytes();
            self.msg(2, 3, 0, 0, &n);
        }
        if !self.out.is_empty() { self.flush()?; }
        if let Some(m) = refused { return Err(Bad::Refused(m)); }
        r.map_err(lost)
    }

    fn wait<T>(&mut self, mut f: impl FnMut(&str, &[Val]) -> Option<T>) -> Result<T, Bad> {
        let until = Instant::now() + Duration::from_secs(10);
        let mut got = None;
        while Instant::now() < until {
            self.read(Duration::from_millis(250), &mut |n, v| if got.is_none() { got = f(n, v); })?;
            if let Some(g) = got.take() { return Ok(g); }
        }
        Err(Bad::Lost("The server did not answer.".into()))
    }

    fn start_media(&mut self, m: &Meta, avcc: &[u8], ts: u32) {
        self.base = ts;
        let ts = 0;
        let mut b = Vec::new();
        amf(&mut b, &Amf::Str("@setDataFrame"));
        amf(&mut b, &Amf::Str("onMetaData"));
        amf(&mut b, &Amf::Array(&[
            ("duration", Amf::Num(0.0)), ("width", Amf::Num(m.w as f64)), ("height", Amf::Num(m.h as f64)),
            ("framerate", Amf::Num(m.fps as f64)), ("videocodecid", Amf::Num(7.0)), ("videodatarate", Amf::Num(m.video_kbps as f64)),
            ("audiocodecid", Amf::Num(10.0)), ("audiodatarate", Amf::Num(m.audio_kbps as f64)), ("audiosamplerate", Amf::Num(48_000.0)),
            ("audiosamplesize", Amf::Num(16.0)), ("audiochannels", Amf::Num(2.0)), ("stereo", Amf::Bool(true)), ("encoder", Amf::Str("Cosmos Record")),
        ]));
        let st = self.stream;
        self.msg(4, 18, st, ts, &b);
        let mut v = vec![0x17, 0, 0, 0, 0];
        v.extend_from_slice(avcc);
        self.msg(6, 9, st, ts, &v);
        self.msg(4, 8, st, ts, &[AAC_TAG, 0, ASC[0], ASC[1]]);
    }

    fn item(&mut self, i: &Item) {
        let st = self.stream;
        match i {
            Item::Video { dts, cts, key, data } => {
                let mut b = Vec::with_capacity(data.len() + 5);
                b.extend_from_slice(&[if *key { 0x17 } else { 0x27 }, 1]);
                b.extend_from_slice(&cts.to_be_bytes()[1..]);
                b.extend_from_slice(data);
                self.msg(6, 9, st, dts.saturating_sub(self.base), &b);
            }
            Item::Audio { dts, data } => {
                let mut b = Vec::with_capacity(data.len() + 2);
                b.extend_from_slice(&[AAC_TAG, 1]);
                b.extend_from_slice(data);
                self.msg(4, 8, st, dts.saturating_sub(self.base), &b);
            }
        }
    }
}

fn refusal(code: &str) -> String {
    match code {
        "NetStream.Publish.BadName" | "NetStream.Publish.Denied" | "NetStream.Publish.Unauthorized" | "NetConnection.Connect.Rejected" =>
            "The server refused the stream. Check the stream key, and that you aren't live from somewhere else.".into(),
        "" => "The server refused the stream.".into(),
        c => format!("The server refused the stream ({c})."),
    }
}

fn network(inner: &Inner, t: &Target, key: &str, meta: &Meta) {
    let set = |p: Phase| *inner.phase.lock().unwrap() = p;
    let mut tries = 0u32;
    let mut was_live = false;
    loop {
        if inner.stop.load(Ordering::SeqCst) { set(Phase::Ended); return; }
        let began = Instant::now();
        let end = match Conn::open(t, key) {
            Ok(c) => {
                was_live = true;
                { let mut q = inner.q.lock().unwrap(); q.items.clear(); q.wait_key = true; }
                inner.want_key.store(true, Ordering::SeqCst);
                set(Phase::Live);
                match publish(inner, c, meta) { Ok(()) => { set(Phase::Ended); return; } Err(e) => e }
            }
            Err(e) => e,
        };
        if inner.stop.load(Ordering::SeqCst) { set(Phase::Ended); return; }
        // it ran well for a while: count from the start again
        if began.elapsed() > Duration::from_secs(60) { tries = 0; }
        let msg = match end {
            // right after a drop the service may still think the old connection is live
            Bad::Refused(m) if !was_live => { set(Phase::Failed(m)); return; }
            Bad::Refused(m) | Bad::Lost(m) => m,
        };
        tries += 1;
        if tries > if was_live { RETRIES } else { 2 } { set(Phase::Failed(msg)); return; }
        set(if was_live { Phase::Reconnecting(tries) } else { Phase::Connecting });
        let until = Instant::now() + Duration::from_secs((1u64 << tries.min(4)).min(12));
        while Instant::now() < until && !inner.stop.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(50)); }
    }
}

fn publish(inner: &Inner, mut c: Conn, meta: &Meta) -> Result<(), Bad> {
    let mut started = false;
    let mut heard = Instant::now();
    let mut last = 0;
    loop {
        let (item, avcc) = {
            let mut q = inner.q.lock().unwrap();
            if q.items.is_empty() && !inner.stop.load(Ordering::SeqCst) {
                q = inner.cv.wait_timeout(q, Duration::from_millis(100)).unwrap().0;
            }
            let i = q.items.pop_front();
            (i, if started { None } else { q.avcc.clone() })
        };
        if let Some(i) = &item {
            if !started {
                // the first item after (re)connecting is a keyframe, so its parameter sets are known
                let Some(a) = avcc else { continue };
                c.start_media(meta, &a, i.dts());
                started = true;
            }
            c.item(i);
            last = i.dts();
            let n = c.out.len() as u64;
            c.flush()?;
            inner.sent.fetch_add(n, Ordering::Relaxed);
        }
        if heard.elapsed() >= Duration::from_millis(50) {
            heard = Instant::now();
            c.read(Duration::ZERO, &mut |_, _| {})?;
        }
        if inner.stop.load(Ordering::SeqCst) {
            let st = c.stream;
            // the sequence end lets players finish cleanly
            if started { c.msg(6, 9, st, last.saturating_sub(c.base), &[0x17, 2, 0, 0, 0]); }
            c.cmd(st, &[Amf::Str("deleteStream"), Amf::Num(6.0), Amf::Null, Amf::Num(st as f64)]);
            let _ = c.flush();
            if let Io::Tls(t, s) = &mut c.io { t.send_close_notify(); let _ = t.write_tls(s); }
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn extra_root() -> Option<Vec<u8>> { std::fs::read(std::env::var_os("GR_TEST_ROOT")?).ok() }

    #[test]
    fn addresses() {
        let t = Target::parse("rtmps://a.rtmps.youtube.com:443/live2").unwrap();
        assert_eq!((t.tls, t.host.as_str(), t.port, t.app.as_str()), (true, "a.rtmps.youtube.com", 443, "live2"));
        assert_eq!(Target::parse("rtmp://127.0.0.1/live/").unwrap().port, 1935);
        for bad in ["http://x/y", "rtmp://x", "rtmp:///a", "x"] { assert!(Target::parse(bad).is_err()); }
    }

    #[test]
    fn nal_units() {
        let b = [0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 9, 0, 0, 1, 0x65, 0, 0, 3, 1, 5, 0, 0];
        assert_eq!(split_nals(&b), [&[0x67u8, 1, 2, 3][..], &[0x68, 9], &[0x65, 0, 0, 3, 1, 5]]);
        let a = avcc(split_nals(&b).into_iter()).unwrap();
        assert_eq!(a, [1, 1, 2, 3, 0xff, 0xe1, 0, 4, 0x67, 1, 2, 3, 1, 0, 2, 0x68, 9]);
    }

    #[test]
    fn chunks_come_back_whole() {
        for (ts, chunk) in [(5u32, 128usize), (0x0100_0000, 100)] {
            let body: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
            let mut out = Vec::new();
            chunks(&mut out, 2, 1, 0, 0, &(chunk as u32).to_be_bytes(), 128);
            chunks(&mut out, 6, 9, 1, ts, &body, chunk);
            let mut r = Reader::new();
            let mut got = Vec::new();
            // a few bytes at a time, as the network may deliver them
            for c in out.chunks(7) { r.buf.extend_from_slice(c); while let Some(m) = r.next().unwrap() { got.push(m); } }
            assert_eq!(got.len(), 2);
            assert_eq!(got[1], (9, body));
            assert_eq!(r.total, out.len() as u64);
        }
    }

    /// Damaged input must end in an error or nothing, never in a panic.
    #[test]
    fn garbage_is_survived() {
        let mut x = 1u32;
        for _ in 0..300 {
            let b: Vec<u8> = (0..400).map(|_| { x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345); (x >> 16) as u8 }).collect();
            let mut r = Reader::new();
            r.buf = b.clone();
            while let Ok(Some(_)) = r.next() {}
            let mut p = &b[..];
            while val(&mut p, 0).is_some() && !p.is_empty() {}
            split_nals(&b);
        }
    }

    /// Publish a real H.264/AAC file: GR_TEST_URL (server/app), GR_TEST_H264 (Annex B, 30 fps, one
    /// picture per access unit delimiter), GR_TEST_AAC (ADTS). Skipped without them.
    #[test]
    fn publishes_to_a_server() {
        let (Ok(url), Ok(h264), Ok(aac)) = (std::env::var("GR_TEST_URL"), std::env::var("GR_TEST_H264"), std::env::var("GR_TEST_AAC")) else { return };
        let (v, a) = (std::fs::read(h264).unwrap(), std::fs::read(aac).unwrap());
        // pictures start at an access unit delimiter
        let mut at: Vec<usize> = v.windows(6).enumerate().filter(|(_, w)| w[..5] == [0, 0, 0, 1, 9]).map(|(i, _)| i).collect();
        at.push(v.len());
        let mut sounds = Vec::new();
        let mut p = 0;
        while p + 7 <= a.len() {
            let len = ((a[p + 3] as usize & 3) << 11) | ((a[p + 4] as usize) << 3) | (a[p + 5] as usize >> 5);
            sounds.push(Arc::new(a[p + 7..p + len].to_vec()));
            p += len;
        }
        let meta = Meta { w: 320, h: 180, fps: 30, video_kbps: 300, audio_kbps: 128 };
        let p = Publisher::start(&url, "test-key".into(), meta).unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while p.phase() != Phase::Live { assert!(Instant::now() < until, "{:?}", p.phase()); std::thread::sleep(Duration::from_millis(20)); }
        let t0 = Instant::now();
        let mut s = 0;
        for (i, w) in at.windows(2).enumerate() {
            let t = i as i64 * 1000 / 30;
            while (t0.elapsed().as_millis() as i64) < t { std::thread::sleep(Duration::from_millis(1)); }
            let pic = &v[w[0]..w[1]];
            p.video(pic, None, t, t, split_nals(pic).iter().any(|n| n[0] & 0x1f == 5));
            while s < sounds.len() && (s as i64 * 1024 * 1000 / 48_000) <= t { p.audio(sounds[s].clone(), s as i64 * 1024 * 1000 / 48_000); s += 1; }
        }
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!((p.phase(), p.dropped()), (Phase::Live, 0));
        println!("sent {} bytes", p.sent_bytes());
    }
}
