//! The service core: one thread, one poll(2) loop over every socket (laptop link, hotspot
//! listener, UI socket, wake pipe). With nothing to do it sleeps in poll with no timeout, so an
//! idle, connected link costs zero wakeups; the kernel's TCP keepalive watches the connection.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use galaxy_link_proto::pair::TrustStore;
use galaxy_link_proto::tls::{self, Identity};
use linkshared::*;
use serde_json::json;

use crate::files::{In, Out};
use crate::jvm;
use crate::link::{Link as TlsLink, Phase, OUT_HIGH_WATER};
use crate::log::{log_info, log_warn};
use crate::net::{self, pfd, WakePipe};
use crate::notif::{NotifIn, Notifs};
use crate::store::{Partial, PeerExtra, Store};

// Message handling lives in a child module so it can use the private fields above.
#[path = "session.rs"]
mod session;
#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;

// ------------------------------------------------------------------ events from other threads

pub enum Ev {
    Cmd(Cmd),
    Notif(NotifIn, Option<Vec<u8>>),
    Relay(crate::relay::RelayEv),
}

static QUEUE: Mutex<Vec<Ev>> = Mutex::new(Vec::new());
static WAKE_W: AtomicI32 = AtomicI32::new(-1);
pub static RUNNING: AtomicBool = AtomicBool::new(false);
/// Set once the core received Shutdown and is closing.
pub static QUITTING: AtomicBool = AtomicBool::new(false);

/// Hand an event to the core thread (any thread).
pub fn post(ev: Ev) {
    if !RUNNING.load(Ordering::Acquire) { return; }
    QUEUE.lock().unwrap().push(ev);
    let w = WAKE_W.load(Ordering::Acquire);
    if w >= 0 { net::wake(w); }
}

// ------------------------------------------------------------------ policy constants

/// Reconnect backoff after a failed round (last address + mDNS), capped at 15 min.
const BACKOFF: &[u64] = &[30, 60, 120, 240, 480, 900];
/// Without "Keep connected in Doze", the service stops itself after this many failed rounds;
/// a NetworkCallback PendingIntent (no running service) waits for the next Wi-Fi network.
const ROUNDS_BEFORE_STOP: u32 = 3;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(6);
/// mDNS discovery window (the Java side holds the MulticastLock only this long).
const DISCOVERY: Duration = Duration::from_secs(10);
const UI_THROTTLE: Duration = Duration::from_millis(200);
/// Unpaired and no UI open: the service has nothing to do.
const IDLE_STOP: Duration = Duration::from_secs(30);
const HISTORY: usize = 30;
/// Fallback wait for the laptop's session tickets after our TLS handshake (see Phase::Settling).
const SETTLE: Duration = Duration::from_millis(500);
/// Files for a laptop that isn't connected go via the relay server after this long (Cosmos Relay).
const RELAY_FALLBACK: Duration = Duration::from_secs(5);
/// Files that were waiting when the connection broke: give the laptop longer to come back.
const RELAY_AFTER_LOSS: Duration = Duration::from_secs(30);
/// TLS handshake and `hello` must be done by then, or the connection counts as failed.
const LINK_SETUP: Duration = Duration::from_secs(20);
/// How long the laptop may take to answer a pairing request.
const PAIR_ANSWER: Duration = Duration::from_secs(20);
const LOG_LINES: usize = 80;
const LOG_FILE_MAX: u64 = 256 * 1024;

fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

struct UiClient { s: UnixStream, inbuf: Vec<u8>, out: Vec<u8> }

struct Connecting { sock: std::net::TcpStream, addr: SocketAddr, deadline: Instant }

/// A pairing the user started (QR scan or typed code).
struct PairReq { host: String, code: String, laptop_id: String, pin: Option<String> }

pub struct Core {
    store: Store,
    ident: Identity,
    my_id: String,
    my_fp: String,
    name: String,
    model: String,
    app_v: String,
    trust: TrustStore,
    extra: PeerExtra,
    settings: Settings,

    wake: WakePipe,
    ui_listener: UnixListener,
    ui: Vec<UiClient>,
    hotspot: Option<(String, TcpListener)>,
    connecting: Option<Connecting>,
    link: Option<TlsLink>,
    /// Deadline for `link` to become ready.
    link_deadline: Option<Instant>,
    /// The laptop said `hello` on `link`.
    got_hello: bool,
    /// The address being tried came from mDNS, i.e. it is the last candidate of this round.
    from_mdns: bool,
    pair_req: Option<PairReq>,

    wifi: bool,
    power_save: bool,
    fails: u32,
    tried_last: bool,
    retry_at: Option<Instant>,
    discover_until: Option<Instant>,
    idle_since: Option<Instant>,
    stopping: bool,
    quit: bool,

