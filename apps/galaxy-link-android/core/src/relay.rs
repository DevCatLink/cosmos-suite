//! Cosmos Relay on the phone: files for the laptop go through the user's relay server when the laptop
//! isn't reachable directly, and files the laptop left there are picked up.
//!
//! * Keys arrive over the paired link (`relay_offer` from the laptop -> we answer `relay_keys`);
//!   the X25519 secret and the relay token never leave this app's private files.
//! * A worker thread (only while there is work) seals files into a private spool (so the upload
//!   doesn't depend on the share sheet's content:// grant), uploads and downloads with resume,
//!   and reports back to the core with [`RelayEv`]. No background polling: it runs when the app
//!   opens, when files are sent, and from the periodic JobScheduler job (≥ 15 min, unmetered).
//! * Network rule: Wi-Fi / unmetered only, unless "Also use mobile data" is on.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use galaxy_link_proto::Msg;
use galaxy_relay::client::{Access, Client, Error};
use galaxy_relay::crypto::{Keypair, Meta};
use galaxy_relay::sync::{Deliver, Event, OutState, Peer, Relay, SyncOpts};
use linkshared::{RelayView, Settings, TState, Transfer};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::engine::{post, Ev};
use crate::jvm;
use crate::log::{log_info, log_warn};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cfg {
    pub device_id: String,
    pub token: String,
    pub keys: Option<Keypair>,
    /// The laptop's relay identity and the server routes, from `relay_offer`.
    pub laptop: Option<Peer>,
    pub lan: String,
    pub lan_fp: String,
    pub url: String,
    /// The laptop confirmed it registered us (`relay_ready{ok}`), or the server accepted us.
    pub ready: bool,
    pub error: Option<String>,
}

/// Worker -> core.
pub enum RelayEv {
    /// A spool finished: the transfer `tid` is now relay item `local_id`.
    Spooled { tid: String, local_id: String },
    SpoolFailed { tid: String, error: String },
    Item(Transfer),
    Received(Transfer),
    /// One pass finished (ok, or the error to show).
    Pass { ok: bool, line: Option<String>, unauthorized: bool },
    /// The worker exited (job = a JobScheduler run was waiting for it).
    Idle { job: bool },
}

struct Spool { tid: String, file: File, name: String, size: u64, mime: String }

#[derive(Default)]
struct Jobs { spool: Vec<Spool>, sync: bool, job: bool, cancel: Vec<String>, clear: bool }

pub struct RelayCtl {
    dir: PathBuf,
    pub cfg: Cfg,
    jobs: Arc<Mutex<Jobs>>,
    running: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    views: Vec<Transfer>,
    line: Option<String>,
    /// Waiting for the JobScheduler run to finish (tell Java when the worker is idle).
    job_waiting: bool,
}

pub const NOTE_WAITING: &str = "Waiting on relay server · delivered when your laptop is online";

fn note_for(state: OutState, err: &Option<String>) -> (TState, String) {
    match state {
        OutState::Queued => (TState::Waiting, "Waiting for Wi-Fi · then sent via your relay server".into()),
        OutState::Uploading => (TState::Active, "Uploading to relay server".into()),
        OutState::Waiting => (TState::Waiting, NOTE_WAITING.into()),
        OutState::Delivered => (TState::Done, "Delivered via relay server".into()),
        OutState::Cancelled => (TState::Cancelled, String::new()),
        OutState::Failed => (TState::Failed, err.clone().unwrap_or_else(|| "Couldn't send via relay server".into())),
    }
}

fn view(id: &str, name: &str, done: u64, total: u64, state: OutState, err: &Option<String>) -> Transfer {
    let (st, note) = note_for(state, err);
    Transfer {
        id: id.into(), name: name.into(), size: total, done, incoming: false, state: st, rate: 0, uri: None,
        mime: String::new(), error: if st == TState::Failed { Some(note.clone()) } else { None }, note: Some(note),
    }
}

