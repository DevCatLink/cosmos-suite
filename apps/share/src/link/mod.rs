//! Cosmos Link, laptop side: the paired phone (Android Cosmos Link app) connects over TLS 1.3
//! with pinned certificates (protocol in the `galaxy-link-proto` crate). We also dial the phone:
//! on its hotspot (default gateway) and when mDNS finds it.
//!
//! Features: pairing (QR + code), resumable file transfer both ways, clipboard sync (opt-in),
//! links, phone notifications (+ actions/replies), battery, media controls, find my phone,
//! read-only shared folders, calendar sync. Everything is also offered to other Cosmos apps
//! through the local pipe (`crate::ipc`).

pub mod calendar;
mod chan;
pub mod clipboard;
pub mod folders;
mod intents;

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use galaxy_link_proto::pair::{self, PairInfo, TrustStore, TrustedPeer};
use galaxy_link_proto::tls::{self, Identity};
use galaxy_link_proto::transfer::{resume_key, Incoming, Outgoing};
use galaxy_link_proto::{Frame, MediaCmd, Msg, DEFAULT_PORT};

use crate::hub::{self, FileItem, PhoneNotif, Status, TId, Via};
use crate::settings::{data_dir, write_atomic};
use chan::Chan;

static IDENTITY: OnceLock<Identity> = OnceLock::new();
static TRUST: Mutex<Option<TrustStore>> = Mutex::new(None);
static PAIRING: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static DIALING: AtomicBool = AtomicBool::new(false);
static SESSION_GEN: AtomicU64 = AtomicU64::new(1);
/// Outgoing files waiting for (or in) transfer; they survive reconnects so transfers resume.
static OUT: Mutex<Vec<OutJob>> = Mutex::new(Vec::new());

const PAIR_WINDOW: Duration = Duration::from_secs(300);
/// Queued files wait this long for the phone.
const QUEUE_KEEP: Duration = Duration::from_secs(1800);

struct OutJob {
    fid: String,
    path: PathBuf,
    tid: TId,
    /// Waiting for the phone since; meaningless while `sending`.
    waiting: Instant,
    /// Bytes of this file already counted in the hub transfer (so resumes don't double count).
    counted: u64,
    sending: bool,
    retried_hash: bool,
}

struct InFile { st: Incoming, file: File, part: PathBuf, tid: TId, name: String }

pub struct Session {
    chan: Arc<Chan>,
    pub fp: String,
    generation: u64,
    incoming: Mutex<HashMap<String, InFile>>,
    cal_full: AtomicBool,
    last_rx: Mutex<Instant>,
}

impl Session {
    pub fn send(&self, m: &Msg) -> bool { self.send_with(m, &[]) }
    pub fn send_with(&self, m: &Msg, payload: &[u8]) -> bool {
        match self.chan.send(m, payload) {
            Ok(()) => true,
            Err(e) => { crate::log(&format!("link send {}: {e}", m.kind())); self.chan.close(); false }
        }
    }
}

// ---------------------------------------------------------------- identity, trust, pairing

fn identity() -> &'static Identity {
    IDENTITY.get_or_init(|| {
        let p = data_dir().join("identity.bin");
        if let Some(id) = std::fs::read(&p).ok().and_then(|b| Identity::from_bytes(&b)) { return id; }
        let name = hub::lock().settings.device_name.clone();
        let id = Identity::generate(&name).expect("certificate generation");
        let _ = write_atomic(&p, &id.to_bytes());
        id
    })
}

