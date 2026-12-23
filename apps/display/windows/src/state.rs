//! Shared application state. Network and streaming threads update it and call [`wake`]; the UI
//! thread reads it when it repaints. One mutex, tiny and rare updates (at most once per second
//! for statistics while streaming).

use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use galaxy_display_proto::{pair::PairInfo, Link, Mode, Transport};

use crate::settings::{data_dir, Settings};

#[derive(Clone, Debug)]
pub struct Tablet {
    pub id: String,
    pub name: String,
    pub model: String,
    /// Screen size in its current orientation.
    pub w: u32,
    pub h: u32,
    pub link: Link,
    pub addr: Option<SocketAddr>,
    pub udp: bool,
}

#[derive(Clone, Debug)]
pub struct Streaming {
    pub mode: Mode,
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub kbps: u32,
    pub transport: Transport,
    pub title: String,
    pub encoder: String,
    pub preset: crate::settings::Preset,
}

/// Rolling numbers for the UI readout (refreshed once a second while streaming).
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub fps: f32,
    pub kbps: f32,
    /// Capture -> encoded (laptop side).
    pub enc_ms: f32,
    /// Capture -> on the tablet's screen (clock-corrected, from acks).
    pub lat_ms: f32,
    pub rtt_ms: f32,
    pub tablet_dec_ms: f32,
    pub tablet_dropped: u32,
    pub repaired: u32,
    pub lost: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DriverState {
    Unknown,
    /// `leftovers`: a refused install left devices without a driver.
    NotInstalled { leftovers: bool },
    /// Device present; `monitor` = GDI name of its monitor when Windows shows it.
    Installed { monitor: Option<String> },
}

#[derive(Default)]
pub struct State {
    pub settings: Settings,
    pub tablet: Option<Tablet>,
    pub streaming: Option<Streaming>,
    pub stats: Stats,
    pub pairing: Option<PairInfo>,
    pub driver: Option<DriverState>,
    /// Long-running admin action in progress ("Installing the virtual display driver…").
    pub busy: Option<String>,
    /// (message, is_error) shown at the top of the window.
    pub banner: Option<(String, bool)>,
    pub show_window: bool,
    /// Window chosen for "Send window to tablet" (HWND as isize).
    pub window_target: Option<(isize, String)>,
    /// Laptop's own IPv4 addresses (for the pairing screen) and metered state.
    pub ips: Vec<std::net::Ipv4Addr>,
    pub metered: bool,
    /// Port the TLS listener actually got.
    pub port: u16,
    pub latency_test: bool,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static WAKER: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn init(settings: Settings) {
    let _ = STATE.set(Mutex::new(State { settings, driver: Some(DriverState::Unknown), ..Default::default() }));
}

pub fn lock() -> MutexGuard<'static, State> {
    STATE.get().expect("state::init").lock().unwrap_or_else(|p| p.into_inner())
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let r = f(&mut lock());
    wake();
    r
}

pub fn set_waker(f: impl Fn() + Send + Sync + 'static) { let _ = WAKER.set(Box::new(f)); }

/// Ask the UI thread to repaint.
pub fn wake() { if let Some(w) = WAKER.get() { w(); } }

pub fn banner(msg: impl Into<String>, error: bool) {
    let m = msg.into();
    log(&m);
    with(|s| s.banner = Some((m, error)));
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Process start, for log timestamps relative to launch.
pub fn t0() -> Instant {
    static T0: OnceLock<Instant> = OnceLock::new();
    *T0.get_or_init(Instant::now)
}

/// Append to %LOCALAPPDATA%\GalaxyStudio\Display\display.log (kept under 256 KB).
pub fn log(msg: &str) {
    static LOG: Mutex<()> = Mutex::new(());
    let _g = LOG.lock();
    let p = data_dir().join("display.log");
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) { let _ = std::fs::rename(&p, p.with_extension("old.log")); }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", now_ms());
    }
}