    peer: Option<Peer>,
    outs: Vec<Out>,
    ins: Vec<In>,
    history: Vec<Transfer>,
    partials: HashMap<String, Partial>,
    found: Vec<Found>,
    listing: Option<Listing>,
    laptop_media: Option<NowPlaying>,
    ringing: bool,
    notifs: Notifs,
    apps: Vec<(String, String)>,
    calendars: Vec<CalEntry>,
    cal_sent: HashMap<String, u64>,
    cal_due: Option<Instant>,
    battery: Option<(u8, bool)>,
    media: Option<MediaNow>,

    started: Instant,
    stats: Stats,
    wake_since: Option<Instant>,
    progress_at: HashMap<String, Instant>,
    ui_dirty: bool,
    ui_next: Instant,
    pss_at: Instant,
    message: Option<String>,
    message_seq: u64,
    pair_status: Option<(String, bool)>,
    pair_deadline: Option<Instant>,
    log: std::collections::VecDeque<String>,
    relay: crate::relay::RelayCtl,
    relay_fallback_at: Option<Instant>,
}

impl Core {
    pub fn new(dir: &Path, name: String, model: String, app_v: String) -> io::Result<Core> {
        let store = Store::new(dir);
        let mut settings = store.settings();
        if settings.device_name.is_empty() { settings.device_name = name.clone(); }
        let ident = store.identity(&name);
        let wake = WakePipe::new()?;
        let sock_path = store.path(UI_SOCKET);
        let _ = std::fs::remove_file(&sock_path);
        let ui_listener = UnixListener::bind(&sock_path)?;
        ui_listener.set_nonblocking(true)?;
        WAKE_W.store(wake.w, Ordering::Release);
        let trust = store.trust();
        let peer = trust.peers.last().map(|p| Peer { id: p.id.clone(), name: p.name.clone(), model: p.model.clone(), battery: None, charging: None });
        Ok(Core {
            my_id: store.device_id(), my_fp: ident.fingerprint(), extra: store.peer_extra(), partials: store.partials(),
            apps: store.apps(), cal_sent: store.cal_sent(), trust, peer, ident, settings, name, model, app_v, wake,
            ui_listener, ui: Vec::new(), hotspot: None, connecting: None, link: None, link_deadline: None, got_hello: false, from_mdns: false, pair_req: None,
            wifi: false, power_save: false, fails: 0, tried_last: false, retry_at: None, discover_until: None,
            idle_since: None, stopping: false, quit: false, outs: Vec::new(), ins: Vec::new(), history: Vec::new(),
            found: Vec::new(), listing: None, laptop_media: None, ringing: false, notifs: Notifs::default(),
            calendars: Vec::new(), cal_due: None, battery: None, media: None, started: Instant::now(),
            stats: Stats::default(), wake_since: None, progress_at: HashMap::new(), ui_dirty: true,
            ui_next: Instant::now(), pss_at: Instant::now(), message: None, message_seq: 0, store,
            pair_status: None, pair_deadline: None, log: std::collections::VecDeque::new(),
            relay: crate::relay::RelayCtl::new(dir), relay_fallback_at: None,
        })
    }

    fn paired(&self) -> Option<&galaxy_link_proto::pair::TrustedPeer> { self.trust.peers.last() }

    // ============================================================== main loop

