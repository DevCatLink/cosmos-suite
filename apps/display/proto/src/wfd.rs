//! Receiver for Windows' own wireless display (Win + K), over the normal network.
//!
//! Windows on ARM refuses every virtual display driver that Microsoft hasn't signed, but it has
//! one of its own: the one behind "Cast". It adds a real monitor for whatever receiver it
//! connects to, so the tablet acts as one:
//!
//! 1. The tablet is announced through mDNS as `_display._tcp`, port [`MICE_PORT`], TXT
//!    `container_id={GUID}` (the app does that through Android's NsdManager).
//! 2. Windows connects to that port and sends SOURCE_READY (MS-MICE, "Miracast over
//!    Infrastructure"); [`Mice`] reads those messages.
//! 3. The tablet connects back to Windows' RTSP port and negotiates (Wi-Fi Display, messages
//!    M1 to M7); [`session`] does that: H.264 up to 1920x1200, no sound, so that the laptop's
//!    speakers keep playing.
//! 4. The picture arrives as MPEG-TS over RTP over UDP; [`Rtp`] and [`Ts`] turn it back into
//!    H.264 access units.
//!
//! This path isn't encrypted by itself (the Wi-Fi's own encryption applies). Therefore the app
//! listens only while it is open, and asks before a PC may connect for the first time.
//! Written from Microsoft's MS-MICE and MS-WFDPE and the Wi-Fi Display parameters they build on.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MICE_PORT: u16 = 7250;
const RTSP_PORT: u16 = 7236;

// ------------------------------------------------------------------ MS-MICE

#[derive(Debug, PartialEq)]
pub enum Mice {
    /// The PC waits for our RTSP connection on this port.
    Ready { name: String, rtsp_port: u16 },
    Stop,
    Other(u8),
}

impl Mice {
    /// Read one message: u16 length of all of it, u8 version, u8 command, then type/length/value.
    pub fn read(r: &mut impl Read) -> Result<Mice> {
        let mut head = [0u8; 4];
        r.read_exact(&mut head)?;
        let len = u16::from_be_bytes([head[0], head[1]]) as usize;
        if len < 4 { return Err(ErrorKind::InvalidData.into()); }
        let mut body = vec![0u8; len - 4];
        r.read_exact(&mut body)?;
        let (mut name, mut rtsp_port) = (String::new(), RTSP_PORT);
        let mut b = &body[..];
        while b.len() >= 3 {
            let n = u16::from_be_bytes([b[1], b[2]]) as usize;
            let Some(v) = b.get(3..3 + n) else { break };
            match b[0] {
                0 => name = utf16(v),
                2 if n == 2 => rtsp_port = u16::from_be_bytes([v[0], v[1]]),
                _ => {}
            }
            b = &b[3 + n..];
        }
        Ok(match head[3] { 1 => Mice::Ready { name, rtsp_port }, 2 => Mice::Stop, c => Mice::Other(c) })
    }
}

/// The PC's name, without control characters and at a length that fits the screen.
fn utf16(v: &[u8]) -> String {
    let t: Vec<u16> = v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&t).chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string()
}

// ------------------------------------------------------------------ the receiver

pub enum Event {
    /// A PC that isn't allowed yet wants to connect: [`Receiver::accept`] lets it.
    Ask { name: String },
    Started { name: String },
    /// Comes before the first frame, and again when Windows changes the resolution.
    Format { sid: u32, w: u32, h: u32 },
    Frame { sid: u32, id: u32, key: bool, data: Vec<u8> },
    /// `None`: ended by the PC or by us, nothing to explain.
    Ended(Option<String>),
}

pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

struct Pending { name: String, addr: SocketAddr }

/// Listens for PCs from [`Receiver::start`] until [`Receiver::stop`]; one session at a time.
pub struct Receiver {
    quit: AtomicBool,
    port: u16,
    label: String,
    allowed: Mutex<Vec<String>>,
    pending: Mutex<Option<Pending>>,
    live: Mutex<Option<Arc<Session>>>,
    sink: Sink,
}