fn trust() -> std::sync::MutexGuard<'static, Option<TrustStore>> {
    let mut g = TRUST.lock().unwrap();
    if g.is_none() {
        *g = Some(std::fs::read(data_dir().join("trust.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default());
    }
    g
}

fn save_trust(t: &TrustStore) { let _ = write_atomic(&data_dir().join("trust.json"), &serde_json::to_vec_pretty(t).unwrap_or_default()); }

pub fn trusted() -> Vec<TrustedPeer> { trust().as_ref().map(|t| t.peers.clone()).unwrap_or_default() }

/// Forget a paired phone; tell it if it's connected.
pub fn revoke(id: &str) {
    let mut g = trust();
    let t = g.as_mut().unwrap();
    let fp = t.peers.iter().find(|p| p.id == id).map(|p| p.fp.clone());
    t.revoke(id);
    save_trust(t);
    drop(g);
    crate::relay_hook::on_revoke(id); // GALAXY RELAY HOOK
    if let (Some(fp), Some(s)) = (fp, session()) {
        if s.fp.eq_ignore_ascii_case(&fp) { s.send(&Msg::Unpair); s.chan.close(); }
    }
    hub::wake();
}

/// Open a 5-minute pairing window and return what the QR code shows.
pub fn start_pairing() -> PairInfo {
    let code = pair::gen_code();
    let deadline = Instant::now() + PAIR_WINDOW;
    *PAIRING.lock().unwrap() = Some((code.clone(), deadline));
    let (port, ip, id) = {
        let s = hub::lock();
        (s.link_port, s.net.primary.unwrap_or_else(|| best_ip(&s.net.ips)), s.settings.link_id.clone())
    };
    hub::with(|s| s.pairing = Some((code.clone(), deadline)));
    PairInfo { host: format!("{ip}:{port}"), id, code, fp: identity().fingerprint() }
}

pub fn stop_pairing() {
    *PAIRING.lock().unwrap() = None;
    hub::with(|s| s.pairing = None);
}

/// Prefer private LAN addresses (192.168/10/172.16) for the QR code.
fn best_ip(ips: &[Ipv4Addr]) -> Ipv4Addr {
    ips.iter().copied().find(|i| i.is_private()).or_else(|| ips.first().copied()).unwrap_or(Ipv4Addr::LOCALHOST)
}

// ---------------------------------------------------------------- connections

pub fn session() -> Option<Arc<Session>> { hub::lock().phone.session.clone() }

/// Listen for the phone (port 47820, or any free port if that's taken).
pub fn start() -> Result<u16, String> {
    let fp = identity().fingerprint();
    let l = TcpListener::bind(("0.0.0.0", DEFAULT_PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0))).map_err(|e| format!("Cosmos Link port: {e}"))?;
    let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
    crate::log(&format!("link: listening on 0.0.0.0:{port} (fingerprint {})", pair::short_fp(&fp)));
    hub::with(|s| { s.link_port = port; s.link_fp = fp; });
    let cfg = tls::server_config(identity())?;
    std::thread::Builder::new().name("link-listen".into()).spawn(move || {
        crate::power::background_thread();
        for s in l.incoming() {
            // e.g. out of sockets: don't spin until it's over
            let Ok(s) = s else { std::thread::sleep(Duration::from_millis(500)); continue };
            let cfg = cfg.clone();
            let _ = std::thread::Builder::new().name("link-in".into()).spawn(move || {
                crate::power::background_thread();
                let peer = s.peer_addr().ok();
                let hotspot = is_gateway(peer);
                crate::log(&format!("link: inbound connection from {peer:?}{}", if hotspot { " (phone hotspot gateway)" } else { "" }));
                match rustls::ServerConnection::new(cfg) {
                    Ok(c) => serve(rustls::Connection::Server(c), s, true, hotspot),
                    Err(e) => crate::log(&format!("link tls: {e}")),
                }
            });
        }
    }).map_err(|e| e.to_string())?;
    start_pinger();
    Ok(port)
}

fn is_gateway(a: Option<SocketAddr>) -> bool {
    matches!(a, Some(SocketAddr::V4(v)) if hub::lock().net.gateways.contains(v.ip()))
}

/// Connect as TLS client, accepting only the pinned certificate. Returns false if it didn't connect.
fn dial(addr: SocketAddr, fp: &str, hotspot: bool) -> bool {
    crate::log(&format!("link: dialing phone hotspot gateway {addr}"));
    let s = match TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
        Ok(s) => s,
        Err(e) => { crate::log(&format!("link: {addr} not reachable: {e}")); return false; }
    };
    let Ok(cfg) = tls::client_config(identity(), Some(fp)) else { return false };
    let Ok(c) = rustls::ClientConnection::new(cfg, tls::server_name()) else { return false };
    serve(rustls::Connection::Client(c), s, false, hotspot);
    true
}

/// Roles: on a normal Wi-Fi the phone connects to the laptop (the laptop only listens). The
/// phone listens itself only on its hotspot, so the laptop dials just one address: the default
/// gateway, and only when this network looks like the phone's hotspot (metered, as Android
/// hotspots announce, or the gateway where the phone answered before).
pub fn on_network_change() {
    let _ = std::thread::Builder::new().name("link-net".into()).spawn(|| {
        crate::power::background_thread();
        let (gws, connected, metered, last) = { let s = hub::lock(); (s.net.gateways.clone(), s.phone.connected, s.net.metered, s.settings.last_hotspot_gw.clone()) };
        if connected { return; }
        let peers = trusted();
        if peers.is_empty() { return; }
        let gws: Vec<Ipv4Addr> = gws.into_iter().filter(|g| metered || last.as_deref() == Some(g.to_string().as_str())).collect();
        if gws.is_empty() { crate::log("link: on Wi-Fi, waiting for the phone to connect"); return; }
        for gw in gws {
            for p in &peers {
                if hub::lock().phone.connected { return; }
                if DIALING.swap(true, Ordering::AcqRel) { return; }
                let ok = dial(SocketAddr::from((gw, DEFAULT_PORT)), &p.fp, true);
                DIALING.store(false, Ordering::Release);
                if ok {
                    hub::with(|s| { s.settings.last_hotspot_gw = Some(gw.to_string()); s.settings.save(); });
                    return;
                }
            }
        }
    });
}