    pub fn run(mut self) {
        log_info!("core started, fp {}", galaxy_link_proto::pair::short_fp(&self.my_fp));
        self.push_settings_to_java();
        if let Some(b) = jvm::call("battery", &json!({})).as_object() {
            if let (Some(p), Some(c)) = (b.get("percent").and_then(|v| v.as_u64()), b.get("charging").and_then(|v| v.as_bool())) {
                self.battery = Some((p as u8, c));
            }
        }
        self.status();
        // Pick up anything the laptop left on the relay server (pull only: app/service start, job, sends).
        self.relay.schedule(&self.settings);
        self.relay.kick(false, &self.settings);
        while !self.quit {
            // Produce file chunks and write until the socket is full (POLLOUT wakes us) or
            // there is nothing left: an idle link then sleeps in poll without a timeout.
            loop {
                let produced = self.pump_outgoing();
                self.flush_link();
                let blocked = self.link.as_ref().is_none_or(|l| l.wants_write());
                if !produced || blocked { break; }
            }
            self.flush_ui();

            #[derive(Clone, Copy)]
            enum K { Wake, UiListen, Ui(usize), Hotspot, Connecting, Link }
            let mut fds = vec![pfd(self.wake.r, libc::POLLIN), pfd(self.ui_listener.as_raw_fd(), libc::POLLIN)];
            let mut kinds = vec![K::Wake, K::UiListen];
            for (i, c) in self.ui.iter().enumerate() {
                let ev = libc::POLLIN | if c.out.is_empty() { 0 } else { libc::POLLOUT };
                fds.push(pfd(c.s.as_raw_fd(), ev)); kinds.push(K::Ui(i));
            }
            if let Some((_, l)) = &self.hotspot { fds.push(pfd(l.as_raw_fd(), libc::POLLIN)); kinds.push(K::Hotspot); }
            if let Some(c) = &self.connecting { fds.push(pfd(c.sock.as_raw_fd(), libc::POLLOUT)); kinds.push(K::Connecting); }
            if let Some(l) = &self.link {
                let ev = libc::POLLIN | if l.wants_write() { libc::POLLOUT } else { 0 };
                fds.push(pfd(l.fd(), ev)); kinds.push(K::Link);
            }
            let timeout = self.next_deadline().map(|d| d.saturating_duration_since(Instant::now()));
            if let Err(e) = net::poll(&mut fds, timeout) { log_warn!("poll: {e}"); std::thread::sleep(Duration::from_millis(200)); }
            self.stats.wakeups += 1;

            let mut dead_ui = Vec::new();
            for (f, k) in fds.iter().zip(kinds) {
                if f.revents == 0 { continue; }
                match k {
                    K::Wake => self.wake.drain(),
                    K::UiListen => self.accept_ui(),
                    K::Ui(i) => if !self.service_ui(i, f.revents) { dead_ui.push(i) },
                    K::Hotspot => self.accept_hotspot(),
                    K::Connecting => self.finish_connect(),
                    K::Link => self.service_link(),
                }
            }
            for i in dead_ui.into_iter().rev() { self.ui.remove(i); self.ui_dirty = true; }

            let evs = std::mem::take(&mut *QUEUE.lock().unwrap());
            for ev in evs {
                match ev {
                    Ev::Cmd(c) => self.on_cmd(c),
                    Ev::Notif(n, icon) => self.on_notif(n, icon),
                    Ev::Relay(e) => self.on_relay(e),
                }
            }
            self.timers();
        }
        self.shutdown();
    }

    fn next_deadline(&self) -> Option<Instant> {
        let mut d: Option<Instant> = None;
        let mut take = |t: Option<Instant>| if let Some(t) = t { d = Some(d.map_or(t, |x| x.min(t))) };
        take(self.retry_at);
        take(self.discover_until);
        take(self.connecting.as_ref().map(|c| c.deadline));
        take(self.notifs.deadline);
        take(self.cal_due);
        take(self.idle_since.map(|t| t + IDLE_STOP));
        take(self.pair_deadline);
        take(self.link_deadline);
        take(self.relay_fallback_at);
        if let Some(Phase::Settling { until, .. }) = self.link.as_ref().map(|l| &l.phase) { take(Some(*until)); }
        if self.ui_dirty && !self.ui.is_empty() { take(Some(self.ui_next)); }
        if !self.ui.is_empty() { take(Some(self.pss_at)); }
        d
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if self.retry_at.is_some_and(|t| now >= t) {
            self.retry_at = None;
            self.tried_last = false;
            self.try_connect();
        }
        if self.discover_until.is_some_and(|t| now >= t) { self.discovery_done(); }
        if self.relay_fallback_at.is_some_and(|t| now >= t) { self.relay_fallback_at = None; self.relay_fallback(); }
        if matches!(self.link.as_ref().map(|l| &l.phase), Some(Phase::Settling { until, .. }) if now >= *until) {
            self.trace("no session ticket from the laptop; sending anyway");
            self.on_handshake();
        }
        if self.pair_deadline.is_some_and(|t| now >= t) {
            self.pair_deadline = None;
            if let Some(mut l) = self.take_link() { l.close(); }
            self.pair_req = None;
            self.pair_fail("The laptop didn't answer. Is \"Pair phone\" still open on the laptop?");
        }
        if self.link_deadline.is_some_and(|t| now >= t) {
            self.link_deadline = None;
            let stuck = self.link.as_ref().is_some_and(|l| matches!(l.phase, Phase::Handshake | Phase::Settling { .. } | Phase::AwaitHello));
            if stuck {
                if let Some(mut l) = self.take_link() { l.close(); }
                if self.pair_req.take().is_some() { self.pair_fail("The laptop didn't answer. Is \"Pair phone\" still open on the laptop?"); }
                self.link_lost("the laptop didn't answer");
            }
        }
        if self.connecting.as_ref().is_some_and(|c| now >= c.deadline) {
            let c = self.connecting.take().unwrap();
            self.connect_failed(c.addr, "timed out");
        }
        if self.notifs.deadline.is_some_and(|t| now >= t) {
            let batch = self.notifs.take();
            if let Some(l) = self.ready_link() {
                for (m, p) in &batch { l.send(m, p); }
                self.stats.notifs_sent += batch.len() as u64;
            }
        }
        if self.cal_due.is_some_and(|t| now >= t) {
            self.cal_due = None;
            // also when it was just turned off: the laptop then removes what it has
            if let Some(l) = self.ready_link() { l.send(&galaxy_link_proto::Msg::CalChanged, &[]); }
        }
        if !self.ui.is_empty() && now >= self.pss_at {
            self.pss_at = now + Duration::from_secs(3);
            let m = jvm::call("mem", &json!({}));
            self.stats.pss_kb = m["pss_kb"].as_u64().unwrap_or(0);
            self.stats.java_events = m["java_events"].as_u64().unwrap_or(0);
            self.ui_dirty = true;
        }
        self.check_idle();
    }

