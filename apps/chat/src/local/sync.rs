//! Shares the chats, projects and notes of the local AI between the user's own PCs, directly over the home network and
//! without any server. Off until the user connects two PCs with a code; until then nothing listens and nothing is sent.
//!
//! - The PCs of one user hold a common random key. A new PC gets it once, through a connection that is protected with
//!   the code (100 random bits, valid for ten minutes and for one PC).
//! - They find each other with a small broadcast that only shows whoever knows the key that it is one of them.
//! - Two PCs that meet tell each other which versions they have, and send what the other one lacks (`store.rs`).
//!
//! This runs in the writing helper. The main window asks with a small file and `WM_SYNC`, and reads the state from
//! another one.
use std::collections::{HashMap, HashSet};
use std::io::{Error, ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};

use super::store::{self, Counts, KINDS, Rec, Store, covers};
use super::wire::{Key, What, Wire};

#[allow(dead_code)] // only the helper listens
pub const PORT: u16 = 47836;
/// How often the PCs look for each other when nothing happens.
const ROUND: Duration = Duration::from_secs(60);
const SHOWN_FOR: Duration = Duration::from_secs(600);
const LOOKS_FOR: Duration = Duration::from_secs(120);
/// Without 0, O, 1 and I.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Device { pub id: String, pub name: String, pub addr: String, pub last: u64 }

/// Stored encrypted for this Windows user, because the key opens all chats.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Config { pub on: bool, pub group: String, pub devices: Vec<Device> }

fn seal(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect { CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) } else { CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }.ok()?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as _)));
        Some(v)
    }
}