impl Receiver {
    pub fn start(port: u16, label: &str, allowed: Vec<String>, sink: Sink) -> Result<Arc<Receiver>> {
        let l = TcpListener::bind(("0.0.0.0", port))?;
        let r = Arc::new(Receiver { quit: AtomicBool::new(false), port: l.local_addr()?.port(), label: label.into(), allowed: Mutex::new(allowed),
            pending: Mutex::new(None), live: Mutex::new(None), sink });
        let me = r.clone();
        std::thread::Builder::new().name("wfd".into()).spawn(move || loop {
            let c = l.accept();
            if me.quit.load(Ordering::Relaxed) { return; }
            match c {
                Ok((s, from)) => { let me = me.clone(); let _ = std::thread::Builder::new().name("mice".into()).spawn(move || me.control(s, from.ip())); }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        })?;
        Ok(r)
    }

    pub fn port(&self) -> u16 { self.port }

    /// One control connection of a PC. It stays open for as long as the PC projects.
    fn control(self: Arc<Self>, mut s: TcpStream, ip: IpAddr) {
        let mut mine: Option<Arc<Session>> = None;
        // nobody may hold a connection open without saying anything
        let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
        while let Ok(m) = Mice::read(&mut s) {
            match m {
                Mice::Ready { name, rtsp_port } => {
                    let _ = s.set_read_timeout(None);
                    let name = if name.is_empty() { "A Windows PC".to_string() } else { name };
                    let p = Pending { name: name.clone(), addr: SocketAddr::new(ip, rtsp_port) };
                    if self.live.lock().unwrap().as_ref().is_some_and(|l| l.peer != ip) { continue; } // busy with another PC
                    if self.allowed.lock().unwrap().contains(&name) { mine = self.open(p); }
                    else { *self.pending.lock().unwrap() = Some(p); (self.sink)(Event::Ask { name }); }
                }
                Mice::Stop => break,
                Mice::Other(_) => {} // PIN and encryption setup: we don't announce them
            }
        }
        // the PC gave up while we were still asking
        let gone = { let mut p = self.pending.lock().unwrap(); let g = p.as_ref().is_some_and(|p| p.addr.ip() == ip); if g { *p = None; } g };
        if gone { (self.sink)(Event::Ended(None)); }
        let live = self.live.lock().unwrap().clone().filter(|l| l.peer == ip && mine.as_ref().is_none_or(|m| Arc::ptr_eq(m, l)));
        if let Some(l) = live { l.close(); }
    }

    /// Let the PC that asked connect, now and from now on.
    pub fn accept(self: &Arc<Self>) {
        let Some(p) = self.pending.lock().unwrap().take() else { return };
        self.allowed.lock().unwrap().push(p.name.clone());
        self.open(p);
    }

    pub fn refuse(&self) { *self.pending.lock().unwrap() = None; }

    fn open(self: &Arc<Self>, p: Pending) -> Option<Arc<Session>> {
        let s = Arc::new(Session { peer: p.addr.ip(), quit: AtomicBool::new(false), rtsp: Mutex::new(None), cseq: AtomicU32::new(1), id: Mutex::new(String::new()),
            last_key: Mutex::new(None) });
        // the lock is held over both, or a stop in between would miss the new session
        let old = { let mut l = self.live.lock().unwrap(); if self.quit.load(Ordering::Relaxed) { return None; } l.replace(s.clone()) };
        if let Some(o) = old { o.close(); }
        let (me, t) = (self.clone(), s.clone());
        let _ = std::thread::Builder::new().name("wfd-rtsp".into()).spawn(move || {
            let r = session(&t, p.addr, &p.name, &me.label, &me.sink);
            let ours = t.quit.load(Ordering::Relaxed);
            t.close();
            let current = { let mut l = me.live.lock().unwrap(); let c = l.as_ref().is_some_and(|x| Arc::ptr_eq(x, &t)); if c { *l = None; } c };
            if current { (me.sink)(Event::Ended(r.err().filter(|_| !ours).map(|e| e.to_string()))); }
        });
        Some(s)
    }

    /// Ask Windows for a complete picture (after losses, or for a new decoder).
    pub fn request_key(&self) { if let Some(s) = self.live.lock().unwrap().clone() { s.request_key(); } }

    /// End the current session, but keep listening.
    pub fn end(&self) { let s = self.live.lock().unwrap().clone(); if let Some(s) = s { s.close(); } }

    pub fn stop(&self) {
        self.quit.store(true, Ordering::Relaxed);
        self.refuse();
        self.end();
        // the listener waits in accept(): wake it
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(200));
    }
}