    // ============================================================== connection management

    fn ready_link(&mut self) -> Option<&mut TlsLink> {
        self.link.as_mut().filter(|l| matches!(l.phase, Phase::Ready | Phase::AwaitHello))
    }

    fn connected(&self) -> bool { self.link.as_ref().is_some_and(|l| l.phase == Phase::Ready) }

    /// Wi-Fi or our own hotspot: the only networks the link uses (never mobile data).
    fn has_net(&self) -> bool { self.wifi || self.hotspot.is_some() }

    fn try_connect(&mut self) {
        if self.link.is_some() || self.connecting.is_some() || self.stopping { return; }
        if let Some(pr) = &self.pair_req {
            match pr.host.parse::<SocketAddr>() {
                Ok(a) => self.start_connect(a),
                Err(_) => { self.pair_req = None; self.msg("That pairing code has an invalid address"); }
            }
            return;
        }
        if self.paired().is_none() || !self.wifi { return; } // on hotspot alone the laptop connects to us
        if !self.tried_last {
            self.tried_last = true;
            self.from_mdns = false;
            if let Ok(a) = self.extra.last_addr.parse::<SocketAddr>() { self.start_connect(a); return; }
        }
        if self.discover_until.is_none() { self.start_discovery(); }
    }

    fn start_discovery(&mut self) {
        self.discover_until = Some(Instant::now() + DISCOVERY + Duration::from_secs(2));
        jvm::tell("discover", json!({ "ms": DISCOVERY.as_millis() as u64 }));
        self.ui_dirty = true;
    }

    fn discovery_done(&mut self) {
        if self.discover_until.take().is_none() { return; }
        self.ui_dirty = true;
        if self.link.is_some() || self.connecting.is_some() || self.pair_req.is_some() || self.paired().is_none() { return; }
        self.round_failed();
    }

    fn round_failed(&mut self) {
        self.fails += 1;
        self.tried_last = false;
        let delay = BACKOFF[(self.fails as usize - 1).min(BACKOFF.len() - 1)];
        log_info!("laptop not reachable (round {}), next try in {delay} s", self.fails);
        self.retry_at = Some(Instant::now() + Duration::from_secs(delay));
        self.status();
    }

    fn start_connect(&mut self, addr: SocketAddr) {
        self.trace(&format!("connecting to {addr}"));
        if self.pair_req.is_some() { self.pair_progress(&format!("Connecting to {addr}…")); }
        match net::start_connect(addr) {
            Ok(sock) => { self.connecting = Some(Connecting { sock, addr, deadline: Instant::now() + CONNECT_TIMEOUT }); }
            Err(e) => self.connect_failed(addr, &e.to_string()),
        }
        self.ui_dirty = true;
        self.status();
    }

    fn finish_connect(&mut self) {
        let Some(c) = self.connecting.take() else { return };
        if let Err(e) = net::connect_result(&c.sock) { return self.connect_failed(c.addr, &e.to_string()); }
        let (pin, pair) = match &self.pair_req {
            Some(pr) => (pr.pin.clone(), Some((pr.code.clone(), pr.laptop_id.clone()))),
            None => (self.paired().map(|p| p.fp.clone()), None),
        };
        let cfg = match tls::client_config(&self.ident, pin.as_deref()) { Ok(c) => c, Err(e) => return self.connect_failed(c.addr, &e) };
        let conn = match rustls::ClientConnection::new(cfg, tls::server_name()) { Ok(c) => c, Err(e) => return self.connect_failed(c.addr, &e.to_string()) };
        self.stats.connects += 1;
        self.trace(&format!("TCP connected to {}, starting TLS", c.addr));
        self.set_link(TlsLink::new(c.sock, conn.into(), Transport::Wifi, c.addr, pair));
        self.ui_dirty = true;
    }

