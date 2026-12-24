//! Cosmos Share — a more reliable Quick Share for Galaxy laptops, plus the laptop side of
//! Cosmos Link (the Android companion app). Part of Cosmos Studio. GPL-3.0 (see [`LICENSE_NOTE`]).
//!
//! Runs standalone (`GalaxyShare.exe`, a thin host around [`start`]) or inside another Galaxy
//! process such as Cosmos Taskbar (see HOSTING.md). Either way one instance per user session
//! (named mutex); later starts forward their arguments to it.
//!
//! Threads: one UI thread (winit + egui on Direct3D 11; windows only exist while shown), one
//! blocking accept thread per listener (Quick Share, Cosmos Link, local pipe), one thread per
//! connection, the mdns-sd daemon, the Now Bar publisher. Background threads run with EcoQoS.
//! Idle = no timers except a once-a-minute ping while a phone is connected.

mod embed;
mod hub;
mod ipc;
mod link;
mod live;
mod net {
    pub mod ble;
    pub mod mdns;
    pub mod netinfo;
}
mod qs;
mod relay_hook; // GALAXY RELAY HOOK
mod runtime;
mod settings;
mod sys {
    pub mod firewall;
    pub mod perf;
    pub mod picker;
    pub mod reg;
    pub mod ring;
    pub mod shell;
    pub mod tray;
}
mod ui;

use galaxy_power as power;
use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// For a host's About page: hosting Cosmos Share makes the host binary GPL-3.0 as well.
pub const LICENSE_NOTE: &str = "Includes Cosmos Share (GNU GPL v3). Quick Share support is based on rquickshare by Martichou \
(GPL-3.0) and NearDrop by grishka; protocol definitions © The Chromium Authors. Because Cosmos Share is linked in, this \
program as a whole is distributed under the GNU GPL v3; see LICENSE.txt and THIRD-PARTY-NOTICES.txt.";

const MUTEX: windows::core::PCWSTR = windows::core::w!("Local\\GalaxyStudio.Share.Instance");

// ------------------------------------------------------------------ public API

pub use embed::Embedded;

/// What a host may plug in. `Default` = standalone behaviour (tray icon, built-in pop-ups).
#[derive(Default)]
pub struct HostHooks {
    /// Running inside another app: no tray icon, never opens the main window by itself, and a
    /// standalone GalaxyShare.exe that's already running is asked to hand over.
    pub hosted: bool,
    /// Command line to apply at start (standalone: `std::env::args().skip(1)`).
    pub args: Vec<String>,
    /// Called (from any thread) whenever state changes. Keep it cheap, e.g. PostMessage.
    pub on_change: Option<Box<dyn Fn() + Send + Sync>>,
    /// Show a pop-up yourself; return true if you did (the built-in One UI pop-up is skipped).
    /// Answer consent pop-ups with [`ShareHandle::respond`].
    pub on_toast: Option<Box<dyn Fn(&ToastInfo) -> bool + Send + Sync>>,
    /// Cosmos Share wants to be seen (send page, a page asked for, back from a file picker): show
    /// [`Embedded`] in the host's own panel and return true, or false for the usual window.
    pub on_open: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    /// Bottom-right corner (physical pixels) for the built-in pop-ups, e.g. just above the taskbar.
    pub popup_anchor: Option<Box<dyn Fn() -> Option<(i32, i32)> + Send + Sync>>,
}