// ------------------------------------------------------------------ RTSP

struct Session {
    peer: IpAddr,
    quit: AtomicBool,
    rtsp: Mutex<Option<TcpStream>>,
    cseq: AtomicU32,
    /// RTSP session number, once there is one.
    id: Mutex<String>,
    last_key: Mutex<Option<Instant>>,
}

impl Session {
    /// Send a request of ours; returns its number.
    fn request(&self, line: &str, headers: &str, body: &str) -> u32 {
        let n = self.cseq.fetch_add(1, Ordering::Relaxed);
        let id = self.id.lock().unwrap().clone();
        let mut m = format!("{line} RTSP/1.0\r\nCSeq: {n}\r\n{headers}");
        if !id.is_empty() { m += &format!("Session: {id}\r\n"); }
        if !body.is_empty() { m += &format!("Content-Type: text/parameters\r\nContent-Length: {}\r\n", body.len()); }
        self.write(&format!("{m}\r\n{body}"));
        n
    }

    fn set(&self, body: &str) { self.request("SET_PARAMETER rtsp://localhost/wfd1.0", "", body); }

    fn write(&self, m: &str) {
        if let Some(s) = self.rtsp.lock().unwrap().as_mut() { if s.write_all(m.as_bytes()).is_err() { let _ = s.shutdown(Shutdown::Both); } }
    }

    fn request_key(&self) {
        if self.id.lock().unwrap().is_empty() { return; }
        let mut t = self.last_key.lock().unwrap();
        if t.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return; }
        *t = Some(Instant::now());
        drop(t);
        self.set("wfd_idr_request\r\n");
    }

    fn close(&self) {
        if self.quit.swap(true, Ordering::Relaxed) { return; }
        if !self.id.lock().unwrap().is_empty() { self.request("TEARDOWN rtsp://localhost/wfd1.0/streamid=0", "", ""); }
        if let Some(s) = self.rtsp.lock().unwrap().as_ref() { let _ = s.shutdown(Shutdown::Both); }
    }
}

struct Rtsp { first: String, headers: Vec<(String, String)>, body: String }

impl Rtsp {
    fn read(r: &mut impl BufRead) -> Result<Rtsp> {
        let mut line = || -> Result<String> {
            let mut b = vec![];
            if r.by_ref().take(16 * 1024).read_until(b'\n', &mut b)? == 0 { return Err(ErrorKind::UnexpectedEof.into()); }
            Ok(String::from_utf8_lossy(&b).trim_end().to_string())
        };
        let mut first = line()?;
        while first.is_empty() { first = line()?; }
        let mut headers = vec![];
        loop {
            let l = line()?;
            if l.is_empty() { break; }
            if headers.len() > 64 { return Err(ErrorKind::InvalidData.into()); }
            if let Some((k, v)) = l.split_once(':') { headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string())); }
        }
        let mut m = Rtsp { first, headers, body: String::new() };
        let n: usize = m.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
        if n > 256 * 1024 { return Err(ErrorKind::InvalidData.into()); }
        let mut b = vec![0; n];
        r.read_exact(&mut b)?;
        m.body = String::from_utf8_lossy(&b).into_owned();
        Ok(m)
    }

    fn header(&self, k: &str) -> Option<&str> { self.headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()) }

    /// A `name: value` line of the body.
    fn param(&self, name: &str) -> Option<&str> {
        self.body.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
    }
}