    fn connect_failed(&mut self, addr: SocketAddr, why: &str) {
        self.trace(&format!("connect {addr} failed: {why}"));
        if self.pair_req.take().is_some() {
            self.pair_fail(&format!("Couldn't reach {addr} ({why}). Are the phone and laptop on the same Wi-Fi?"));
            return self.status();
        }
        self.next_candidate();
    }

    /// After the last address comes mDNS; when that address failed too, the round is over.
    fn next_candidate(&mut self) {
        if std::mem::take(&mut self.from_mdns) { self.round_failed(); } else { self.try_connect(); }
    }

    fn set_link(&mut self, l: TlsLink) {
        self.link = Some(l);
        self.link_deadline = Some(Instant::now() + LINK_SETUP);
        self.got_hello = false;
    }

    fn accept_hotspot(&mut self) {
        let Some((_, l)) = &self.hotspot else { return };
        let Ok((sock, addr)) = l.accept() else { return };
        if self.paired().is_none() { return; } // pairing always starts from the phone
        let _ = sock.set_nonblocking(true);
        let cfg = match tls::server_config(&self.ident) { Ok(c) => c, Err(e) => return log_warn!("server config: {e}") };
        let Ok(conn) = rustls::ServerConnection::new(cfg) else { return };
        if let Some(mut old) = self.link.take() { old.close(); self.link_lost("replaced by hotspot link"); }
        self.connecting = None;
        log_info!("laptop connected over the hotspot from {addr}");
        self.set_link(TlsLink::new(sock, conn.into(), Transport::Hotspot, addr, None));
        self.ui_dirty = true;
    }

    fn service_link(&mut self) {
        let Some(l) = self.link.as_mut() else { return };
        let frames = match l.read() {
            Ok(f) => f,
            Err(e) => {
                let msg = e.to_string();
                let addr = l.addr;
                let in_handshake = l.phase == Phase::Handshake;
                if let Some(mut l) = self.link.take() { self.account(&l); l.close(); }
                if self.pair_req.take().is_some() {
                    self.pair_deadline = None;
                    let why = if msg.contains("certificate") || msg.contains("ApplicationVerificationFailure") {
                        "This QR code doesn't match the laptop's key. Scan the code that's on screen now.".to_string()
                    } else if in_handshake {
                        format!("Secure connection to {addr} failed: {msg}")
                    } else {
                        "The laptop closed the connection. Open \"Pair phone\" on the laptop and try again.".to_string()
                    };
                    self.pair_fail(&why);
                }
                return self.link_lost(&msg);
            }
        };
        let (recv, client) = (l.recv, matches!(l.tls, rustls::Connection::Client(_)));
        match l.phase {
            Phase::Handshake if !l.tls.is_handshaking() => {
                if client {
                    l.phase = Phase::Settling { recv_at: recv, until: Instant::now() + SETTLE };
                    self.trace("secure connection ready, waiting for the laptop to finish its side");
                    if self.pair_req.is_some() { self.pair_progress("Connected, waiting for laptop…"); }
                } else {
                    self.on_handshake();
                }
            }
            // Anything after our handshake (the laptop's session tickets) means it is done too.
            Phase::Settling { recv_at, .. } if recv > recv_at => self.on_handshake(),
            _ => {}
        }
        for f in frames { self.on_frame(f.msg, f.payload); if self.link.is_none() { break; } }
        self.ui_dirty = true;
    }

    /// Detach the link (counting its traffic) so the caller can close it.
    fn take_link(&mut self) -> Option<TlsLink> {
        let l = self.link.take();
        if let Some(l) = &l { self.account(l); }
        l
    }

    fn account(&mut self, l: &TlsLink) {
        self.stats.bytes_sent += l.sent;
        self.stats.bytes_recv += l.recv;
    }

    fn flush_link(&mut self) {
        let Some(l) = self.link.as_mut() else { return };
        if let Err(e) = l.flush() {
            let msg = e.to_string();
            if let Some(l) = self.link.take() { self.account(&l); }
            self.link_lost(&msg);
        }
    }

    /// The connection ended: transfers wait to resume, and we look for the laptop again.
    pub(crate) fn link_lost(&mut self, why: &str) {
        self.trace(&format!("link lost: {why}"));
        for o in &mut self.outs { o.requeue(); }
        for i in std::mem::take(&mut self.ins) {
            // The MediaStore item stays pending; the laptop's next offer of the same file resumes it.
            let mut v = i.view();
            v.state = TState::Failed;
            v.error = Some("Interrupted, resumes when the laptop sends it again".into());
            self.remember(v);
        }
        self.notifs.reset();
        self.listing = None;
        self.laptop_media = None;
        if let Some(p) = &mut self.peer { p.battery = None; p.charging = None; }
        self.update_wakelock();
        self.link_deadline = None;
        if self.outs.iter().any(|o| o.state == TState::Waiting) && self.relay.usable(&self.settings) {
            self.relay_fallback_at = Some(Instant::now() + RELAY_AFTER_LOSS);
        }
        if std::mem::take(&mut self.got_hello) {
            self.tried_last = false;
            self.fails = 0;
            self.status();
            self.try_connect();
        } else {
            // something answers there, but it isn't our laptop: don't hammer it
            self.status();
            self.next_candidate();
        }
    }

