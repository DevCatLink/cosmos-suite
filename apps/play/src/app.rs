//! App state: saved hosts and their live status, pairing, app lists and box art, the stream
//! session and its overlay, dialogs. Network work runs on short-lived threads that report back
//! through a channel and wake the UI (no polling loop; idle = no work).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::ID3D11Device;

use crate::config::{self, Host, Settings};
use crate::nv::cert::Identity;
use crate::nv::discover::Discovery;
use crate::nv::host::{App as HostApp, ServerInfo, Target};
use crate::nv::{self, pair};
use crate::stream::gamepad::{Gamepads, Mode as PadMode, Nav, Note};
use crate::stream::{self, Event, Session, input};
use crate::sys::{gaming, live, power, shell};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen { Hosts, Apps(usize), Pair(usize), HostSettings(usize), Settings, About, Stream }

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Status { #[default] Unknown, Online, Busy, Offline }

#[derive(Default)]
pub struct HostRt {
    pub status: Status,
    pub info: Option<ServerInfo>,
    pub apps: Vec<HostApp>,
    pub apps_error: Option<String>,
    pub apps_loading: bool,
    /// The host answered with its app list (which can be empty: nothing added in Sunshine yet).
    pub apps_loaded: bool,
    /// Another address this paired PC was seen at (its IP changed), tried when the saved one fails.
    other_address: Option<String>,
    /// `address` was switched to `other_address`; saved once the PC has answered there.
    switched: bool,
    polling: bool,
    last_poll: Option<Instant>,
    pub waking: Option<Instant>,
}

pub enum Dialog {
    AddHost(String),
    Metered(Box<StreamRequest>),
    QuitApp(usize),
    RemoveHost(usize),
    Message(String, Vec<String>),
}

/// A stream about to start (kept while the metered-network question is open).
#[derive(Clone)]
pub struct StreamRequest { pub host: usize, pub app_id: u32, pub title: String, pub resume: bool, pub s: config::Stream, pub notes: Vec<String> }

pub struct PairState { pub host: usize, pub pin: String, pub cancelled: Arc<AtomicBool>, pub error: Option<String>, pub busy: bool }

/// Live stream UI state.
pub struct StreamUi {
    pub session: Session,
    pub host: usize,
    pub host_name: String,
    pub title: String,
    pub settings: config::Stream,
    pub stage: String,
    pub overlay: bool,
    pub poor: bool,
    pub stats: stream::stats::Snapshot,
    pub stats_at: Instant,
    pub power: power::PowerNow,
    pub battery: Option<power::Battery>,
    pub notes: Vec<String>,
    pub held: bool,
    pub started_at: Option<Instant>,
    pub quit_app_on_stop: bool,
    pub ended: Option<String>,
    pub fullscreen: bool,
}

/// Window changes the runtime applies (the app has no window handle of its own).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum WinCmd { Fullscreen(bool), Minimize, StreamCursor(bool), InputBegin }

enum Job {
    Identity(Result<Arc<Identity>, String>),
    Info(String, Result<ServerInfo, String>),
    Apps(String, Result<Vec<HostApp>, String>),
    BoxArt(String, u32, Option<egui::ColorImage>),
    /// The attempt's own `cancelled` flag (tells it from a newer attempt), the address, the certificate.
    Paired(Arc<AtomicBool>, String, Result<Vec<u8>, String>),
    QuitDone(String, Result<(), String>),
    Hevc(bool),
}

pub struct App {
    pub egui: egui::Context,
    pub settings: Settings,
    pub hosts: Vec<Host>,
    pub rt: Vec<HostRt>,
    pub screen: Screen,
    pub id: Option<Arc<Identity>>,
    pub id_error: Option<String>,
    tx: Sender<Job>,
    rx: Receiver<Job>,
    discovery: Option<Discovery>,
    pub pair: Option<PairState>,
    pub dialog: Option<Dialog>,
    pub toast: Option<(String, Instant)>,
    pub boxart: HashMap<(String, u32), egui::TextureHandle>,
    boxart_pending: HashSet<(String, u32)>,
    pub hevc_ok: Option<bool>,
    pub stream: Option<StreamUi>,
    pub win: Vec<WinCmd>,
    pub device: ID3D11Device,
    pub gamepads: Arc<Gamepads>,
    pub pads: Arc<Mutex<Vec<String>>>,
    pad_rx: Receiver<Note>,
    pub nav: Vec<Nav>,
    pub visible: bool,
    pub focused: bool,
    pub version: &'static str,
    pub adapter: String,
    pub wake: Arc<dyn Fn() + Send + Sync>,
    /// Cosmos Update (chip on the home page, card in Settings).
    pub upd: galaxy_update::ui::Updater,
    /// When the PCs on screen want their next status check; the runtime wakes the window for it.
    pub next_poll: Option<Instant>,
    /// Refresh rate × 100 of the monitor the window is on (set by the runtime).
    pub refresh_x100: i32,
    /// Size of that monitor in pixels.
    pub screen_px: (u32, u32),
    /// "Restart to update" was tapped: close (never while streaming).
    pub quit: bool,
}

impl App {
    pub fn new(egui: egui::Context, device: ID3D11Device, adapter: String, wake: Arc<dyn Fn() + Send + Sync>) -> App {
        let (tx, rx) = channel();
        let settings = Settings::load();
        let hosts = config::load_hosts();
        let rt = hosts.iter().map(|_| HostRt::default()).collect();
        // client identity: created once (RSA key generation takes a moment), off the UI thread
        {
            let (tx, ctx) = (tx.clone(), egui.clone());
            std::thread::spawn(move || { let _ = tx.send(Job::Identity(Identity::load_or_create(&shell::data_dir()))); ctx.request_repaint(); });
        }
        {
            let (tx, ctx) = (tx.clone(), egui.clone());
            std::thread::spawn(move || {
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                stream::video::check_av1();
                let _ = tx.send(Job::Hevc(stream::video::hevc_available()));
                ctx.request_repaint();
            });
        }
        let (pad_tx, pad_rx) = channel();
        let pads = Arc::new(Mutex::new(Vec::new()));
        let w2 = wake.clone();
        let gamepads = Arc::new(Gamepads::start(move |n| { let _ = pad_tx.send(n); w2(); }));
        App {
            egui, settings, hosts, rt, screen: Screen::Hosts, id: None, id_error: None, tx, rx, discovery: None, pair: None, dialog: None,
            toast: None, boxart: HashMap::new(), boxart_pending: HashSet::new(), hevc_ok: None, stream: None, win: vec![], device,
            gamepads, pads, pad_rx, nav: vec![], visible: true, focused: true,
            version: env!("CARGO_PKG_VERSION"), adapter, wake,
            upd: galaxy_update::ui::Updater::new("Play", env!("CARGO_PKG_VERSION")), next_poll: None, refresh_x100: 6000, screen_px: (0, 0), quit: false,
        }
    }

    pub fn toast(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), Instant::now())); }

    pub fn save_hosts(&self) {
        let keep: Vec<Host> = self.hosts.iter().filter(|h| h.manual || h.paired()).cloned().collect();
        config::save_hosts(&keep);
    }

    fn target(&self, i: usize) -> Option<(String, Vec<u8>, u16, Arc<Identity>)> {
        let h = self.hosts.get(i)?;
        Some((h.address.clone(), h.cert(), if h.https_port == 0 { nv::HTTPS_PORT } else { h.https_port }, self.id.clone()?))
    }

    fn host_index(&self, address: &str) -> Option<usize> { self.hosts.iter().position(|h| h.address == address) }

    pub fn open(&mut self, s: Screen) {
        self.screen = s;
        if let Screen::Apps(i) = s { self.load_apps(i); }
        self.egui.request_repaint();
    }

    // -------------------------------------------------------------------------------- per frame

    /// Apply finished jobs, keep discovery/polling in step with what is on screen.
    pub fn poll(&mut self) {
        while let Ok(j) = self.rx.try_recv() { self.job(j); }
        while let Ok(n) = self.pad_rx.try_recv() { self.pad_note(n); }
        let want_discovery = self.visible && self.screen == Screen::Hosts;
        if want_discovery && self.discovery.is_none() {
            let ctx = self.egui.clone();
            self.discovery = Discovery::start(move || ctx.request_repaint()).map_err(|e| shell::log(&format!("mdns: {e}"))).ok();
        } else if !want_discovery && self.discovery.is_some() {
            self.discovery = None;
        }
        if let Some(d) = &self.discovery {
            for f in d.poll() {
                if self.host_index(&f.address).is_some() { continue; }
                // a paired PC at a new address: no second card, but remember where it is now
                if let Some(i) = self.hosts.iter().position(|h| !h.name.is_empty() && h.name == f.name && h.paired()) {
                    self.rt[i].other_address = Some(f.address);
                    if self.rt[i].status == Status::Offline { self.try_other_address(i); }
                } else {
                    self.hosts.push(Host { name: f.name, address: f.address, ..Default::default() });
                    self.rt.push(HostRt::default());
                }
            }
        }
        // host status: every 5 s for the hosts on screen (not via request_repaint_after: this runs
        // before egui's pass starts, which forgets delays asked for earlier)
        self.next_poll = None;
        if self.visible && self.stream.is_none() {
            let on_screen: Vec<usize> = match self.screen {
                Screen::Hosts => (0..self.hosts.len()).collect(),
                Screen::Apps(i) | Screen::HostSettings(i) => vec![i],
                _ => vec![],
            };
            for i in on_screen { self.poll_host(i, Duration::from_secs(5)); }
            if matches!(self.screen, Screen::Hosts | Screen::Apps(_)) { self.next_poll = Some(Instant::now() + Duration::from_secs(5)); }
        }
        self.poll_stream();
    }

    fn poll_host(&mut self, i: usize, every: Duration) {
        let Some(r) = self.rt.get_mut(i) else { return };
        if r.polling || r.last_poll.is_some_and(|t| t.elapsed() < every) { return; }
        let Some(id) = self.id.clone() else { return };
        let h = &self.hosts[i];
        r.polling = true;
        r.last_poll = Some(Instant::now());
        let (addr, cert, port) = (h.address.clone(), h.cert(), if h.https_port == 0 { nv::HTTPS_PORT } else { h.https_port });
        let (tx, ctx) = (self.tx.clone(), self.egui.clone());
        std::thread::spawn(move || {
            let r = Target { address: &addr, id: &id, server_cert: &cert, https_port: port }.server_info();
            let _ = tx.send(Job::Info(addr, r));
            ctx.request_repaint();
        });
    }

    /// The saved address failed: poll the PC at the other address it announced (the two swap, so
    /// both stay in play while it is off). False when there is none or pairing uses the current one.
    fn try_other_address(&mut self, i: usize) -> bool {
        if self.rt[i].polling || self.pair.is_some() { return false; }
        let Some(a) = self.rt[i].other_address.take() else { return false };
        if self.host_index(&a).is_some() { return false; }
        let r = &mut self.rt[i];
        r.other_address = Some(std::mem::replace(&mut self.hosts[i].address, a));
        r.switched = true;
        r.apps_loading = false; // an answer for the old address would no longer be matched to this PC
        r.last_poll = None;
        self.egui.request_repaint();
        true
    }

    pub fn refresh(&mut self, i: usize) {
        if let Some(r) = self.rt.get_mut(i) { r.last_poll = None; }
        self.poll_host(i, Duration::ZERO);
    }

    fn job(&mut self, j: Job) {
        match j {
            Job::Identity(Ok(id)) => { self.id = Some(id); for r in &mut self.rt { r.last_poll = None; } }
            Job::Identity(Err(e)) => self.id_error = Some(e),
            Job::Hevc(ok) => {
                self.hevc_ok = Some(ok);
                if !ok { shell::log("video: no hardware HEVC decoder, streams use H.264"); }
            }
            Job::Info(addr, r) => {
                let Some(i) = self.host_index(&addr) else { return };
                let rt = &mut self.rt[i];
                rt.polling = false;
                // after an address switch: a different PC answering there must not touch this one's pairing
                let h = &self.hosts[i];
                let stranger = rt.switched && !h.uuid.is_empty() && r.as_ref().is_ok_and(|si| si.uuid != h.uuid);
                match r {
                    Ok(si) if !stranger => {
                        rt.status = if si.busy { Status::Busy } else { Status::Online };
                        rt.waking = None;
                        let h = &mut self.hosts[i];
                        let mut changed = std::mem::take(&mut rt.switched);
                        if h.name.is_empty() || h.name != si.hostname { h.name = si.hostname.clone(); changed = true; }
                        if !si.mac.is_empty() && h.mac != si.mac { h.mac = si.mac.clone(); changed = true; }
                        if h.uuid != si.uuid { h.uuid = si.uuid.clone(); changed = true; }
                        if h.https_port != si.https_port { h.https_port = si.https_port; changed = true; }
                        // the host forgot us (unpaired in Sunshine): drop the pin so the UI offers pairing
                        if h.paired() && !si.paired { h.cert_hex.clear(); changed = true; }
                        rt.info = Some(si);
                        // the same PC found twice (discovery + saved under another address)
                        let uuid = self.hosts[i].uuid.clone();
                        if !uuid.is_empty() {
                            if let Some(j) = (0..self.hosts.len()).find(|&j| j != i && self.hosts[j].uuid == uuid) {
                                let (keep, drop) = if self.hosts[j].paired() || self.hosts[j].manual { (j, i) } else { (i, j) };
                                self.hosts[keep].address = addr.clone();
                                // answers still on their way for its old address find no PC any more
                                let status = self.rt[i].status;
                                let k = &mut self.rt[keep];
                                (k.status, k.polling, k.apps_loading, k.last_poll) = (status, false, false, None);
                                self.merge_away(drop, keep);
                                changed = true;
                            }
                        }
                        if changed { self.save_hosts(); }
                    }
                    _ => {
                        // first failure at this address: look at the other one right away, then every 5 s
                        let first = rt.status != Status::Offline;
                        rt.status = Status::Offline;
                        if self.try_other_address(i) && !first { self.rt[i].last_poll = Some(Instant::now()); }
                    }
                }
            }
            Job::Apps(addr, r) => {
                let Some(i) = self.host_index(&addr) else { return };
                let rt = &mut self.rt[i];
                rt.apps_loading = false;
                match r {
                    Ok(a) => { rt.apps = a; rt.apps_error = None; rt.apps_loaded = true; }
                    Err(e) => rt.apps_error = Some(e),
                }
            }
            Job::BoxArt(uuid, app, img) => {
                // without a picture the key stays pending: the tile keeps its game icon instead of
                // asking again on every frame (Refresh asks again)
                if let Some(img) = img {
                    self.boxart_pending.remove(&(uuid.clone(), app));
                    let t = self.egui.load_texture(format!("boxart-{uuid}-{app}"), img, egui::TextureOptions::LINEAR);
                    self.boxart.insert((uuid, app), t);
                }
            }
            Job::Paired(attempt, addr, r) => {
                // an attempt that was cancelled earlier can still answer minutes later
                let current = self.pair.as_ref().filter(|p| Arc::ptr_eq(&p.cancelled, &attempt)).map(|p| p.host);
                match r {
                    Ok(cert) => {
                        let Some(i) = current.or_else(|| self.host_index(&addr)) else { return };
                        self.hosts[i].cert_hex = nv::xml::hex(&cert);
                        self.save_hosts();
                        self.refresh(i);
                        if current.is_some() {
                            self.pair = None;
                            self.toast(format!("Paired with {}", self.hosts[i].name));
                            self.open(Screen::Apps(i));
                        }
                    }
                    Err(e) => if let (Some(_), Some(p)) = (current, &mut self.pair) { p.busy = false; p.error = Some(e); },
                }
            }
            Job::QuitDone(addr, r) => {
                let i = self.host_index(&addr);
                match r {
                    Ok(()) => self.toast("The app was closed on the host."),
                    Err(e) => self.dialog = Some(Dialog::Message("Couldn't quit the app".into(), vec![e])),
                }
                if let Some(i) = i { self.refresh(i); }
            }
        }
    }

    /// Remove host `drop` (a duplicate of `keep`), fixing up the screen index.
    fn merge_away(&mut self, drop: usize, keep: usize) {
        self.hosts.remove(drop);
        self.rt.remove(drop);
        let fix = |k: usize| if k > drop { k - 1 } else if k == drop { if keep > drop { keep - 1 } else { keep } } else { k };
        self.screen = match self.screen {
            Screen::Apps(k) => Screen::Apps(fix(k)),
            Screen::Pair(k) => Screen::Pair(fix(k)),
            Screen::HostSettings(k) => Screen::HostSettings(fix(k)),
            s => s,
        };
        if let Some(p) = &mut self.pair { p.host = fix(p.host); }
        if let Some(s) = &mut self.stream { s.host = fix(s.host); }
        match &mut self.dialog {
            Some(Dialog::QuitApp(k) | Dialog::RemoveHost(k)) => *k = fix(*k),
            Some(Dialog::Metered(r)) => r.host = fix(r.host),
            _ => {}
        }
    }

    // ------------------------------------------------------------------------------- host actions

    pub fn add_host(&mut self, address: &str) {
        let a = address.trim().trim_start_matches("http://").trim_start_matches("https://").trim_end_matches('/').to_string();
        if a.is_empty() { return; }
        if let Some(i) = self.host_index(&a) { self.hosts[i].manual = true; self.save_hosts(); self.refresh(i); return; }
        self.hosts.push(Host { name: a.clone(), address: a, manual: true, ..Default::default() });
        self.rt.push(HostRt::default());
        self.save_hosts();
        self.refresh(self.hosts.len() - 1);
    }

    pub fn remove_host(&mut self, i: usize) {
        if i >= self.hosts.len() { return; }
        self.hosts.remove(i);
        self.rt.remove(i);
        self.save_hosts();
        self.open(Screen::Hosts);
    }

    pub fn wake_host(&mut self, i: usize) {
        let h = &self.hosts[i];
        match nv::wake(&h.mac, Some(&h.address)) {
            Ok(()) => {
                self.rt[i].waking = Some(Instant::now());
                self.toast(format!("Wake-up sent to {}. It can take a minute to come online.", h.name));
            }
            Err(e) => self.dialog = Some(Dialog::Message("Couldn't wake the PC".into(), vec![e])),
        }
    }

    pub fn start_pairing(&mut self, i: usize) {
        let Some(id) = self.id.clone() else { self.toast("Preparing Cosmos Play's certificate… try again in a second."); return };
        let pin = pair::new_pin();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.pair = Some(PairState { host: i, pin: pin.clone(), cancelled: cancelled.clone(), error: None, busy: true });
        self.screen = Screen::Pair(i);
        let h = &self.hosts[i];
        let (addr, port, name) = (h.address.clone(), if h.https_port == 0 { nv::HTTPS_PORT } else { h.https_port }, self.settings.device_name.clone());
        let (tx, ctx) = (self.tx.clone(), self.egui.clone());
        std::thread::spawn(move || {
            let r = pair::pair(&addr, port, &id, &pin, &name, &|| cancelled.load(Ordering::Acquire));
            let _ = tx.send(Job::Paired(cancelled, addr, r));
            ctx.request_repaint();
        });
    }

    pub fn cancel_pairing(&mut self) {
        if let Some(p) = self.pair.take() { p.cancelled.store(true, Ordering::Release); }
        self.open(Screen::Hosts);
    }

    pub fn load_apps(&mut self, i: usize) {
        let Some((addr, cert, port, id)) = self.target(i) else { return };
        if cert.is_empty() { return; }
        let r = &mut self.rt[i];
        if r.apps_loading { return; }
        r.apps_loading = true;
        let (tx, ctx) = (self.tx.clone(), self.egui.clone());
        std::thread::spawn(move || {
            let r = Target { address: &addr, id: &id, server_cert: &cert, https_port: port }.app_list();
            let _ = tx.send(Job::Apps(addr, r));
            ctx.request_repaint();
        });
    }

    /// Ask the host for its games again, and for box art that was missing before.
    pub fn reload_apps(&mut self, i: usize) {
        self.refresh(i);
        let h = &self.hosts[i];
        let key = if h.uuid.is_empty() { h.address.clone() } else { h.uuid.clone() };
        self.boxart_pending.retain(|(k, _)| *k != key);
        let r = &mut self.rt[i];
        r.apps.clear();
        r.apps_loaded = false;
        self.load_apps(i);
    }

    /// Box art texture, fetched (disk cache first) on demand.
    pub fn boxart(&mut self, i: usize, app_id: u32) -> Option<egui::TextureHandle> {
        let uuid = self.hosts.get(i).map(|h| if h.uuid.is_empty() { h.address.clone() } else { h.uuid.clone() })?;
        let key = (uuid.clone(), app_id);
        if let Some(t) = self.boxart.get(&key) { return Some(t.clone()); }
        if self.boxart_pending.contains(&key) { return None; }
        let Some((addr, cert, port, id)) = self.target(i) else { return None };
        self.boxart_pending.insert(key);
        let (tx, ctx) = (self.tx.clone(), self.egui.clone());
        std::thread::spawn(move || {
            let dir = shell::data_dir().join("boxart").join(uuid.replace([':', '/', '\\'], "_"));
            let file = dir.join(format!("{app_id}.png"));
            let bytes = std::fs::read(&file).ok().or_else(|| {
                let b = Target { address: &addr, id: &id, server_cert: &cert, https_port: port }.box_art(app_id).ok()?;
                let _ = std::fs::create_dir_all(&dir);
                let _ = std::fs::write(&file, &b);
                Some(b)
            });
            let img = bytes.and_then(|b| decode_png_half(&b));
            // never keep a file that isn't a picture (cut off, or an error page)
            if img.is_none() { let _ = std::fs::remove_file(&file); }
            let _ = tx.send(Job::BoxArt(uuid, app_id, img));
            ctx.request_repaint();
        });
        None
    }

    pub fn quit_app(&mut self, i: usize) {
        let Some((addr, cert, port, id)) = self.target(i) else { return };
        let (tx, ctx) = (self.tx.clone(), self.egui.clone());
        self.toast("Closing the app on the host…");
        std::thread::spawn(move || {
            let r = Target { address: &addr, id: &id, server_cert: &cert, https_port: port }.quit_app();
            let _ = tx.send(Job::QuitDone(addr, r));
            ctx.request_repaint();
        });
    }

    // --------------------------------------------------------------------------------- streaming

    /// Tap on an app: apply the battery rule, ask on metered networks, then stream.
    pub fn request_stream(&mut self, host: usize, app: &HostApp, resume: bool) {
        let mut s = self.hosts[host].stream.clone();
        let mut notes = vec![];
        let (on_battery, pct) = power::status();
        if on_battery && self.settings.battery_preset_on_battery && s.preset() != Some(0) {
            s.apply_preset(0);
            notes.push("On battery: using the Battery preset (720p, 10 Mbit/s).".to_string());
        }
        if on_battery && pct.is_some_and(|p| p < 20) {
            notes.push(format!("Battery is at {} %. Plug in for longer sessions.", pct.unwrap_or(0)));
        }
        let req = StreamRequest { host, app_id: app.id, title: app.title.clone(), resume, s, notes };
        if self.settings.ask_on_metered && power::metered() {
            self.dialog = Some(Dialog::Metered(Box::new(req)));
        } else {
            self.start_stream(req);
        }
    }

    pub fn start_stream(&mut self, req: StreamRequest) {
        if self.stream.is_some() { return; }
        let Some((addr, cert, port, id)) = self.target(req.host) else { return };
        let info = self.rt[req.host].info.clone().unwrap_or_default();
        let hevc_ok = self.hevc_ok.unwrap_or(true);
        if req.s.codec == config::Codec::Hevc && !hevc_ok {
            self.toast("No hardware HEVC decoder on this PC: streaming in H.264.");
        }
        let n_pads = self.pads.lock().unwrap().len().clamp(0, 4);
        let start = stream::Start {
            address: addr, cert, https_port: port, id, app_id: req.app_id, resume: req.resume, s: req.s.clone(),
            app_version: if info.app_version.is_empty() { "7.1.431.-1".into() } else { info.app_version.clone() },
            gfe_version: info.gfe_version.clone(), codec_support: info.codec_support, hevc_ok,
            gamepad_mask: ((1u32 << n_pads) - 1) as u16, refresh_x100: self.refresh_x100,
        };
        shell::log_restart();
        shell::log(&format!("Cosmos Play {} → {} ({}), {}x{}@{} {} kbit/s {:?}", self.version, self.hosts[req.host].name, req.title,
            req.s.width, req.s.height, req.s.fps, req.s.bitrate_kbps, req.s.codec));
        let wake = self.wake.clone();
        let pads = self.gamepads.clone();
        let session = Session::start(start, self.device.clone(), move || wake(), move |n, l, h| pads.rumble(n, l, h));
        gaming::flag_on(&self.hosts[req.host].name, &req.title);
        gaming::process_boost(true);
        gaming::keep_awake(true);
        self.gamepads.set_labels(req.s.nintendo_labels);
        self.gamepads.set_mode(PadMode::Stream);
        self.discovery = None;
        let fullscreen = req.s.fullscreen;
        self.stream = Some(StreamUi {
            session, host: req.host, host_name: self.hosts[req.host].name.clone(), title: req.title, settings: req.s, stage: "Connecting".into(),
            overlay: true, poor: false, stats: Default::default(), stats_at: Instant::now(), power: Default::default(), battery: power::Battery::open(),
            notes: req.notes, held: false, started_at: None, quit_app_on_stop: false, ended: None, fullscreen,
        });
        if fullscreen { self.win.push(WinCmd::Fullscreen(true)); }
        self.win.push(WinCmd::InputBegin);
        self.screen = Screen::Stream;
    }

    /// Leave the stream (`quit_app` also closes the game on the host).
    pub fn stop_stream(&mut self, quit_app: bool) {
        if let Some(s) = &mut self.stream {
            s.quit_app_on_stop |= quit_app;
            s.stage = if quit_app { "Quitting the app".into() } else { "Disconnecting".into() };
            // while the connection is still up: the host must hear that nothing is held any more
            input::set_live(false);
            self.gamepads.set_mode(PadMode::Off);
            s.session.stop(quit_app);
            self.win.push(WinCmd::StreamCursor(false));
        }
    }

    /// The stream broke off by itself: stop it and say why once it is down.
    pub fn stream_ended(&mut self, why: String) {
        match &mut self.stream { Some(s) if !s.session.stopping => s.ended = Some(why), _ => return }
        self.stop_stream(false);
    }

    /// The graphics device was made again: everything that lived on the old one is loaded again.
    pub fn device_replaced(&mut self, egui: egui::Context, device: ID3D11Device, adapter: String) {
        (self.egui, self.device, self.adapter) = (egui, device, adapter);
        self.boxart.clear();
        self.boxart_pending.clear();
    }

    pub fn set_overlay(&mut self, on: bool) {
        let Some(s) = &mut self.stream else { return };
        s.overlay = on;
        let live = !on && s.session.started && !s.session.stopping;
        input::set_live(live);
        self.win.push(WinCmd::StreamCursor(live));
        self.egui.request_repaint();
    }

    pub fn input_action(&mut self, a: input::Action) {
        match a {
            input::Action::Disconnect => self.stop_stream(false),
            input::Action::QuitAndDisconnect => self.stop_stream(true),
            input::Action::ToggleOverlay => { let on = self.stream.as_ref().is_some_and(|s| !s.overlay); self.set_overlay(on); }
            input::Action::ToggleFullscreen => {
                if let Some(s) = &mut self.stream { s.fullscreen = !s.fullscreen; self.win.push(WinCmd::Fullscreen(s.fullscreen)); }
            }
            input::Action::ToggleMouseMode => {
                let m = match input::mouse_mode() { Some(config::MouseMode::Relative) => config::MouseMode::Absolute, _ => config::MouseMode::Relative };
                input::set_mouse_mode(m);
                self.win.push(WinCmd::StreamCursor(self.stream.as_ref().is_some_and(|s| !s.overlay)));
                self.toast(if m == config::MouseMode::Relative { "Mouse: games (relative)" } else { "Mouse: desktop (absolute)" });
            }
            input::Action::Paste => {
                let text = shell::clipboard_text().unwrap_or_default().replace("\r\n", "\n");
                if text.is_empty() { self.toast("There is no copied text on this device."); return; }
                let n = text.chars().count();
                if n > 10_000 { self.toast("The copied text is too long to type (10,000 characters at most)."); return; }
                if !input::send_text(&text) { self.toast("The PC doesn't take typed text."); }
                else { self.toast(format!("{n} {} typed on the PC", if n == 1 { "character" } else { "characters" })); }
            }
            input::Action::Minimize => self.win.push(WinCmd::Minimize),
            input::Action::CaptureChanged(on) => {
                self.toast(if on { "Win, Alt+Tab and other system keys go to the host" } else { "System keys stay on this device" });
            }
        }
    }

    fn pad_note(&mut self, n: Note) {
        match n {
            Note::Connected(name) => { self.pads.lock().unwrap().push(name.clone()); self.toast(format!("{name} connected")); }
            Note::Disconnected(name) => {
                let mut p = self.pads.lock().unwrap();
                if let Some(i) = p.iter().position(|x| *x == name) { p.remove(i); }
                drop(p);
                self.toast(format!("{name} disconnected"));
            }
            Note::QuitCombo => if self.stream.is_some() { self.stop_stream(false) },
            Note::Nav(v) => if self.stream.is_none() { self.nav.push(v); self.egui.request_repaint(); },
        }
    }

    pub fn focus_changed(&mut self, focused: bool) {
        self.focused = focused;
        if self.stream.is_none() { self.gamepads.set_mode(if focused { PadMode::Menu } else { PadMode::Off }); }
        if !focused { input::release_all(); }
    }

    /// Session events; called every UI frame.
    fn poll_stream(&mut self) {
        let Some(s) = &mut self.stream else { return };
        let mut stopped = false;
        let mut failed: Option<String> = None;
        let mut ended: Option<String> = None;
        while let Ok(e) = s.session.rx.try_recv() {
            match e {
                Event::Stage(t) => s.stage = t,
                Event::Started => {
                    s.session.started = true;
                    s.started_at = Some(Instant::now());
                    s.stage.clear();
                    s.overlay = self.settings.stats_at_start;
                    // input goes to the host from now on (unless the overlay is up, or it was stopped meanwhile)
                    let live = !s.overlay && !s.session.stopping;
                    input::set_live(live);
                    self.win.push(WinCmd::StreamCursor(live));
                }
                Event::Failed(e) => failed = Some(e),
                Event::Terminated(msg) => ended = Some(msg),
                Event::Poor(p) => s.poor = p,
                Event::Stopped => stopped = true,
            }
        }
        if let Some(e) = failed {
            let mut lines = vec![e];
            let tail = shell::log_tail(6);
            if !tail.is_empty() { lines.push(String::new()); lines.push("Last log lines:".into()); lines.extend(tail); }
            self.dialog = Some(Dialog::Message("The stream couldn't start".into(), lines));
        }
        if let Some(msg) = ended { self.stream_ended(msg); }
        if stopped { self.end_stream(); }
    }

    fn end_stream(&mut self) {
        let Some(mut s) = self.stream.take() else { return };
        s.session.join();
        live::clear();
        input::end();
        gaming::flag_off();
        gaming::process_boost(false);
        gaming::keep_awake(false);
        self.gamepads.set_mode(if self.focused { PadMode::Menu } else { PadMode::Off });
        self.win.push(WinCmd::StreamCursor(false));
        self.win.push(WinCmd::Fullscreen(false));
        if let Some(msg) = s.ended.filter(|m| !m.starts_with("The host ended")) {
            self.dialog = Some(Dialog::Message("The stream ended".into(), vec![msg]));
        }
        self.screen = Screen::Apps(s.host);
        if s.host < self.rt.len() { self.refresh(s.host); }
    }

    /// Once a second while streaming: stats, battery, throttling, perf line.
    pub fn stream_tick(&mut self) -> bool {
        let Some(s) = &mut self.stream else { return false };
        if s.stats_at.elapsed() < Duration::from_secs(1) { return false; }
        s.stats_at = Instant::now();
        s.stats = s.session.tick_stats();
        let (on_battery, pct) = power::status();
        s.power = power::PowerNow { on_battery, percent: pct, draw_mw: s.battery.as_ref().and_then(|b| b.draw_mw()), throttled: power::throttled() };
        s.held = power::notifications_held();
        // Now Bar (Cosmos Taskbar): host + game, fps and delay
        if s.session.started && !s.session.stopping {
            let st = &s.stats;
            let delay = st.e2e_ms + st.rtt_ms as f32 / 2.0 + st.host_ms;
            live::publish(&format!("Playing {}", s.title), &format!("{} · {:.0} fps · {:.0} ms", s.host_name, st.fps_out, delay));
        }
        true
    }
}

/// PNG → half-size RGBA (600×800 box art → 300×400 keeps memory small).
fn decode_png_half(b: &[u8]) -> Option<egui::ColorImage> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(b));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type { png::ColorType::Rgba => 4, png::ColorType::Rgb => 3, png::ColorType::GrayscaleAlpha => 2, _ => 1 };
    let px = |x: usize, y: usize| -> [u8; 4] {
        let o = (y * w + x) * ch;
        match ch { 4 => [buf[o], buf[o + 1], buf[o + 2], buf[o + 3]], 3 => [buf[o], buf[o + 1], buf[o + 2], 255],
            2 => [buf[o], buf[o], buf[o], buf[o + 1]], _ => [buf[o], buf[o], buf[o], 255] }
    };
    let f = if w >= 400 { 2 } else { 1 };
    let (ow, oh) = (w / f, h / f);
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        for x in 0..ow {
            let mut acc = [0u32; 4];
            for dy in 0..f { for dx in 0..f { let p = px(x * f + dx, y * f + dy); for k in 0..4 { acc[k] += p[k] as u32; } } }
            for a in acc { out.push((a / (f * f) as u32) as u8); }
        }
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([ow, oh], &out))
}