/// What the tablet can do, for each parameter Windows asks about. Unknown ones are left out.
fn capability(name: &str, rtp_port: u16, label: &str) -> Option<String> {
    // native 1920x1200p60 (VESA table, 29); High then Baseline profile, up to level 4.2;
    // everything of the CEA, VESA and handheld tables up to 1920x1200p60
    const MODES: &str = "0001FFFF 3FFFFFFF 00000FFF 00 0000 0000 11";
    Some(match name.to_ascii_lowercase().as_str() {
        "wfd_video_formats" => format!("E9 00 02 10 {MODES} none none, 01 10 {MODES} none none"),
        // no sound: Windows then keeps playing it on the laptop
        "wfd_audio_codecs" | "wfd_3d_video_formats" | "wfd_content_protection" | "wfd_coupled_sink" | "wfd_uibc_capability" | "wfd_standby_resume_capability"
        | "microsoft_format_change_capability" | "microsoft_rtcp_capability" | "microsoft_video_formats" | "microsoft_multiscreen_projection"
        | "microsoft_diagnostics_capability" | "microsoft_cursor" | "microsoft_color_space_conversion" => "none".into(),
        "wfd_client_rtp_ports" => format!("RTP/AVP/UDP;unicast {rtp_port} 0 mode=play"),
        "wfd_connector_type" => "05".into(),
        "wfd_idr_request_capability" => "1".into(),
        "wfd_display_edid" => { let e = edid(label); format!("{:04X} {}", e.len() / 128, e.iter().map(|b| format!("{b:02x}")).collect::<String>()) }
        "microsoft_latency_management_capability" => "supported".into(),
        "microsoft_max_bitrate" => "40000000".into(),
        "intel_friendly_name" | "intel_sink_model_name" => label.into(),
        "intel_sink_manufacturer_name" => "Cosmos Suite".into(),
        "intel_sink_version" => "1.0".into(),
        _ => return None,
    })
}