    /// Service housekeeping: stop when there is nothing to wait for (see ROUNDS_BEFORE_STOP).
    fn check_idle(&mut self) {
        if self.stopping { return; }
        let busy = self.link.is_some() || self.connecting.is_some() || self.discover_until.is_some()
            || !self.ui.is_empty() || self.pair_req.is_some() || self.hotspot.is_some()
            || self.ins.iter().any(|i| i.state == TState::Active) || self.relay.busy();
        let give_up = self.paired().is_none() || !self.has_net()
            || (!self.settings.keep_doze && self.fails >= ROUNDS_BEFORE_STOP);
        if busy || !give_up { self.idle_since = None; return; }
        let since = *self.idle_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= IDLE_STOP {
            log_info!("nothing to do: stopping the service until the next Wi-Fi network");
            for o in &mut self.outs {
                if o.state == TState::Waiting { o.state = TState::Failed; o.error = Some("Laptop not reachable".into()); }
            }
            self.stopping = true;
            jvm::tell("stop_self", json!({ "paired": self.paired().is_some() }));
        }
    }

    fn shutdown(&mut self) {
        self.relay.stop();
        if let Some(mut l) = self.link.take() { l.close(); }
        self.store.save_partials(&self.partials);
        let _ = std::fs::remove_file(self.store.path(UI_SOCKET));
        WAKE_W.store(-1, Ordering::Release);
        if self.wake_since.is_some() { jvm::tell("wake", json!({ "on": false })); }
        log_info!("core stopped");
    }

    // ============================================================== UI socket

    fn accept_ui(&mut self) {
        while let Ok((s, _)) = self.ui_listener.accept() {
            if !net::peer_is_self(s.as_raw_fd()) { continue; }
            let _ = s.set_nonblocking(true);
            self.ui.push(UiClient { s, inbuf: Vec::new(), out: Vec::new() });
            // The app was opened: a good moment to pick up items from the relay server.
            self.relay.kick(false, &self.settings);
            self.ui_dirty = true;
            self.ui_next = Instant::now();
            self.pss_at = Instant::now();
        }
    }