/// Ping the phone every minute so a vanished phone is noticed (and the hotspot link stays alive).
fn start_pinger() {
    let _ = std::thread::Builder::new().name("link-ping".into()).stack_size(64 * 1024).spawn(|| {
        crate::power::background_thread();
        loop {
            std::thread::sleep(Duration::from_secs(60));
            if let Some(s) = session() {
                if s.last_rx.lock().unwrap().elapsed() > Duration::from_secs(150) { s.chan.close(); } else { s.send(&Msg::Ping); }
            } else {
                drop_expired();
            }
        }
    });
}

/// Handshake, then pairing (unknown peer while the window is open) or straight to the session.
fn serve(conn: rustls::Connection, sock: TcpStream, server: bool, hotspot: bool) {
    sock.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let (chan, rsock) = match Chan::establish(conn, sock) {
        Ok(x) => x,
        Err(e) => { crate::log(&format!("link: TLS handshake failed: {e}")); return; }
    };
    let Some(fp) = chan.peer_fp() else { crate::log("link: TLS ok but no peer certificate"); chan.close(); return };
    let known = trust().as_ref().and_then(|t| t.by_fp(&fp).cloned());
    let pairing_open = PAIRING.lock().unwrap().as_ref().is_some_and(|(_, d)| Instant::now() < *d);
    crate::log(&format!("link: TLS ok, peer {} ({}), pairing window {}", pair::short_fp(&fp),
        known.as_ref().map(|p| format!("paired: {}", p.name)).unwrap_or_else(|| "not paired".into()), if pairing_open { "open" } else { "closed" }));
    let chan = Arc::new(chan);
    let mut sess: Option<Arc<Session>> = None;
    // paired sessions are pinged every minute: 150 s of silence means the phone is gone
    const ALIVE: Option<Duration> = Some(Duration::from_secs(150));
    if known.is_some() {
        rsock.set_read_timeout(ALIVE).ok();
        sess = Some(establish(chan.clone(), fp.clone(), hotspot));
    } else if !(server && pairing_open) {
        crate::log("link: pair_fail sent (unknown phone and no pairing code on screen)");
        let _ = chan.send(&Msg::PairFail { reason: "This laptop isn't paired with your phone. Pair again from Cosmos Share.".into() }, &[]);
        chan.close();
        return;
    }
    let r = chan.read_loop(rsock, |f, rsock| {
        if let Some(s) = &sess { *s.last_rx.lock().unwrap() = Instant::now(); }
        match &sess {
            Some(s) => { on_frame(s, f); Ok(()) }
            None => match f.msg {
                Msg::PairReq { id, name, model, proof } => {
                    crate::log(&format!("link: pair_req from \"{name}\" ({model})"));
                    let code = PAIRING.lock().unwrap().as_ref().map(|(c, _)| c.clone()).unwrap_or_default();
                    let mine = identity().fingerprint();
                    if code.is_empty() || !pair::ct_eq(&proof, &pair::proof(&code, &mine, &fp, "phone")) {
                        crate::log(&format!("link: pair_fail sent: {}", if code.is_empty() { "pairing window closed" } else { "proof doesn't match (wrong code, or a different laptop certificate was seen)" }));
                        let _ = chan.send(&Msg::PairFail { reason: "Wrong code".into() }, &[]);
                        return Err(std::io::Error::other("wrong pairing code"));
                    }
                    let mut g = trust();
                    let t = g.as_mut().unwrap();
                    t.trust(TrustedPeer { id: id.clone(), name: name.clone(), model, fp: fp.clone(), paired_ms: hub::now_ms() });
                    save_trust(t);
                    drop(g);
                    stop_pairing();
                    // the cached calendar may be another phone's: fetch it completely again
                    hub::with(|s| s.calendar = calendar::Cache::default());
                    let (my_id, my_name) = { let s = hub::lock(); (s.settings.link_id.clone(), s.settings.device_name.clone()) };
                    chan.send(&Msg::PairOk { id: my_id, name: my_name, proof: pair::proof(&code, &mine, &fp, "laptop") }, &[])?;
                    crate::log(&format!("link: pair_ok sent, \"{name}\" is paired"));
                    hub::toast(hub::Toast::Info { title: "Phone paired".into(), text: format!("{name} is now linked with this laptop.") });
                    rsock.set_read_timeout(ALIVE).ok();
                    sess = Some(establish(chan.clone(), fp.clone(), hotspot));
                    Ok(())
                }
                m => { crate::log(&format!("link: expected pair_req, got {}", m.kind())); Err(std::io::Error::other("expected pairing request")) }
            },
        }
    });
    match r {
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock =>
            crate::log(&format!("link: session ended: no data from the phone in time ({}): {e}", if sess.is_some() { "150 s" } else { "30 s, waiting for pair_req" })),
        Err(e) => crate::log(&format!("link: session ended: {e}")),
        Ok(()) => crate::log("link: session closed by the phone"),
    }
    chan.close();
    if let Some(s) = sess { closed(&s); }
}

