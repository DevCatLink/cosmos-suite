//! The laptop side, hosted by Cosmos Share (which lives inside Cosmos Taskbar). One background
//! thread that:
//! 1. registers the laptop and the paired phone on the relay server over SSH ([`crate::admin`]),
//! 2. while online, keeps one long-poll open (≈ one request every 4 minutes, answered the moment
//!    something arrives), downloads + decrypts new items into Downloads\Galaxy Share and confirms
//!    them so the server deletes them,
//! 3. uploads what the user sends to the phone while the phone isn't reachable directly.
//!
//! On metered networks (phone hotspot) nothing is downloaded automatically (SUITE rule); the
//! status line offers "Download" instead. Idle cost: one sleeping thread and one idle TCP
//! connection.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use galaxy_link_proto::Msg;
use serde::{Deserialize, Serialize};

use crate::admin::{self, SshTarget};
use crate::api::{DeviceEntry, DevicesFile};
use crate::client::{Access, Client, Error};
use crate::crypto::Keypair;
use crate::sync::{Event, OutState, Peer, Relay, SyncOpts, ToFolder};

/// Long-poll length (the server caps it at 280 s; nginx's read timeout is 300 s).
const POLL_S: u64 = 240;
const RETRY: &[u64] = &[15, 30, 60, 120, 300];
/// Metered networks: look (headers only) this often.
const METERED_CHECK: Duration = Duration::from_secs(300);

pub struct HostConfig {
    /// `%LOCALAPPDATA%\GalaxyStudio\Share\relay`
    pub data_dir: PathBuf,
    /// `Downloads\Galaxy Share` (same place as Quick Share / Cosmos Link).
    pub downloads: PathBuf,
    pub device_name: String,
    /// How to reach the relay server for registering; asked each time, `None` = not set up on this PC.
    pub ssh: Box<dyn Fn() -> Option<SshTarget> + Send + Sync>,
    /// Status or items changed (repaint the UI).
    pub on_change: Box<dyn Fn() + Send + Sync>,
    /// A file arrived (toast + history, like any received file).
    pub on_received: Box<dyn Fn(&Received) + Send + Sync>,
    /// Send a Cosmos Link message to the connected phone (false = not connected).
    pub send_link: Box<dyn Fn(Msg) -> bool + Send + Sync>,
    /// One line for the app's log file.
    pub log: Box<dyn Fn(&str) + Send + Sync>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Received { pub path: PathBuf, pub name: String, pub from: String, pub size: u64 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Phone {
    /// Cosmos Link peer id (pairing uuid).
    link_id: String,
    name: String,
    relay_id: String,
    pk: String,
    token_sha256: String,
}

/// `relay\config.json` (private: per-user LOCALAPPDATA).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    enabled: bool,
    device_id: String,
    token: String,
    keys: Option<Keypair>,
    access: Option<Access>,
    phones: Vec<Phone>,
    /// SHA-256 of the device list the server has (re-register when it differs).
    registered: String,
    ssh: Option<SshTarget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase { Off, SettingUp, NeedsPhone, Ready, Offline, Error }

/// One line per transfer for the Share window (Simplicity rule).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemView {
    pub id: String,
    pub name: String,
    pub incoming: bool,
    /// "Waiting on relay server · delivered when your phone is online"
    pub line: String,
    pub progress: Option<f32>,
    pub finished: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub enabled: bool,
    pub phase: Phase,
    /// The "Relay server" card's status line.
    pub line: String,
    /// Items waiting for this laptop that weren't downloaded (metered network).
    pub waiting_in: usize,
    pub waiting_in_bytes: u64,
    pub metered: bool,
    pub items: Vec<ItemView>,
}

enum Cmd { Send(Vec<PathBuf>), Cancel(String), Clear }

struct Shared {
    saved: Saved,
    online: bool,
    metered: bool,
    kick: bool,
    quit: bool,
    download_now: bool,
    cmds: Vec<Cmd>,
    phase: Phase,
    error: Option<String>,
    waiting: (usize, u64),
    items: Vec<ItemView>,
    /// Connection of a running long-poll, to cut it short when there is work.
    poll_conn: Option<TcpStream>,
    /// Phones that sent `relay_keys` and wait for `relay_ready`.
    ready_pending: Vec<String>,
    /// Stops a running pass after the current chunk.
    stop: Option<Arc<AtomicBool>>,
}

struct Inner { cfg: HostConfig, m: Mutex<Shared>, cv: Condvar }

#[derive(Clone)]
pub struct Host { inner: Arc<Inner> }

fn config_path(dir: &Path) -> PathBuf { dir.join("config.json") }

fn human(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{} MB", (b + (1 << 19)) >> 20),
        b if b >= 1 << 10 => format!("{} KB", (b + 512) >> 10),
        b => format!("{b} bytes"),
    }
}