    fn service_ui(&mut self, i: usize, rev: i16) -> bool {
        if rev & (libc::POLLERR | libc::POLLNVAL) != 0 { return false; }
        let mut cmds = Vec::new();
        {
            let c = &mut self.ui[i];
            if rev & libc::POLLOUT != 0 && !flush_client(c) { return false; }
            if rev & (libc::POLLIN | libc::POLLHUP) != 0 {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    match c.s.read(&mut buf) {
                        Ok(0) => return false,
                        Ok(n) => c.inbuf.extend_from_slice(&buf[..n]),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(_) => return false,
                    }
                }
                while let Some(p) = c.inbuf.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = c.inbuf.drain(..=p).collect();
                    match serde_json::from_slice::<Cmd>(&line) {
                        Ok(cmd) => cmds.push(cmd),
                        Err(e) => log_warn!("ui cmd: {e}"),
                    }
                }
                if c.inbuf.len() > 1 << 20 { return false; }
            }
        }
        for c in cmds { self.on_cmd(c); }
        true
    }

    fn flush_ui(&mut self) {
        if !self.ui_dirty || self.ui.is_empty() || Instant::now() < self.ui_next { return; }
        self.ui_dirty = false;
        self.ui_next = Instant::now() + UI_THROTTLE;
        let mut line = serde_json::to_vec(&self.ui_state()).unwrap_or_default();
        line.push(b'\n');
        self.ui.retain_mut(|c| {
            if c.out.len() > 4 << 20 { return false; } // stuck client
            c.out.extend_from_slice(&line);
            flush_client(c)
        });
    }

    fn ui_state(&mut self) -> UiState {
        let link = if let Some(l) = &self.link {
            match l.phase { Phase::Ready => Link::Connected, Phase::PairSent { .. } => Link::Pairing, _ if self.pair_req.is_some() => Link::Pairing, _ => Link::Connecting }
        } else if self.pair_req.is_some() { Link::Pairing }
        else if self.paired().is_none() { Link::Unpaired }
        else if self.connecting.is_some() { Link::Connecting }
        else if !self.has_net() { Link::NoNetwork }
        else if self.discover_until.is_some() { Link::Searching }
        else { Link::Offline };
        let mut transfers: Vec<Transfer> = self.ins.iter().map(In::view).chain(self.outs.iter().map(Out::view)).collect();
        transfers.extend(self.relay.views().iter().filter(|t| matches!(t.state, TState::Active | TState::Waiting)).cloned());
        transfers.extend(self.relay.views().iter().filter(|t| !matches!(t.state, TState::Active | TState::Waiting)).cloned());
        transfers.extend(self.history.iter().rev().cloned());
        let mut stats = self.stats.clone();
        stats.uptime_s = self.started.elapsed().as_secs();
        if let Some(l) = &self.link { stats.bytes_sent += l.sent; stats.bytes_recv += l.recv; }
        if let Some(t) = self.wake_since { stats.wakelock_ms += t.elapsed().as_millis() as u64; }
        stats.notifs_batched = self.notifs.batched;
        let apps = self.apps.iter().map(|(pkg, label)| AppEntry {
            pkg: pkg.clone(), label: label.clone(), forwarded: crate::notif::forwarded(&self.settings, pkg),
            sensitive: crate::notif::is_sensitive_pkg(pkg),
        }).collect();
        let calendars = self.calendars.iter().cloned().map(|mut c| { c.synced = self.settings.cal_ids.contains(&c.id); c }).collect();
        UiState {
            link, transport: self.link.as_ref().map(|l| l.transport).unwrap_or_default(), peer: self.peer.clone(),
            phone_fp: self.my_fp.clone(), settings: self.settings.clone(), transfers, found: self.found.clone(),
            listing: self.listing.clone(), laptop_media: self.laptop_media.clone(), ringing: self.ringing,
            power_save: self.power_save, wifi: self.wifi, hotspot: self.hotspot.is_some(), apps, calendars, stats,
            message: self.message.clone(), message_seq: self.message_seq,
            pair_status: self.pair_status.as_ref().map(|p| p.0.clone()),
            pair_error: self.pair_status.as_ref().is_some_and(|p| p.1),
            log: self.log.iter().cloned().collect(),
            relay: self.relay.view(&self.settings),
        }
    }

    /// One connection step: logcat, the in-app log (Battery & memory) and <filesDir>/link.log.
    pub(crate) fn trace(&mut self, step: &str) {
        log_info!("{step}");
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let line = format!("{:02}:{:02}:{:02} {step}", secs / 3600 % 24, secs / 60 % 60, secs % 60);
        let path = self.store.path("link.log");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_FILE_MAX) {
            let _ = std::fs::rename(&path, self.store.path("link.log.1"));
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{line} (UTC)");
        }
        self.log.push_back(line);
        if self.log.len() > LOG_LINES { self.log.pop_front(); }
        self.ui_dirty = true;
    }

    pub(crate) fn pair_progress(&mut self, s: &str) { self.pair_status = Some((s.to_string(), false)); self.ui_dirty = true; }

    pub(crate) fn pair_fail(&mut self, s: &str) {
        self.trace(&format!("pairing failed: {s}"));
        self.pair_status = Some((s.to_string(), true));
        self.pair_deadline = None;
        self.ui_dirty = true;
    }

    pub(crate) fn msg(&mut self, m: &str) {
        self.message = Some(m.to_string());
        self.message_seq += 1;
        self.ui_dirty = true;
    }

    // ============================================================== Java side effects

    /// Foreground-service notification text: short and only updated when it changes.
    pub(crate) fn status(&mut self) {
        let st = self.ui_state();
        let name = self.peer.as_ref().map(|p| p.name.clone()).unwrap_or_else(|| "laptop".into());
        let text = match st.link {
            Link::Connected if st.transport == Transport::Hotspot => format!("Connected to {name} over your hotspot"),
            Link::Connected => format!("Connected to {name}"),
            Link::Connecting | Link::Searching => format!("Looking for {name}…"),
            Link::Pairing => "Pairing…".to_string(),
            Link::NoNetwork => "Waiting for Wi-Fi".to_string(),
            Link::Offline => format!("{name} is not reachable"),
            Link::Unpaired => "Not paired".to_string(),
        };
        jvm::tell("status", json!({ "text": text, "connected": st.link == Link::Connected }));
        self.ui_dirty = true;
    }

    pub(crate) fn push_settings_to_java(&self) {
        jvm::tell("settings", json!({ "settings": self.settings, "paired": self.paired().is_some() }));
    }

    pub(crate) fn update_wakelock(&mut self) {
        let active = self.ins.iter().any(|i| i.state == TState::Active)
            || (self.connected() && self.outs.iter().any(|o| matches!(o.state, TState::Active | TState::Waiting)));
        match (active, self.wake_since) {
            (true, None) => { self.wake_since = Some(Instant::now()); jvm::tell("wake", json!({ "on": true })); }
            (false, Some(t)) => {
                self.stats.wakelock_ms += t.elapsed().as_millis() as u64;
                self.wake_since = None;
                jvm::tell("wake", json!({ "on": false }));
            }
            _ => {}
        }
    }

    pub(crate) fn progress(&mut self, t: &Transfer, force: bool) {
        let now = Instant::now();
        let due = self.progress_at.get(&t.id).is_none_or(|at| now.duration_since(*at) >= Duration::from_secs(1));
        if !(force || due) { return; }
        self.progress_at.insert(t.id.clone(), now);
        if force { self.progress_at.remove(&t.id); }
        let pct = if t.size == 0 { 100 } else { (t.done * 100 / t.size) as u32 };
        jvm::tell("progress", json!({ "id": t.id, "name": t.name, "pct": pct, "incoming": t.incoming,
                                       "state": t.state, "uri": t.uri, "mime": t.mime, "error": t.error }));
    }

    pub(crate) fn remember(&mut self, t: Transfer) {
        self.progress(&t, true);
        self.history.retain(|h| h.id != t.id);
        self.history.push(t);
        if self.history.len() > HISTORY { self.history.remove(0); }
        self.ui_dirty = true;
    }
}

