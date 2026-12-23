//! Listeners: TLS control channel (TCP 47830) and discovery (UDP 47831), plus identity, the
//! paired-tablet trust store and pairing by 6-digit code / QR.
//! One blocking thread per listener and per connection; nothing polls.

use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use galaxy_display_proto::chan::Chan;
use galaxy_display_proto::disc::{self, Here};
use galaxy_display_proto::pair::{self, PairInfo, TrustStore, TrustedPeer};
use galaxy_display_proto::tls::{self, Identity};
use galaxy_display_proto::{Link, Msg, DISCOVERY_PORT, PROTO_VERSION, TCP_PORT};

use crate::settings::{data_dir, read_state, write_atomic};
use crate::state::{self, Tablet};

use super::{netinfo, session};

/// The pairing code on the screen.
struct Code { code: String, until: Instant, wrong: u32 }
static PAIRING: Mutex<Option<Code>> = Mutex::new(None);
const PAIRING_TIME: Duration = Duration::from_secs(300);
/// Wrong codes until pairing closes: six digits must not be guessable by trying.
const MAX_WRONG: u32 = 5;
static TRUST: Mutex<Option<TrustStore>> = Mutex::new(None);

fn identity() -> &'static Identity {
    static ID: OnceLock<Identity> = OnceLock::new();
    ID.get_or_init(|| {
        let p = data_dir().join("identity.bin");
        let old = read_state(&p, Identity::from_bytes);
        if let Ok(Some(id)) = old { return id; }
        let name = state::lock().settings.device_name.clone();
        let id = Identity::generate(&name).expect("certificate generation");
        match old {
            Ok(_) => if let Err(e) = write_atomic(&p, &id.to_bytes()) { state::log(&format!("identity.bin: {e}")); },
            Err(e) => state::log(&format!("identity.bin can't be read, using a temporary identity: {e}")),
        }
        id
    })
}

fn trust() -> std::sync::MutexGuard<'static, Option<TrustStore>> {
    let mut g = TRUST.lock().unwrap();
    if g.is_none() {
        *g = Some(read_state(&data_dir().join("trusted.json"), |b| serde_json::from_slice(b).ok()).ok().flatten().unwrap_or_default());
    }
    g
}

fn save_trust(t: &TrustStore) {
    if let Err(e) = write_atomic(&data_dir().join("trusted.json"), &serde_json::to_vec_pretty(t).unwrap_or_default()) { state::log(&format!("trusted.json: {e}")); }
}

pub fn trusted() -> Vec<TrustedPeer> { trust().as_ref().map(|t| t.peers.clone()).unwrap_or_default() }

/// Forget a tablet; tells it too if it's connected.
pub fn unpair(id: &str) {
    if let Some(s) = session::current().filter(|s| s.tablet.id == id) { let _ = s.send(&Msg::Unpair); session::end(&s); }
    let mut g = trust();
    if let Some(t) = g.as_mut() { if t.revoke(id) { save_trust(t); } }
    drop(g);
    state::wake();
}

/// Show a pairing code for 5 minutes. Returns what the QR code shows.
pub fn start_pairing() -> PairInfo {
    let code = pair::gen_code();
    *PAIRING.lock().unwrap() = Some(Code { code: code.clone(), until: Instant::now() + PAIRING_TIME, wrong: 0 });
    // take an expired code off the screen (unless pairing ended or a new code came meanwhile)
    let shown = code.clone();
    let _ = std::thread::Builder::new().name("pairing".into()).spawn(move || {
        std::thread::sleep(PAIRING_TIME);
        if PAIRING.lock().unwrap().as_ref().is_some_and(|c| c.code == shown && Instant::now() >= c.until) { stop_pairing(); }
    });
    let (ips, port, id) = { let s = state::lock(); (s.ips.clone(), s.port, s.settings.device_id.clone()) };
    let info = PairInfo { host: format!("{}:{port}", best_ip(&ips)), id, code, fp: identity().fingerprint() };
    state::with(|s| s.pairing = Some(info.clone()));
    info
}

pub fn stop_pairing() {
    *PAIRING.lock().unwrap() = None;
    state::with(|s| s.pairing = None);
}

/// The code while it is valid.
fn pairing_code() -> Option<String> {
    PAIRING.lock().unwrap().as_ref().filter(|c| Instant::now() < c.until).map(|c| c.code.clone())
}

/// A wrong code was tried; after a few, pairing closes and has to be started again.
fn wrong_code() {
    let close = PAIRING.lock().unwrap().as_mut().is_some_and(|c| { c.wrong += 1; c.wrong >= MAX_WRONG });
    if close {
        stop_pairing();
        state::banner("Too many wrong pairing codes. Click \"Pair a tablet\" to try again.", true);
    }
}

/// Prefer private LAN addresses for the QR code (the tablet also finds us by discovery).
fn best_ip(ips: &[Ipv4Addr]) -> Ipv4Addr {
    ips.iter().copied().find(|ip| ip.is_private()).or(ips.first().copied()).unwrap_or(Ipv4Addr::LOCALHOST)
}