impl RelayCtl {
    pub fn new(files_dir: &Path) -> RelayCtl {
        let dir = files_dir.join("relay");
        let _ = std::fs::create_dir_all(&dir);
        let cfg: Cfg = galaxy_relay::read_state(&dir.join("config.json"));
        // Show what is still pending from earlier runs (the queue survives restarts).
        let mut views = Vec::new();
        if let (Some(keys), Some(l)) = (&cfg.keys, &cfg.laptop) {
            if let Ok(r) = Relay::open(&dir, cfg.device_id.clone(), keys.clone(), vec![l.clone()]) {
                views = r.outs().iter().rev().take(20).map(|o| view(&o.local_id, &o.name, o.sent, o.total, o.state, &o.error)).collect();
            }
        }
        RelayCtl { dir, cfg, jobs: Arc::default(), running: Arc::default(), stop: Arc::default(), views, line: None, job_waiting: false }
    }

    fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(&self.cfg) { let _ = galaxy_relay::write_state(&self.dir.join("config.json"), &b); }
    }

    pub fn configured(&self) -> bool { self.cfg.laptop.is_some() && self.cfg.keys.is_some() && (!self.cfg.url.is_empty() || !self.cfg.lan.is_empty()) }

    /// Turned on and set up by the laptop: files may go this way.
    pub fn usable(&self, s: &Settings) -> bool { s.relay && self.configured() && self.cfg.ready }

    pub fn busy(&self) -> bool { self.running.load(Ordering::Acquire) }

    /// `relay_offer` from the laptop: remember it and answer with our keys (if the switch is on).
    pub fn on_offer(&mut self, laptop_id: String, laptop_pk: String, laptop_name: String, url: String, lan: String, lan_fp: String, s: &Settings) -> Option<Msg> {
        if !galaxy_relay::valid_id(&laptop_id) || galaxy_relay::crypto::public_key(&laptop_pk).is_err() { return None; }
        if self.cfg.keys.is_none() || self.cfg.device_id.is_empty() || self.cfg.token.is_empty() {
            self.cfg.keys = Some(Keypair::generate());
            self.cfg.device_id = galaxy_relay::new_id();
            self.cfg.token = galaxy_relay::b64(&galaxy_relay::random::<32>());
        }
        let laptop = Peer { id: laptop_id, name: if laptop_name.is_empty() { "laptop".into() } else { laptop_name }, pk: laptop_pk };
        let changed = self.cfg.laptop.as_ref() != Some(&laptop) || self.cfg.url != url || self.cfg.lan != lan || self.cfg.lan_fp != lan_fp;
        if changed {
            if self.cfg.laptop.as_ref().is_some_and(|l| l.id != laptop.id) { self.cfg.ready = false; }
            self.cfg.laptop = Some(laptop);
            self.cfg.url = url;
            self.cfg.lan = lan;
            self.cfg.lan_fp = lan_fp;
        }
        self.save();
        s.relay.then(|| self.keys_msg()).flatten()
    }

    pub fn keys_msg(&self) -> Option<Msg> {
        Some(Msg::RelayKeys { id: self.cfg.device_id.clone(), pk: self.cfg.keys.as_ref()?.pk.clone(), token_sha256: galaxy_relay::sha256_hex(self.cfg.token.as_bytes()) })
    }

    pub fn on_ready(&mut self, ok: bool, error: Option<String>, s: &Settings) {
        self.cfg.ready = ok;
        self.cfg.error = if ok { None } else { error };
        self.save();
        self.schedule(s);
        if ok { self.kick(false, s); }
    }

    /// The laptop turned the relay server off.
    pub fn on_off(&mut self, s: &Settings) {
        self.cfg.ready = false;
        self.cfg.url.clear();
        self.cfg.lan.clear();
        self.save();
        self.schedule(s);
    }

    /// (Un)schedule the periodic pick-up job to match the settings.
    pub fn schedule(&self, s: &Settings) {
        jvm::tell("relay_schedule", json!({ "on": self.usable(s), "any_network": s.relay_mobile }));
    }

    fn access(&self) -> Option<Access> {
        Some(Access { device_id: self.cfg.device_id.clone(), token: self.cfg.token.clone(), lan: self.cfg.lan.clone(), lan_fp: self.cfg.lan_fp.clone(), public_url: self.cfg.url.clone() })
    }

    /// Hand a file (owned fd) to the relay server path. `tid` = its transfer id in the UI.
    pub fn queue(&mut self, file: File, tid: String, name: String, size: u64, mime: String, s: &Settings) {
        self.views.retain(|v| v.id != tid);
        self.views.insert(0, Transfer {
            id: tid.clone(), name: name.clone(), size, done: 0, incoming: false, state: TState::Waiting, rate: 0, uri: None,
            mime: mime.clone(), error: None, note: Some("Preparing for your relay server…".into()),
        });
        self.jobs.lock().unwrap().spool.push(Spool { tid, file, name, size, mime });
        self.kick(false, s);
    }

    pub fn cancel(&mut self, id: &str, s: &Settings) -> bool {
        let Some(v) = self.views.iter_mut().find(|v| v.id == id && !v.incoming) else { return false };
        v.state = TState::Cancelled;
        v.note = None;
        self.push_cancel(id.to_string(), s);
        true
    }

    /// Interrupts a running upload or download, so the cancel doesn't wait for its end.
    fn push_cancel(&mut self, id: String, s: &Settings) {
        {
            let mut j = self.jobs.lock().unwrap();
            j.cancel.push(id);
            self.stop.store(true, Ordering::Relaxed);
        }
        self.kick(false, s);
    }

    pub fn clear_finished(&mut self) {
        self.views.retain(|v| matches!(v.state, TState::Active | TState::Waiting));
        self.jobs.lock().unwrap().clear = true;
    }

    /// Stop after the current chunk (JobScheduler `onStopJob`, service shutdown).
    pub fn stop(&self) { self.stop.store(true, Ordering::Relaxed); }

    /// Run a pass now (app opened, file queued, job, network back). Starts the worker if needed.
    pub fn kick(&mut self, job: bool, s: &Settings) {
        if job { self.job_waiting = true; }
        if !self.usable(s) {
            if job { self.job_waiting = false; jvm::tell("relay_job_done", json!({})); }
            // Spool jobs stay queued until the laptop sets us up.
            if self.jobs.lock().unwrap().spool.is_empty() || !self.configured() { return; }
        }
        {
            let mut j = self.jobs.lock().unwrap();
            j.sync = true;
            j.job |= job;
        }
        if self.running.swap(true, Ordering::AcqRel) { return; } // the running worker picks it up
        self.stop.store(false, Ordering::Relaxed);
        let (Some(keys), Some(laptop), Some(access)) = (self.cfg.keys.clone(), self.cfg.laptop.clone(), self.access()) else {
            self.running.store(false, Ordering::Release);
            return;
        };
        let ctx = Worker { dir: self.dir.clone(), me: self.cfg.device_id.clone(), keys, laptop, access, mobile: s.relay_mobile, jobs: self.jobs.clone(), stop: self.stop.clone() };
        let running = self.running.clone();
        let spawned = std::thread::Builder::new().name("relay".into()).spawn(move || {
            let job = ctx.run();
            running.store(false, Ordering::Release);
            post(Ev::Relay(RelayEv::Idle { job }));
        });
        if spawned.is_err() { self.running.store(false, Ordering::Release); }
    }

    /// Apply a worker event. Returns a transfer to report as finished (notification) if any.
    pub fn on_event(&mut self, ev: RelayEv, s: &Settings) -> Option<Transfer> {
        match ev {
            RelayEv::Spooled { tid, local_id } => {
                if let Some(v) = self.views.iter_mut().find(|v| v.id == tid) {
                    v.id = local_id.clone();
                    // cancelled while it was being prepared
                    if v.state == TState::Cancelled { self.push_cancel(local_id, s); }
                }
                None
            }
            RelayEv::SpoolFailed { tid, error } => {
                let v = self.views.iter_mut().find(|v| v.id == tid)?;
                v.state = TState::Failed;
                v.error = Some(error.clone());
                v.note = Some(error);
                Some(v.clone())
            }
            RelayEv::Item(t) => {
                // progress that was still on its way when the user cancelled
                if self.views.iter().any(|v| v.id == t.id && v.state == TState::Cancelled) { return None; }
                let finished = matches!(t.state, TState::Done | TState::Failed);
                match self.views.iter_mut().find(|v| v.id == t.id) {
                    Some(v) => { let mime = std::mem::take(&mut v.mime); *v = t.clone(); if v.mime.is_empty() { v.mime = mime; } }
                    None => self.views.insert(0, t.clone()),
                }
                self.views.truncate(30);
                finished.then_some(t)
            }
            RelayEv::Received(t) => {
                self.views.retain(|v| v.id != t.id);
                self.views.insert(0, t.clone());
                self.views.truncate(30);
                Some(t)
            }
            RelayEv::Pass { ok, line, unauthorized } => {
                self.line = line;
                // nothing is being received between passes; an interrupted file shows up again with the next one
                self.views.retain(|v| !(v.incoming && v.state == TState::Active));
                if unauthorized && self.cfg.ready {
                    // The server doesn't know us (yet): wait for the laptop to register us again.
                    self.cfg.ready = false;
                    self.cfg.error = Some("Open Cosmos Link with your laptop nearby once to finish".into());
                    self.save();
                    self.schedule(s);
                } else if ok && self.cfg.error.is_some() {
                    self.cfg.error = None;
                    self.save();
                }
                None
            }
            RelayEv::Idle { job } => {
                if job || self.job_waiting {
                    self.job_waiting = false;
                    jvm::tell("relay_job_done", json!({}));
                }
                // Something arrived while the worker was finishing: go again.
                let more = { let j = self.jobs.lock().unwrap(); !j.spool.is_empty() || j.sync || !j.cancel.is_empty() };
                if more { self.kick(false, s); }
                None
            }
        }
    }

    pub fn views(&self) -> &[Transfer] { &self.views }

    /// Files that still have to go up (worth a pass when Wi-Fi comes back).
    pub fn pending_uploads(&self) -> bool {
        self.views.iter().any(|v| !v.incoming && v.state == TState::Waiting && v.note.as_deref() != Some(NOTE_WAITING))
    }

    pub fn view(&self, s: &Settings) -> RelayView {
        let line = if !s.relay { "Off".to_string() }
            else if !self.configured() { "Turn on Relay server in Cosmos Share on your laptop, then connect once".to_string() }
            else if !self.cfg.ready { self.cfg.error.clone().unwrap_or_else(|| "Setting up…".to_string()) }
            else if let Some(l) = &self.line { l.clone() }
            else { "On · used when your laptop is away".to_string() };
        RelayView { available: self.configured(), line }
    }
}