/// The monitor description (EDID 1.4, one block): a 1920x1200p60 panel of 10.4 inches.
fn edid(label: &str) -> Vec<u8> {
    let mut b = vec![0u8; 128];
    b[1..7].fill(0xFF);
    b[8..10].copy_from_slice(&(((b'G' - 64) as u16) << 10 | ((b'L' - 64) as u16) << 5 | (b'X' - 64) as u16).to_be_bytes());
    b[10..12].copy_from_slice(&0x0D15u16.to_le_bytes());
    (b[12], b[16], b[17], b[18], b[19]) = (1, 1, 36, 1, 4); // serial, week, 2026, version 1.4
    (b[20], b[21], b[22], b[23], b[24]) = (0xA5, 22, 14, 120, 0x06); // digital 8 bit, 22 x 14 cm, gamma 2.2, sRGB, first timing is native
    b[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
    for p in b[38..54].chunks_exact_mut(2) { p.fill(1); }
    // 1920x1200p60, CVT reduced blanking: 154 MHz, 2080 x 1235 in total
    b[54..72].copy_from_slice(&[0x28, 0x3C, 0x80, 0xA0, 0x70, 0xB0, 0x23, 0x40, 0x30, 0x20, 0x36, 0x00, 220, 138, 0, 0, 0, 0x1A]);
    let mut name = [0x20u8; 13];
    let t: Vec<u8> = label.bytes().filter(|c| (0x20..0x7F).contains(c)).take(12).collect();
    name[..t.len()].copy_from_slice(&t);
    name[t.len()] = 0x0A;
    b[72..77].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
    b[77..90].copy_from_slice(&name);
    for d in [90, 108] { b[d + 3] = 0x10; } // unused
    b[127] = b[..127].iter().fold(0u8, |s, x| s.wrapping_add(*x)).wrapping_neg();
    b
}

fn session(s: &Arc<Session>, addr: SocketAddr, name: &str, label: &str, sink: &Sink) -> Result<()> {
    let fail = |t: &str| Error::other(t.to_string());
    let udp = UdpSocket::bind(("0.0.0.0", 0))?;
    let rtp_port = udp.local_addr()?.port();
    let mut tries = 0;
    let tcp = loop {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
            Ok(t) => break t,
            Err(_) if tries < 4 && !s.quit.load(Ordering::Relaxed) => { tries += 1; std::thread::sleep(Duration::from_millis(300)); }
            Err(e) => return Err(fail(&format!("{name} can't be reached back ({e}). Windows' firewall may block it: the network must be set to Private there."))),
        }
    };
    let _ = tcp.set_nodelay(true);
    // Windows says something at least every 30 seconds
    tcp.set_read_timeout(Some(Duration::from_secs(70)))?;
    let mut r = BufReader::new(tcp.try_clone()?);
    *s.rtsp.lock().unwrap() = Some(tcp);
    let (mut url, mut setup, mut asked, mut playing) = (format!("rtsp://{}/wfd1.0/streamid=0", addr.ip()), 0, false, false);
    let mut udp = Some(udp);
    loop {
        if s.quit.load(Ordering::Relaxed) { return Ok(()); }
        let m = match Rtsp::read(&mut r) {
            Ok(m) => m,
            // after the picture ran, a closed connection is simply the end
            Err(e) if playing && !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(()),
            Err(e) => return Err(fail(&format!("The connection to {name} was lost ({e})."))),
        };
        let cseq = m.header("cseq").unwrap_or("0").to_string();
        let ok = |headers: &str, body: &str| {
            let h = if body.is_empty() { String::new() } else { format!("Content-Type: text/parameters\r\nContent-Length: {}\r\n", body.len()) };
            s.write(&format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{headers}{h}\r\n{body}"));
        };
        if m.first.starts_with("RTSP/") {
            if setup == 0 || cseq != setup.to_string() { continue; } // answers to the rest need nothing
            if !m.first.contains(" 200") { return Err(fail(&format!("{name} refused the picture ({}).", m.first))); }
            setup = 0;
            *s.id.lock().unwrap() = m.header("session").unwrap_or("").split(';').next().unwrap_or("").trim().to_string();
            if let Some(u) = udp.take() {
                let (s, sink) = (s.clone(), sink.clone());
                std::thread::Builder::new().name("wfd-rtp".into()).spawn(move || receive(u, s, sink))?;
            }
            s.request(&format!("PLAY {url}"), "", "");
            s.set("microsoft_latency_management_capability: low\r\n");
            playing = true;
            sink(Event::Started { name: name.into() });
            continue;
        }
        match m.first.split(' ').next().unwrap_or("") {
            "OPTIONS" => {
                ok("Public: org.wfa.wfd1.0, GET_PARAMETER, SET_PARAMETER\r\n", "");
                if !asked { asked = true; s.request("OPTIONS *", "Require: org.wfa.wfd1.0\r\n", ""); }
            }
            "GET_PARAMETER" => {
                let body: String = m.body.lines().map(|l| l.split(':').next().unwrap_or("").trim()).filter(|k| !k.is_empty())
                    .filter_map(|k| capability(k, rtp_port, label).map(|v| format!("{k}: {v}\r\n"))).collect();
                ok("", &body);
            }
            "SET_PARAMETER" => {
                ok("", "");
                if let Some(u) = m.param("wfd_presentation_url").and_then(|v| v.split_whitespace().next()).filter(|u| u.starts_with("rtsp://")) { url = u.to_string(); }
                match m.param("wfd_trigger_method") {
                    Some("SETUP") if udp.is_some() => setup = s.request(&format!("SETUP {url}"), &format!("Transport: RTP/AVP/UDP;unicast;client_port={rtp_port}\r\n"), ""),
                    Some("PLAY") => { s.request(&format!("PLAY {url}"), "", ""); }
                    Some("PAUSE") => { s.request(&format!("PAUSE {url}"), "", ""); }
                    Some("TEARDOWN") => return Ok(()),
                    _ => {}
                }
            }
            "TEARDOWN" => { ok("", ""); return Ok(()); }
            _ => ok("", ""),
        }
    }
}

// ------------------------------------------------------------------ RTP

/// Puts packets back in order. A missing one is waited for only shortly.
#[derive(Default)]
pub struct Rtp { next: Option<u16>, held: BTreeMap<u16, (Vec<u8>, bool)>, since: Option<Instant> }

const HOLD: Duration = Duration::from_millis(25);

pub enum Piece { Data(Vec<u8>, bool), Lost }

impl Rtp {
    pub fn push(&mut self, p: &[u8]) -> Vec<Piece> {
        let Some((seq, marker, data)) = rtp_parse(p) else { return vec![] };
        let next = *self.next.get_or_insert(seq);
        let ahead = seq.wrapping_sub(next);
        if ahead >= 0x8000 {
            // late or a duplicate; far off means that the sender started again
            if next.wrapping_sub(seq) < 1000 { return vec![]; }
            self.held.clear();
            self.next = Some(seq.wrapping_add(1));
            return vec![Piece::Lost, Piece::Data(data.to_vec(), marker)];
        }
        self.held.insert(seq, (data.to_vec(), marker));
        let mut out = self.ready();
        if self.held.len() > 256 { out.extend(self.skip()); }
        out
    }

    fn ready(&mut self) -> Vec<Piece> {
        let mut out = vec![];
        while let Some(n) = self.next {
            let Some((d, m)) = self.held.remove(&n) else { break };
            out.push(Piece::Data(d, m));
            self.next = Some(n.wrapping_add(1));
        }
        if self.held.is_empty() { self.since = None; } else if self.since.is_none() || !out.is_empty() { self.since = Some(Instant::now()); }
        out
    }

    /// Give up on what is missing and go on with what is there.
    fn skip(&mut self) -> Vec<Piece> {
        let Some(n) = self.next else { return vec![] };
        let Some(first) = self.held.keys().min_by_key(|k| k.wrapping_sub(n)).copied() else { return vec![] };
        self.next = Some(first);
        let mut out = vec![Piece::Lost];
        out.extend(self.ready());
        out
    }

    /// Call when nothing arrived for a moment, and after each push.
    pub fn overdue(&mut self) -> Vec<Piece> { if self.since.is_some_and(|t| t.elapsed() >= HOLD) { self.skip() } else { vec![] } }
}

fn rtp_parse(p: &[u8]) -> Option<(u16, bool, &[u8])> {
    if p.len() < 12 || p[0] >> 6 != 2 { return None; }
    let mut off = 12 + 4 * (p[0] & 15) as usize;
    if p[0] & 0x10 != 0 { off += 4 + 4 * u16::from_be_bytes([*p.get(off + 2)?, *p.get(off + 3)?]) as usize; }
    let pad = if p[0] & 0x20 != 0 { *p.last()? as usize } else { 0 };
    Some((u16::from_be_bytes([p[2], p[3]]), p[1] & 0x80 != 0, p.get(off..p.len().checked_sub(pad)?)?))
}

// ------------------------------------------------------------------ MPEG-TS

/// Takes the H.264 access units out of the transport stream.
#[derive(Default)]
pub struct Ts {
    pmt: Option<u16>,
    video: Option<u16>,
    cc: Option<u8>,
    pes: Vec<u8>,
    /// Bytes the PES says it has (0 = not said).
    want: usize,
    open: bool,
    /// The last packet of a picture is usually filled up. Once that proves wrong, wait for the next picture instead.
    distrust: bool,
    /// The picture was handed out early; more of it would mean that the guess was wrong.
    early: bool,
}

/// A picture without a recognisable end is taken as complete after this long.
const IDLE: Duration = Duration::from_millis(40);

impl Ts {
    /// `marker`: the RTP packet says that a picture ends with it.
    /// Complete pictures, or `None` for one that lost something.
    pub fn push(&mut self, data: &[u8], marker: bool) -> Vec<Option<Vec<u8>>> {
        let mut out = vec![];
        for p in data.chunks_exact(188) { self.packet(p, &mut out); }
        if marker && !self.distrust && self.open { self.finish(&mut out); }
        out
    }

    pub fn lost(&mut self) { self.pes.clear(); self.open = false; self.cc = None; self.early = false; }

    pub fn waiting(&self) -> bool { self.open && !self.pes.is_empty() }

    /// Nothing more came for [`IDLE`].
    pub fn idle(&mut self) -> Vec<Option<Vec<u8>>> { let mut o = vec![]; if self.waiting() { self.finish(&mut o); } o }

    fn finish(&mut self, out: &mut Vec<Option<Vec<u8>>>) {
        self.open = false;
        self.early = true;
        let pes = std::mem::take(&mut self.pes);
        if pes.len() < 9 || pes[..3] != [0, 0, 1] { return; }
        if let Some(es) = pes.get(9 + pes[8] as usize..).filter(|e| !e.is_empty()) { out.push(Some(es.to_vec())); }
    }

    fn packet(&mut self, p: &[u8], out: &mut Vec<Option<Vec<u8>>>) {
        if p[0] != 0x47 { return; }
        let (start, pid) = (p[1] & 0x40 != 0, u16::from_be_bytes([p[1] & 0x1F, p[2]]));
        let (mut off, mut stuffed) = (4, false);
        if p[3] & 0x20 != 0 {
            let n = p[4] as usize;
            off = 5 + n;
            if n == 0 { stuffed = true; } else {
                let f = p[5];
                let used = 1 + 6 * (f >> 4 & 1) as usize + 6 * (f >> 3 & 1) as usize + (f >> 2 & 1) as usize;
                stuffed = f & 3 == 0 && n > used;
            }
        }
        if p[3] & 0x10 == 0 || off >= 188 { return; }
        let d = &p[off..];
        if pid == 0 || Some(pid) == self.pmt {
            if !start { return; }
            let Some(t) = d.get(1 + d[0] as usize..) else { return };
            if pid == 0 { self.pmt = pat(t).or(self.pmt); } else if let Some(v) = pmt(t) { if self.video != Some(v) { self.lost(); self.video = Some(v); } }
            return;
        }
        if Some(pid) != self.video { return; }
        let cc = p[3] & 15;
        let gap = self.cc.is_some_and(|c| (c + 1) & 15 != cc);
        if gap && self.cc == Some(cc) { return; } // sent twice
        self.cc = Some(cc);
        if gap { self.pes.clear(); self.open = false; self.early = false; out.push(None); }
        if start {
            if self.open { self.finish(out); }
            self.open = true;
            self.early = false;
            let n = d.get(4..6).map(|l| u16::from_be_bytes([l[0], l[1]]) as usize).unwrap_or(0);
            self.want = if n == 0 { 0 } else { n + 6 };
        } else if !self.open {
            // more of a picture that was already handed out: it was cut
            if self.early { self.early = false; self.distrust = true; out.push(None); }
            return;
        }
        self.pes.extend_from_slice(d);
        if self.pes.len() > 8 << 20 { self.lost(); out.push(None); return; }
        if (self.want > 0 && self.pes.len() >= self.want) || (self.want == 0 && stuffed && !self.distrust) { self.finish(out); }
    }
}

/// Program association table: where the first program's table is.
fn pat(t: &[u8]) -> Option<u16> {
    let end = 3 + (u16::from_be_bytes([*t.get(1)? & 0x0F, *t.get(2)?]) as usize);
    if t[0] != 0 { return None; }
    t.get(8..end.checked_sub(4)?)?.chunks_exact(4).find(|e| e[0] != 0 || e[1] != 0).map(|e| u16::from_be_bytes([e[2] & 0x1F, e[3]]))
}

/// Program map table: the H.264 stream.
fn pmt(t: &[u8]) -> Option<u16> {
    let end = 3 + (u16::from_be_bytes([*t.get(1)? & 0x0F, *t.get(2)?]) as usize);
    if t[0] != 2 { return None; }
    let mut e = t.get(12 + (u16::from_be_bytes([*t.get(10)? & 0x0F, *t.get(11)?]) as usize)..end.checked_sub(4)?)?;
    while e.len() >= 5 {
        if e[0] == 0x1B { return Some(u16::from_be_bytes([e[1] & 0x1F, e[2]])); }
        e = e.get(5 + (u16::from_be_bytes([e[3] & 0x0F, e[4]]) as usize)..)?;
    }
    None
}

// ------------------------------------------------------------------ H.264

/// The size in the picture's SPS, and whether it is a key frame.
pub fn inspect(au: &[u8]) -> (Option<(u32, u32)>, bool) {
    let (mut size, mut key, mut i) = (None, false, 0);
    while i + 3 < au.len() {
        if au[i..i + 3] != [0, 0, 1] { i += 1; continue; }
        match au[i + 3] & 31 {
            7 => size = sps_size(&au[i + 4..(i + 4 + 256).min(au.len())]),
            5 => key = true,
            _ => {}
        }
        if matches!(au[i + 3] & 31, 1 | 5) { break; } // parameters come before the picture
        i += 4;
    }
    (size, key)
}

struct Bits { d: Vec<u8>, at: usize }

impl Bits {
    fn bit(&mut self) -> Option<u32> { let b = self.d.get(self.at / 8)? >> (7 - self.at % 8) & 1; self.at += 1; Some(b as u32) }
    fn bits(&mut self, n: u32) -> Option<u32> { (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?)) }
    fn ue(&mut self) -> Option<u32> {
        let mut z = 0;
        while self.bit()? == 0 { z += 1; if z > 31 { return None; } }
        Some((1 << z) - 1 + self.bits(z)?)
    }
    fn se(&mut self) -> Option<i32> { let v = self.ue()? as i32; Some(if v & 1 == 1 { v / 2 + 1 } else { -(v / 2) }) }
}

