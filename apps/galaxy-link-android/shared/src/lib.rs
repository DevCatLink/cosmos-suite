//! Types exchanged between the service core (liblinkcore) and the UI (libgalaxylink) over the
//! local socket `<filesDir>/ui.sock` (newline-delimited JSON, same UID only).
//! The core pushes [`UiState`] snapshots; the UI (and the Java glue, via `Native.cmd`) send [`Cmd`]s.

use serde::{Deserialize, Serialize};

/// File name of the local UI socket inside the app's private files dir.
pub const UI_SOCKET: &str = "ui.sock";

/// User settings. Every feature that talks to the laptop is opt-in except files and battery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub clip_sync: bool,
    pub notif_fwd: bool,
    /// Packages never forwarded (user choice + banking/2FA defaults).
    pub notif_excluded: Vec<String>,
    /// Packages the user explicitly allowed although they look like banking/2FA apps.
    pub notif_allowed: Vec<String>,
    pub cal_sync: bool,
    /// Calendar ids (CalendarContract) that sync; empty = none.
    pub cal_ids: Vec<String>,
    pub media: bool,
    pub battery: bool,
    /// Ask Android to exempt the app from battery optimisation so the link survives Doze.
    pub keep_doze: bool,
    pub device_name: String,
    /// Cosmos Relay: send through the relay server when the laptop is away (set up from the laptop).
    pub relay: bool,
    /// Cosmos Relay may use mobile data (off: Wi-Fi / unmetered networks only).
    pub relay_mobile: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            clip_sync: false,
            notif_fwd: false,
            notif_excluded: Vec::new(),
            notif_allowed: Vec::new(),
            cal_sync: false,
            cal_ids: Vec::new(),
            media: true,
            battery: true,
            keep_doze: false,
            device_name: String::new(),
            relay: true,
            relay_mobile: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// Not paired with any laptop.
    #[default]
    Unpaired,
    /// Paired, but no Wi-Fi/hotspot (no attempts are made).
    NoNetwork,
    Searching,
    Connecting,
    Pairing,
    Connected,
    /// Tried and gave up until the next network change.
    Offline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Transport { #[default] Wifi, Hotspot }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub model: String,
    pub battery: Option<u8>,
    pub charging: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TState { Waiting, Active, Done, Failed, Cancelled }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub done: u64,
    /// true = laptop -> phone.
    pub incoming: bool,
    pub state: TState,
    /// Bytes per second (smoothed) while active.
    pub rate: u64,
    /// content:// URI of a finished incoming file (for "Open").
    pub uri: Option<String>,
    pub mime: String,
    pub error: Option<String>,
    /// Extra line for relay-server transfers ("Waiting on relay server · delivered when your laptop is online").
    #[serde(default)]
    pub note: Option<String>,
}

/// The "Relay server" card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RelayView {
    /// The laptop has set the relay server up for this phone.
    pub available: bool,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found { pub id: String, pub name: String, pub host: String }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DirEntry { pub name: String, pub dir: bool, pub size: u64, pub mtime_ms: i64 }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Listing { pub path: String, pub entries: Vec<DirEntry>, pub loading: bool }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct NowPlaying { pub title: String, pub artist: String, pub playing: bool }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppEntry { pub pkg: String, pub label: String, pub forwarded: bool, pub sensitive: bool }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalEntry { pub id: String, pub name: String, pub account: String, pub account_type: String, pub color: u32, pub writable: bool, pub synced: bool }

/// Numbers for the "Battery & memory" screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Stats {
    pub uptime_s: u64,
    pub bytes_sent: u64,
    pub bytes_recv: u64,
    /// Times the core's event loop woke up (every wakeup costs battery).
    pub wakeups: u64,
    /// Broadcasts/callbacks the Java glue handled.
    pub java_events: u64,
    pub pss_kb: u64,
    pub connects: u64,
    pub notifs_sent: u64,
    pub notifs_batched: u64,
    pub wakelock_ms: u64,
}

/// Everything the UI shows, pushed by the core whenever it changes (throttled).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UiState {
    pub link: Link,
    pub transport: Transport,
    pub peer: Option<Peer>,
    pub phone_fp: String,
    pub settings: Settings,
    pub transfers: Vec<Transfer>,
    pub found: Vec<Found>,
    pub listing: Option<Listing>,
    pub laptop_media: Option<NowPlaying>,
    pub ringing: bool,
    pub power_save: bool,
    pub wifi: bool,
    pub hotspot: bool,
    pub apps: Vec<AppEntry>,
    pub calendars: Vec<CalEntry>,
    pub stats: Stats,
    pub relay: RelayView,
    /// Pairing progress or error shown on the pairing screen ("Connected, waiting for laptop…").
    pub pair_status: Option<String>,
    pub pair_error: bool,
    /// Recent connection steps (newest last), also written to <filesDir>/link.log.
    pub log: Vec<String>,
    /// Last error or info line for a toast-style message.
    pub message: Option<String>,
    pub message_seq: u64,
}

/// A file handed to the core: the Java glue opened it and passes ownership of the fd.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendFile { pub fd: i32, pub name: String, pub size: u64, pub mime: String }

/// Commands for the core, from the UI socket or from Java (`Native.cmd`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "c", rename_all = "snake_case")]
pub enum Cmd {
    // ---- from the UI
    PairQr { url: String },
    PairCode { host: String, id: String, code: String },
    /// Hide a pairing error ("Try again").
    PairDismiss,
    Discover,
    Unpair,
    SetSettings { settings: Settings },
    SendClip { text: String },
    FindLaptop,
    Browse { path: String },
    Get { path: String },
    Cancel { id: String },
    ClearTransfers,
    MediaCmd { cmd: String },
    RingStop,
    // ---- from Java
    Net { wifi: bool, hotspot_ip: Option<String> },
    Found { host: String, port: u16, id: String, name: String },
    DiscoveryDone,
    SendFiles { files: Vec<SendFile> },
    SendUrl { href: String },
    Battery { percent: u8, charging: bool },
    PowerSave { on: bool },
    Media {
        title: String, artist: String, playing: bool, app: String,
        // ---- Cosmos Link 1.4 (all optional)
        #[serde(default)] album: String,
        #[serde(default)] pos_ms: Option<i64>,
        #[serde(default)] dur_ms: Option<i64>,
        /// The player's own buttons from its PlaybackState custom actions.
        #[serde(default)] actions: Vec<MediaAct>,
        #[serde(default)] label: String,
        #[serde(default)] icon_key: Option<String>,
        /// Cover as a ≤ 256 px JPEG (base64) and its id (a hash); null = no cover.
        #[serde(default)] art_b64: Option<String>,
        #[serde(default)] art_id: Option<String>,
    },
    /// An app's icon (96 px PNG, base64) the laptop may ask for (`app_icon_req`).
    AppIcon { key: String, pkg: String, #[serde(default)] label: String, b64: String },
    NotifRemoved { key: String },
    CalDirty,
    Calendars { calendars: Vec<CalEntry> },
    Apps { apps: Vec<(String, String)> },
    /// Cosmos Relay pass (app opened, or the periodic JobScheduler job with `job: true`).
    RelaySync { #[serde(default)] job: bool },
    /// The JobScheduler stopped the job: finish the current chunk and stop.
    RelayStop,
    /// The service is being destroyed: close the link cleanly.
    Shutdown,
}

/// A media session custom action (Spotify's heart …).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MediaAct { pub id: String, #[serde(default)] pub title: String }