fn flush_client(c: &mut UiClient) -> bool {
    while !c.out.is_empty() {
        match c.s.write(&c.out) {
            Ok(0) => return false,
            Ok(n) => { c.out.drain(..n); }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return true,
            Err(_) => return false,
        }
    }
    true
}

/// The phone's media session as last reported by Java (Cosmos Link 1.4 adds position, the
/// player's own buttons, its icon and the cover).
#[derive(Clone, Debug, Default)]
pub struct MediaNow {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub app: String,
    pub album: String,
    pub pos_ms: Option<i64>,
    pub dur_ms: Option<i64>,
    pub at: Option<Instant>,
    pub actions: Vec<(String, String)>,
    pub label: String,
    pub icon_key: Option<String>,
    pub art_id: Option<String>,
    pub art: Option<std::sync::Arc<Vec<u8>>>,
}

impl MediaNow {
    /// Same state apart from the running position (which the laptop extrapolates)?
    pub fn same_as(&self, o: &MediaNow) -> bool {
        let pos = |m: &MediaNow| m.pos_ms.map(|p| p + if m.playing { m.at.map_or(0, |t| t.elapsed().as_millis() as i64) } else { 0 });
        let jump = match (pos(self), pos(o)) { (Some(a), Some(b)) => (a - b).abs() > 2000, (a, b) => a.is_some() != b.is_some() };
        self.title == o.title && self.artist == o.artist && self.playing == o.playing && self.app == o.app && self.album == o.album
            && self.dur_ms == o.dur_ms && self.actions == o.actions && self.label == o.label && self.icon_key == o.icon_key && self.art_id == o.art_id && !jump
    }

    /// The message for the laptop; the cover goes along when `with_art`.
    pub fn msg(&self, with_art: bool) -> (galaxy_link_proto::Msg, Vec<u8>) {
        let art = self.art.as_ref().filter(|_| with_art).map(|a| a.as_ref().clone()).unwrap_or_default();
        let pos = self.pos_ms.map(|p| p + if self.playing { self.at.map_or(0, |t| t.elapsed().as_millis() as i64) } else { 0 });
        (galaxy_link_proto::Msg::Media {
            title: self.title.clone(), artist: self.artist.clone(), playing: self.playing, app: (!self.app.is_empty()).then(|| self.app.clone()),
            album: self.album.clone(), pos_ms: pos, dur_ms: self.dur_ms,
            actions: self.actions.iter().map(|(id, title)| galaxy_link_proto::NotifActionDef { id: id.clone(), title: title.clone(), reply: false }).collect(),
            len: (!art.is_empty()).then_some(art.len() as u64), art_id: self.art_id.clone(),
            label: (!self.label.is_empty()).then(|| self.label.clone()), icon_key: self.icon_key.clone(),
        }, art)
    }
}

/// Standard / URL-safe base64 (padding optional).
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> { Some(match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, _ => return None } as u32) };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for c in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, b) in c.iter().enumerate() { n |= val(*b)? << (18 - 6 * i); }
        out.push((n >> 16) as u8);
        if c.len() > 2 { out.push((n >> 8) as u8); }
        if c.len() > 3 { out.push(n as u8); }
    }
    Some(out)
}