fn establish(chan: Arc<Chan>, fp: String, hotspot: bool) -> Arc<Session> {
    let s = Arc::new(Session {
        chan, fp, generation: SESSION_GEN.fetch_add(1, Ordering::Relaxed),
        incoming: Mutex::new(HashMap::new()), cal_full: AtomicBool::new(false), last_rx: Mutex::new(Instant::now()),
    });
    let old = hub::with(|st| {
        st.phone.connected = true;
        st.phone.hotspot = hotspot;
        st.phone.session.replace(s.clone())
    });
    if let Some(o) = old {
        o.chan.close();
        requeue_out(); // its `closed` no longer does it: `s` is the current session
    }
    crate::log(&format!("link: session established{}", if hotspot { " over the phone hotspot" } else { "" }));
    let (name, bat) = (hub::lock().settings.device_name.clone(), crate::power::status());
    s.send(&Msg::Hello { name, model: crate::sys::reg::pc_model(), battery: bat.percent, charging: Some(bat.ac), app_v: env!("CARGO_PKG_VERSION").into() });
    crate::ipc::push_state();
    // resume anything that was interrupted
    reoffer(&s);
    s
}

fn closed(s: &Arc<Session>) {
    let was_current = hub::with(|st| {
        let cur = st.phone.session.as_ref().is_some_and(|c| c.generation == s.generation);
        if cur {
            st.phone.session = None;
            st.phone.connected = false;
            st.phone.hotspot = false;
            st.phone.media = None;
        }
        cur
    });
    // incoming files keep their partial data for resume; mark the cards as waiting
    for (_, f) in s.incoming.lock().unwrap().drain() {
        let _ = f.file.sync_all();
        hub::finish(f.tid, Status::Failed("Connection to the phone lost. Send again to resume where it stopped.".into()));
    }
    if was_current {
        requeue_out();
        crate::ipc::push_state();
    }
}

/// The connection is gone: files in flight go back to waiting and are offered again on the next one.
fn requeue_out() {
    for j in OUT.lock().unwrap().iter_mut() {
        if std::mem::take(&mut j.sending) { j.waiting = Instant::now(); }
        hub::update(j.tid, |t| if !t.status.finished() { t.status = Status::Connecting; });
    }
}

// ---------------------------------------------------------------- incoming messages

