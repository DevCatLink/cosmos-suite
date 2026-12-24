//! App state, page refreshes (live reads on every page open), background jobs and the
//! change / undo flow shared by all pages.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::actions::{self, Outcome, Plan};
use crate::elevate::CANCELLED;
use crate::sys::{self, about, battery, defender, diet, display, monitor::Monitor, network, powercfg, startup, storage, suite};
use crate::undo::{Change, Entry, Journal, Ticket};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Page {
    // Cosmos Suite
    Apps, Taskbar, Desktop,
    // Windows
    Network, Bluetooth, Display, Sound, Personalization, Battery, WinApps, Accounts, Time, Notifications, Privacy, Security, WinUpdate, System,
    // Tune-up
    Performance, Diet, Background, Storage, Device, Changes,
}

impl Page {
    /// Sidebar order (grouped by `group`).
    pub const ALL: [Page; 23] = [Page::Apps, Page::Taskbar, Page::Desktop,
        Page::Network, Page::Bluetooth, Page::Display, Page::Sound, Page::Personalization, Page::Battery, Page::WinApps, Page::Accounts,
        Page::Time, Page::Notifications, Page::Privacy, Page::Security, Page::WinUpdate, Page::System,
        Page::Performance, Page::Diet, Page::Background, Page::Storage, Page::Device, Page::Changes];

    /// `--page <name>` (Cosmos Tasks opens `--page diet`; old names still work).
    pub fn parse(s: &str) -> Option<Page> {
        Some(match s.to_ascii_lowercase().as_str() {
            "performance" | "perf" | "speed" | "home" => Page::Performance, "diet" | "processdiet" => Page::Diet, "battery" | "power" => Page::Battery,
            "background" | "startup" => Page::Background, "storage" => Page::Storage, "display" | "touch" | "screen" => Page::Display,
            "privacy" | "location" => Page::Privacy, "security" | "defender" => Page::Security, "apps" | "galaxystudio" | "suite" => Page::Apps,
            "galaxybook" | "device" | "about" | "fn" => Page::Device, "changes" | "undo" | "history" => Page::Changes,
            "taskbar" => Page::Taskbar, "desktop" | "widgets" => Page::Desktop, "network" | "wifi" | "internet" => Page::Network,
            "bluetooth" | "devices" => Page::Bluetooth, "sound" | "audio" | "volume" => Page::Sound,
            "personalization" | "personalisation" | "wallpaper" | "colors" | "colours" => Page::Personalization,
            "winapps" | "installed" | "uninstall" => Page::WinApps, "accounts" | "account" => Page::Accounts,
            "time" | "language" | "timezone" | "clock" => Page::Time, "notifications" | "focus" => Page::Notifications,
            "winupdate" | "windowsupdate" | "update" => Page::WinUpdate, "system" | "clipboard" => Page::System,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Page::Apps => "Cosmos Suite", Page::Taskbar => "Cosmos Taskbar", Page::Desktop => "Cosmos Desktop",
            Page::Network => "Network & internet", Page::Bluetooth => "Bluetooth & devices", Page::Display => "Display", Page::Sound => "Sound",
            Page::Personalization => "Personalization", Page::Battery => "Power & battery", Page::WinApps => "Apps", Page::Accounts => "Accounts",
            Page::Time => "Time & language", Page::Notifications => "Notifications", Page::WinUpdate => "Windows Update", Page::System => "System", Page::Privacy => "Privacy", Page::Security => "Windows Security",
            Page::Performance => "Performance", Page::Diet => "Process diet", Page::Background => "Startup & background", Page::Storage => "Storage",
            Page::Device => if crate::sys::about::samsung_pc() { "Galaxy Book" } else { "This PC" }, Page::Changes => "Change history",
        }
    }

    /// Name accepted by `--page` (used to reopen the same page after an update restart).
    pub fn id(self) -> &'static str {
        match self {
            Page::Performance => "performance", Page::Diet => "diet", Page::Battery => "battery", Page::Background => "background",
            Page::Storage => "storage", Page::Display => "display", Page::Privacy => "privacy", Page::Security => "security",
            Page::Apps => "apps", Page::Device => "device", Page::Changes => "changes", Page::Taskbar => "taskbar", Page::Desktop => "desktop",
            Page::Network => "network", Page::Bluetooth => "bluetooth", Page::Sound => "sound", Page::Personalization => "personalization",
            Page::WinApps => "winapps", Page::Accounts => "accounts", Page::Time => "time", Page::Notifications => "notifications",
            Page::WinUpdate => "winupdate", Page::System => "system",
        }
    }

    pub fn from_id(id: &str) -> Option<Page> { Page::ALL.iter().copied().find(|p| p.id() == id) }

    /// Label under the icon in the narrow sidebar (one short word, never truncated).
    pub fn short(self) -> &'static str {
        match self {
            Page::Performance => "Speed", Page::Diet => "Diet", Page::Battery => "Power", Page::Background => "Startup",
            Page::Storage => "Storage", Page::Display => "Display", Page::Privacy => "Privacy", Page::Security => "Security",
            Page::Apps => "Studio", Page::Device => "Device", Page::Changes => "History", Page::Taskbar => "Taskbar", Page::Desktop => "Desktop",
            Page::Network => "Network", Page::Bluetooth => "Devices", Page::Sound => "Sound", Page::Personalization => "Style",
            Page::WinApps => "Apps", Page::Accounts => "Account", Page::Time => "Time", Page::Notifications => "Alerts",
            Page::WinUpdate => "Update", Page::System => "System",
        }
    }

    /// Monochrome Segoe Fluent glyph (drawn in the accent colour when selected).
    pub fn icon(self) -> &'static str {
        match self {
            Page::Performance => "\u{EC4A}", Page::Diet => "\u{E945}", Page::Battery => "\u{E83F}", Page::Background => "\u{E8FC}",
            Page::Storage => "\u{EDA2}", Page::Display => "\u{E7F4}", Page::Privacy => "\u{E72E}", Page::Security => "\u{EA18}",
            Page::Apps => "\u{E8F1}", Page::Device => "\u{E7F8}", Page::Changes => "\u{E81C}", Page::Taskbar => "\u{ECA5}", Page::Desktop => "\u{E80F}",
            Page::Network => "\u{E701}", Page::Bluetooth => "\u{E702}", Page::Sound => "\u{E767}", Page::Personalization => "\u{E771}",
            Page::WinApps => "\u{E71D}", Page::Accounts => "\u{E77B}", Page::Time => "\u{E823}", Page::Notifications => "\u{EA8F}",
            Page::WinUpdate => "\u{E895}", Page::System => "\u{E770}",
        }
    }

    /// Sidebar group: 0 Cosmos Suite, 1 Windows, 2 Tune-up.
    pub fn group(self) -> usize {
        match self {
            Page::Apps | Page::Taskbar | Page::Desktop => 0,
            Page::Performance | Page::Diet | Page::Background | Page::Storage | Page::Device | Page::Changes => 2,
            _ => 1,
        }
    }
}