// ------------------------------------------------------------------ worker thread

struct Worker { dir: PathBuf, me: String, keys: Keypair, laptop: Peer, access: Access, mobile: bool, jobs: Arc<Mutex<Jobs>>, stop: Arc<AtomicBool> }

/// Received files go to Download/Galaxy Share through MediaStore (the same Java path as Cosmos Link).
struct ToMediaStore { last_uri: Option<String> }

impl Deliver for ToMediaStore {
    fn deliver(&mut self, part: &Path, meta: &Meta, _from: &Peer) -> io::Result<String> {
        let r = jvm::call("incoming_open", &json!({ "name": meta.name, "mime": meta.mime, "uri": null }));
        let (Some(fd), Some(uri)) = (r["fd"].as_i64(), r["uri"].as_str()) else { return Err(io::Error::other("phone storage unavailable")) };
        let uri = uri.to_string();
        let res = (|| -> io::Result<()> {
            let mut out = unsafe { File::from_raw_fd(fd as i32) };
            out.set_len(0)?;
            io::copy(&mut File::open(part)?, &mut out)?;
            out.flush()?;
            out.sync_data()
        })();
        jvm::tell("incoming_finish", json!({ "uri": uri, "ok": res.is_ok() }));
        res?;
        self.last_uri = Some(uri.clone());
        Ok(uri)
    }
}