fn on_frame(s: &Arc<Session>, f: Frame) {
    let Frame { msg, payload } = f;
    match msg {
        Msg::Ping => { s.send(&Msg::Pong); }
        Msg::Hello { name, model, battery, charging, .. } => {
            hub::with(|st| {
                st.phone.name = name.clone();
                st.phone.battery = battery;
                st.phone.charging = charging.unwrap_or(false);
            });
            // keep the trust entry's display name current
            let mut g = trust();
            if let Some(t) = g.as_mut() {
                if let Some(p) = t.peers.iter_mut().find(|p| p.fp == s.fp) { if p.name != name { p.name = name; p.model = model; save_trust(t); } }
            }
            drop(g);
            request_calendar(s);
            crate::ipc::push_state();
            crate::relay_hook::on_hello(s); // GALAXY RELAY HOOK
        }
        Msg::Battery { percent, charging } => {
            hub::with(|st| { st.phone.battery = Some(percent); st.phone.charging = charging; });
            crate::ipc::broadcast(&Msg::Battery { percent, charging }, None);
            crate::ipc::push_state();
        }
        Msg::Clip { text } => { if hub::lock().settings.clipboard_sync { clipboard::write_text(&text); } }
        Msg::ClipImg { .. } => { if hub::lock().settings.clipboard_sync { clipboard::write_png(&payload); } }
        Msg::Url { href } => open_url(&href),
        Msg::Notif { key, app, title, text, actions, category, pkg, icon_key, color, .. } => {
            let icon = (!payload.is_empty()).then(|| Arc::new(payload.clone()));
            let n = PhoneNotif { key: key.clone(), app: app.clone(), title: title.clone(), text: text.clone(), actions: actions.clone(), icon: icon.clone(), when: std::time::SystemTime::now(), category: category.clone(),
                pkg: pkg.clone(), icon_key: icon_key.clone(), color };
            let (mirror, external) = { let st = hub::lock(); (st.settings.mirror_notifications, st.external_notif_ui) };
            hub::with(|st| {
                st.phone.notifs.retain(|x| x.key != key);
                st.phone.notifs.insert(0, n);
                st.phone.notifs.truncate(100);
            });
            let is_call = category.as_deref() == Some("call");
            let m = Msg::Notif { key: key.clone(), app, title, text, len: None, actions, when_ms: Some(hub::now_ms()), category, pkg, icon_key, color };
            crate::ipc::broadcast(&m, icon.as_deref().map(|v| v.as_slice()));
            // the taskbar's notification center shows them itself when it's connected
            if mirror && !external { hub::toast(hub::Toast::Notif(key)); }
            if is_call { crate::live::poke(); }
        }
        Msg::NotifDismiss { key } => {
            hub::with(|st| { st.phone.notifs.retain(|x| x.key != key); st.toasts.retain(|t| !matches!(&t.toast, hub::Toast::Notif(k) if *k == key)); });
            crate::ipc::broadcast(&Msg::NotifDismiss { key }, None);
            crate::live::poke();
        }
        Msg::Media { ref title, ref artist, playing, ref app, .. } => {
            // 1.4 phones attach the cover only when it changed: keep the last one for late subscribers
            let art = (!payload.is_empty()).then(|| Arc::new(payload.clone()));
            hub::with(|st| {
                let keep = st.phone.media.as_ref().and_then(|m| m.art.clone());
                st.phone.media = Some(hub::Media { title: title.clone(), artist: artist.clone(), playing, app: app.clone().unwrap_or_default(),
                    raw: Some(msg.clone()), art: art.clone().or(keep) });
            });
            crate::ipc::broadcast(&msg, art.as_deref().map(|v| v.as_slice()));
        }
        // 1.4: app icons for notifications and the media card (only forwarded; clients cache them)
        Msg::AppIcon { .. } => crate::ipc::broadcast(&msg, (!payload.is_empty()).then_some(payload.as_slice())),
        Msg::Browse { path } => {
            let shared = hub::lock().settings.shared_folders.clone();
            match folders::list(&shared, &path) {
                Ok(entries) => { s.send(&Msg::Listing { path, entries }); }
                Err(e) => { s.send(&Msg::Error { msg: e }); }
            }
        }
        Msg::Get { path } => {
            let shared = hub::lock().settings.shared_folders.clone();
            match folders::resolve(&shared, &path) {
                Ok(p) if p.is_file() => queue_files(vec![p], "Phone is downloading"),
                Ok(_) => { s.send(&Msg::Error { msg: "Not a file".into() }); }
                Err(e) => { s.send(&Msg::Error { msg: e }); }
            }
        }
        Msg::FileOffer { id, name, size, .. } => incoming_offer(s, id, name, size),
        Msg::FileData { id, offset, .. } => incoming_data(s, &id, offset, &payload),
        Msg::FileDone { id, sha256 } => incoming_done(s, &id, &sha256),
        Msg::FileCancel { id } => {
            if let Some(f) = s.incoming.lock().unwrap().remove(&id) { hub::finish(f.tid, Status::Cancelled); }
            out_finished(&id, Some(Status::Cancelled));
        }
        Msg::FileAccept { id, offset } => start_sending(s, &id, offset),
        Msg::FileReject { id, reason } => out_rejected(s, &id, reason),
        Msg::FileOk { id } => out_finished(&id, None),
        Msg::CalData { calendars, events, deleted } => {
            let full = s.cal_full.swap(false, Ordering::Relaxed);
            let msg = hub::with(|st| {
                st.calendar.merge(calendars, events, deleted, full);
                st.calendar.save();
                st.calendar.as_msg()
            });
            crate::ipc::broadcast(&msg, None);
        }
        Msg::CalChanged => request_calendar(s),
        m @ Msg::CalAck { .. } => crate::ipc::broadcast(&m, None),
        Msg::Unpair => {
            let mut g = trust();
            let id = g.as_ref().and_then(|t| t.by_fp(&s.fp)).map(|p| p.id.clone());
            if let Some(t) = g.as_mut() { t.revoke(&s.fp); save_trust(t); }
            drop(g);
            if let Some(id) = id { crate::relay_hook::on_revoke(&id); } // GALAXY RELAY HOOK
            hub::toast(hub::Toast::Info { title: "Phone unlinked".into(), text: "Your phone removed this laptop. Pair again to reconnect.".into() });
            s.chan.close();
        }
        Msg::PairFail { reason } => { hub::banner(format!("Phone: {reason}"), true); }
        Msg::Error { msg } => { hub::with(|st| st.phone.last_error = msg); }
        // "Find laptop" from the phone
        Msg::FindPhone { stop } => if stop { crate::sys::ring::stop() } else { crate::sys::ring::start() },
        m @ Msg::RelayKeys { .. } => crate::relay_hook::on_frame(s, &m), // GALAXY RELAY HOOK
        _ => {}
    }
}