impl Host {
    /// Start the worker (does nothing while the feature is off).
    pub fn start(cfg: HostConfig) -> Host {
        let _ = std::fs::create_dir_all(&cfg.data_dir);
        let saved: Saved = crate::read_state(&config_path(&cfg.data_dir));
        let inner = Arc::new(Inner {
            cfg,
            m: Mutex::new(Shared {
                phase: if saved.enabled { Phase::SettingUp } else { Phase::Off }, saved, online: true, metered: false,
                kick: true, quit: false, download_now: false, cmds: Vec::new(), error: None, waiting: (0, 0), items: Vec::new(),
                poll_conn: None, ready_pending: Vec::new(), stop: None,
            }),
            cv: Condvar::new(),
        });
        let w = inner.clone();
        let _ = std::thread::Builder::new().name("galaxy-relay".into()).spawn(move || worker(w));
        Host { inner }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> { self.inner.m.lock().unwrap_or_else(|e| e.into_inner()) }

    fn kick(&self) {
        let mut g = self.lock();
        g.kick = true;
        if let Some(c) = g.poll_conn.take() { let _ = c.shutdown(std::net::Shutdown::Both); }
        drop(g);
        self.inner.cv.notify_all();
    }

    /// Like [`Host::kick`], and don't let a long upload or download finish first.
    fn interrupt(&self) {
        if let Some(s) = &self.lock().stop { s.store(true, Ordering::Relaxed); }
        self.kick();
    }

    pub fn stop(&self) { self.lock().quit = true; self.interrupt(); }

    /// The "Relay server" switch.
    pub fn set_enabled(&self, on: bool) {
        {
            let mut g = self.lock();
            if g.saved.enabled == on { return; }
            g.saved.enabled = on;
            g.phase = if on { Phase::SettingUp } else { Phase::Off };
            save(&self.inner.cfg.data_dir, &g.saved);
        }
        if !on { (self.inner.cfg.send_link)(Msg::RelayOff); }
        (self.inner.cfg.on_change)();
        self.interrupt();
    }

    /// Call at start and on every network change (Cosmos Share's netinfo already tracks both).
    pub fn network_changed(&self, online: bool, metered: bool) {
        {
            let mut g = self.lock();
            g.online = online;
            g.metered = metered;
        }
        self.kick();
    }

    /// Ready to send to the phone through the relay server.
    pub fn ready(&self) -> bool {
        let g = self.lock();
        g.saved.enabled && g.saved.access.is_some() && !g.saved.phones.is_empty() && g.registered_ok()
    }

    /// Queue files for the phone (call after the direct link didn't connect within ~5 s).
    pub fn send_files(&self, paths: Vec<PathBuf>) -> Result<(), String> {
        if !self.ready() { return Err("The relay server isn't set up yet".into()); }
        self.lock().cmds.push(Cmd::Send(paths));
        self.kick();
        Ok(())
    }

    pub fn cancel(&self, id: &str) { self.lock().cmds.push(Cmd::Cancel(id.to_string())); self.interrupt(); }
    pub fn clear_finished(&self) { self.lock().cmds.push(Cmd::Clear); self.kick(); }

    /// "Download" on a metered network.
    pub fn download_now(&self) { self.lock().download_now = true; self.kick(); }

    pub fn status(&self) -> Status {
        let g = self.lock();
        let phase = g.phase;
        let line = match phase {
            Phase::Off if g.saved.access.is_none() => "Not set up".to_string(),
            Phase::Off => "Off".to_string(),
            Phase::SettingUp => "Setting up your relay server…".to_string(),
            Phase::NeedsPhone => "On · open Cosmos Link on your phone once to finish".to_string(),
            Phase::Offline => "Waiting for internet".to_string(),
            Phase::Error => g.error.clone().unwrap_or_else(|| "Relay server not reachable · trying again soon".into()),
            Phase::Ready => {
                let sending = g.items.iter().filter(|i| !i.incoming && !i.finished).count();
                match (g.waiting.0, sending) {
                    (0, 0) => "On · nothing waiting".to_string(),
                    (0, n) => format!("{n} file{} on the way to your phone", if n == 1 { "" } else { "s" }),
                    (n, _) => format!("{n} file{} waiting for you ({}) · uses phone data", if n == 1 { "" } else { "s" }, human(g.waiting.1)),
                }
            }
        };
        Status { enabled: g.saved.enabled, phase, line, waiting_in: g.waiting.0, waiting_in_bytes: g.waiting.1, metered: g.metered, items: g.items.clone() }
    }

    /// The phone connected over Cosmos Link (after `hello`): tell it how to use the relay server.
    pub fn on_link_hello(&self, _link_id: &str) {
        let g = self.lock();
        let msg = if !g.saved.enabled { None } else { offer(&g.saved, &self.inner.cfg.device_name) };
        drop(g);
        if let Some(m) = msg { (self.inner.cfg.send_link)(m); }
    }

    /// Feed every Cosmos Link message from the paired phone; returns true if it was a relay message.
    pub fn on_link_msg(&self, link_id: &str, phone_name: &str, m: &Msg) -> bool {
        let Msg::RelayKeys { id, pk, token_sha256 } = m else { return false };
        if !crate::valid_id(id) || crate::crypto::public_key(pk).is_err() || token_sha256.len() != 64 {
            (self.inner.cfg.send_link)(Msg::RelayReady { ok: false, error: Some("bad relay keys".into()) });
            return true;
        }
        let mut g = self.lock();
        if !g.saved.enabled { return true; }
        let p = Phone { link_id: link_id.into(), name: phone_name.into(), relay_id: id.clone(), pk: pk.clone(), token_sha256: token_sha256.clone() };
        // One phone per laptop (like Cosmos Link pairing): a new key replaces the old one.
        let changed = g.saved.phones.len() != 1 || g.saved.phones[0] != p;
        if changed {
            g.saved.phones = vec![p];
            save(&self.inner.cfg.data_dir, &g.saved);
        }
        let registered = g.registered_ok();
        if !registered { g.ready_pending.push(link_id.into()); }
        drop(g);
        if registered { (self.inner.cfg.send_link)(Msg::RelayReady { ok: true, error: None }); }
        // the phone repeats its keys on every connection: only work if something is new
        if changed || !registered { self.kick(); }
        true
    }

    /// The phone was unpaired in Cosmos Link: remove it from the relay server too.
    pub fn on_unpaired(&self, link_id: &str) {
        let mut g = self.lock();
        let before = g.saved.phones.len();
        g.saved.phones.retain(|p| p.link_id != link_id);
        if g.saved.phones.len() != before { save(&self.inner.cfg.data_dir, &g.saved); drop(g); self.kick(); }
    }
}

impl Shared {
    fn registered_ok(&self) -> bool { !self.saved.registered.is_empty() && self.saved.registered == devices_hash(&self.saved) && self.saved.access.is_some() }
}

fn save(dir: &Path, s: &Saved) {
    if let Ok(b) = serde_json::to_vec_pretty(s) { let _ = crate::write_state(&config_path(dir), &b); }
}

fn devices(s: &Saved, name: &str) -> DevicesFile {
    let mut v = vec![DeviceEntry { id: s.device_id.clone(), name: name.chars().take(64).collect(), kind: "laptop".into(), token_sha256: crate::sha256_hex(s.token.as_bytes()), added_ms: 0 }];
    for p in &s.phones {
        v.push(DeviceEntry { id: p.relay_id.clone(), name: p.name.chars().filter(|c| !c.is_control()).take(64).collect(), kind: "phone".into(), token_sha256: p.token_sha256.to_ascii_lowercase(), added_ms: 0 });
    }
    DevicesFile { v: 1, devices: v }
}

fn devices_hash(s: &Saved) -> String {
    let ids: Vec<String> = std::iter::once(format!("{}:{}", s.device_id, crate::sha256_hex(s.token.as_bytes())))
        .chain(s.phones.iter().map(|p| format!("{}:{}", p.relay_id, p.token_sha256))).collect();
    crate::sha256_hex(ids.join(",").as_bytes())
}

fn offer(s: &Saved, name: &str) -> Option<Msg> {
    let a = s.access.as_ref()?;
    Some(Msg::RelayOffer {
        laptop_id: s.device_id.clone(), laptop_pk: s.keys.as_ref()?.pk.clone(), laptop_name: name.into(),
        url: a.public_url.clone(), lan: a.lan.clone(), lan_fp: a.lan_fp.clone(),
    })
}

fn out_line(state: OutState, done: u64, total: u64, err: &Option<String>) -> (String, Option<f32>) {
    match state {
        OutState::Queued => ("Waiting for internet to upload to your relay server".into(), None),
        OutState::Uploading => {
            let p = if total == 0 { 0.0 } else { done as f32 / total as f32 };
            (format!("Uploading to relay server · {} %", (p * 100.0) as u32), Some(p))
        }
        OutState::Waiting => ("Waiting on relay server · delivered when your phone is online".into(), None),
        OutState::Delivered => ("Delivered via relay server".into(), None),
        OutState::Cancelled => ("Cancelled".into(), None),
        OutState::Failed => (err.clone().unwrap_or_else(|| "Couldn't send".into()), None),
    }
}

fn worker(inner: Arc<Inner>) {
    let set = |f: &dyn Fn(&mut Shared)| { f(&mut inner.m.lock().unwrap_or_else(|e| e.into_inner())); (inner.cfg.on_change)(); };
    let mut relay: Option<Relay> = None;
    let mut client: Option<Client> = None;
    let mut fails = 0usize;
    let mut poll_fails = 0usize;
    let mut next_at: Option<Instant> = None;
    let mut last_online = (true, false);
    loop {
        // ---- wait for work
        {
            let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
            while !g.kick && !g.quit && next_at.is_none_or(|t| Instant::now() < t) {
                g = match next_at {
                    Some(t) => inner.cv.wait_timeout(g, t.saturating_duration_since(Instant::now())).unwrap_or_else(|e| e.into_inner()).0,
                    None => inner.cv.wait(g).unwrap_or_else(|e| e.into_inner()),
                };
            }
            if g.quit { return; }
            g.kick = false;
            next_at = None;
            if (g.online, g.metered) != last_online { last_online = (g.online, g.metered); if let Some(c) = &mut client { c.reset(); } fails = 0; }
            if !g.saved.enabled { relay = None; client = None; g.stop = None; continue; }
        }

        // ---- identity + registration over SSH
        let (needs_reg, snapshot) = {
            let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
            if g.saved.keys.is_none() || g.saved.device_id.is_empty() || g.saved.token.is_empty() {
                g.saved.keys = Some(Keypair::generate());
                g.saved.device_id = crate::new_id();
                g.saved.token = crate::b64(&crate::random::<32>());
                save(&inner.cfg.data_dir, &g.saved);
            }
            (!g.registered_ok(), g.saved.clone())
        };
        if needs_reg {
            set(&|g| { g.phase = Phase::SettingUp; });
            let ssh = snapshot.ssh.clone().or_else(|| (inner.cfg.ssh)());
            match ssh.ok_or_else(|| admin::NOT_CONFIGURED.to_string()).and_then(|t| admin::put_devices(&t, &devices(&snapshot, &inner.cfg.device_name))) {
                Ok(info) => {
                    let access = Access {
                        device_id: snapshot.device_id.clone(), token: snapshot.token.clone(),
                        lan: info.lan, lan_fp: info.lan_fp, public_url: info.public_url,
                    };
                    let (pending, msg) = {
                        let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
                        g.saved.access = Some(access);
                        g.saved.registered = devices_hash(&snapshot);
                        save(&inner.cfg.data_dir, &g.saved);
                        g.error = None;
                        (std::mem::take(&mut g.ready_pending), offer(&g.saved, &inner.cfg.device_name))
                    };
                    relay = None;
                    client = None;
                    // Phone connected right now: (re)offer, confirm its registration.
                    if let Some(m) = msg { (inner.cfg.send_link)(m); }
                    if !pending.is_empty() { (inner.cfg.send_link)(Msg::RelayReady { ok: true, error: None }); }
                }
                Err(e) => {
                    (inner.cfg.log)(&format!("relay: registering failed: {e}"));
                    let pending = std::mem::take(&mut inner.m.lock().unwrap_or_else(|e| e.into_inner()).ready_pending);
                    if !pending.is_empty() { (inner.cfg.send_link)(Msg::RelayReady { ok: false, error: Some(e.clone()) }); }
                    set(&|g| { g.phase = Phase::Error; g.error = Some(if e == admin::NOT_CONFIGURED { e.clone() } else if e == admin::NOT_INSTALLED { format!("{e} · trying again in 5 min") } else { format!("Couldn't set up the relay server: {e}") }); });
                    next_at = Some(Instant::now() + Duration::from_secs(300));
                    continue;
                }
            }
        }

        let (online, metered, download_now, cmds, saved) = {
            let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
            // everything asked so far is handled below
            if let Some(s) = &g.stop { s.store(false, Ordering::Relaxed); }
            (g.online, g.metered, std::mem::take(&mut g.download_now), std::mem::take(&mut g.cmds), g.saved.clone())
        };
        let Some(access) = saved.access.clone() else { continue };
        let peers: Vec<Peer> = saved.phones.iter().map(|p| Peer { id: p.relay_id.clone(), name: p.name.clone(), pk: p.pk.clone() }).collect();
        if relay.is_none() {
            match Relay::open(&inner.cfg.data_dir, saved.device_id.clone(), saved.keys.clone().unwrap(), peers.clone()) {
                Ok(r) => {
                    inner.m.lock().unwrap_or_else(|e| e.into_inner()).stop = Some(r.stop.clone());
                    relay = Some(r);
                }
                Err(e) => { set(&|g| { g.phase = Phase::Error; g.error = Some(format!("Relay server: {e}")); }); next_at = Some(Instant::now() + Duration::from_secs(60)); continue; }
            }
        }
        let r = relay.as_mut().unwrap();
        r.peers = peers.clone();
        let c = client.get_or_insert_with(|| Client::new(access.clone()));

        // ---- commands from the UI
        for cmd in cmds {
            match cmd {
                Cmd::Send(paths) => {
                    let Some(to) = peers.first().map(|p| p.id.clone()) else { continue };
                    for p in paths {
                        if let Err(e) = r.queue_file(&p, &to, "") { set(&|g| { g.error = Some(format!("Couldn't queue {}: {e}", p.display())); }); }
                    }
                }
                Cmd::Cancel(id) => r.cancel(online.then_some(&mut *c), &id),
                Cmd::Clear => r.clear_finished(),
            }
        }
        publish(&inner, r);

        if peers.is_empty() { set(&|g| g.phase = Phase::NeedsPhone); }
        if !online { set(&|g| g.phase = Phase::Offline); continue; }

        // ---- one sync pass
        let opts = SyncOpts { download: !metered || download_now, upload: true };
        let mut deliver = ToFolder(inner.cfg.downloads.clone());
        let mut evs = Vec::new();
        let res = r.sync(c, &opts, &mut deliver, &mut |e| {
            if let Event::Received { name, at, from, size, .. } = &e {
                (inner.cfg.on_received)(&Received { path: PathBuf::from(at), name: name.clone(), from: from.clone(), size: *size });
            }
            if matches!(e, Event::Out { .. } | Event::In { .. }) { publish_event(&inner, &e); }
            evs.push(e);
        });
        match res {
            Ok(rep) => {
                fails = 0;
                publish(&inner, r);
                set(&|g| { g.phase = if peers.is_empty() { Phase::NeedsPhone } else { Phase::Ready }; g.waiting = (rep.skipped, rep.skipped_bytes); g.error = None; });
            }
            Err(Error::Api(401, _)) => {
                // the server lost our registration (reinstalled?): register again
                fails += 1;
                (inner.cfg.log)("relay: the server doesn't know this laptop, registering again");
                set(&|g| { g.saved.registered.clear(); g.phase = Phase::SettingUp; });
                next_at = Some(Instant::now() + Duration::from_secs(if fails == 1 { 5 } else { RETRY[(fails - 1).min(RETRY.len() - 1)] }));
                continue;
            }
            // cancelled or switched off: the kick that came with it goes on
            Err(_) if r.stop.load(Ordering::Relaxed) => { publish(&inner, r); continue; }
            Err(e) => {
                fails += 1;
                let wait = RETRY[(fails - 1).min(RETRY.len() - 1)];
                let msg = format!("Relay server not reachable · trying again in {}", if wait >= 60 { format!("{} min", wait / 60) } else { format!("{wait} s") });
                set(&|g| { g.phase = Phase::Error; g.error = Some(msg.clone()); });
                (inner.cfg.log)(&format!("relay: {e}, trying again in {wait} s"));
                c.reset();
                next_at = Some(Instant::now() + Duration::from_secs(wait));
                continue;
            }
        }

        // ---- wait for the next change
        if metered {
            next_at = Some(Instant::now() + METERED_CHECK);
            continue;
        }
        if c.connect().is_err() { next_at = Some(Instant::now() + Duration::from_secs(RETRY[0])); continue; }
        {
            let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
            if g.kick || g.quit { continue; }
            g.poll_conn = c.interrupter();
        }
        let res = r.wait_changes(c, POLL_S);
        inner.m.lock().unwrap_or_else(|e| e.into_inner()).poll_conn = None;
        match res {
            Ok(_) => { poll_fails = 0; inner.m.lock().unwrap_or_else(|e| e.into_inner()).kick = true; }
            Err(_) => {
                c.reset();
                let kicked = inner.m.lock().unwrap_or_else(|e| e.into_inner()).kick;
                // Cut on purpose (kick), or an idle connection the server had closed: go again
                // right away once; repeated failures wait.
                if !kicked { poll_fails += 1; next_at = Some(Instant::now() + if poll_fails == 1 { Duration::from_secs(1) } else { Duration::from_secs(RETRY[0]) }); }
            }
        }
    }
}

/// Rebuild the item lines from the queue.
fn publish(inner: &Inner, r: &Relay) {
    let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
    let mut items: Vec<ItemView> = r.outs().iter().rev().take(12).map(|o| {
        let (line, progress) = out_line(o.state, o.sent, o.total, &o.error);
        ItemView { id: o.local_id.clone(), name: o.name.clone(), incoming: false, line, progress, finished: o.state.finished() || o.state == OutState::Waiting, failed: o.state == OutState::Failed }
    }).collect();
    for i in r.ins().iter().filter(|i| i.chunks_done > 0 && !i.delivered) {
        let p = if i.plain_size == 0 { 0.0 } else { ((i.chunks_done * crate::CHUNK as u64) as f32 / i.plain_size as f32).min(1.0) };
        items.insert(0, ItemView { id: i.server_id.clone(), name: i.name.clone().unwrap_or_default(), incoming: true,
            line: format!("Receiving via relay server · {} %", (p * 100.0) as u32), progress: Some(p), finished: false, failed: false });
    }
    g.items = items;
    drop(g);
    (inner.cfg.on_change)();
}

/// Apply one progress event while `sync` holds the queue (the list is rebuilt after the pass).
fn publish_event(inner: &Inner, ev: &Event) {
    let mut g = inner.m.lock().unwrap_or_else(|e| e.into_inner());
    match ev {
        Event::Out { local_id, name, done, total, state, error } => {
            let (line, progress) = out_line(*state, *done, *total, error);
            let v = ItemView { id: local_id.clone(), name: name.clone(), incoming: false, line, progress, finished: state.finished() || *state == OutState::Waiting, failed: *state == OutState::Failed };
            match g.items.iter_mut().find(|i| &i.id == local_id) { Some(x) => *x = v, None => g.items.insert(0, v) }
        }
        Event::In { server_id, name, done, total } => {
            let p = if *total == 0 { 1.0 } else { *done as f32 / *total as f32 };
            let v = ItemView { id: server_id.clone(), name: name.clone(), incoming: true, line: format!("Receiving via relay server · {} %", (p * 100.0) as u32), progress: Some(p), finished: false, failed: false };
            match g.items.iter_mut().find(|i| &i.id == server_id) { Some(x) => *x = v, None => g.items.insert(0, v) }
        }
        _ => {}
    }
    drop(g);
    (inner.cfg.on_change)();
}