/// Error messages for the toast: each once, and not more than fit.
fn listed(mut e: Vec<String>) -> String {
    e.sort();
    e.dedup();
    let more = e.len().saturating_sub(3);
    e.truncate(3);
    e.join("; ") + &if more > 0 { format!("; and {more} more") } else { String::new() }
}

/// Results of background work, drained by the UI every frame (and while the window is minimised).
pub enum Done {
    /// One journal ticket per plan (None = nothing to undo).
    Batch { tickets: Vec<Option<Ticket>>, res: Result<Vec<Outcome>, String> },
    /// The entries, with what went wrong (None = put back).
    Undo(Vec<(Entry, Option<String>)>),
    /// A picture was chosen: the wallpapers it replaces, read just now.
    WallpaperChosen(String, Result<Vec<(String, String)>, String>),
    Startup(Vec<startup::Item>, Vec<startup::BgApp>),
    Radios(Vec<network::RadioInfo>),
    Plan(diet::Preset, Vec<diet::Tweak>, f32),
    Junk(storage::Junk, storage::Found),
    Cleaned(storage::Junk, u64, usize),
    Measure(diet::Measure),
    Defender(defender::Status),
    Fn(Vec<(&'static str, about::Component)>),
    Services(Vec<sys::services::Running>),
    Msg(String),
    /// Current wallpaper of every monitor and the fit.
    Wallpaper(Result<(Vec<(String, String)>, i32), String>),
    /// A display mode was applied for now (the "Keep changes?" countdown starts) or failed.
    ModeApplied(Result<(), String>),
    Displays(Vec<sys::displaymode::Monitor>, HashMap<String, Vec<(u32, u32, u32)>>),
    Wifi(sys::wifi::Info),
    Bt(Vec<sys::btdev::Dev>),
    Installed(Vec<sys::installed::InstalledApp>),
    NotifApps(Vec<sys::notif::App>),
    Zones(Vec<(String, String)>),
    Serial(String),
    /// Files or a folder chosen in a Windows dialog, for `tag`.
    Picked(&'static str, Vec<std::path::PathBuf>),
    /// Cosmos Index: AI models still missing (None = no answer).
    IndexModels(Option<crate::pure::indexall::Models>),
    /// Cosmos Index took or refused `--index-all <cmd>`.
    IndexCmd(Result<(), String>),
    IndexDownload(sys::indexall::End),
}

/// A display mode tried for 15 s before it is kept ("Keep these display settings?").
pub struct PendingMode { pub device: String, pub old: [u32; 4], pub new: [u32; 4], pub until: Option<Instant>, pub label: String }

/// What a confirmation dialog does when accepted.
pub enum Act { Batch(Vec<Plan>, bool), Undo(Vec<u64>), EndTask(u32), Clean(storage::Junk), RestartExplorer, ClearSearchHistory,
    /// Forget a remembered Wi-Fi network (name, interface).
    Forget(String, windows::core::GUID),
    /// Remove a paired Bluetooth device (id, name).
    Unpair(String, String),
    /// Start a desktop program's own uninstaller (its UninstallString).
    Uninstall(String),
    /// Start a Cosmos app with arguments (e.g. Cosmos Desktop --restore) after the user confirmed.
    Launch(std::path::PathBuf, Vec<String>),
    /// Download Cosmos Index' AI models over phone data.
    IndexPhoneData }

pub struct Confirm {
    pub title: String,
    pub body: Vec<String>,
    /// Shows the shield and the "Windows will ask for permission" line.
    pub admin: bool,
    pub danger: bool,
    pub button: String,
    pub act: Act,
}

#[derive(Default)]
pub struct PerfState {
    pub mode: Option<windows::core::GUID>,
    pub scheme: String,
    /// (setting key, source) → value in the active scheme.
    pub values: HashMap<(&'static str, powercfg::Source), u32>,
    /// Edited but not yet applied (admin).
    pub staged: HashMap<(&'static str, powercfg::Source), u32>,
    pub visual: Vec<(&'static str, u32)>,
}

#[derive(Default)]
pub struct DietState {
    pub preset: Option<diet::Preset>,
    pub tweaks: Option<Vec<diet::Tweak>>,
    pub loading: bool,
    pub restore_point: bool,
    pub measures: diet::Measures,
    pub measuring: bool,
    pub services: Vec<sys::services::Running>,
    pub filter: Option<diet::Group>,
    /// Make it faster was tapped: confirm the Light plan once it and the 'before' measurement are ready.
    pub one_tap: bool,
    /// The preset chooser and checklist are open (Review changes / More options).
    pub show_presets: bool,
    pub explorer_before: Option<f32>,
}

pub struct AppRow { pub stem: &'static str, pub installed: bool, pub version: String, pub registered: bool, pub autostart: bool }

pub struct App {
    pub hwnd: isize,
    pub ctx: egui::Context,
    pub page: Page,
    /// Open sub-page of the page ("glass", "pins", "tiles", …; None = the page itself).
    pub sub: Option<&'static str>,
    pub search: String,
    /// Card title and row title (empty = the whole card) to outline after a search result was tapped.
    pub highlight: Option<(String, String, Instant)>,
    /// The highlighted row isn't drawn yet (its page still loads): the highlight waits for it since then.
    pub hl_wait: Option<Instant>,
    /// Other Cosmos apps' settings files (sys/appcfg.rs), re-read on page open and on
    /// "GalaxyStudio.SettingsChanged". None = the file exists but can't be read.
    pub cfgs: HashMap<&'static str, Option<serde_json::Value>>,
    pub audio: sys::audio::Audio,
    /// Galaxy Buds3 Pro: the card on the Sound page, while they are connected.
    pub buds: sys::buds::Buds,
    /// Level when the current volume slider drag started: (which slider, value) for one undo entry per drag.
    pub vol_drag: Option<(String, u8)>,
    pub monitors: Vec<sys::displaymode::Monitor>,
    pub modes: HashMap<String, Vec<(u32, u32, u32)>>,
    pub pending_mode: Option<PendingMode>,
    pub wallpaper: Option<(Vec<(String, String)>, i32)>,
    pub picker: Option<crate::picker::Picker>,
    pub update_status: Option<serde_json::Value>,
    /// Cosmos Index: "Index all drives now" and its AI model download.
    pub index: sys::indexall::View,
    /// Spotify Client ID being typed (saved on Enter / leaving the field).
    pub edit_text: HashMap<&'static str, String>,
    pub wifi: Option<sys::wifi::Info>,
    pub bt: Option<Vec<sys::btdev::Dev>>,
    pub installed: Option<Vec<sys::installed::InstalledApp>>,
    pub notif_apps: Option<Vec<sys::notif::App>>,
    pub zones: Vec<(String, String)>,
    pub serial: String,
    pub journal: Journal,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    /// Changes and undos, done one after the other (`change_job`).
    changes: Sender<Box<dyn FnOnce() + Send>>,
    /// How many of them are not done yet.
    changing: Arc<AtomicUsize>,
    pub jobs: usize,
    pub toast: Option<(String, Instant)>,
    /// The toast offers "Undo" (it reports a change that just went through).
    pub toast_undo: bool,
    pub confirm: Option<Confirm>,
    pub monitor: Monitor,
    pub brightness: display::Brightness,
    pub backdrop: usize,
    pub palette: usize,
    pub translucent_ok: bool,
    pub gpu_name: String,
    pub perf_mon: crate::perf::Perf,
    // ---- page state (refreshed from the live system on every page open)
    pub perf: PerfState,
    pub battery: Option<battery::Info>,
    pub power: HashMap<(&'static str, powercfg::Source), u32>,
    pub samsung_settings: Option<String>,
    pub startup: Option<Vec<startup::Item>>,
    pub bg_apps: Vec<startup::BgApp>,
    pub proc_sort_cpu: bool,
    pub drives: Vec<storage::Drive>,
    pub scan: Option<storage::Scan>,
    pub junk: HashMap<storage::Junk, storage::Found>,
    pub junk_open: Option<storage::Junk>,
    pub screen: display::Screen,
    pub radios: Option<Vec<network::RadioInfo>>,
    pub defender: Option<defender::Status>,
    pub defender_staged: HashMap<&'static str, String>,
    pub apps: Vec<AppRow>,
    pub taskbar_running: bool,
    pub desktop_running: bool,
    /// Cosmos Desktop 0.4 or newer: older ones drop the "Weather and clock" widget without a word.
    pub desktop_04: bool,
    pub desktop_features: String,
    pub islands: bool,
    /// Cosmos Taskbar 0.3.20 or newer: its battery can be an icon or a number.
    pub taskbar_battery: bool,
    /// "Remember window size and position" for every Cosmos app (apps/common/window_state).
    pub remember_windows: bool,
    pub about: Option<about::About>,
    pub fn_parts: Option<Vec<(&'static str, about::Component)>>,
    pub diet: DietState,
    /// Brightness when the current slider drag started (for one undo entry per drag).
    pub brightness_drag: Option<u8>,
    /// Cosmos Update: "Update ready" chip, the Updates card on the Cosmos Suite page, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Leave the event loop (the user chose "Restart to update").
    pub quit: bool,
}

impl App {
    pub fn new(hwnd: isize, ctx: egui::Context, start: Instant, page: Page) -> Self {
        let (tx, rx) = channel();
        let (changes, queue) = channel::<Box<dyn FnOnce() + Send>>();
        crate::power::spawn("changes", move || { while let Ok(f) = queue.recv() { f(); } });
        let (backdrop, palette) = crate::ui::load_look();
        let audio = sys::audio::Audio::start(ctx.clone());
        let buds = sys::buds::Buds::start(ctx.clone());
        let mut a = App {
            hwnd, monitor: Monitor::new(ctx.clone()), brightness: display::Brightness::start(ctx.clone()), ctx,
            page: Page::Performance, sub: None, search: String::new(), highlight: None, hl_wait: None, cfgs: HashMap::new(), audio, buds,
            vol_drag: None, monitors: vec![], modes: HashMap::new(), pending_mode: None, wallpaper: None, picker: None, update_status: None, index: Default::default(), edit_text: HashMap::new(),
            wifi: None, bt: None, installed: None, notif_apps: None, zones: vec![], serial: String::new(), journal: crate::undo::open_journal(), tx, rx, changes, changing: Arc::new(AtomicUsize::new(0)), jobs: 0,
            toast: None, toast_undo: false, confirm: None, backdrop, palette, translucent_ok: true, gpu_name: String::new(), perf_mon: crate::perf::Perf::new(start),
            perf: PerfState::default(), battery: None, power: HashMap::new(), samsung_settings: None,
            startup: None, bg_apps: vec![], proc_sort_cpu: false, drives: vec![], scan: None, junk: HashMap::new(), junk_open: None,
            screen: display::Screen::default(), radios: None, defender: None, defender_staged: HashMap::new(), apps: vec![], taskbar_running: false, desktop_running: false, desktop_04: false, desktop_features: String::new(), islands: false, taskbar_battery: false, remember_windows: galaxy_window_state::remember_enabled(),
            about: None, fn_parts: None, diet: DietState { restore_point: true, measures: diet::load_measures(), ..Default::default() }, brightness_drag: None,
            upd: galaxy_update::ui::Updater::new("Settings", env!("CARGO_PKG_VERSION")), quit: false,
        };
        a.open(page);
        a.check_taskmgr();
        if let Some(p) = a.journal.damaged.take() {
            a.say(format!("The change history was damaged and starts again empty. The old file is kept as {}.", p.file_name().unwrap_or_default().to_string_lossy()));
        }
        a
    }

    /// Start-up safety check for Cosmos Tasks' Task Manager replacement (see sys/taskmgr.rs).
    fn check_taskmgr(&mut self) {
        match sys::taskmgr::check() {
            None => {}
            Some(sys::taskmgr::Fix::RunTasks(exe)) => {
                let _ = sys::shell::launch(&exe, &["--restore-taskmgr"]);
                self.say("Cosmos Tasks didn't start 3 times, so Ctrl+Shift+Esc is being handed back to Windows Task Manager.");
            }
            Some(sys::taskmgr::Fix::Elevated(dbg)) => {
                let plan = Plan { key: "taskmgr:restore".into(), page: "Cosmos Suite", label: "Ctrl+Shift+Esc opens Windows Task Manager again".into(),
                    changes: vec![], ops: vec![actions::Op::Admin { action: "taskmgr.restore".into(), value: "1".into() }] };
                self.confirm = Some(Confirm { title: "Give Task Manager back to Windows?".into(),
                    body: vec![format!("Ctrl+Shift+Esc is set to open Cosmos Tasks ({dbg}), but Cosmos Tasks isn't there any more, so the shortcut would open nothing."),
                        "Cosmos Settings removes that switch (or puts back the one it replaced). Windows asks for permission once.".into()],
                    admin: true, danger: false, button: "Fix it".into(), act: Act::Batch(vec![plan], false) });
            }
        }
    }

    pub fn say(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), Instant::now())); self.toast_undo = false; }

    /// Run blocking work on an EcoQoS worker; its result arrives as a `Done`.
    pub fn spawn(&mut self, f: impl FnOnce() -> Done + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.jobs += 1;
        crate::power::spawn("job", move || { let _ = tx.send(f()); ctx.request_repaint(); });
    }

    /// The same for work that changes the system or puts it back: one at a time in the order it was
    /// asked for, so two quick changes of one setting can't overtake each other.
    fn change_job(&mut self, f: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx, left) = (self.tx.clone(), self.ctx.clone(), self.changing.clone());
        self.jobs += 1;
        left.fetch_add(1, Ordering::AcqRel);
        let _ = self.changes.send(Box::new(move || { let _ = tx.send(f()); left.fetch_sub(1, Ordering::AcqRel); ctx.request_repaint(); }));
    }

    /// Closing: let changes that were just made finish (a moment at most; what is left stays in the journal).
    pub fn settle(&mut self) {
        self.buds.close();
        let end = Instant::now() + Duration::from_secs(3);
        while self.changing.load(Ordering::Acquire) > 0 && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
        self.poll();
    }

    /// Switch page and read its state live from the system.
    pub fn open(&mut self, p: Page) {
        if p != self.page { self.sub = None; }
        self.page = p;
        let t = Instant::now();
        self.refresh();
        self.perf_mon.op("page_open_ms", t.elapsed().as_secs_f32() * 1000.0);
    }

    /// Outline this row (or the whole card when `row` is empty) and scroll to it.
    pub fn point_at(&mut self, section: &str, row: &str) {
        self.highlight = Some((section.into(), row.into(), Instant::now()));
        self.hl_wait = Some(Instant::now());
    }

    /// The exact setting named on the command line, once its page is open.
    pub fn point_at_args(&mut self, args: &[String]) {
        let Some(e) = crate::pure::search::target(args) else { return };
        self.sub = (!e.sub.is_empty()).then_some(e.sub);
        self.point_at(e.section, e.row);
    }

    pub fn refresh(&mut self) {
        match self.page {
            Page::Performance => {
                self.perf.mode = powercfg::get_mode();
                self.perf.scheme = powercfg::active_scheme().map(|g| powercfg::scheme_name(&g)).unwrap_or_default();
                self.perf.values.clear();
                for s in powercfg::SETTINGS.iter().filter(|s| s.sub == powercfg::SETTINGS[0].sub) {
                    for src in [powercfg::Source::Ac, powercfg::Source::Dc] {
                        // no "On battery" values (or presets for them) on a PC without one
                        if src == powercfg::Source::Dc && !about::has_battery() { continue; }
                        if let Some(v) = powercfg::read(s, src) { self.perf.values.insert((s.key, src), v); }
                    }
                }
                self.perf.staged.clear();
                self.perf.visual = sys::visual::EFFECTS.iter().filter_map(|e| sys::visual::get(e.id).map(|v| (e.id, v))).collect();
                self.refresh_services();
            }
            Page::Battery => {
                self.battery = battery::Battery::open().map(|b| b.info());
                self.perf.mode = powercfg::get_mode();
                let keys: Vec<&str> = powercfg::SETTINGS.iter().filter(|s| s.sub != powercfg::SETTINGS[0].sub).map(|s| s.key).collect();
                self.read_power(&keys);
                self.samsung_settings = sys::shell::samsung_settings();
            }
            Page::Background => self.spawn(|| Done::Startup(startup::list(), startup::background_apps())),
            Page::Storage => self.drives = storage::drives(),
            Page::Display => {
                self.screen = display::screen(windows::Win32::Foundation::HWND(self.hwnd as _));
                self.brightness.refresh();
                // every mode of every screen: a few hundred driver calls, so on a worker
                self.spawn(|| { let m = sys::displaymode::monitors(); let modes = m.iter().map(|x| (x.device.clone(), sys::displaymode::modes(&x.device))).collect(); Done::Displays(m, modes) });
                self.read_power(&["adaptive"]);
            }
            Page::Network => { self.spawn(|| Done::Radios(network::radios())); self.spawn(|| Done::Wifi(sys::wifi::read())); }
            Page::Bluetooth => { self.spawn(|| Done::Radios(network::radios())); self.spawn(|| Done::Bt(sys::btdev::paired())); }
            Page::WinApps => self.spawn(|| Done::Installed(sys::installed::list())),
            Page::Notifications => { self.read_cfg("Taskbar"); self.taskbar_running = suite::taskbar_running(); self.spawn(|| Done::NotifApps(sys::notif::apps())); }
            Page::Time => if self.zones.is_empty() { self.spawn(|| Done::Zones(sys::timezone::list())); },
            Page::System => {
                self.drives = storage::drives();
                self.about = Some(about::read());
                if self.serial.is_empty() { self.spawn(|| Done::Serial(about::serial())); }
            }
            Page::Accounts | Page::WinUpdate => {}
            Page::Privacy => {}
            Page::Taskbar => { self.read_cfg("Taskbar"); self.islands = suite::features("GalaxyTaskbar").split_whitespace().any(|f| f == "islands-v1"); self.taskbar_running = suite::taskbar_running();
                self.taskbar_battery = suite::app("GalaxyTaskbar").is_some_and(|a| suite::at_least(&suite::version(a), (0, 3, 20))); }
            Page::Desktop => { self.read_cfg("Desktop"); self.desktop_features = suite::features("GalaxyDesktop"); self.desktop_running = suite::desktop_running();
                self.desktop_04 = suite::app("GalaxyDesktop").is_some_and(|a| suite::at_least(&suite::version(a), (0, 4, 0))); }
            Page::Sound => self.audio.refresh(),
            Page::Personalization => {
                self.perf.visual = sys::visual::EFFECTS.iter().filter_map(|e| sys::visual::get(e.id).map(|v| (e.id, v))).collect();
                self.spawn(|| Done::Wallpaper(sys::wallpaper::current()));
            }
            Page::Security => { self.defender_staged.clear(); self.spawn(|| Done::Defender(defender::status())); }
            Page::Apps => {
                self.read_cfg("Index");
                self.read_cfg("Messenger");
                self.index_refresh();
                self.update_status = suite::update_status();
                self.apps = suite::APPS.iter().map(|a| AppRow { stem: a.stem, installed: suite::installed(a), version: suite::version(a),
                    registered: suite::is_registered(a), autostart: suite::autostart_value(a).is_some() }).collect();
                self.taskbar_running = suite::taskbar_running();
                (self.backdrop, self.palette) = crate::ui::load_look();
            }
            Page::Device => {
                self.about = Some(about::read());
                self.battery = battery::Battery::open().map(|b| b.info());
                if about::samsung_pc() {
                    self.samsung_settings = sys::shell::samsung_settings();
                    let br = self.brightness.get().is_some();
                    self.brightness.refresh();
                    self.spawn(move || Done::Fn(about::components(br)));
                }
            }
            Page::Diet => {
                self.refresh_services();
                if let Some(p) = self.diet.preset { self.load_preset(p); }
            }
            Page::Changes => { let _ = self.journal.reload(); }
        }
    }

    /// Re-read another Cosmos app's settings file (the file is the truth, the app may have changed it).
    pub fn read_cfg(&mut self, app: &'static str) { self.cfgs.insert(app, sys::appcfg::read(app)); }

    /// Cosmos Index may have been updated, or its models downloaded, since the page was last open.
    fn index_refresh(&mut self) {
        if !suite::app("GalaxyIndex").is_some_and(suite::installed) { return; }
        if let Some(s) = sys::indexall::read() { self.index.status = s; }
        if !self.index.asked && self.index.job.is_none() { self.index.asked = true; self.spawn(|| Done::IndexModels(sys::indexall::models())); }
    }

    /// `--index-all start|pause|stop`
    pub fn index_send(&mut self, cmd: &'static str) {
        self.index.sent = Some((cmd, Instant::now(), self.index.status.clone()));
        self.spawn(move || Done::IndexCmd(sys::indexall::send(cmd)));
    }

    /// Download the missing AI models; indexing starts when they are there.
    pub fn index_download(&mut self, phone_data: bool) {
        if self.index.job.is_some() { return; }
        let mb = match self.index.models { Some(crate::pure::indexall::Models::Missing { download_mb }) => download_mb, _ => 0 };
        let (ctx, ctx2, tx) = (self.ctx.clone(), self.ctx.clone(), self.tx.clone());
        match sys::indexall::Job::start(mb, phone_data, move || ctx.request_repaint(), move |e| { let _ = tx.send(Done::IndexDownload(e)); ctx2.request_repaint(); }) {
            Ok(j) => { self.jobs += 1; self.index.job = Some(j); }
            Err(e) => self.say(e),
        }
    }

    fn index_downloaded(&mut self, end: sys::indexall::End) {
        use sys::indexall::End;
        self.index.job = None;
        // ask again: a part may have finished
        self.index.asked = true;
        self.spawn(|| Done::IndexModels(sys::indexall::models()));
        match end {
            End::Ok => { self.index.models = Some(crate::pure::indexall::Models::Installed); self.say("AI search is downloaded. Indexing starts now."); self.index_send("start"); }
            End::Cancelled => self.say("Download stopped. It continues from here next time."),
            End::Failed(e) => self.say(format!("The download didn't finish: {e}")),
            End::Metered => self.confirm = Some(Confirm { title: "Download on phone data?".into(),
                body: vec![match self.index.models { Some(crate::pure::indexall::Models::Missing { download_mb }) =>
                    format!("This PC is connected through a phone or mobile data. The download needs up to {}.", crate::pure::indexall::size_mb(download_mb)),
                    _ => "This PC is connected through a phone or mobile data.".into() }],
                admin: false, danger: false, button: "Download anyway".into(), act: Act::IndexPhoneData }),
        }
    }

    /// Current values of these power plan settings (both power sources).
    fn read_power(&mut self, keys: &[&str]) {
        for k in keys {
            let Some(s) = powercfg::setting(k) else { continue };
            for src in [powercfg::Source::Ac, powercfg::Source::Dc] {
                match powercfg::read(s, src) { Some(v) => { self.power.insert((s.key, src), v); } None => { self.power.remove(&(s.key, src)); } }
            }
        }
    }

    /// Change keys of a Cosmos app's settings file (journaled, written by a worker, then broadcast).
    /// The page shows the new value at once; the file is re-read when the write is done.
    pub fn cfg_set(&mut self, app: &'static str, key: &str, label: String, edits: &[(&str, Option<serde_json::Value>)]) {
        let page = match app { "Taskbar" => "Cosmos Taskbar", "Desktop" => "Cosmos Desktop", _ => "Cosmos Suite" };
        let Some(plan) = Plan::cfg(&format!("cfg:{app}:{key}"), page, label, app, edits) else {
            self.say("The app's settings file can't be read right now, so nothing was changed. Try again in a moment.");
            return;
        };
        if let Some(Some(v)) = self.cfgs.get_mut(app) {
            for (k, val) in edits { crate::pure::json_merge::set_path(v, &crate::pure::json_merge::path(k), val.clone()); }
        }
        self.change(plan, "");
    }

    /// The window came to the front: settings may have been changed in the apps themselves.
    pub fn on_focus(&mut self) {
        match self.page {
            Page::Taskbar => { self.read_cfg("Taskbar"); self.islands = suite::features("GalaxyTaskbar").split_whitespace().any(|f| f == "islands-v1"); },
            Page::Notifications => { self.read_cfg("Taskbar"); self.taskbar_running = suite::taskbar_running();
                self.taskbar_battery = suite::app("GalaxyTaskbar").is_some_and(|a| suite::at_least(&suite::version(a), (0, 3, 20))); }
            Page::Desktop => { self.read_cfg("Desktop"); self.desktop_features = suite::features("GalaxyDesktop"); },
            Page::Apps => { self.index_refresh(); self.read_cfg("Index"); self.read_cfg("Messenger"); self.update_status = suite::update_status(); }
            Page::Sound => self.audio.refresh(),
            // an uninstaller may have finished while we were in the background
            Page::WinApps => self.spawn(|| Done::Installed(sys::installed::list())),
            _ => {}
        }
    }

    /// `GalaxyStudio.SettingsChanged` arrived (bit = app id, see sys/appcfg.rs).
    fn on_settings_changed(&mut self, bits: u32) {
        use sys::appcfg::*;
        let any = |id: u32| bits & (1 | 1 << id) != 0;
        if any(ID_TASKBAR) { self.read_cfg("Taskbar"); }
        if any(ID_DESKTOP) { self.read_cfg("Desktop"); }
        if any(ID_INDEX) { self.read_cfg("Index"); }
        if any(ID_ALL) { self.read_cfg("Messenger"); }
        if any(ID_UPDATE) { self.update_status = suite::update_status(); }
        if any(ID_SUITE) { (self.backdrop, self.palette) = crate::ui::load_look(); self.remember_windows = galaxy_window_state::remember_enabled(); }
    }

    /// "Undo last change" (Change history page and the toast after a change).
    pub fn undo_last(&mut self) {
        match self.journal.last().map(|e| e.id) { Some(id) => self.undo(vec![id]), None => self.say("Nothing to undo.") }
    }

    /// Apply a display mode for now; the "Keep changes?" dialog saves or reverts it.
    pub fn try_mode(&mut self, device: String, old: [u32; 4], new: [u32; 4], label: String) {
        if old == new || self.pending_mode.is_some() { return; }
        let d = device.clone();
        self.pending_mode = Some(PendingMode { device, old, new, until: None, label });
        self.change_job(move || Done::ModeApplied(sys::displaymode::apply(&d, &new, false)));
    }

    /// Keep (save + journal) or revert the mode on trial.
    pub fn finish_mode(&mut self, keep: bool) {
        let Some(p) = self.pending_mode.take() else { return };
        let undo = vec![Change::DisplayMode { device: p.device.clone(), prev: p.old }];
        let no = keep.then(|| self.journal.record(&format!("display:{}", p.device), "Display", p.label, undo, false).err()).flatten();
        let keep = keep && no.is_none();
        let (dev, mode) = (p.device, if keep { p.new } else { p.old });
        self.change_job(move || Done::Msg(match (sys::displaymode::apply(&dev, &mode, true), no) {
            (Ok(()), Some(e)) => format!("Put back: the undo journal couldn't be written ({e})."),
            (Ok(()), None) if keep => "Kept. You can undo it any time.".into(), (Ok(()), None) => "Put back.".into(), (Err(e), _) => e }));
    }

    /// Windows' file dialog on its own thread (the window keeps drawing); the paths come back as `Done::Picked(tag, …)`.
    pub fn pick(&mut self, tag: &'static str, folder: bool, filter: crate::picker::Filter) {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.jobs += 1;
        let _ = std::thread::Builder::new().name("pick".into()).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
            let v = if folder { sys::shell::pick_folder() } else { crate::picker::windows_dialog(filter, false) };
            let _ = tx.send(Done::Picked(tag, v));
            ctx.request_repaint();
        });
    }

    fn refresh_services(&mut self) { self.spawn(|| Done::Services(sys::services::running())); }

    pub fn load_preset(&mut self, p: diet::Preset) {
        self.diet.preset = Some(p);
        self.diet.loading = true;
        self.spawn(move || { let t = Instant::now(); let v = diet::plan(p); Done::Plan(p, v, t.elapsed().as_secs_f32() * 1000.0) });
    }

    /// Apply one change: per-user changes right away, admin ones after the explanation dialog.
    pub fn change(&mut self, plan: Plan, why: &str) {
        if plan.admin() {
            self.confirm = Some(Confirm { title: plan.label.clone(), body: vec![why.to_string()], admin: true, danger: false,
                button: "Continue".into(), act: Act::Batch(vec![plan], false) });
        } else {
            self.run_batch(vec![plan], false);
        }
    }

    /// Record every plan in the journal *first*, then apply the batch on a worker.
    pub fn run_batch(&mut self, plans: Vec<Plan>, restore_point: bool) {
        let mut tickets: Vec<Option<Ticket>> = vec![];
        for p in &plans {
            if p.changes.is_empty() { tickets.push(None); continue; }
            match self.journal.record(&p.key, p.page, p.label.clone(), p.changes.clone(), true) {
                Ok(t) => tickets.push(Some(t)),
                Err(e) => {
                    self.journal.rollback(&tickets.into_iter().flatten().collect::<Vec<_>>());
                    self.say(format!("Nothing was changed: the undo journal couldn't be written ({e})."));
                    return;
                }
            }
        }
        let owner = self.hwnd;
        self.change_job(move || Done::Batch { res: actions::run_batch(&plans, restore_point, owner), tickets });
    }

    /// A slider changed something while it was dragged: note the value from before the drag.
    pub fn note_done(&mut self, key: &str, page: &str, label: String, change: Change) {
        if let Err(e) = self.journal.record(key, page, label, vec![change], false) { self.say(format!("Changed, but Undo couldn't be saved ({e}).")); }
    }

    /// A picture for the desktop was picked: read the present ones first, so Undo has them.
    pub fn choose_wallpaper(&mut self, path: String) {
        self.spawn(move || Done::WallpaperChosen(path, sys::wallpaper::current().map(|c| c.0)));
    }

    /// Undo entries; admin ones are explained first (unless that dialog was just accepted).
    pub fn undo(&mut self, ids: Vec<u64>) { self.undo_with(ids, false); }

    fn undo_with(&mut self, ids: Vec<u64>, confirmed: bool) {
        let entries: Vec<&Entry> = self.journal.entries.iter().filter(|e| ids.contains(&e.id) && !e.pending).collect();
        if entries.is_empty() { return; }
        if entries.iter().any(|e| e.admin()) && !confirmed {
            let n = entries.iter().filter(|e| e.admin()).count();
            self.confirm = Some(Confirm { title: if entries.len() == 1 { format!("Undo: {}", entries[0].label) } else { format!("Undo {} changes", entries.len()) },
                body: vec![format!("{n} of these were admin changes; putting them back needs one Windows permission prompt.")],
                admin: true, danger: false, button: "Undo".into(), act: Act::Undo(ids) });
            return;
        }
        let entries = self.journal.begin_undo(&ids);
        let owner = self.hwnd;
        self.change_job(move || Done::Undo(actions::run_undo(entries, owner)));
    }

    pub fn undo_key(&mut self, key: &str) {
        if let Some(id) = self.journal.find(key).map(|e| e.id) { self.undo(vec![id]); }
    }

    pub fn accept(&mut self, act: Act) {
        match act {
            Act::Batch(plans, rp) => self.run_batch(plans, rp),
            Act::Undo(ids) => self.undo_with(ids, true),
            Act::EndTask(pid) => match sys::procs::end(pid) { Ok(()) => self.say("Ended."), Err(e) => self.say(format!("Couldn't end it: {e}")) },
            Act::Clean(j) => {
                let f = self.junk.get(&j).cloned().unwrap_or_default();
                self.spawn(move || { let (freed, skipped) = storage::clean(j, &f); Done::Cleaned(j, freed, skipped) });
            }
            Act::RestartExplorer => self.spawn(|| Done::Msg(match diet::restart_explorer() { Ok(()) => "Explorer restarted.".into(), Err(e) => e })),
            Act::Launch(exe, args) => {
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                if let Err(e) = sys::shell::launch(&exe, &a) { self.say(format!("Couldn't start it: {e}")); }
            }
            Act::IndexPhoneData => self.index_download(true),
            Act::Forget(name, g) => self.spawn(move || Done::Msg(match sys::wifi::forget(&name, g) { Ok(()) => format!("Forgot {name}."), Err(e) => e })),
            Act::Unpair(id, name) => self.spawn(move || Done::Msg(match sys::btdev::remove(&id) { Ok(()) => format!("Removed {name}."), Err(e) => e })),
            Act::Uninstall(cmd) => match sys::installed::run_uninstaller(&cmd) { Ok(()) => self.say("The app's uninstaller is open. Follow its steps; come back and the list updates."), Err(e) => self.say(e) },
            Act::ClearSearchHistory => { crate::ui::clear_search_history(); self.say("Search history cleared."); }
        }
    }

    /// Drain finished background work.
    pub fn poll(&mut self) {
        while let Ok(d) = self.rx.try_recv() {
            self.jobs = self.jobs.saturating_sub(1);
            match d {
                Done::Batch { tickets, res } => {
                    match res {
                        Err(e) => {
                            self.journal.rollback(&tickets.into_iter().flatten().collect::<Vec<_>>());
                            self.say(if e == CANCELLED { "Cancelled. Nothing was changed.".to_string() } else { format!("Nothing was changed: {e}") });
                        }
                        Ok(out) => {
                            let (mut errs, mut undone, mut kept) = (vec![], vec![], false);
                            for (r, t) in out.into_iter().zip(tickets) {
                                match t {
                                    Some(t) if r.as_ref().is_some_and(|r| r.untouched) => undone.push(t),
                                    Some(t) => { self.journal.commit(&t); kept = true; }
                                    None => {}
                                }
                                if let Some(r) = r { errs.push(r.why); }
                            }
                            self.journal.rollback(&undone);
                            if errs.is_empty() { self.say("Done."); self.toast_undo = kept; }
                            else if errs.iter().all(|e| e == CANCELLED) { self.say(if kept { "The changes that need permission were cancelled. The others are done." } else { "Cancelled. Nothing was changed." }); }
                            else { self.say(format!("Some changes didn't apply: {}", listed(errs))); }
                        }
                    }
                    self.after_change();
                }
                Done::IndexModels(m) => { self.index.asked = false; if m.is_some() { self.index.models = m; } }
                Done::IndexCmd(r) => if let Err(e) = r { self.index.sent = None; self.say(e); },
                Done::IndexDownload(e) => self.index_downloaded(e),
                Done::Undo(out) => {
                    let (mut ok, mut failed, mut errs) = (vec![], vec![], vec![]);
                    for (e, err) in out { match err { None => ok.push(e), Some(x) => { failed.push(e); errs.push(x); } } }
                    self.journal.undone(&ok);
                    self.journal.undo_failed(&failed);
                    if errs.is_empty() { self.say("Put back."); }
                    else if errs.iter().all(|e| e == CANCELLED) { self.say(if ok.is_empty() { "Cancelled." } else { "The changes that need permission were cancelled. The others are put back." }); }
                    else { self.say(format!("Some changes couldn't be put back: {}", listed(errs))); }
                    self.after_change();
                }
                Done::WallpaperChosen(path, r) => match r {
                    Ok(prev) if !prev.is_empty() => crate::ui::set_wallpaper(self, &path, prev),
                    Ok(_) => self.say("Windows lists no screen for the wallpaper right now, so nothing was changed."),
                    Err(e) => self.say(format!("Nothing was changed: the present wallpaper couldn't be read ({e})")),
                },
                Done::Startup(s, b) => { self.startup = Some(s); self.bg_apps = b; }
                Done::Radios(r) => self.radios = Some(r),
                Done::Plan(p, v, ms) => {
                    self.perf_mon.op("diet_plan_ms", ms);
                    if self.diet.preset == Some(p) { self.diet.tweaks = Some(v); self.diet.loading = false; }
                    self.one_tap_ready();
                }
                Done::Junk(j, f) => { self.junk.insert(j, f); }
                Done::Cleaned(j, freed, skipped) => {
                    self.junk.remove(&j);
                    self.say(format!("{}: freed {}{}", j.name(), sys::shell::bytes(freed), if skipped > 0 { format!(", {skipped} files in use were skipped") } else { String::new() }));
                    self.drives = storage::drives();
                }
                Done::Measure(m) => {
                    self.diet.measuring = false;
                    let which = if self.diet.measures.before.is_none() { "before" } else { "after" };
                    self.perf_mon.log_measure(which, &m);
                    if which == "before" { self.diet.measures.before = Some(m); } else { self.diet.measures.after = Some(m); }
                    diet::save_measures(&self.diet.measures);
                    self.one_tap_ready();
                }
                Done::Defender(s) => self.defender = Some(s),
                Done::Fn(c) => self.fn_parts = Some(c),
                Done::Services(s) => self.diet.services = s,
                Done::Msg(m) => { self.say(m); if matches!(self.page, Page::Display | Page::Network | Page::Bluetooth) { self.refresh(); } }
                Done::Wallpaper(r) => match r { Ok(w) => self.wallpaper = Some(w), Err(e) => { self.wallpaper = Some((vec![], 4)); self.say(format!("Couldn't read the wallpaper: {e}")); } },
                Done::ModeApplied(r) => match r {
                    Ok(()) => if let Some(p) = &mut self.pending_mode { p.until = Some(Instant::now() + Duration::from_secs(15)); },
                    Err(e) => { self.pending_mode = None; self.say(format!("Not changed: {e}")); }
                },
                Done::Picked(tag, paths) => self.on_picked(tag, paths),
                Done::Displays(m, modes) => { self.monitors = m; self.modes = modes; }
                Done::Wifi(i) => self.wifi = Some(i),
                Done::Bt(d) => self.bt = Some(d),
                Done::Installed(l) => self.installed = Some(l),
                Done::NotifApps(l) => self.notif_apps = Some(l),
                Done::Zones(z) => self.zones = z,
                Done::Serial(s) => self.serial = s,
            }
        }
        // a second start with `--page` was handed over to this window
        if let Some(args) = sys::handover::take() {
            if let Some(p) = crate::pure::search::arg(&args, "--page").and_then(Page::parse) {
                self.search.clear();
                self.sub = None;
                self.open(p);
                self.point_at_args(&args);
            }
        }
        let bits = sys::appcfg::take_changed();
        if bits != 0 { self.on_settings_changed(bits); }
        // "Keep changes?" ran out: put the old mode back
        if self.pending_mode.as_ref().and_then(|p| p.until).is_some_and(|t| Instant::now() >= t) { self.finish_mode(false); }
    }

    /// A file or folder came back from a Windows dialog.
    fn on_picked(&mut self, tag: &'static str, paths: Vec<std::path::PathBuf>) {
        let Some(p) = paths.into_iter().next() else { return };
        let path = p.display().to_string();
        match tag {
            "wallpaper" => self.choose_wallpaper(path),
            "desktop_video" => self.cfg_set("Desktop", "wallpaper.video", "Cosmos Desktop video wallpaper chosen".into(),
                &[("wallpaper.video", Some(serde_json::json!(path))), ("wallpaper.mode", Some(serde_json::json!("Video")))]),
            "index_folder" => {
                self.read_cfg("Index");
                let Some(Some(v)) = self.cfgs.get("Index") else { self.say("Cosmos Index's settings file can't be read right now, so the folder wasn't added."); return };
                let mut list = sys::appcfg::get_strings(v, "doc_folders");
                if !list.iter().any(|x| x.eq_ignore_ascii_case(&path)) { list.push(path.clone()); }
                self.cfg_set("Index", "doc_folders", format!("Cosmos Index folder added: {path}"), &[("doc_folders", Some(serde_json::json!(list)))]);
            }
            _ => {}
        }
    }

    /// Re-read the page after a change (the system is the truth, not what we think we wrote).
    fn after_change(&mut self) {
        let look = crate::ui::load_look();
        if look != (self.backdrop, self.palette) { (self.backdrop, self.palette) = look; }
        let p = self.page;
        if p == Page::Diet { self.diet.tweaks = None; }
        self.refresh();
    }

    /// "Make it faster": the recommended Light plan with its default ticks, one confirmation.
    pub fn make_faster(&mut self) {
        self.diet.one_tap = true;
        if self.diet.measures.before.is_none() && !self.diet.measuring { self.measure(false); }
        if self.diet.preset != Some(diet::Preset::Light) || self.diet.tweaks.is_none() { self.diet.tweaks = None; self.load_preset(diet::Preset::Light); }
        self.one_tap_ready();
    }

    fn one_tap_ready(&mut self) {
        if !self.diet.one_tap || self.diet.measuring || self.diet.preset != Some(diet::Preset::Light) { return; }
        let Some(t) = &self.diet.tweaks else { return };
        self.diet.one_tap = false;
        let picked: Vec<&diet::Tweak> = t.iter().filter(|t| t.checked && t.blocked.is_none() && !t.done).collect();
        if picked.is_empty() { self.say("Already fast: nothing left to change in the recommended set."); return; }
        let mut groups: Vec<&str> = picked.iter().map(|t| t.group).collect();
        groups.dedup();
        let chosen: Vec<Plan> = picked.iter().map(|t| t.plan.clone()).collect();
        let rp = self.diet.restore_point;
        let mut body = vec![format!("{} small changes: {}.", chosen.len(), groups.join(", ").to_lowercase()),
            "Windows, security, Wi-Fi, sound, touch, the Fn keys and the Cosmos apps are never touched. Everything can be undone.".to_string()];
        if rp { body.push("A restore point is made first.".into()); }
        body.push("To see and untick each item, tap Cancel and then Review changes.".into());
        let admin = rp || chosen.iter().any(Plan::admin);
        self.confirm = Some(Confirm { title: "Make it faster?".into(), body, admin, danger: false, button: "Make it faster".into(), act: Act::Batch(chosen, rp) });
    }

    pub fn measure(&mut self, reset_before: bool) {
        if reset_before { self.diet.measures = diet::Measures::default(); }
        self.diet.measuring = true;
        self.spawn(|| Done::Measure(diet::measure()));
    }

    pub fn find_junk(&mut self) {
        for j in storage::Junk::ALL { self.spawn(move || Done::Junk(j, storage::find(j))); }
    }
}