fn request_calendar(s: &Session) {
    let since = hub::lock().calendar.synced_ms;
    s.cal_full.store(since == 0, Ordering::Relaxed);
    s.send(&Msg::CalSync { since_ms: (since > 0).then_some(since) });
}

/// Open a link from the phone (web links only; never local files or other schemes).
fn open_url(href: &str) {
    // galaxystudio:open / galaxystudio:compose / mailto: from the phone apps
    if intents::handle(href) { return; }
    let lower = href.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) { return; }
    if hub::lock().settings.open_links {
        crate::sys::shell::open(href);
    } else {
        hub::toast(hub::Toast::Info { title: "Link from your phone".into(), text: href.into() });
    }
}

// ---------------------------------------------------------------- incoming files (resumable)

fn partial_dir() -> PathBuf { let d = data_dir().join("partial"); let _ = std::fs::create_dir_all(&d); d }

fn incoming_offer(s: &Arc<Session>, id: String, name: String, size: u64) {
    let name = crate::qs::inbound::safe_name(&name);
    let part_of = |key: &str| partial_dir().join(format!("{}.part", resume_key(&s.fp, key, size)));
    let mut part = part_of(&name);
    // two files with the same name and size at once must not share one partial file
    if s.incoming.lock().unwrap().values().any(|f| f.part == part) { part = part_of(&format!("{name}/{id}")); }
    let existing = std::fs::metadata(&part).ok().map(|m| m.len());
    let mut st = Incoming::new(&id, &name, size, existing);
    let r = (|| -> std::io::Result<File> {
        let mut f = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&part)?;
        let off = st.accept_offset();
        if off == 0 { f.set_len(0)?; } else {
            // the checksum covers the whole file, including what we already have
            let mut buf = vec![0u8; 1 << 20];
            let mut left = off;
            while left > 0 {
                let n = f.read(&mut buf[..(left as usize).min(1 << 20)])?;
                if n == 0 { break; }
                st.hash_prefix(&buf[..n]);
                left -= n as u64;
            }
            f.set_len(off)?;
        }
        f.seek(SeekFrom::Start(off))?;
        Ok(f)
    })();
    let peer = hub::lock().phone.name.clone();
    let (tid, _) = hub::new_transfer(true, Via::Link, &peer, vec![FileItem { name: name.clone(), size, path: None }], None);
    match r {
        Ok(file) => {
            let off = st.accept_offset();
            hub::update(tid, |t| { t.bytes = off; t.status = Status::Transferring; });
            s.send(&st.accept_msg());
            s.incoming.lock().unwrap().insert(id, InFile { st, file, part, tid, name });
        }
        Err(e) => {
            s.send(&Msg::FileReject { id, reason: Some(format!("laptop can't write: {e}")) });
            hub::finish(tid, Status::Failed(format!("Couldn't save: {e}")));
        }
    }
}

fn incoming_data(s: &Arc<Session>, id: &str, offset: u64, data: &[u8]) {
    let mut g = s.incoming.lock().unwrap();
    let Some(f) = g.get_mut(id) else { return };
    let r = f.st.on_data(offset, data).map_err(|e| e.to_string()).and_then(|_| f.file.write_all(data).map_err(|e| e.to_string()));
    match r {
        Ok(()) => hub::progress(f.tid, data.len() as u64),
        Err(e) => {
            let f = g.remove(id).unwrap();
            drop(g);
            s.send(&Msg::FileCancel { id: id.into() });
            hub::finish(f.tid, Status::Failed(e));
        }
    }
}

fn incoming_done(s: &Arc<Session>, id: &str, sha: &str) {
    let Some(mut f) = s.incoming.lock().unwrap().remove(id) else { return };
    let _ = f.file.flush();
    let _ = f.file.sync_all();
    match f.st.on_done(sha) {
        Ok(()) => {
            drop(f.file);
            let dir = hub::lock().settings.downloads();
            let dest = crate::qs::inbound::unique(&dir.join(&f.name));
            let moved = std::fs::rename(&f.part, &dest).or_else(|_| std::fs::copy(&f.part, &dest).map(|_| { let _ = std::fs::remove_file(&f.part); }));
            match moved {
                Ok(()) => {
                    s.send(&Msg::FileOk { id: id.into() });
                    hub::update(f.tid, |t| t.files[0].path = Some(dest.clone()));
                    hub::finish(f.tid, Status::Done);
                    intents::on_file_received(&f.name, &dest);
                }
                Err(e) => { s.send(&Msg::FileReject { id: id.into(), reason: Some(e.to_string()) }); hub::finish(f.tid, Status::Failed(e.to_string())); }
            }
        }
        Err(e) => {
            drop(f.file);
            let _ = std::fs::remove_file(&f.part);
            s.send(&Msg::FileReject { id: id.into(), reason: Some(e.to_string()) });
            hub::finish(f.tid, Status::Failed(format!("{e}: the file was discarded")));
        }
    }
}