/// A pop-up the host may render.
#[derive(Clone, Debug)]
pub enum ToastInfo {
    /// Incoming request: show Accept / Decline and the PIN; answer with `respond(transfer, yes)`.
    Consent { transfer: u64, peer: String, title: String, pin: Option<String> },
    /// A transfer ended (received files, or a failure).
    Done { transfer: u64, ok: bool, incoming: bool, peer: String, title: String, error: Option<String>, paths: Vec<PathBuf> },
    /// Phone notification (Cosmos Link).
    Notification { key: String, app: String, title: String, text: String },
    Info { title: String, text: String },
    /// The phone asked this laptop to ring (Find laptop): show Stop → [`ShareHandle::stop_ringing`].
    FindLaptop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPage { Home, Phone, History, Settings }

#[derive(Clone, Debug)]
pub struct TransferInfo {
    pub id: u64,
    pub incoming: bool,
    pub peer: String,
    pub title: String,
    /// 0.0–1.0
    pub progress: f32,
    /// "Connecting", "Waiting", "Transferring", "Done", "Failed: …", …
    pub status: String,
    pub bytes_per_s: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ShareState {
    pub visible: bool,
    pub device_name: String,
    pub phone_connected: bool,
    pub phone_name: String,
    pub phone_battery: Option<u8>,
    pub phone_charging: bool,
    pub on_phone_hotspot: bool,
    pub metered: bool,
    pub wifi: Option<String>,
    /// Phones currently in Quick Share receive mode (only filled while the send page is open).
    pub nearby: Vec<String>,
    pub transfers: Vec<TransferInfo>,
}

#[derive(Debug)]
pub enum StartError {
    /// Another process owns Cosmos Share (forward with [`forward`]).
    AlreadyRunning,
    Failed(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self { StartError::AlreadyRunning => write!(f, "Cosmos Share is already running"), StartError::Failed(e) => write!(f, "{e}") }
    }
}

/// Control of the running Cosmos Share.
pub struct ShareHandle {
    ui: Option<std::thread::JoinHandle<Option<String>>>,
}

impl ShareHandle {
    pub fn set_visible(&self, on: bool) { set_visible(on) }
    /// Queue files and open the send page (same as `--send`).
    pub fn send_files(&self, files: Vec<PathBuf>) {
        hub::with(|s| { for f in files { if f.is_file() && !s.pending_send.contains(&f) { s.pending_send.push(f); } } s.open_page = Some(OpenPage::Home); s.show_window = true; });
    }
    /// Text or a link to send: opens the send page with it filled in.
    pub fn send_text(&self, text: String) { hub::with(|s| { s.pending_text = Some(text); s.open_page = Some(OpenPage::Home); s.show_window = true; }); }
    /// Open the phone pairing screen (QR + code).
    pub fn pair(&self) { sys::tray::WANT_PAIR.store(true, Ordering::Relaxed); self.open_window(OpenPage::Phone); }
    pub fn open_window(&self, page: OpenPage) { hub::with(|s| { s.open_page = Some(page); s.show_window = true; }); }
    /// Accept (true) / decline an incoming request (from a host pop-up).
    pub fn respond(&self, transfer: u64, yes: bool) { ui::main_view::respond(transfer, yes) }
    pub fn cancel(&self, transfer: u64) {
        let via = hub::lock().transfers.iter().find(|t| t.id == transfer).map(|t| t.via);
        if let Some(via) = via { ui::main_view::cancel(transfer, via); }
    }
    /// Phone notification action / dismissal (host-rendered notifications).
    pub fn notif_action(&self, key: &str, action: &str, reply: Option<String>) { link::notif_action(key, action, reply) }
    pub fn notif_dismiss(&self, key: &str) { link::notif_dismiss(key) }
    /// Silence "Find laptop" ringing.
    pub fn stop_ringing(&self) { sys::ring::stop() }
    /// Apply a command line (`--send`, `--pair`, `--live-action`, paths) as if forwarded.
    pub fn handle_args(&self, args: &[String]) { handle_args(args, true) }

    pub fn state(&self) -> ShareState {
        let s = hub::lock();
        ShareState {
            visible: s.settings.visible, device_name: s.settings.device_name.clone(),
            phone_connected: s.phone.connected, phone_name: s.phone.name.clone(), phone_battery: s.phone.battery,
            phone_charging: s.phone.charging, on_phone_hotspot: s.phone.hotspot, metered: s.net.metered, wifi: s.net.ssid.clone(),
            nearby: s.qs_devices.iter().map(|d| d.name.clone()).collect(),
            transfers: s.transfers.iter().map(|t| TransferInfo {
                id: t.id, incoming: t.incoming, peer: t.peer.clone(), title: t.title(), progress: t.progress(), bytes_per_s: t.rate,
                status: match &t.status {
                    hub::Status::Connecting => "Connecting".into(), hub::Status::Consent => "Waiting for you".into(),
                    hub::Status::WaitingPeer => "Waiting for the phone".into(), hub::Status::Transferring => "Transferring".into(),
                    hub::Status::Done => "Done".into(), hub::Status::Failed(e) => format!("Failed: {e}"),
                    hub::Status::Declined => "Declined".into(), hub::Status::Cancelled => "Cancelled".into(),
                },
            }).collect(),
        }
    }

