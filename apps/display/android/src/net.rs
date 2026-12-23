//! Networking on the tablet: finding the laptop (UDP broadcast probes, adb reverse on
//! 127.0.0.1, last known address), the TLS control channel with pinned certificates, pairing,
//! and the encrypted UDP video receiver. Everything runs on its own blocking threads; the render
//! thread only gets [`Event`]s and a wake-up.
//!
//! The connection exists only while the app is on screen (it disconnects on pause / screen
//! off), so the 2-second ping used for latency measurement never runs in the background.
//! Every connection has a number ([`GEN`]): once it is replaced or ended, what its threads still
//! report is ignored, and one that was still being set up is dropped.

use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use galaxy_display_proto::chan::Chan;
use galaxy_display_proto::disc::{Here, PROBE};
use galaxy_display_proto::pair::{self, TrustedPeer};
use galaxy_display_proto::udp::{self, Crypt, Out, Reassembler, DIR_TABLET};
use galaxy_display_proto::{now_us, tls, wfd, Link, Mode, Msg, Transport, DISCOVERY_PORT, PROTO_VERSION, TCP_PORT};

use crate::decoder::Job;
use crate::store::Store;

pub enum Event {
    Found(Vec<Found>),
    Connected { name: String, link: Link },
    Stream { sid: u32, w: u32, h: u32, mode: Mode, transport: Transport, title: String, latency_test: bool },
    StreamStop,
    Cursor { x: i32, y: i32, visible: bool },
    CursorShape { w: u32, h: u32, hx: i32, hy: i32, rgba: Vec<u8> },
    Info { fps: f32, kbps: u32, enc_ms: f32, preset: String },
    Disconnected(String),
    /// Windows' wireless display (see [`wireless`]).
    Wireless(wfd::Event),
}

/// Events with the connection they belong to (0 = none).
static EVENTS: Mutex<VecDeque<(u32, Event)>> = Mutex::new(VecDeque::new());
/// Number of the current connection; changes on every connect and disconnect (under the LIVE lock).
static GEN: AtomicU32 = AtomicU32::new(1);
static LIVE: Mutex<Option<Arc<Live>>> = Mutex::new(None);

fn post(gen: u32, e: Event) { EVENTS.lock().unwrap().push_back((gen, e)); crate::wake(); }

/// Next event, without those of connections that are over (asked one by one: handling an event may end one).
pub fn next_event() -> Option<Event> {
    let mut q = EVENTS.lock().unwrap();
    while let Some((gen, e)) = q.pop_front() {
        if gen == 0 || gen == GEN.load(Ordering::Relaxed) { return Some(e); }
    }
    None
}

/// A laptop answering discovery (or reachable through adb reverse).
#[derive(Clone, Debug)]
pub struct Found {
    pub addr: SocketAddr,
    /// None for the adb-reverse candidate (identity learned in the TLS handshake).
    pub here: Option<Here>,
    pub link: Link,
}

impl Found {
    pub fn name(&self) -> String { self.here.as_ref().map(|h| h.name.clone()).unwrap_or_else(|| "Laptop over USB (adb)".into()) }
}

// ------------------------------------------------------------------ interfaces + discovery

struct Iface { name: String, ip: Ipv4Addr, mask: Ipv4Addr, bcast: Option<Ipv4Addr> }