// ---------------------------------------------------------------- outgoing files (resumable)

/// Send files to the phone (queued until it's connected; interrupted files resume).
pub fn send_files(paths: Vec<PathBuf>) { queue_files(paths, "") }

fn queue_files(paths: Vec<PathBuf>, label: &str) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.is_file()).collect();
    if paths.is_empty() { return; }
    let peer = { let s = hub::lock(); if label.is_empty() { s.phone.name.clone() } else { format!("{label} · {}", s.phone.name) } };
    let items = paths.iter().map(|p| FileItem {
        name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        size: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
        path: Some(p.clone()),
    }).collect();
    let (tid, _) = hub::new_transfer(false, Via::Link, &peer, items, None);
    {
        let mut out = OUT.lock().unwrap();
        for p in paths {
            out.push(OutJob { fid: format!("{tid}-{}", pair::gen_code()), path: p, tid, waiting: Instant::now(), counted: 0, sending: false, retried_hash: false });
        }
    }
    match session() {
        Some(s) => reoffer(&s),
        None => hub::update(tid, |t| t.status = Status::Connecting),
    }
}

fn offer_msg(j: &OutJob) -> Msg {
    let size = std::fs::metadata(&j.path).map(|m| m.len()).unwrap_or(0);
    let name = j.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Outgoing::new(&j.fid, &name, size, crate::qs::outbound::mime_of(&j.path)).offer()
}

/// Give up on files that waited too long for the phone.
fn drop_expired() {
    let mut expired = vec![];
    OUT.lock().unwrap().retain(|j| { let keep = j.sending || j.waiting.elapsed() < QUEUE_KEEP; if !keep { expired.push(j.tid); } keep });
    for t in expired { hub::finish(t, Status::Failed("The phone didn't come back in time".into())); }
}

/// (Re)offer every queued file that isn't in flight.
fn reoffer(s: &Arc<Session>) {
    drop_expired();
    let offers: Vec<(TId, Msg)> = OUT.lock().unwrap().iter().filter(|j| !j.sending).map(|j| (j.tid, offer_msg(j))).collect();
    for (tid, m) in offers {
        hub::update(tid, |t| if t.status == Status::Connecting { t.status = Status::WaitingPeer; });
        s.send(&m);
    }
}

fn start_sending(s: &Arc<Session>, fid: &str, offset: u64) {
    let (path, tid, counted) = {
        let mut out = OUT.lock().unwrap();
        let Some(j) = out.iter_mut().find(|j| j.fid == fid) else { return };
        if j.sending { return; }
        j.sending = true;
        (j.path.clone(), j.tid, j.counted)
    };
    let s = s.clone();
    let fid = fid.to_string();
    let _ = std::thread::Builder::new().name("link-send".into()).spawn(move || {
        crate::power::background_thread();
        let r = (|| -> Result<(), String> {
            let mut f = File::open(&path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
            let size = f.metadata().map_err(|e| e.to_string())?.len();
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut o = Outgoing::new(&fid, &name, size, "");
            let skip = o.on_accept(offset).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; galaxy_link_proto::CHUNK];
            let mut left = skip;
            while left > 0 {
                let cap = (left as usize).min(buf.len());
                let n = f.read(&mut buf[..cap]).map_err(|e| e.to_string())?;
                if n == 0 { return Err("file shrank while sending".into()); }
                o.hash_prefix(&buf[..n]);
                left -= n as u64;
            }
            // count the part the phone already has (once)
            if offset > counted { hub::progress(tid, offset - counted); }
            else if offset < counted { uncount(tid, counted - offset); }
            let cancel = hub::lock().transfers.iter().find(|t| t.id == tid).map(|t| t.cancel.clone());
            let mut gone = false;
            while let Some((off, len)) = o.next_chunk() {
                if gone || cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed)) {
                    s.send(&Msg::FileCancel { id: fid.clone() });
                    return Err("cancelled".into());
                }
                f.read_exact(&mut buf[..len]).map_err(|e| e.to_string())?;
                if !s.send_with(&o.data_msg(off, len), &buf[..len]) { return Err("connection lost".into()); }
                o.on_sent(&buf[..len]).map_err(|e| e.to_string())?;
                hub::progress(tid, len as u64);
                match OUT.lock().unwrap().iter_mut().find(|j| j.fid == fid) {
                    Some(j) => j.counted = off + len as u64,
                    None => gone = true, // cancelled on the phone, or another file of the batch failed
                }
            }
            if !s.send(&o.done_msg()) { return Err("connection lost".into()); }
            Ok(())
        })();
        match r {
            Ok(()) => {} // wait for file_ok / file_reject
            Err(e) if e == "cancelled" => out_finished(&fid, Some(Status::Cancelled)),
            Err(e) if e == "connection lost" => {} // stays queued; resumes on reconnect
            Err(e) => out_finished(&fid, Some(Status::Failed(e))),
        }
    });
}