    /// Stop: hide from phones, close windows, release the single-instance lock.
    /// Network threads end with the process.
    pub fn stop(mut self) {
        stop_services();
        sys::tray::QUIT.store(true, Ordering::Relaxed);
        hub::wake();
        if let Some(t) = self.ui.take() { let _ = t.join(); }
        release_mutex();
    }

    /// Standalone host: block until the user quits. Returns a fatal error message, if any.
    pub fn wait(mut self) -> Option<String> {
        let r = self.ui.take().and_then(|t| t.join().ok()).flatten();
        stop_services();
        release_mutex();
        r
    }
}

static HOSTED: AtomicBool = AtomicBool::new(false);
static MUTEX_HANDLE: AtomicIsize = AtomicIsize::new(0);
pub(crate) static HOOKS: OnceLock<HostHooks> = OnceLock::new();

pub(crate) fn hosted() -> bool { HOSTED.load(Ordering::Relaxed) }

/// Hand a command line to the running Cosmos Share (standalone or hosted). False if none runs.
pub fn forward(args: &[String]) -> bool {
    (0..20).any(|_| { if sys::tray::forward(args) { true } else { std::thread::sleep(Duration::from_millis(150)); false } })
}

fn take_mutex() -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    unsafe {
        let Ok(h) = windows::Win32::System::Threading::CreateMutexW(None, false, MUTEX) else { return false };
        if GetLastError() == ERROR_ALREADY_EXISTS { let _ = windows::Win32::Foundation::CloseHandle(h); return false; }
        MUTEX_HANDLE.store(h.0 as isize, Ordering::Relaxed);
        true
    }
}

fn release_mutex() {
    let h = MUTEX_HANDLE.swap(0, Ordering::Relaxed);
    if h != 0 { unsafe { let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(h as _)); } }
}