fn ifaces() -> Vec<Iface> {
    let mut out = vec![];
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 { return out; }
        let mut p = head;
        while !p.is_null() {
            let a = &*p;
            if !a.ifa_addr.is_null() && (*a.ifa_addr).sa_family as i32 == libc::AF_INET && a.ifa_flags & libc::IFF_UP as u32 != 0 {
                let v4 = |sa: *const libc::sockaddr| (!sa.is_null()).then(|| Ipv4Addr::from(u32::from_be((*(sa as *const libc::sockaddr_in)).sin_addr.s_addr)));
                let name = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
                let bcast = if a.ifa_flags & libc::IFF_BROADCAST as u32 != 0 { v4(a.ifa_ifu) } else { None };
                if let (Some(ip), Some(mask)) = (v4(a.ifa_addr), v4(a.ifa_netmask)) {
                    if !ip.is_loopback() { out.push(Iface { name, ip, mask, bcast }); }
                }
            }
            p = a.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

fn is_usb_iface(name: &str) -> bool { name.starts_with("rndis") || name.starts_with("usb") || name.starts_with("ncm") }

/// Which link reaches `ip` (USB tethering interface or Wi-Fi).
fn link_for(ip: IpAddr) -> Link {
    let IpAddr::V4(ip) = ip else { return Link::Unknown };
    if ip.is_loopback() { return Link::Usb; }
    for i in ifaces() {
        let m = u32::from(i.mask);
        if u32::from(i.ip) & m == u32::from(ip) & m { return if is_usb_iface(&i.name) { Link::Usb } else { Link::Wifi }; }
    }
    Link::Wifi
}

/// Probe for laptops: three broadcast rounds over ~1.5 s, plus adb reverse. Bounded, on demand.
pub fn discover() {
    let _ = std::thread::Builder::new().name("discover".into()).spawn(|| {
        let mut found: Vec<Found> = vec![];
        // adb reverse tcp:47830 tcp:47830 makes the laptop appear on our loopback
        let lo = SocketAddr::from((Ipv4Addr::LOCALHOST, TCP_PORT));
        if TcpStream::connect_timeout(&lo, Duration::from_millis(250)).is_ok() { found.push(Found { addr: lo, here: None, link: Link::Usb }); }
        if let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) {
            let _ = sock.set_broadcast(true);
            let _ = sock.set_read_timeout(Some(Duration::from_millis(100)));
            let mut targets = vec![Ipv4Addr::BROADCAST];
            targets.extend(ifaces().into_iter().filter_map(|i| i.bcast));
            let mut buf = [0u8; 1024];
            for round in 0..3 {
                for t in &targets { let _ = sock.send_to(PROBE, (*t, DISCOVERY_PORT)); }
                let until = Instant::now() + Duration::from_millis(300 + round * 300);
                while Instant::now() < until {
                    let (n, from) = match sock.recv_from(&mut buf) { Ok(x) => x, Err(e) => { pause_on(&e); continue } };
                    let Some(h) = Here::parse(&buf[..n]) else { continue };
                    if found.iter().any(|f| f.here.as_ref().is_some_and(|x| x.id == h.id && x.fp == h.fp)) { continue; }
                    let link = link_for(from.ip());
                    found.push(Found { addr: SocketAddr::new(from.ip(), h.port), here: Some(h), link });
                }
            }
        }
        // USB first: the cable has the lowest latency
        found.sort_by_key(|f| f.link != Link::Usb);
        post(0, Event::Found(found));
    });
}

// ------------------------------------------------------------------ live connection

#[derive(Default)]
pub struct Counters {
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
    pub frames_in: AtomicU32,
}

pub static COUNTERS: Counters = Counters { bytes_in: AtomicU64::new(0), bytes_out: AtomicU64::new(0), frames_in: AtomicU32::new(0) };

pub struct Live {
    chan: Arc<Chan>,
    alive: AtomicBool,
    /// laptop clock - tablet clock (µs), from the ping with the smallest RTT.
    offset_us: AtomicI64,
    best_rtt_us: AtomicI64,
    pub rtt_ms: AtomicU32,
    last_key_req: Mutex<Instant>,
    /// A key frame request that came too soon after the last one: sent a little later.
    key_waiting: AtomicBool,
    udp_quit: Mutex<Option<Arc<AtomicBool>>>,
    pub link: Link,
}

impl Live {
    pub fn send(&self, m: &Msg) {
        if !self.alive.load(Ordering::Relaxed) { return; }
        // half a record may have gone out: the connection can't go on, so let the reader end now
        if self.chan.send(m, &[]).is_err() { self.alive.store(false, Ordering::Relaxed); self.chan.close(); }
        COUNTERS.bytes_out.fetch_add(64, Ordering::Relaxed);
    }

    /// Laptop clock now (µs), for latency measurements.
    pub fn laptop_now(&self) -> i64 { now_us() + self.offset_us.load(Ordering::Relaxed) }

    /// Ask for a key frame, at most every 300 ms (a request in between is kept for `flush_key`).
    fn request_key(&self) {
        let mut t = self.last_key_req.lock().unwrap();
        if t.elapsed() <= Duration::from_millis(300) { self.key_waiting.store(true, Ordering::Relaxed); return; }
        *t = Instant::now();
        self.key_waiting.store(false, Ordering::Relaxed);
        drop(t);
        self.send(&Msg::KeyReq);
    }

    /// Send a request that had to wait, or a still picture would stay damaged.
    fn flush_key(&self) { if self.key_waiting.load(Ordering::Relaxed) { self.request_key(); } }

    fn stop_udp(&self) { if let Some(q) = self.udp_quit.lock().unwrap().take() { q.store(true, Ordering::Relaxed); } }
}

pub fn live() -> Option<Arc<Live>> { LIVE.lock().unwrap().clone().filter(|l| l.alive.load(Ordering::Relaxed)) }

pub fn send(m: &Msg) { if let Some(l) = live() { l.send(m); } }

/// Ask for an IDR frame (lost UDP data, decoder start).
pub fn request_key() {
    if let Some(l) = live() { l.request_key(); } else if let Some(w) = wireless() { w.request_key(); }
}

pub fn fatal(msg: &str) { if let Some(n) = end(None) { post(n, Event::Disconnected(msg.into())); } }

pub fn disconnect() { end(None); }

// ------------------------------------------------------------------ Windows' wireless display

static WIRELESS: Mutex<Option<Arc<wfd::Receiver>>> = Mutex::new(None);

pub fn wireless() -> Option<Arc<wfd::Receiver>> { WIRELESS.lock().unwrap().clone() }

/// Be a wireless display for Windows (Win + K) until [`wireless_stop`]. Pictures go straight to the decoder.
pub fn wireless_start(label: &str, allowed: Vec<String>, dec: Sender<Job>) -> bool {
    wireless_stop();
    let dec = Mutex::new(dec);
    let sink: wfd::Sink = Arc::new(move |e| match e {
        wfd::Event::Frame { sid, id, key, data } => {
            COUNTERS.bytes_in.fetch_add(data.len() as u64, Ordering::Relaxed);
            COUNTERS.frames_in.fetch_add(1, Ordering::Relaxed);
            let _ = dec.lock().unwrap().send(Job::Frame { sid, id, ts: 0, key, data });
        }
        e => {
            if let wfd::Event::Format { sid, w, h } = e { let _ = dec.lock().unwrap().send(Job::Configure { sid, w, h, fps: 60 }); }
            post(0, Event::Wireless(e));
        }
    });
    match wfd::Receiver::start(wfd::MICE_PORT, label, allowed, sink) {
        Ok(r) => { *WIRELESS.lock().unwrap() = Some(r); true }
        Err(e) => { log::warn!("wireless display: {e}"); false }
    }
}

pub fn wireless_stop() { let r = WIRELESS.lock().unwrap().take(); if let Some(r) = r { r.stop(); } }

/// End the current connection, or only connection `gen` if that is still the current one.
/// Returns the number that follows, to report the end under: a newer connection makes that stale too.
fn end(gen: Option<u32>) -> Option<u32> {
    let mut g = LIVE.lock().unwrap();
    if gen.is_some_and(|n| n != GEN.load(Ordering::Relaxed)) { return None; }
    let next = next_gen();
    if let Some(l) = g.take() {
        l.stop_udp();
        l.alive.store(false, Ordering::Relaxed);
        l.chan.close(); // never blocks the UI thread, even on a dead link
    }
    Some(next)
}

/// A new connection number (never 0). Only while holding the LIVE lock.
fn next_gen() -> u32 {
    let n = GEN.load(Ordering::Relaxed).wrapping_add(1).max(1);
    GEN.store(n, Ordering::Relaxed);
    n
}

/// After a failed receive: anything but the time limit returns at once, so don't spin on it.
fn pause_on(e: &std::io::Error) {
    if !matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) { std::thread::sleep(Duration::from_millis(50)); }
}