/// These bytes are sent again.
fn uncount(tid: TId, n: u64) { hub::update(tid, |t| t.bytes = t.bytes.saturating_sub(n)); }

fn out_rejected(s: &Arc<Session>, fid: &str, reason: Option<String>) {
    let reason = reason.unwrap_or_else(|| "The phone declined".into());
    // a checksum mismatch means the phone's partial copy was stale: send once more from scratch
    let retry = {
        let mut out = OUT.lock().unwrap();
        match out.iter_mut().find(|j| j.fid == fid) {
            Some(j) if reason.contains("checksum") && !j.retried_hash => { j.retried_hash = true; j.sending = false; Some((offer_msg(j), j.tid, std::mem::take(&mut j.counted))) }
            _ => None,
        }
    };
    match retry {
        Some((m, tid, counted)) => { uncount(tid, counted); s.send(&m); }
        None => out_finished(fid, Some(if reason.to_lowercase().contains("declin") { Status::Declined } else { Status::Failed(reason) })),
    }
}

/// A file finished (None = success). The batch's card finishes with its last file.
fn out_finished(fid: &str, err: Option<Status>) {
    let mut out = OUT.lock().unwrap();
    let Some(i) = out.iter().position(|j| j.fid == fid) else { return };
    let tid = out[i].tid;
    match err {
        Some(st) => {
            out.retain(|j| j.tid != tid); // fail/cancel the whole batch
            drop(out);
            hub::finish(tid, st);
        }
        None => {
            out.remove(i);
            let rest = out.iter().any(|j| j.tid == tid);
            drop(out);
            if !rest { hub::finish(tid, Status::Done); }
        }
    }
}

/// Cancel a Cosmos Link transfer from the UI.
pub fn cancel(tid: TId) {
    let ids: Vec<String> = OUT.lock().unwrap().iter().filter(|j| j.tid == tid).map(|j| j.fid.clone()).collect();
    if let Some(s) = session() { for id in &ids { s.send(&Msg::FileCancel { id: id.clone() }); } }
    OUT.lock().unwrap().retain(|j| j.tid != tid);
    if let Some(s) = session() {
        let mut g = s.incoming.lock().unwrap();
        let ids: Vec<String> = g.iter().filter(|(_, f)| f.tid == tid).map(|(k, _)| k.clone()).collect();
        for id in ids { g.remove(&id); s.send(&Msg::FileCancel { id }); }
    }
    hub::finish(tid, Status::Cancelled);
}

// ---------------------------------------------------------------- small commands for the UI / pipe

pub fn send(m: Msg) -> bool { session().is_some_and(|s| s.send(&m)) }
/// Ring the phone; shown as a live activity (Now Bar) with "Stop" for 30 s.
pub fn find_phone() -> bool {
    let ok = send(Msg::FindPhone { stop: false });
    if ok { hub::with(|s| s.phone.ringing_until = Some(Instant::now() + Duration::from_secs(30))); crate::live::poke(); }
    ok
}

pub fn stop_find_phone() {
    send(Msg::FindPhone { stop: true });
    hub::with(|s| s.phone.ringing_until = None);
    crate::live::poke();
}
pub fn media(cmd: MediaCmd) -> bool { send(Msg::MediaCmd { cmd }) }
pub fn send_url(href: &str) -> bool { send(Msg::Url { href: href.into() }) }

pub fn notif_action(key: &str, action: &str, reply: Option<String>) {
    send(Msg::NotifAction { key: key.into(), action: action.into(), reply_text: reply });
}

pub fn notif_dismiss(key: &str) {
    send(Msg::NotifDismiss { key: key.into() });
    hub::with(|st| { st.phone.notifs.retain(|x| x.key != key); st.toasts.retain(|t| !matches!(&t.toast, hub::Toast::Notif(k) if k == key)); });
    crate::ipc::broadcast(&Msg::NotifDismiss { key: key.into() }, None);
}

/// The laptop clipboard changed (WM_CLIPBOARDUPDATE).
pub fn on_clipboard_change() {
    if !hub::lock().settings.clipboard_sync { return; }
    let Some(s) = session() else { return };
    let _ = std::thread::Builder::new().name("clip".into()).spawn(move || {
        crate::power::background_thread();
        match clipboard::read_changed() {
            Some(clipboard::Clip::Text(t)) => { s.send(&Msg::Clip { text: t }); }
            Some(clipboard::Clip::Png(p)) => { s.send_with(&Msg::ClipImg { mime: "image/png".into(), len: p.len() as u64 }, &p); }
            None => {}
        }
    });
}