/// Start Cosmos Share in this process. Call once.
pub fn start(hooks: HostHooks) -> Result<ShareHandle, StartError> {
    if !take_mutex() {
        if !hooks.hosted { return Err(StartError::AlreadyRunning); }
        // a standalone GalaxyShare.exe is running: ask it to hand over to the host
        sys::tray::forward(&["--quit-for-host".to_string()]);
        let deadline = Instant::now() + Duration::from_secs(4);
        while !take_mutex() {
            if Instant::now() > deadline { return Err(StartError::AlreadyRunning); }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    HOSTED.store(hooks.hosted, Ordering::Relaxed);
    let args = hooks.args.clone();
    let background = hooks.hosted || args.iter().any(|a| a == "--background" || a == "--live-action");
    let _ = HOOKS.set(hooks);
    if !hosted() {
        unsafe { let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Share")); }
    }
    let settings = settings::Settings::load();
    let perf = settings.perf || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
    hub::init(settings);
    if perf { sys::perf::start(Instant::now()); }
    handle_args(&args, false);

    let (tx, rx) = std::sync::mpsc::channel();
    let ui = std::thread::Builder::new().name("share-ui".into()).spawn(move || runtime::run(background, tx))
        .map_err(|e| StartError::Failed(e.to_string()))?;
    match rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => { release_mutex(); return Err(StartError::Failed(e)); }
        Err(_) => { release_mutex(); return Err(StartError::Failed("UI thread failed to start".into())); }
    }
    if let Err(e) = start_services() {
        sys::tray::QUIT.store(true, Ordering::Relaxed);
        hub::wake();
        let _ = ui.join();
        release_mutex();
        return Err(StartError::Failed(e));
    }
    Ok(ShareHandle { ui: Some(ui) })
}

// ------------------------------------------------------------------ shared helpers

/// Append to %LOCALAPPDATA%\GalaxyStudio\Share\share.log (kept under 256 KB).
pub(crate) fn log(msg: &str) {
    let p = settings::data_dir().join("share.log");
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) { let _ = std::fs::rename(&p, p.with_extension("old.log")); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", hub::now_ms());
    }
}

/// Quick Share visibility (receive mode) on/off.
pub(crate) fn set_visible(on: bool) {
    let ble = hub::with(|s| { s.settings.visible = on; s.settings.save(); s.settings.ble_listen });
    net::mdns::refresh();
    net::ble::listen(on && ble);
}

/// Command line (ours or forwarded from a second instance):
/// `--send <files…>` or bare file paths = queue for sending; `--pair`; `--background`; `--perf`;
/// `--live-action <id> <action>` (Now Bar buttons); `--quit-for-host` (a host takes over).
pub(crate) fn handle_args(args: &[String], forwarded: bool) {
    if args.iter().any(|a| a == "--quit-for-host") {
        // only a standalone instance gives way; a hosted one stays
        if !hosted() { sys::tray::QUIT.store(true, Ordering::Relaxed); hub::wake(); }
        return;
    }
    // Now Bar button: act and stay in the background
    if let Some(i) = args.iter().position(|a| a == "--live-action") {
        if let (Some(id), Some(act)) = (args.get(i + 1), args.get(i + 2)) { live::action(id, act); }
        return;
    }
    let mut files = vec![];
    let mut show = forwarded;
    let mut page = None; // sending happens on Home, pairing on Phone, whatever page was open
    for a in args {
        match a.as_str() {
            "--send" => { page = Some(OpenPage::Home); show = true; }
            "--background" => show = false,
            "--perf" => sys::perf::start(Instant::now()),
            "--pair" => { sys::tray::WANT_PAIR.store(true, Ordering::Relaxed); page = Some(OpenPage::Phone); show = true; }
            s if !s.starts_with("--") => { let p = PathBuf::from(s); if p.is_file() { files.push(p); page = Some(OpenPage::Home); show = true; } }
            _ => {}
        }
    }
    hub::with(|s| {
        for f in files { if !s.pending_send.contains(&f) { s.pending_send.push(f); } }
        if page.is_some() { s.open_page = page; }
        s.show_window |= show;
    });
}

/// Re-check the Windows Firewall rules (startup, network change, after Allow/Remove) and log it.
pub(crate) fn check_firewall() {
    let _ = std::thread::Builder::new().name("fw-check".into()).spawn(|| {
        power::background_thread();
        let st = sys::firewall::status();
        let net = hub::lock().net.clone();
        log(&format!("firewall: {st:?} (network {:?}, laptop {:?})", net.ssid, net.primary));
        hub::with(|s| s.firewall = Some(st));
    });
}

fn on_network_change() {
    check_firewall();
    net::mdns::reannounce();
    link::on_network_change();
    ipc::push_state();
    relay_hook::network_changed(); // GALAXY RELAY HOOK
}

fn stop_services() {
    sys::ring::stop();
    net::mdns::shutdown();
    net::ble::listen(false);
    let _ = net::ble::beacon(false);
    live::clear();
}

fn start_services() -> Result<(), String> {
    net::netinfo::start(on_network_change);
    // fixed port so the firewall rule can name it; any free port if it's taken
    let qs = TcpListener::bind(("0.0.0.0", sys::firewall::QS_PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
        .map_err(|e| format!("Couldn't open a network port: {e}"))?;
    let qs_port = qs.local_addr().map(|a| a.port()).unwrap_or(0);
    log(&format!("quick share: listening on 0.0.0.0:{qs_port}{}", if qs_port != sys::firewall::QS_PORT { " (47821 was taken: the firewall rule doesn't cover this port)" } else { "" }));
    hub::with(|s| s.qs_port = qs_port);
    std::thread::Builder::new().name("qs-listen".into()).spawn(move || qs::inbound::serve(qs)).map_err(|e| e.to_string())?;
    if let Err(e) = link::start() { log(&e); hub::banner(e, true); }
    if let Err(e) = net::mdns::start() { hub::banner(format!("{e}. Phones won't find this laptop."), true); }
    let (ble, vis) = { let s = hub::lock(); (s.settings.ble_listen, s.settings.visible) };
    net::ble::listen(ble && vis);
    ipc::start();
    live::start();
    sys::reg::register_app();
    link::on_network_change(); // try the phone's hotspot right away
    check_firewall();
    relay_hook::start(); // GALAXY RELAY HOOK
    Ok(())
}