impl Config {
    fn file(dir: &Path) -> PathBuf { dir.join("sync.dat") }
    pub fn load(dir: &Path) -> Config { std::fs::read(Config::file(dir)).ok().and_then(|b| seal(&b, false)).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn save(&self, dir: &Path) -> Result<()> { store::write(&Config::file(dir), &seal(&serde_json::to_vec(self)?, true).ok_or(ErrorKind::PermissionDenied)?) }
    fn key(&self) -> Option<Key> { unhex(&self.group) }
}

fn unhex(s: &str) -> Option<Key> {
    if s.len() != 64 || !s.is_ascii() { return None; }
    let mut k = [0; 32];
    for (i, b) in k.iter_mut().enumerate() { *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?; }
    Some(k)
}
fn new_code() -> String { store::random::<20>().iter().enumerate().map(|(i, b)| format!("{}{}", if i > 0 && i % 4 == 0 { "-" } else { "" }, LETTERS[(b & 31) as usize] as char)).collect() }
/// The code as it was typed, or None.
fn tidy(code: &str) -> Option<String> {
    let c: String = code.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
    (c.len() == 20 && c.bytes().all(|b| LETTERS.contains(&b))).then_some(c)
}
fn code_key(code: &str) -> Option<Key> { Some(Sha256::digest(format!("cosmos ai: connect two PCs: {}", tidy(code)?)).into()) }

// ---------- between the main window and the helper ----------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Ask { On(bool), ShowCode, Join { code: String, address: String }, Cancel, Leave }

/// Leaves a wish for the helper. It is told with `WM_SYNC` afterwards.
#[allow(dead_code)] // only the main window asks
pub fn ask(dir: &Path, a: &Ask) { let _ = store::write(&dir.join("sync-ask.json"), &serde_json::to_vec(a).unwrap_or_default()); }

/// For the page: what is connected, and how a connection is going.
#[allow(dead_code)]
pub fn view(dir: &Path) -> Value {
    let c = Config::load(dir);
    let mut v: Value = std::fs::read(dir.join("sync-status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| json!({}));
    v["on"] = c.on.into();
    v["connected"] = c.key().is_some().into();
    v["devices"] = json!(c.devices.iter().map(|d| json!({ "name": d.name, "last": d.last })).collect::<Vec<_>>());
    v["me"] = name().into();
    v
}

pub fn name() -> String { std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into()) }

// ---------- the beacon ----------

const BEACON: usize = 4 + 1 + 8 + 2 + 16 + 16;
fn beacon(key: &Key, reply: bool, run: &[u8; 8], port: u16) -> Vec<u8> {
    let mut b = b"CAI1".to_vec();
    b.push(reply as u8);
    b.extend_from_slice(run);
    b.extend_from_slice(&port.to_be_bytes());
    b.extend_from_slice(&store::random::<16>());
    let t = tag(key, &b);
    b.extend_from_slice(&t);
    b
}
fn tag(key: &Key, b: &[u8]) -> [u8; 16] { let mut h = Sha256::new(); h.update(key); h.update(b"beacon"); h.update(b); h.finalize()[..16].try_into().unwrap_or_default() }
/// (is a reply, port), if it is from another PC that knows the key.
fn read_beacon(key: &Key, b: &[u8], run: &[u8; 8]) -> Option<(bool, u16)> {
    if b.len() != BEACON || !b.starts_with(b"CAI1") || b[5..13] == run[..] { return None; }
    let (head, t) = b.split_at(BEACON - 16);
    (tag(key, head) == t).then(|| (b[4] == 1, u16::from_be_bytes([b[13], b[14]])))
}

// ---------- the service ----------

struct Pairing { key: Key, shows: bool, code: String, until: Instant, clock: u64 }
impl Pairing { fn new(key: Key, shows: bool, code: String, t: Duration) -> Pairing { Pairing { key, shows, code, until: Instant::now() + t, clock: store::now() + t.as_millis() as u64 } } }

struct Inner {
    dir: PathBuf,
    port: u16,
    /// Where beacons go; None: to everybody in the network.
    to: Option<Vec<SocketAddr>>,
    run: [u8; 8],
    state: Mutex<State>,
    news: Box<dyn Fn() + Send + Sync>,
    busy: AtomicUsize,
    listening: AtomicBool,
    wake: Mutex<Option<Sender<bool>>>,
}
#[derive(Default)]
struct State { config: Config, pairing: Option<Pairing>, tcp: u16, error: String, tried: HashMap<(IpAddr, bool), Instant>, told: String }

pub struct Service(Arc<Inner>);

impl Service {
    /// `news`: something came from another PC, or the state changed. Called on other threads.
    pub fn start(dir: PathBuf, port: u16, to: Option<Vec<SocketAddr>>, news: impl Fn() + Send + Sync + 'static) -> Service {
        let _ = std::fs::create_dir_all(&dir);
        let config = Config::load(&dir);
        let (tx, rx) = channel::<bool>();
        let s = Arc::new(Inner { dir, port, to, run: store::random(), state: Mutex::new(State { config, ..Default::default() }), news: Box::new(news), busy: AtomicUsize::new(0), listening: AtomicBool::new(false), wake: Mutex::new(Some(tx)) });
        s.tell();
        let i = s.clone();
        std::thread::spawn(move || {
            let mut round = 0u32;
            loop {
                i.obey();
                let (on, pairing, first) = { let mut s = i.state(); i.expire(&mut s); (s.config.on && s.config.key().is_some(), s.pairing.is_some(), s.config.devices.is_empty()) };
                if on || pairing { i.listen(); i.look(round.is_multiple_of(5)); } else { i.deafen(); }
                // nothing to do until the user asks: no timer then
                let r = if pairing || on && first && round < 10 { rx.recv_timeout(Duration::from_secs(3)) } else if on { rx.recv_timeout(ROUND) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                match r {
                    Ok(false) => { i.deafen(); return; }
                    // several changes in a row are one
                    Ok(true) => { std::thread::sleep(Duration::from_millis(if pairing { 50 } else { 500 })); while let Ok(m) = rx.try_recv() { if !m { i.deafen(); return; } } round = 0; }
                    Err(RecvTimeoutError::Timeout) => round = round.wrapping_add(1),
                    Err(RecvTimeoutError::Disconnected) => { i.deafen(); return; }
                }
            }
        });
        Service(s)
    }
    /// The store or the wishes of the main window have changed.
    pub fn poke(&self) { self.0.poke(true); }
}
impl Drop for Service { fn drop(&mut self) { self.0.poke(false); } }

/// This PC's own addresses, each with the address that reaches everybody in its network. From the network adapters: the
/// name of the PC doesn't always lead to all of them.
fn networks() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    use windows::Win32::NetworkManagement::IpHelper::{GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
    let mut v = Vec::new();
    // 8 bytes each, so that the list is aligned; it says how much it needs if this is too little
    let mut buf = vec![0u64; 2048];
    for _ in 0..3 {
        let mut len = (buf.len() * 8) as u32;
        let first = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        match unsafe { GetAdaptersAddresses(AF_INET.0 as u32, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER, None, Some(first), &mut len) } {
            0 => {
                let mut a = first as *const IP_ADAPTER_ADDRESSES_LH;
                while let Some(x) = unsafe { a.as_ref() } {
                    let mut u = if x.OperStatus == IfOperStatusUp { x.FirstUnicastAddress } else { std::ptr::null_mut() };
                    while let Some(y) = unsafe { u.as_ref() } {
                        if let Some(s) = unsafe { (y.Address.lpSockaddr as *const SOCKADDR_IN).as_ref() } && s.sin_family == AF_INET {
                            let ip = u32::from_be(unsafe { s.sin_addr.S_un.S_addr });
                            let hosts = u32::MAX.checked_shr(y.OnLinkPrefixLength as u32).unwrap_or(0);
                            if !Ipv4Addr::from(ip).is_loopback() && near(Ipv4Addr::from(ip).into()) { v.push((ip.into(), (ip | hosts).into())); }
                        }
                        u = y.Next;
                    }
                    a = x.Next;
                }
                break;
            }
            111 => buf = vec![0; len as usize / 8 + 512], // ERROR_BUFFER_OVERFLOW
            _ => break,
        }
    }
    v.sort();
    v.dedup();
    v
}
/// Only PCs in the same private network are talked to.
fn near(ip: IpAddr) -> bool { match ip { IpAddr::V4(i) => i.is_private() || i.is_link_local() || i.is_loopback(), _ => false } }

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    fn poke(&self, on: bool) { if let Some(t) = &*self.wake.lock().unwrap_or_else(|e| e.into_inner()) { let _ = t.send(on); } }

    /// Writes the state for the main window.
    fn tell(&self) {
        let v = {
            let s = self.state();
            json!({ "error": s.error, "code": s.pairing.as_ref().filter(|p| p.shows).map(|p| p.code.clone()), "until": s.pairing.as_ref().map(|p| p.clock), "joining": s.pairing.as_ref().is_some_and(|p| !p.shows),
                "addresses": if s.pairing.is_some() { networks().iter().map(|a| a.0.to_string()).collect() } else { vec![] } })
        };
        let v = v.to_string();
        if std::mem::replace(&mut self.state().told, v.clone()) != v { let _ = store::write(&self.dir.join("sync-status.json"), v.as_bytes()); }
        (self.news)();
    }

    fn expire(&self, s: &mut State) {
        if s.pairing.as_ref().is_some_and(|p| p.until <= Instant::now()) {
            let shows = s.pairing.take().is_some_and(|p| p.shows);
            s.error = if shows { "The code has expired. Show a new one." } else { "No PC with this code was found. Both PCs need to be on and in the same network, and Windows has to allow Cosmos AI in it on at least one of them. If it still doesn’t work, type the address that the other PC shows below its code." }.into();
            // `tell` takes the lock itself
            self.poke(true);
        }
    }

    /// Carries out what the main window asked for.
    fn obey(self: &Arc<Self>) {
        let file = self.dir.join("sync-ask.json");
        let a = std::fs::read(&file).ok();
        let Some(a) = a else { if !self.state().error.is_empty() { self.tell(); } return };
        let _ = std::fs::remove_file(&file);
        let Ok(a) = serde_json::from_slice::<Ask>(&a) else { return };
        let mut direct = None;
        {
            let mut s = self.state();
            s.error.clear();
            match a {
                Ask::On(on) => { s.config.on = on; if !on { s.pairing = None; } }
                Ask::ShowCode => {
                    if s.config.key().is_none() { s.config.group = store::hex(&store::random::<32>()); }
                    let code = new_code();
                    s.config.on = true;
                    s.pairing = code_key(&code).map(|key| Pairing::new(key, true, code, SHOWN_FOR));
                }
                Ask::Join { code, address } => match code_key(&code) {
                    Some(key) => {
                        s.pairing = Some(Pairing::new(key, false, String::new(), LOOKS_FOR));
                        let a = address.trim();
                        if !a.is_empty() { match a.parse::<Ipv4Addr>() { Ok(i) if near(i.into()) => direct = Some(SocketAddr::new(i.into(), self.port)), _ => s.error = "This address doesn’t look right. It is four numbers with dots, as the other PC shows it.".into() } }
                    }
                    None => s.error = "This code isn’t complete. It has 20 letters and digits.".into(),
                },
                Ask::Cancel => s.pairing = None,
                Ask::Leave => { s.pairing = None; s.config = Config::default(); }
            }
            if s.config.save(&self.dir).is_err() { s.error = "Windows couldn’t save the key.".into(); }
        }
        self.tell();
        if let Some(a) = direct { let i = self.clone(); std::thread::spawn(move || i.call(a, What::Pair)); }
    }

    // ---------- finding each other ----------

    fn listen(self: &Arc<Self>) {
        if self.listening.swap(true, Ordering::SeqCst) { return; }
        let all = |p| SocketAddr::from(([0, 0, 0, 0], p));
        let tcp = TcpListener::bind(all(self.port)).or_else(|_| TcpListener::bind(all(0)));
        let (Ok(tcp), Ok(udp)) = (tcp, UdpSocket::bind(all(self.port))) else {
            self.listening.store(false, Ordering::SeqCst);
            self.state().error = "Another program uses the connection that Cosmos AI needs.".into();
            return self.tell();
        };
        self.state().tcp = tcp.local_addr().map_or(self.port, |a| a.port());
        let i = self.clone();
        std::thread::spawn(move || for c in tcp.incoming() {
            if !i.listening.load(Ordering::SeqCst) { return; }
            let Ok(c) = c else { std::thread::sleep(Duration::from_millis(200)); continue };
            if !c.peer_addr().is_ok_and(|a| near(a.ip())) || i.busy.load(Ordering::SeqCst) >= 6 { continue; }
            i.busy.fetch_add(1, Ordering::SeqCst);
            let i = i.clone();
            std::thread::spawn(move || { let _ = i.answer(c); i.busy.fetch_sub(1, Ordering::SeqCst); });
        });
        let i = self.clone();
        std::thread::spawn(move || {
            let mut b = [0; 128];
            loop {
                let r = udp.recv_from(&mut b);
                if !i.listening.load(Ordering::SeqCst) { return; }
                // Windows reports here that an earlier answer didn't reach anybody
                let Ok((n, from)) = r else { std::thread::sleep(Duration::from_millis(50)); continue };
                i.heard(&udp, &b[..n], from);
            }
        });
    }

    fn deafen(&self) {
        if !self.listening.swap(false, Ordering::SeqCst) { return; }
        // wakes both threads, so that they see it and end
        let me = |p| SocketAddr::from(([127, 0, 0, 1], p));
        let tcp = self.state().tcp;
        let _ = TcpStream::connect_timeout(&me(tcp), Duration::from_millis(300));
        if let Ok(u) = UdpSocket::bind(me(0)) { let _ = u.send_to(b"x", me(self.port)); }
    }

    /// The keys that count now, with what they are for.
    fn keys(&self) -> Vec<(What, Key)> {
        let s = self.state();
        let mut v = Vec::new();
        if let Some(p) = s.pairing.as_ref().filter(|p| p.until > Instant::now()) { v.push((What::Pair, p.key)); }
        if s.config.on && let Some(k) = s.config.key() { v.push((What::Sync, k)); }
        v
    }

    /// Tells the network that this PC is here. Answers come back to the same socket, which the firewall lets through
    /// even where it lets nobody in.
    fn look(self: &Arc<Self>, direct: bool) {
        let tcp = self.state().tcp;
        let keys = self.keys();
        let all = if self.to.is_none() { networks() } else { vec![] };
        let socks: Vec<UdpSocket> = match &self.to {
            Some(_) => UdpSocket::bind("127.0.0.1:0").into_iter().collect(),
            None => all.iter().filter_map(|a| UdpSocket::bind((a.0, 0)).ok()).collect(),
        };
        for u in &socks {
            let _ = u.set_broadcast(true);
            for (_, k) in &keys {
                let b = beacon(k, false, &self.run, tcp);
                match &self.to { Some(l) => for a in l { let _ = u.send_to(&b, a); }, None => {
                    // both kinds: some networks and adapters pass on only one of them
                    let own = u.local_addr().map(|a| a.ip()).ok();
                    let net = all.iter().find(|n| Some(IpAddr::V4(n.0)) == own).map(|n| n.1);
                    for a in net.into_iter().chain([Ipv4Addr::BROADCAST]) { let _ = u.send_to(&b, (a, self.port)); }
                } }
            }
        }
        for u in socks {
            let i = self.clone();
            std::thread::spawn(move || {
                let _ = u.set_read_timeout(Some(Duration::from_millis(1500)));
                let mut b = [0; 128];
                for _ in 0..20 { match u.recv_from(&mut b) { Ok((n, from)) => i.heard(&u, &b[..n], from), Err(e) if e.kind() == ErrorKind::ConnectionReset => {} Err(_) => return } }
            });
        }
        // where the others were last, for networks that swallow broadcasts
        if direct && self.to.is_none() && keys.iter().any(|k| k.0 == What::Sync) {
            let known: HashSet<SocketAddr> = self.state().config.devices.iter().filter_map(|d| d.addr.parse().ok()).collect();
            for a in known { let i = self.clone(); std::thread::spawn(move || i.call(a, What::Sync)); }
        }
    }

    fn heard(self: &Arc<Self>, u: &UdpSocket, b: &[u8], from: SocketAddr) {
        if !near(from.ip()) { return; }
        for (what, key) in self.keys() {
            let Some((reply, port)) = read_beacon(&key, b, &self.run) else { continue };
            if !reply { let _ = u.send_to(&beacon(&key, true, &self.run, self.state().tcp), from); }
            let i = self.clone();
            std::thread::spawn(move || i.call(SocketAddr::new(from.ip(), port), what));
            return;
        }
    }

    // ---------- talking ----------

    fn call(&self, a: SocketAddr, what: What) {
        {
            // both announce themselves, so the same PC comes up several times
            let mut s = self.state();
            let who = (a.ip(), what == What::Pair); // right after connecting the first exchange follows
            if s.tried.get(&who).is_some_and(|t| t.elapsed() < Duration::from_millis(400)) && self.to.is_none() { return; }
            s.tried.insert(who, Instant::now());
        }
        let Some((_, key)) = self.keys().into_iter().find(|k| k.0 == what) else { return };
        let Ok(tcp) = TcpStream::connect_timeout(&a, Duration::from_millis(2500)) else { return };
        let Ok(w) = Wire::call(tcp, what, &key) else { return };
        let _ = match what { What::Pair => self.pair(w, true, key), What::Sync => self.share(w, true, a.port()) };
    }

    fn answer(&self, tcp: TcpStream) -> Result<()> {
        let keys = self.keys();
        let (w, what) = Wire::answer(tcp, |what| keys.iter().find(|k| k.0 == what).map(|k| k.1))?;
        match what { What::Pair => self.pair(w, false, keys.iter().find(|k| k.0 == what).map(|k| k.1).unwrap_or_default()), What::Sync => self.share(w, false, 0) }
    }

    /// The PC that shows the code gives the common key to the one where it was typed.
    fn pair(&self, mut w: Wire, called: bool, key: Key) -> Result<()> {
        // still the same code, and nobody was faster
        let shows = self.state().pairing.as_ref().filter(|p| p.key == key).map(|p| p.shows).ok_or(ErrorKind::NotFound)?;
        let hello = json!({ "shows": shows });
        let theirs = if called { w.send(&hello)?; w.receive()? } else { let t = w.receive()?; w.send(&hello)?; t };
        if theirs["shows"] == shows { return Err(ErrorKind::InvalidInput.into()); }
        if shows {
            // used up with the first PC that knows it
            let group = { let mut s = self.state(); if s.pairing.as_ref().is_none_or(|p| p.key != key) { return Err(ErrorKind::NotFound.into()); } s.pairing = None; s.config.group.clone() };
            w.send(&json!({ "group": group }))?;
            let _ = w.receive();
        } else {
            let v = w.receive()?;
            let group = v["group"].as_str().filter(|g| unhex(g).is_some()).ok_or(ErrorKind::InvalidData)?;
            {
                let mut s = self.state();
                (s.pairing, s.error) = (None, String::new());
                s.config = Config { on: true, group: group.into(), devices: vec![] };
                s.config.save(&self.dir)?;
            }
            w.send(&json!({ "ok": true }))?;
        }
        self.tell();
        self.poke(true);
        Ok(())
    }

    /// Brings two stores to the same state.
    fn share(&self, mut w: Wire, called: bool, port: u16) -> Result<()> {
        let mut store = Store::at(self.dir.clone());
        let mut have = serde_json::Map::new();
        for k in KINDS { for h in store.list(k) { have.insert(format!("{k}/{}", h.id), json!(h.counts)); } }
        let mine = json!({ "id": store.me(), "name": name(), "port": self.state().tcp, "have": have });
        let hello = if called { w.send(&mine)?; w.receive()? } else { let h = w.receive()?; w.send(&mine)?; h };
        let id = hello["id"].as_str().filter(|i| i.len() == 32 && *i != store.me()).ok_or(ErrorKind::InvalidData)?.to_string();
        let mut theirs: HashMap<String, Counts> = serde_json::from_value(hello["have"].clone())?;
        // one after the other, so that both never wait for each other with full lines
        let mut new = 0;
        if called { send(&mut store, &mut w, &theirs)?; new += take(&store, &mut w, &mut theirs)?; w.send(&json!({ "bye": true }))?; }
        else { new += take(&store, &mut w, &mut theirs)?; send(&mut store, &mut w, &theirs)?; let _ = w.receive(); }
        let port = if port > 0 { port } else { hello["port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(self.port) };
        let d = Device { id, name: hello["name"].as_str().unwrap_or("PC").chars().take(60).collect(), addr: w.peer().map(|a| SocketAddr::new(a.ip(), port).to_string()).unwrap_or_default(), last: store::now() };
        let changed = {
            let mut s = self.state();
            if s.config.key().is_none() { return Ok(()); } // left meanwhile
            let old = s.config.devices.iter().position(|o| o.id == d.id);
            // the time alone isn't worth a write every minute
            let changed = old.is_none_or(|i| { let o = &s.config.devices[i]; (&o.name, &o.addr) != (&d.name, &d.addr) || d.last.saturating_sub(o.last) > 300_000 });
            match old { Some(i) => s.config.devices[i] = d, None => s.config.devices.push(d) }
            if changed { let _ = s.config.save(&self.dir); }
            changed
        };
        if changed { self.tell(); } else if new > 0 { (self.news)(); }
        Ok(())
    }
}

fn send(store: &mut Store, w: &mut Wire, theirs: &HashMap<String, Counts>) -> Result<()> {
    for k in KINDS {
        for h in store.list(k) {
            if theirs.get(&format!("{k}/{}", h.id)).is_some_and(|t| covers(t, &h.counts)) { continue; }
            if let Some(r) = store.get(k, &h.id) { w.send(&json!({ "rec": r }))?; }
        }
    }
    w.send(&json!({ "end": true }))
}

fn take(store: &Store, w: &mut Wire, theirs: &mut HashMap<String, Counts>) -> Result<usize> {
    let mut new = 0;
    loop {
        let mut v = w.receive()?;
        if v["end"] == true { return Ok(new); }
        let r: Rec = serde_json::from_value(v["rec"].take())?;
        let (name, counts) = (format!("{}/{}", r.kind, r.id), r.counts.clone());
        match store.accept(r) {
            Ok(n) => { new += n as usize; theirs.insert(name, counts); }
            Err(e) if e.kind() == ErrorKind::InvalidData => {}
            Err(e) => return Err(Error::other(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{chat, state, temp};
    use super::*;

    fn wait(what: &str, f: impl Fn() -> bool) { let t = Instant::now(); while !f() { assert!(t.elapsed() < Duration::from_secs(15), "{what}"); std::thread::sleep(Duration::from_millis(30)); } }

    #[test]
    fn codes() {
        let c = new_code();
        assert_eq!(c.len(), 24);
        assert_eq!(code_key(&c), code_key(&format!(" {} ", c.to_lowercase().replace('-', " "))));
        assert!(code_key("ABCD").is_none() && code_key(&c.replace(&c[..1], "0")).is_none());
        let (k, me, other) = (code_key(&c).unwrap(), [1; 8], [2; 8]);
        let b = beacon(&k, false, &other, 5);
        assert_eq!(read_beacon(&k, &b, &me), Some((false, 5)));
        assert_eq!(read_beacon(&k, &b, &other), None);
        assert_eq!(read_beacon(&[0; 32], &b, &me), None);
        let mut x = b.clone();
        x[14] ^= 1;
        assert_eq!(read_beacon(&k, &x, &me), None);
    }

    #[test]
    fn two_pcs_connect_and_share() {
        let (mut a, mut b) = (temp("sync1"), temp("sync2"));
        let at = |p: u16| Some(vec![SocketAddr::from(([127, 0, 0, 1], p))]);
        a.put(&mut chat("from a", &["x"])).unwrap();
        b.put(&mut chat("from b", &["y"])).unwrap();
        let (da, db) = (a.dir().to_path_buf(), b.dir().to_path_buf());
        let (sa, sb) = (Service::start(da.clone(), 47911, at(47912), || ()), Service::start(db.clone(), 47912, at(47911), || ()));
        // nothing listens before the user asks for it
        std::thread::sleep(Duration::from_millis(300));
        assert!(TcpStream::connect_timeout(&at(47911).unwrap()[0], Duration::from_millis(300)).is_err());
        ask(&da, &Ask::ShowCode);
        sa.poke();
        wait("code", || view(&da)["code"].is_string());
        let code = view(&da)["code"].as_str().unwrap().to_string();
        // a wrong one leads nowhere
        ask(&db, &Ask::Join { code: new_code(), address: "127.0.0.1".into() });
        sb.poke();
        wait("looking", || view(&db)["joining"] == true);
        std::thread::sleep(Duration::from_millis(1500));
        assert!(view(&db)["connected"] == false && view(&da)["code"] == code.as_str() && b.living("chat").len() == 1);
        ask(&db, &Ask::Join { code, address: String::new() });
        sb.poke();
        wait("connected", || view(&db)["connected"] == true && view(&da)["code"].is_null());
        wait("shared", || Store::at(da.clone()).living("chat").len() == 2 && Store::at(db.clone()).living("chat").len() == 2);
        wait("devices", || view(&da)["devices"].as_array().unwrap().len() == 1 && view(&db)["devices"].as_array().unwrap().len() == 1);
        assert_eq!(state(&mut a), state(&mut b));
        // a change arrives by itself, a big one too
        let mut c = chat("big", &["z".repeat(3_000_000).as_str()]);
        a.put(&mut c).unwrap();
        sa.poke();
        wait("big", || Store::at(db.clone()).alive("chat", &c.id).is_some());
        // left: nothing goes over any more
        ask(&db, &Ask::Leave);
        sb.poke();
        wait("left", || view(&db)["connected"] == false);
        a.put(&mut chat("later", &["1"])).unwrap();
        sa.poke();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(b.living("chat").len(), 3);
        drop((sa, sb));
        std::thread::sleep(Duration::from_millis(500));
        for d in [da, db] { let _ = std::fs::remove_dir_all(d); }
    }
}