fn sps_size(sps: &[u8]) -> Option<(u32, u32)> {
    // without the 3 that keeps start codes out of the data
    let mut d = vec![];
    for &b in sps { if b == 3 && d.ends_with(&[0, 0]) { continue; } d.push(b); }
    let profile = *d.first()?;
    let mut b = Bits { d, at: 24 };
    b.ue()?;
    let mut chroma = 1;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128) {
        chroma = b.ue()?;
        if chroma == 3 { b.bit()?; }
        b.ue()?; b.ue()?; b.bit()?;
        if b.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? == 0 { continue; }
                let (mut last, mut next) = (8, 8);
                for _ in 0..if i < 6 { 16 } else { 64 } {
                    if next != 0 { next = (last + b.se()? + 256) % 256; }
                    if next != 0 { last = next; }
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => { b.ue()?; }
        1 => { b.bit()?; b.se()?; b.se()?; for _ in 0..b.ue()?.min(255) { b.se()?; } }
        _ => {}
    }
    b.ue()?; b.bit()?;
    let w = (b.ue()?.min(1023) + 1) * 16;
    let units = b.ue()?.min(1023) + 1;
    let frames = b.bit()?;
    if frames == 0 { b.bit()?; }
    b.bit()?;
    let h = units * 16 * (2 - frames);
    let (mut cx, mut cy) = (0, 0);
    if b.bit()? == 1 {
        let (l, r, t, bo) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        cx = l.saturating_add(r).saturating_mul(if matches!(chroma, 1 | 2) { 2 } else { 1 });
        cy = t.saturating_add(bo).saturating_mul(if chroma == 1 { 2 } else { 1 } * (2 - frames));
    }
    Some((w.checked_sub(cx).filter(|w| *w > 0)?, h.checked_sub(cy).filter(|h| *h > 0)?))
}