impl Worker {
    /// Returns whether a JobScheduler run asked for this pass.
    fn run(self) -> bool {
        let mut job = false;
        let mut relay = match Relay::open(&self.dir, self.me.clone(), self.keys.clone(), vec![self.laptop.clone()]) {
            Ok(r) => r,
            Err(e) => {
                log_warn!("relay: {e}");
                // take the work along, or it would start the next worker at once, forever
                let jobs = std::mem::take(&mut *self.jobs.lock().unwrap());
                for s in jobs.spool { post(Ev::Relay(RelayEv::SpoolFailed { tid: s.tid, error: format!("Couldn't prepare the file: {e}") })); }
                return true;
            }
        };
        relay.stop = self.stop.clone();
        let mut client = Client::new(self.access.clone());
        loop {
            let (spool, sync, cancel, clear) = {
                let mut j = self.jobs.lock().unwrap();
                job |= std::mem::take(&mut j.job);
                if !j.cancel.is_empty() { self.stop.store(false, Ordering::Relaxed); } // see push_cancel
                (std::mem::take(&mut j.spool), std::mem::take(&mut j.sync), std::mem::take(&mut j.cancel), std::mem::take(&mut j.clear))
            };
            if spool.is_empty() && !sync && cancel.is_empty() && !clear { return job; }
            if clear { relay.clear_finished(); }
            // 1. seal new files into the private spool (no network needed)
            for mut s in spool {
                match relay.queue_spooled(&mut s.file, &s.name, s.size, &s.mime, &self.laptop.id) {
                    Ok(local_id) => {
                        post(Ev::Relay(RelayEv::Spooled { tid: s.tid, local_id: local_id.clone() }));
                        if let Some(o) = relay.outs().iter().find(|o| o.local_id == local_id) {
                            post(Ev::Relay(RelayEv::Item(view(&o.local_id, &o.name, 0, o.total, o.state, &o.error))));
                        }
                    }
                    Err(e) => post(Ev::Relay(RelayEv::SpoolFailed { tid: s.tid, error: format!("Couldn't prepare the file: {e}") })),
                }
            }
            // 2. network rule
            let net = jvm::call("relay_net", &json!({}));
            let internet = net["internet"].as_bool().unwrap_or(true);
            let unmetered = net["unmetered"].as_bool().unwrap_or(true);
            for id in &cancel { relay.cancel(internet.then_some(&mut client), id); }
            if !internet {
                post(Ev::Relay(RelayEv::Pass { ok: false, line: relay.has_uploads().then(|| "Waiting for internet".to_string()), unauthorized: false }));
                continue;
            }
            if !unmetered && !self.mobile {
                let line = relay.has_uploads().then(|| "Waiting for Wi-Fi (mobile data is off for the relay server)".to_string());
                post(Ev::Relay(RelayEv::Pass { ok: false, line, unauthorized: false }));
                continue;
            }
            // 3. one pass: uploads, delivery state, downloads
            let mut deliver = ToMediaStore { last_uri: None };
            let res = relay.sync(&mut client, &SyncOpts { download: true, upload: true }, &mut deliver, &mut |e| match e {
                Event::Out { local_id, name, done, total, state, error } => post(Ev::Relay(RelayEv::Item(view(&local_id, &name, done, total, state, &error)))),
                Event::In { server_id, name, done, total } => post(Ev::Relay(RelayEv::Item(Transfer {
                    id: server_id, name, size: total, done, incoming: true, state: TState::Active, rate: 0, uri: None, mime: String::new(),
                    error: None, note: Some("Receiving via relay server".into()),
                }))),
                Event::Received { server_id, name, at, size, .. } => post(Ev::Relay(RelayEv::Received(Transfer {
                    id: server_id, name, size, done: size, incoming: true, state: TState::Done, rate: 0, uri: Some(at),
                    mime: String::new(), error: None, note: Some("Received via relay server".into()),
                }))),
                Event::InFailed { server_id, error } => log_warn!("relay: item {server_id}: {error}"),
            });
            match res {
                Ok(rep) => {
                    log_info!("relay: pass ok ({} up, {} down) via {:?}", rep.uploaded, rep.received, client.route);
                    let waiting = relay.outs().iter().filter(|o| o.state == OutState::Waiting).count();
                    let line = (waiting > 0).then(|| format!("{waiting} file{} waiting for your laptop", if waiting == 1 { "" } else { "s" }));
                    post(Ev::Relay(RelayEv::Pass { ok: true, line, unauthorized: false }));
                }
                Err(Error::Api(401, _)) => post(Ev::Relay(RelayEv::Pass { ok: false, line: None, unauthorized: true })),
                Err(_) if self.stop.load(Ordering::Relaxed) => {}
                Err(e) => {
                    log_warn!("relay: {e}");
                    post(Ev::Relay(RelayEv::Pass { ok: false, line: Some("Relay server not reachable · trying again later".into()), unauthorized: false }));
                }
            }
            if self.stop.load(Ordering::Relaxed) && self.jobs.lock().unwrap().cancel.is_empty() { return job; }
        }
    }
}