/// Bind the listeners and start their threads.
pub fn start() -> Result<(), String> {
    let l = TcpListener::bind(("0.0.0.0", TCP_PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
        .map_err(|e| format!("Couldn't open a network port: {e}"))?;
    let port = l.local_addr().map(|a| a.port()).unwrap_or(TCP_PORT);
    state::with(|s| s.port = port);
    let cfg = tls::server_config(identity())?;
    std::thread::Builder::new().name("listen".into()).spawn(move || {
        for sock in l.incoming() {
            // a lasting error must not turn this into a busy loop
            let Ok(sock) = sock else { std::thread::sleep(Duration::from_millis(100)); continue };
            let cfg = cfg.clone();
            let _ = std::thread::Builder::new().name("tablet".into()).spawn(move || {
                match rustls::ServerConnection::new(cfg) {
                    Ok(c) => serve(rustls::Connection::Server(c), sock),
                    Err(e) => state::log(&format!("tls: {e}")),
                }
            });
        }
    }).map_err(|e| e.to_string())?;
    // discovery answers (the tablet broadcasts while it searches)
    match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(u) => {
            let _ = std::thread::Builder::new().name("discovery".into()).spawn(move || {
                crate::sys::power::background_thread();
                let mut buf = [0u8; 512];
                loop {
                    let Ok((n, from)) = u.recv_from(&mut buf) else { std::thread::sleep(Duration::from_millis(50)); continue };
                    if !disc::is_probe(&buf[..n]) { continue; }
                    let (id, name) = { let s = state::lock(); (s.settings.device_id.clone(), s.settings.device_name.clone()) };
                    let here = Here { id, name, port, fp: identity().fingerprint(), v: PROTO_VERSION };
                    let _ = u.send_to(&here.to_bytes(), from);
                }
            });
        }
        Err(e) => state::log(&format!("discovery port {DISCOVERY_PORT}: {e}")),
    }
    Ok(())
}

/// Tell the tablet why and close. Closing at once could reset the connection before it has read
/// the reason, and it would only show a network error.
fn refuse(chan: &Chan, reason: &str) {
    let _ = chan.send(&Msg::PairFail { reason: reason.into() }, &[]);
    std::thread::sleep(Duration::from_millis(500));
    chan.close();
}

fn serve(conn: rustls::Connection, sock: TcpStream) {
    // the tablet pings every second; 10 s of silence = gone (screen off, out of range)
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let (chan, rsock) = match Chan::establish(conn, sock) {
        Ok(x) => x,
        Err(e) => { state::log(&format!("handshake: {e}")); return; }
    };
    let Some(fp) = chan.peer_fp() else { chan.close(); return };
    let chan = Arc::new(chan);
    let mut paired = trust().as_ref().and_then(|t| t.by_fp(&fp).cloned());
    if paired.is_none() && pairing_code().is_none() {
        refuse(&chan, "This PC doesn't know your tablet yet. Click \"Pair a tablet\" in Cosmos Display on the PC.");
        return;
    }
    let metered = state::lock().metered;
    let mut sess: Option<Arc<session::Session>> = None;
    let peer = chan.peer_addr();
    let r = chan.read_loop(rsock, |f| {
        if let Some(s) = &sess { session::on_msg(s, f.msg); return Ok(()); }
        match f.msg {
            Msg::PairReq { id, name, model, proof } if paired.is_none() => {
                let code = pairing_code().unwrap_or_default();
                let mine = identity().fingerprint();
                if code.is_empty() || !pair::ct_eq(&proof, &pair::proof(&code, &mine, &fp, "phone")) {
                    wrong_code();
                    refuse(&chan, "Wrong code");
                    return Err(std::io::Error::other("wrong pairing code"));
                }
                let peer_rec = TrustedPeer { id: id.clone(), name: name.clone(), model, fp: fp.clone(), paired_ms: state::now_ms() };
                { let mut g = trust(); let t = g.as_mut().unwrap(); t.trust(peer_rec.clone()); save_trust(t); }
                stop_pairing();
                let (my_id, my_name) = { let s = state::lock(); (s.settings.device_id.clone(), s.settings.device_name.clone()) };
                chan.send(&Msg::PairOk { id: my_id, name: my_name, proof: pair::proof(&code, &mine, &fp, "laptop") }, &[])?;
                state::log(&format!("paired with {name}"));
                paired = Some(peer_rec);
                Ok(())
            }
            Msg::Hello { name, model, w, h, link, udp, .. } if paired.is_some() => {
                let p = paired.clone().unwrap();
                // the tablet knows when it came over adb/USB; otherwise judge by our interface
                let link = if link == Link::Unknown || link == Link::Wifi { match netinfo::classify(peer.map(|a| a.ip()), metered) { Link::Unknown => link, l => l } } else { link };
                let t = Tablet { id: p.id, name: if name.is_empty() { p.name } else { name }, model, w, h, link, addr: peer, udp };
                sess = Some(session::begin(chan.clone(), t));
                Ok(())
            }
            Msg::Ping { ts } => chan.send(&Msg::Pong { ts, peer: galaxy_display_proto::now_us() }, &[]),
            _ => Ok(()),
        }
    });
    if let Err(e) = r { state::log(&format!("connection ended: {e}")); }
    match sess {
        Some(s) => session::end(&s),
        None => chan.close(),
    }
}