// ------------------------------------------------------------------ picture data

static SID: AtomicU32 = AtomicU32::new(0x4000_0000);

fn receive(udp: UdpSocket, s: Arc<Session>, sink: Sink) {
    #[cfg(unix)]
    grow(&udp);
    let (mut rtp, mut ts) = (Rtp::default(), Ts::default());
    let mut sid = SID.fetch_add(1, Ordering::Relaxed);
    let (mut id, mut size, mut broken) = (0u32, None, true);
    let mut asked = Instant::now();
    let mut buf = vec![0u8; 65536];
    let mut timeout = Duration::ZERO;
    let mut last = Instant::now();
    while !s.quit.load(Ordering::Relaxed) {
        let want = if rtp.since.is_some() || ts.waiting() { Duration::from_millis(5) } else { Duration::from_millis(500) };
        if want != timeout { timeout = want; let _ = udp.set_read_timeout(Some(want)); }
        let mut pieces = match udp.recv_from(&mut buf) {
            Ok((n, from)) if from.ip() == s.peer => { last = Instant::now(); rtp.push(&buf[..n]) }
            Ok(_) => vec![],
            Err(e) => { if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) { std::thread::sleep(Duration::from_millis(20)); } vec![] }
        };
        pieces.extend(rtp.overdue());
        let mut pictures = vec![];
        for p in pieces {
            match p {
                Piece::Data(d, marker) => pictures.extend(ts.push(&d, marker)),
                Piece::Lost => { ts.lost(); pictures.push(None); }
            }
        }
        if last.elapsed() >= IDLE { pictures.extend(ts.idle()); }
        for p in pictures {
            let Some(data) = p else { broken = true; s.request_key(); asked = Instant::now(); continue };
            let (sps, key) = inspect(&data);
            if let Some((w, h)) = sps.filter(|n| key && Some(*n) != size) {
                if size.is_some() { sid = SID.fetch_add(1, Ordering::Relaxed); }
                size = sps;
                sink(Event::Format { sid, w, h });
            }
            if size.is_none() { continue; }
            // after a loss, the pictures up to the next key frame would be smeared
            if key { broken = false; } else if broken { continue; }
            id = id.wrapping_add(1);
            sink(Event::Frame { sid, id, key, data });
        }
        if broken && asked.elapsed() >= Duration::from_millis(500) { s.request_key(); asked = Instant::now(); }
    }
}

/// Room for a whole key frame, so it isn't dropped in the socket.
#[cfg(unix)]
fn grow(u: &UdpSocket) {
    use std::os::fd::AsRawFd;
    extern "C" { fn setsockopt(fd: i32, level: i32, name: i32, val: *const i32, len: u32) -> i32; }
    let v = 4 << 20;
    unsafe { setsockopt(u.as_raw_fd(), 1, 8, &v, 4); } // SOL_SOCKET, SO_RCVBUF on Linux and Android
}