pub struct Me { pub id: String, pub name: String, pub model: String, pub w: u32, pub h: u32, pub dpi: u32 }

/// Connect (and pair, with `code`) in the background. `fp`: expected laptop certificate, if known.
pub fn connect(addr: SocketAddr, fp: Option<String>, code: Option<String>, me: Me, store: Arc<Mutex<Store>>, dec: Sender<Job>) {
    disconnect();
    let gen = { let _g = LIVE.lock().unwrap(); next_gen() };
    let _ = std::thread::Builder::new().name("link".into()).spawn(move || {
        let r = session(gen, addr, fp, code, me, store, dec);
        // ended by the user or replaced: there is nothing left to say
        if let (Some(n), Err(e)) = (end(Some(gen)), r) { post(n, Event::Disconnected(e)); }
    });
}

#[allow(clippy::too_many_arguments)]
fn session(gen: u32, addr: SocketAddr, fp: Option<String>, code: Option<String>, me: Me, store: Arc<Mutex<Store>>, dec: Sender<Job>) -> Result<(), String> {
    let identity = store.lock().unwrap().identity.clone();
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| format!("Couldn't reach the laptop at {addr} ({e})"))?;
    tcp.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let cfg = tls::client_config(&identity, fp.as_deref())?;
    let conn = rustls::ClientConnection::new(cfg, tls::server_name()).map_err(|e| e.to_string())?;
    let (chan, rsock) = Chan::establish(rustls::Connection::Client(conn), tcp).map_err(|e| format!("Secure connection failed: {e}"))?;
    let laptop_fp = chan.peer_fp().ok_or("no laptop certificate")?;
    let known = store.lock().unwrap().trust.by_fp(&laptop_fp).cloned();
    if known.is_none() && code.is_none() {
        chan.close();
        return Err("PAIR".into()); // the UI asks for the code shown on the laptop
    }
    let chan = Arc::new(chan);
    let link = link_for(addr.ip());
    let live = Arc::new(Live {
        chan: chan.clone(), alive: AtomicBool::new(true), offset_us: AtomicI64::new(0), best_rtt_us: AtomicI64::new(i64::MAX),
        rtt_ms: AtomicU32::new(0), last_key_req: Mutex::new(Instant::now() - Duration::from_secs(1)), key_waiting: AtomicBool::new(false), udp_quit: Mutex::new(None), link,
    });
    let my_fp = identity.fingerprint();
    // pairing first if needed; the laptop answers pair_ok / pair_fail before anything else
    let mut laptop = known.clone();
    if let (None, Some(code)) = (&known, &code) {
        chan.send(&Msg::PairReq { id: me.id.clone(), name: me.name.clone(), model: me.model.clone(), proof: pair::proof(code, &laptop_fp, &my_fp, "phone") }, &[])
            .map_err(|e| e.to_string())?;
    }
    let udp_sock = UdpSocket::bind(("0.0.0.0", 0)).ok();
    if let Some(u) = &udp_sock { grow_rcvbuf(u); }
    let hello = Msg::Hello { id: me.id.clone(), name: me.name.clone(), model: me.model.clone(), app_v: env!("CARGO_PKG_VERSION").into(), proto: PROTO_VERSION,
        w: me.w, h: me.h, dpi: me.dpi, link, udp: udp_sock.is_some(), low_latency: true };
    if laptop.is_some() { chan.send(&hello, &[]).map_err(|e| e.to_string())?; }
    {
        let mut g = LIVE.lock().unwrap();
        if gen != GEN.load(Ordering::Relaxed) {
            // the app was left, or another connection chosen, while this one was being set up
            chan.close();
            return Ok(());
        }
        *g = Some(live.clone());
    }
    // clock offset + RTT: a few quick pings, then every 2 s while connected
    let pl = live.clone();
    let _ = std::thread::Builder::new().name("ping".into()).spawn(move || {
        let mut n = 0;
        while pl.alive.load(Ordering::Relaxed) {
            pl.send(&Msg::Ping { ts: now_us() });
            pl.flush_key();
            n += 1;
            std::thread::sleep(if n < 5 { Duration::from_millis(200) } else { Duration::from_secs(2) });
        }
    });
    let laptop_ip = addr.ip();
    let r = chan.read_loop(rsock, |f| {
        COUNTERS.bytes_in.fetch_add(f.payload.len() as u64 + 64, Ordering::Relaxed);
        match f.msg {
            Msg::PairOk { id, name, proof } => {
                let code = code.clone().unwrap_or_default();
                if !pair::ct_eq(&proof, &pair::proof(&code, &laptop_fp, &my_fp, "laptop")) { return Err(std::io::Error::other("The laptop's pairing answer didn't match")); }
                let p = TrustedPeer { id, name, model: String::new(), fp: laptop_fp.clone(), paired_ms: now_us() / 1000 };
                store.lock().unwrap().pair(p.clone());
                laptop = Some(p);
                chan.send(&hello, &[])?;
            }
            Msg::PairFail { reason } => return Err(std::io::Error::other(reason)),
            Msg::Welcome { name, .. } => {
                if let Some(l) = &laptop { store.lock().unwrap().remember(&l.id, &addr.to_string()); }
                post(gen, Event::Connected { name, link });
            }
            Msg::Stream { sid, w, h, fps, mode, transport, udp_port, title, latency_test, .. } => {
                let _ = dec.send(Job::Configure { sid, w, h, fps });
                live.stop_udp();
                if transport == Transport::Udp {
                    match (udp_sock.as_ref().and_then(|u| u.try_clone().ok()), chan.udp_key()) {
                        (Some(u), Some(key)) => *live.udp_quit.lock().unwrap() = Some(udp_receiver(u, key, SocketAddr::new(laptop_ip, udp_port), sid, dec.clone(), live.clone())),
                        _ => log::warn!("UDP stream without a socket"),
                    }
                }
                post(gen, Event::Stream { sid, w, h, mode, transport, title, latency_test });
            }
            Msg::StreamStop { .. } => { live.stop_udp(); post(gen, Event::StreamStop); }
            Msg::Video { sid, id, ts, key, .. } => {
                COUNTERS.frames_in.fetch_add(1, Ordering::Relaxed);
                let _ = dec.send(Job::Frame { sid, id, ts, key, data: f.payload });
            }
            Msg::Cursor { x, y, visible } => post(gen, Event::Cursor { x, y, visible }),
            Msg::CursorShape { w, h, hx, hy, .. } => post(gen, Event::CursorShape { w, h, hx, hy, rgba: f.payload }),
            Msg::Info { fps, kbps, enc_ms, preset } => post(gen, Event::Info { fps, kbps, enc_ms, preset }),
            Msg::Ping { ts } => chan.send(&Msg::Pong { ts, peer: now_us() }, &[])?,
            Msg::Pong { ts, peer } => {
                let now = now_us();
                let rtt = now - ts;
                live.rtt_ms.store((rtt / 1000) as u32, Ordering::Relaxed);
                // keep the offset measured with the least queueing (smallest RTT)
                if rtt <= live.best_rtt_us.load(Ordering::Relaxed) + 2000 {
                    live.best_rtt_us.fetch_min(rtt, Ordering::Relaxed);
                    live.offset_us.store(peer - (ts + now) / 2, Ordering::Relaxed);
                }
            }
            Msg::Unpair => {
                if let Some(l) = &laptop { store.lock().unwrap().unpair(&l.id); }
                return Err(std::io::Error::other("The laptop removed this tablet. Pair again to use it."));
            }
            Msg::Bye => return Ok(()),
            _ => {}
        }
        Ok(())
    });
    live.alive.store(false, Ordering::Relaxed);
    live.stop_udp();
    match r {
        Ok(()) => Err("The laptop closed the connection.".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Room for a whole key frame burst (~200 KB) so it isn't dropped in the socket.
fn grow_rcvbuf(u: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let v: libc::c_int = 2 << 20;
    unsafe { libc::setsockopt(u.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVBUF, &v as *const _ as *const libc::c_void, std::mem::size_of::<libc::c_int>() as u32); }
}

/// Receive one UDP stream until `quit`. Sends the authenticated hello (our address for the
/// laptop) right away and once a second while the stream runs.
fn udp_receiver(sock: UdpSocket, key: [u8; 16], laptop: SocketAddr, sid: u32, dec: Sender<Job>, live: Arc<Live>) -> Arc<AtomicBool> {
    let quit = Arc::new(AtomicBool::new(false));
    let q = quit.clone();
    let _ = std::thread::Builder::new().name("udp".into()).spawn(move || {
        let crypt = Crypt::new(&key, DIR_TABLET);
        let mut reasm = Reassembler::new();
        let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = vec![0u8; 2048];
        let mut last_hello = Instant::now() - Duration::from_secs(5);
        while !q.load(Ordering::Relaxed) {
            if last_hello.elapsed() >= Duration::from_secs(1) {
                let _ = sock.send_to(&crypt.seal(&udp::hello_plain(sid)), laptop);
                last_hello = Instant::now();
            }
            live.flush_key();
            let (n, from) = match sock.recv_from(&mut buf) { Ok(x) => x, Err(e) => { pause_on(&e); continue } };
            if from.ip() != laptop.ip() { continue; }
            COUNTERS.bytes_in.fetch_add(n as u64, Ordering::Relaxed);
            let Some(plain) = crypt.open(&buf[..n]) else { continue };
            for o in reasm.push(&plain) {
                match o {
                    Out::Frame { sid, id, ts, key, data } => {
                        COUNTERS.frames_in.fetch_add(1, Ordering::Relaxed);
                        let _ = dec.send(Job::Frame { sid, id, ts, key, data });
                    }
                    Out::Lost => live.request_key(),
                }
            }
            crate::stats::udp(reasm.repaired, reasm.lost);
        }
    });
    quit
}
