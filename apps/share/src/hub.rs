//! Shared application state. Network threads update it and call [`wake`]; the UI thread reads it
//! when it repaints. Everything is behind one mutex: updates are tiny and rare (per chunk at most).

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::settings::{data_dir, Settings};

pub type TId = u64;

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Connecting,
    /// Waiting for the user to accept on the laptop.
    Consent,
    /// Waiting for the phone user to accept.
    WaitingPeer,
    Transferring,
    Done,
    Failed(String),
    Declined,
    Cancelled,
}

impl Status {
    pub fn finished(&self) -> bool { matches!(self, Status::Done | Status::Failed(_) | Status::Declined | Status::Cancelled) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Via { QuickShare, Link }

#[derive(Clone, Debug)]
pub struct FileItem { pub name: String, pub size: u64, pub path: Option<PathBuf> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKind { Text, Url, Wifi }

pub struct Transfer {
    pub id: TId,
    pub incoming: bool,
    pub via: Via,
    pub peer: String,
    pub files: Vec<FileItem>,
    pub text: Option<(TextKind, String)>,
    pub pin: Option<String>,
    pub total: u64,
    pub bytes: u64,
    pub status: Status,
    pub started: Instant,
    pub ended: Option<Instant>,
    /// 1 for the first attempt; retries count up.
    pub attempt: u32,
    /// Accept (true) / decline (false) an incoming request. Taken when used.
    pub respond: Option<Box<dyn FnOnce(bool) + Send>>,
    pub cancel: Arc<AtomicBool>,
    /// Throughput for the progress card and perf log (bytes/s, smoothed).
    pub rate: f64,
    rate_mark: (Instant, u64),
}

impl Transfer {
    pub fn progress(&self) -> f32 { if self.total == 0 { if self.status == Status::Done { 1.0 } else { 0.0 } } else { self.bytes as f32 / self.total as f32 } }
    pub fn title(&self) -> String {
        if let Some((k, t)) = &self.text {
            return match k { TextKind::Url => "Link".into(), TextKind::Wifi => "Wi-Fi network".into(), TextKind::Text => if t.len() > 40 { "Text".into() } else { t.clone() } };
        }
        match self.files.len() { 0 => "Nothing".into(), 1 => self.files[0].name.clone(), n => format!("{n} files") }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub time_ms: i64,
    pub incoming: bool,
    pub via: Via,
    pub peer: String,
    pub files: Vec<String>,
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
    pub ok: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub secs: f32,
}

/// A phone that is currently in Quick Share receive mode (found with mDNS).
#[derive(Clone, Debug)]
pub struct QsDevice { pub fullname: String, pub name: String, pub kind: crate::qs::DeviceKind, pub addr: SocketAddr }

#[derive(Clone, Debug)]
pub struct PhoneNotif {
    pub key: String,
    pub app: String,
    pub title: String,
    pub text: String,
    pub actions: Vec<galaxy_link_proto::NotifActionDef>,
    pub icon: Option<Arc<Vec<u8>>>,
    pub when: SystemTime,
    /// Android category ("call" = incoming call: shown as a live activity).
    pub category: Option<String>,
    /// Cosmos Link 1.4+: package, app icon key and accent colour (forwarded to pipe clients).
    pub pkg: Option<String>,
    pub icon_key: Option<String>,
    pub color: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Media {
    pub title: String, pub artist: String, pub playing: bool, pub app: String,
    /// The phone's message as received (1.4+ fields: position, the player's buttons …) and the
    /// last cover (JPEG), so a pipe client that subscribes later gets everything.
    pub raw: Option<galaxy_link_proto::Msg>,
    pub art: Option<Arc<Vec<u8>>>,
}

#[derive(Default)]
pub struct Phone {
    pub connected: bool,
    pub name: String,
    pub battery: Option<u8>,
    pub charging: bool,
    /// Connected through the phone's hotspot (gateway address).
    pub hotspot: bool,
    pub notifs: Vec<PhoneNotif>,
    /// Find my phone is ringing (until this time).
    pub ringing_until: Option<Instant>,
    pub media: Option<Media>,
    pub session: Option<Arc<crate::link::Session>>,
    /// Folder listing the phone asked for last (shown nowhere; kept for diagnostics).
    pub last_error: String,
}

#[derive(Default, Clone)]
pub struct Net {
    pub ssid: Option<String>,
    pub metered: bool,
    pub ips: Vec<std::net::Ipv4Addr>,
    pub gateways: Vec<std::net::Ipv4Addr>,
    /// Address on the adapter that has the default gateway (the real LAN, not Hyper-V/WSL).
    pub primary: Option<std::net::Ipv4Addr>,
}

pub enum Toast {
    /// Incoming request waiting for consent.
    Consent(TId),
    /// Transfer finished (Open / Show in Files / Open in Gallery).
    Done(TId),
    /// Phone notification by key.
    Notif(String),
    Info { title: String, text: String },
    /// "Your phone is looking for this laptop" with Stop.
    FindLaptop,
}

pub struct ToastEntry { pub toast: Toast, pub shown: Instant, pub reply: String }

pub struct State {
    pub settings: Settings,
    pub transfers: Vec<Transfer>,
    pub history: Vec<HistoryEntry>,
    pub qs_devices: Vec<QsDevice>,
    pub phone: Phone,
    pub net: Net,
    pub toasts: VecDeque<ToastEntry>,
    /// One-line status for the main window (errors, firewall hints).
    pub banner: Option<(String, bool)>,
    /// Pairing window: code + deadline while the QR is on screen.
    pub pairing: Option<(String, Instant)>,
    pub link_port: u16,
    pub qs_port: u16,
    pub link_fp: String,
    /// A pipe client (Cosmos Taskbar notification center) shows phone notifications itself.
    pub external_notif_ui: bool,
    /// Ask the UI to bring the main window to front.
    pub show_window: bool,
    /// Paths queued for "send" until a target is picked.
    pub pending_send: Vec<PathBuf>,
    /// Text/link queued for "send" (host API).
    pub pending_text: Option<String>,
    /// Page to show when the window opens next (host API).
    pub open_page: Option<crate::OpenPage>,
    pub calendar: crate::link::calendar::Cache,
    /// Windows Firewall state for this exe on the current network (None = not checked yet).
    pub firewall: Option<crate::sys::firewall::Status>,
}

pub struct Hub { state: Mutex<State> }

static HUB: OnceLock<Hub> = OnceLock::new();
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// Set by the UI while the window is hidden, so per-chunk progress doesn't wake it.
pub static UI_HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn init(settings: Settings) {
    let history = load_history();
    let _ = HUB.set(Hub {
        state: Mutex::new(State {
            settings, transfers: vec![], history, qs_devices: vec![], phone: Phone::default(), net: Net::default(),
            toasts: VecDeque::new(), banner: None, pairing: None, link_port: 0, qs_port: 0, link_fp: String::new(),
            external_notif_ui: false, show_window: false, pending_send: vec![], pending_text: None, open_page: None, calendar: crate::link::calendar::Cache::load(), firewall: None,
        }),
    });
}

pub fn set_waker(f: impl Fn() + Send + Sync + 'static) { let _ = WAKER.set(Box::new(f)); }

/// Ask the UI thread to repaint.
pub fn wake() { if let Some(w) = WAKER.get() { w() } }

/// Lock the state. Never hold it across network I/O.
pub fn lock() -> MutexGuard<'static, State> {
    HUB.get().expect("hub::init first").state.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let r = f(&mut lock());
    wake();
    r
}

pub fn now_ms() -> i64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

pub fn new_transfer(incoming: bool, via: Via, peer: &str, files: Vec<FileItem>, text: Option<(TextKind, String)>) -> (TId, Arc<AtomicBool>) {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    let total = files.iter().map(|f| f.size).sum();
    with(|s| {
        s.transfers.push(Transfer {
            id, incoming, via, peer: peer.into(), files, text, pin: None, total, bytes: 0, status: Status::Connecting,
            started: Instant::now(), ended: None, attempt: 1, respond: None, cancel: cancel.clone(), rate: 0.0,
            rate_mark: (Instant::now(), 0),
        });
        crate::live::poke();
        // keep the list short: drop old finished cards
        while s.transfers.len() > 12 {
            match s.transfers.iter().position(|t| t.status.finished()) { Some(i) => { s.transfers.remove(i); } None => break }
        }
    });
    (id, cancel)
}

pub fn update(id: TId, f: impl FnOnce(&mut Transfer)) {
    with(|s| { if let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) { f(t) } });
    crate::live::poke();
}

/// Add transferred bytes. Wakes the UI at most ~8 times a second and only when it's visible.
pub fn progress(id: TId, add: u64) {
    let mut s = lock();
    let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) else { return };
    t.bytes += add;
    t.status = Status::Transferring;
    let dt = t.rate_mark.0.elapsed().as_secs_f64();
    if dt >= 0.125 {
        let r = t.bytes.saturating_sub(t.rate_mark.1) as f64 / dt;
        t.rate = if t.rate == 0.0 { r } else { t.rate * 0.7 + r * 0.3 };
        t.rate_mark = (Instant::now(), t.bytes);
        drop(s);
        if !UI_HIDDEN.load(Ordering::Relaxed) { wake(); }
    }
}

/// Mark a transfer finished, log it to history and show the result toast.
pub fn finish(id: TId, status: Status) {
    with(|s| {
        let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) else { return };
        if t.status.finished() { return; }
        t.status = status.clone();
        t.ended = Some(Instant::now());
        t.respond = None;
        let h = HistoryEntry {
            time_ms: now_ms(), incoming: t.incoming, via: t.via, peer: t.peer.clone(),
            files: if let Some((_, txt)) = &t.text { vec![txt.chars().take(200).collect()] } else { t.files.iter().map(|f| f.name.clone()).collect() },
            paths: t.files.iter().filter_map(|f| f.path.clone()).collect(),
            bytes: t.bytes, ok: status == Status::Done,
            error: match &status { Status::Failed(e) => e.clone(), Status::Declined => "Declined".into(), Status::Cancelled => "Cancelled".into(), _ => String::new() },
            secs: t.started.elapsed().as_secs_f32(),
        };
        append_history(&h);
        s.history.insert(0, h);
        s.history.truncate(500);
        s.toasts.retain(|e| !matches!(e.toast, Toast::Consent(x) if x == id));
        crate::live::poke();
    });
    // a result card for what the user didn't do: received, failed, or declined by the phone
    let incoming = lock().transfers.iter().any(|t| t.id == id && t.incoming);
    let show = match &status { Status::Done => incoming, Status::Failed(_) => true, Status::Declined => !incoming, _ => false };
    if show { toast(Toast::Done(id)); }
}

/// What a host pop-up needs (built under the lock; the hook is called after releasing it).
fn info(t: &Toast) -> Option<crate::ToastInfo> {
    let s = lock();
    Some(match t {
        Toast::Consent(id) => {
            let x = s.transfers.iter().find(|x| x.id == *id)?;
            crate::ToastInfo::Consent { transfer: *id, peer: x.peer.clone(), title: x.title(), pin: x.pin.clone() }
        }
        Toast::Done(id) => {
            let x = s.transfers.iter().find(|x| x.id == *id)?;
            crate::ToastInfo::Done {
                transfer: *id, ok: x.status == Status::Done, incoming: x.incoming, peer: x.peer.clone(), title: x.title(),
                error: if let Status::Failed(e) = &x.status { Some(e.clone()) } else { None },
                paths: x.files.iter().filter_map(|f| f.path.clone()).collect(),
            }
        }
        Toast::Notif(k) => {
            let n = s.phone.notifs.iter().find(|n| &n.key == k)?;
            crate::ToastInfo::Notification { key: k.clone(), app: n.app.clone(), title: n.title.clone(), text: n.text.clone() }
        }
        Toast::Info { title, text } => crate::ToastInfo::Info { title: title.clone(), text: text.clone() },
        Toast::FindLaptop => crate::ToastInfo::FindLaptop,
    })
}

/// Show a pop-up: the host's (if it takes it) or the built-in One UI one.
pub fn toast(t: Toast) {
    if let Some(hook) = crate::HOOKS.get().and_then(|h| h.on_toast.as_ref())
        && let Some(i) = info(&t) && hook(&i) { wake(); return; }
    with(|s| s.toasts.push_back(ToastEntry { toast: t, shown: Instant::now(), reply: String::new() }));
}

pub fn banner(text: impl Into<String>, error: bool) { with(|s| s.banner = Some((text.into(), error))); }

fn history_path() -> PathBuf { data_dir().join("history.jsonl") }

fn load_history() -> Vec<HistoryEntry> {
    let txt = std::fs::read_to_string(history_path()).unwrap_or_default();
    let mut v: Vec<HistoryEntry> = txt.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    v.reverse();
    v.truncate(500);
    v
}

fn append_history(h: &HistoryEntry) {
    use std::io::Write;
    let p = history_path();
    // keep the file bounded: rewrite the newest 400 lines when it grows past ~1 MB
    if std::fs::metadata(&p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let txt = std::fs::read_to_string(&p).unwrap_or_default();
        let lines: Vec<&str> = txt.lines().collect();
        let keep = lines[lines.len().saturating_sub(400)..].join("\n") + "\n";
        // through a second file: a power cut in between must not cost the whole history
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, keep).and_then(|_| std::fs::rename(&tmp, &p)).is_err() { let _ = std::fs::remove_file(&tmp); }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}", serde_json::to_string(h).unwrap_or_default());
    }
}

pub fn clear_history() {
    let _ = std::fs::remove_file(history_path());
    with(|s| s.history.clear());
}
