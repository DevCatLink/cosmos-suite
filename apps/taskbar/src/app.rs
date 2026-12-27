//! The running taskbar: owns the windows, the window list, status sources and settings, turns
//! Windows messages into state changes and bar actions into Windows calls.
//! Single UI thread; every redraw is caused by an event (input, hook, timer, notification).

use std::time::Instant;

use egui::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use crate::ffi::WM_MOUSELEAVE;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::appbar::{self, AppBar, Geo};
use crate::config::{Backdrop, Config, Pin, SearchAction, SuiteLook, TrayAction};
use crate::launcher::{Hit as IndexHit, Launcher};
use crate::gfx::Device;
use crate::hooks::{self, Hooks};
use crate::icons::Icons;
use crate::perf::Perf;
use crate::power::{self, Power};
use crate::status::{Clock, Net, Network, Volume};
use crate::surface::Surface;
use crate::tasks::Tasks;
use crate::ui::bar::{self, Action, Hit};
use crate::ui::menu::{self, Cmd, Entry, Menu};
use crate::ui::peek::{self, PeekAction};
use crate::ui::{self, ic};
use crate::{safety, shell};

pub const WM_APPBAR: u32 = WM_APP + 1;
pub const WM_REFRESH: u32 = WM_APP + 2;
pub const WM_ICONS: u32 = WM_APP + 3;
pub const WM_NET: u32 = WM_APP + 4;
pub const WM_VOLUME: u32 = WM_APP + 5;
/// From a second instance: open Settings.
pub const WM_CMD_SETTINGS: u32 = WM_APP + 6;
/// From `--restore` or the menu: quit (restores the Windows taskbar).
pub const WM_CMD_QUIT: u32 = WM_APP + 7;
/// Launcher worker finished (apps listed / index results).
pub const WM_LAUNCHER: u32 = WM_APP + 8;
pub const WM_LINK: u32 = WM_APP + 9;
pub const WM_WINNOTIF: u32 = WM_APP + 10;
/// Windows media session changed (Now Bar).
pub const WM_MEDIA: u32 = WM_APP + 11;
/// Control Center worker finished (radios, brightness, Bluetooth devices).
pub const WM_CONTROL: u32 = WM_APP + 13;
/// The wallpaper brightness was measured (frosted glass tint).
/// A window's flight out of its button has arrived; WPARAM 0: there was no picture to show.
pub const WM_FLOWN: u32 = WM_APP + 47;
pub const WM_GLASS: u32 = WM_APP + 34;
/// The Spotify Web API worker has news (connected, liked state).
pub const WM_SPOTIFY: u32 = WM_APP + 35;
/// The Start menu's data (shortcuts, recent files, account name) was loaded.
pub const WM_START_DATA: u32 = WM_APP + 36;
/// AppBar notifications for the simple bars on other monitors.
pub const WM_APPBAR2: u32 = WM_APP + 40;
/// New numbers for the Now Bar's performance item (sysload.rs).
pub const WM_LOAD: u32 = WM_APP + 41;

const T_CLOCK: usize = 1;
const T_HOVER: usize = 2;
const T_HIDE_PEEK: usize = 3;
const T_AUTOHIDE: usize = 4;
const T_TRAY_ENTER: usize = 5;
const T_REPLACE: usize = 6;
const T_PERF: usize = 7;
const T_QUERY: usize = 8;
const T_BANNER: usize = 9;
/// Half a second after a lone Win: is Windows' Start in front?
const T_WIN_CHECK: usize = 91;
/// Windows' Start or search came to the front without a press of Win reaching us: is it Start?
const T_STOCK: usize = 92;
/// A click on the bar is done: close the pop-up it wasn't meant for.
const T_BAR_CLICK: usize = 93;
const T_PANEL_DESTROY: usize = 10;
const HOTKEY_PANEL: i32 = 1;
const T_OSD: usize = 11;
const T_LIVE_EXPIRE: usize = 12;
const T_REHIDE: usize = 13;
const T_SELECT_IDLE: usize = 14;
const T_UPDATE: usize = 15;
const T_PANEL_REFOCUS: usize = 16;
/// Second look at a window restored from the bar (150 ms, then 400 ms).
const T_ACTIVATE: usize = 17;
/// A panel that loses the foreground this soon after opening gets it back once (see WM_ACTIVATE).
const PANEL_GRACE_MS: u128 = 400;
const HK_CONTROL: i32 = 6;
// shell mode hotkeys
const HK_FILES: i32 = 2;
const HK_DESKTOP: i32 = 3;
const HK_RUN: i32 = 4;
const HK_TASKMGR: i32 = 5;
const HK_SETTINGS: i32 = 7;
const HK_WINX: i32 = 8;
const HK_EMERGENCY: i32 = 9;
/// Shell mode: Win+A opens the Control Center (Explorer's quick settings aren't there).
const HK_WIN_A: i32 = 10;
/// Print, for when the keyboard hook misses it.
const HK_PRINT: i32 = 12;
/// Shell mode: Win+Shift+S starts the Snipping Tool's screen clip (Explorer normally does).
const HK_SNIP: i32 = 11;
/// Win+1 … Win+9: 21…29
const HK_NUM: i32 = 21;
/// Shell mode: start Cosmos Desktop if it didn't come up with the startup programs.
const T_SHELL_DESKTOP: usize = 18;
/// A Start menu folder changed: re-read the app list once things settle (installers write many files).
const T_APPS: usize = 19;
/// The panel lost the focus while a mouse button was held (maybe a file drag to its Quick Share
/// tile): check again until the button is up.
const T_PANEL_HELD: usize = 20;
/// Check the reserved strip against the work area again (see check_work_area).
const T_WORKAREA: usize = 21;
/// Look for full-screen apps again: a window may change its frame a moment after its size.
const T_FULL: usize = 22;
/// The Alt+Tab switcher is open.
const T_SWITCH: usize = 23;
/// The file search was still making its list: ask again.
const T_FILES: usize = 24;
const T_HUSH: usize = 25;
/// While a call rings: is it still in Windows' list?
const T_CALL: usize = 26;
const CALL_MAX_S: u64 = 60;
/// The search's row that switches the file search on.
const FIND_ON: &str = "find-on";

pub struct Windows { pub bar: HWND, pub guard: HWND, pub peek: HWND, pub menu: HWND, pub launcher: HWND, pub banner: HWND, pub start: HWND, pub switcher: HWND, pub tray: Option<HWND> }

#[path = "switcher.rs"]
mod switcher;

enum PeekKind { Tooltip(String), Preview { key: String, layout: peek::Layout, anchor: Rect } }

pub struct App {
    dev: Device,
    bar: Surface,
    peek: Surface,
    menu: Surface,
    settings: Option<Surface>,
    guard: HWND,
    appbar: AppBar,
    cfg: Config,
    look: SuiteLook,
    geo: Geo,
    tasks: Tasks,
    icons: Icons,
    hooks: Hooks,
    clock: Clock,
    power: Power,
    net: Net,
    network: Network,
    volume: Volume,
    vol: Option<(f32, bool)>,
    bar_state: bar::State,
    hover: Option<(Hit, Rect)>,
    peek_kind: Option<PeekKind>,
    switcher: switcher::Switcher,
    thumbs: Vec<isize>,
    menu_open: Option<Menu>,
    /// Auto-hide slide: 0 = hidden below the screen, 1 = shown.
    slide: f32,
    slide_anim: Option<(f32, f32, Instant)>,
    fullscreen: bool,
    /// Full-screen changes written to the log (only the first ones).
    full_logs: u32,
    select_logs: u32,
    min_logs: u32,
    print_key: bool,
    print_refused: bool,
    fly_logs: u32,
    /// The last one: window, minimized, when.
    flown: Vec<(isize, bool, Instant)>,
    taskbar_created: u32,
    started: Instant,
    select_exe: Option<String>,
    perf: Option<Perf>,
    launch: Surface,
    launcher: Launcher,
    launcher_open: bool,
    query: String,
    focus_query: bool,
    /// The search panel was opened from the bar's search box: the text shows in the box.
    search_pill: bool,
    /// Caret and selection end in the query (characters), drawn by the bar.
    search_cursor: (usize, usize),
    /// What was opened from the search lately.
    recent_search: crate::search_recent::Recent,
    /// Another program registered Alt+Space (e.g. PowerToys Run): hint in Settings.
    alt_space_conflict: bool,
    query_gen: u64,
    search_sel: usize,
    /// Cosmos Update: apps with a downloaded update waiting.
    updates: Vec<crate::updates::ReadyApp>,
    /// What clicking the banner does: None = open notifications, Some(module) = restart it.
    banner_restart: Option<usize>,
    started_ok: bool,
    /// Frosted glass state last applied: (on, bar uses the window accent, tint alpha byte).
    glass_state: Option<(bool, bool, u8)>,
    host_glass: bool,
    /// Cosmos Record (hosted): last known state, refreshed on WM_RECORD.
    rec: Option<crate::recordhost::RecordState>,
    index: IndexState,
    /// Files by name for the search: their query's generation and what came.
    files_gen: u64,
    files: Result<crate::launcher::Files, crate::launcher::FindError>,
    hits: Vec<IndexHit>,
    link: crate::link::Link,
    winn: crate::winnotif::WinNotifs,
    panel: Option<Surface>,
    panel_open: bool,
    /// When the panel was opened, and whether it already took the foreground back once.
    panel_opened: Instant,
    panel_refocused: bool,
    /// Control Center: window height that fits its content (points), measured each frame.
    cc_height: f32,
    /// How much taller the Control Center is while the Sound popup needs it: now, from, to, since.
    cc_grow: (f32, f32, f32, Instant),
    /// Windows account picture path (looked up once) for the Control Center header.
    account_pic: Option<Option<String>>,
    panel_state: ui::panel::State,
    banner: Surface,
    banner_item: Option<(String, bool, String, String)>,
    toast: Option<String>,
    /// Text describing the panel hotkey actually registered.
    pub panel_hotkey: &'static str,
    /// Our notification center replaces Windows' right now.
    own_notifications: bool,
    /// The Windows notification the banner shows (a click opens it).
    banner_win: Option<u32>,
    /// The banner is a ringing call in Messenger; since when.
    call: Option<(crate::toast_logic::Call, Instant)>,
    tray_hwnd: Option<HWND>,
    tray_open: bool,
    /// How often "Explorer showed its taskbar" was logged in this run.
    tray_logs: u32,
    /// Where the tray flyout is anchored on the bar, and for how many icons it was sized.
    tray_place: (Rect, usize),
    osd: Option<(&'static str, String, Option<f32>)>,
    /// Windows minimized by Win+D in shell mode (restored by the next Win+D).
    desktop_shown: Vec<isize>,
    touch: bool,
    live: Vec<crate::nowbar::Activity>,
    win_media: crate::nowbar::MediaWatch,
    now_visible: crate::nowbar::Visible,
    /// The lock-screen widget; None while it isn't in use.
    lockbar: Option<crate::lockbar::Publisher>,
    now_sel: usize,
    /// The PC is locked / its screen is off: nothing is measured.
    locked: bool,
    screen_off: bool,
    /// The open list in Cosmos Music's card, and the card's height (a change places it anew).
    now_expand: ui::nowbar::Expand,
    now_h: f32,
    /// The item chosen by hand (see `now_key`): it stays chosen when others come, go or change places.
    now_pick: Option<String>,
    /// The players that were playing.
    now_playing: Vec<String>,
    now_replace: bool,
    /// When the browser's volume was last asked for (while its card is open).
    web_volume_at: Instant,
    /// The card's height on its way: from, to, since when (a list opened, the queue ended).
    now_grow: (f32, f32, Instant),
    now_open: bool,
    now_dismissed: std::collections::HashSet<String>,
    control: crate::control::Control,
    cc_state: ui::control::State,
    panel_mode: PanelMode,
    networks: Vec<crate::control::WifiNet>,
    dark: bool,
    battery: crate::control::Battery,
    /// Hover popup motion: window glide (from, to, start) and thumbnail crossfade
    /// (start, outgoing thumbnails, closing).
    peek_glide: Option<(RECT, RECT, Instant)>,
    peek_fade: Option<(Instant, Vec<isize>, bool)>,
    peek_alpha: f32,
    /// Until when the first ABM_SETPOS may wait for the Windows taskbar to release its strip.
    appbar_settle: Option<Instant>,
    /// Search panel card height (points) that fits its content, measured each frame.
    search_h: f32,
    /// A window restored from the bar, waiting for its second look (second = the last one).
    activating: Option<(shell::Restore, bool)>,
    /// The Sound popup's data and when it was read (refreshed every 1.5 s while open).
    sound_view: Option<(ui::control::SoundView, Instant)>,
    /// The Sound popup was open in the last frame (see buds.rs).
    buds_open: bool,
    /// When the Bluetooth popup last re-read devices and battery levels.
    bt_read: Instant,
    /// Attempts to get the work area to match the reserved strip (see check_work_area).
    wa_tries: u8,
    /// A second look is on its way (T_WORKAREA): don't escalate before it.
    wa_wait: bool,
    /// Windows wouldn't reserve the strip with our hidden-icons window around: do without it.
    no_tray_host: bool,
    /// Simple bars on the other monitors (none with a single screen).
    others: Vec<crate::secondary::SecBar>,
    /// The monitor whose simple bar opened the current popup (None = the full bar).
    popup_host: Option<isize>,
    /// Cosmos Display's state for the Control Center popup (read when it opens).
    display_view: Option<ui::control::DisplayView>,
    /// When the second screen's status was read; when its monitors were; a switch just pressed
    /// (Cosmos Display needs a moment to report it).
    display_read: Instant,
    monitors_read: Option<Instant>,
    display_want: Option<(Instant, bool)>,
    /// Notification panel height (points): (shown now, animating from, to, start).
    notif_h: (f32, f32, f32, Instant),
    /// The Cosmos Start menu.
    start: Surface,
    start_open: bool,
    /// The simple bar's monitor Cosmos Start is open on (None = the full bar's).
    start_host: Option<isize>,
    /// Who was in front when Cosmos Start opened, and whether that was a full-screen app: it gets
    /// the keyboard back when Start closes without opening something.
    start_prev: Option<(isize, bool)>,
    /// The last window in front that is neither ours nor Windows' Start, and whether it was full-screen.
    last_front: Option<(isize, bool)>,
    /// When Win last reached us, when Start last closed, how often T_STOCK looked.
    win_tapped: Option<Instant>,
    start_closed: Option<Instant>,
    stock_looks: u32,
    /// When a pop-up last opened, and when a button last went down on a bar.
    popup_opened: Instant,
    bar_pressed: Option<Instant>,
    /// A press outside the panel is still held (a file on its way to the panel's tile?).
    panel_outside: bool,
    start_state: ui::start::State,
    /// The height of Cosmos Start's window, its card's on the way (from, to, since when), and where it stands.
    start_h: f32,
    start_grow: (f32, f32, Instant),
    start_anchor: Rect,
    start_page_h: f32,
    start_data: crate::startmenu::StartData,
    start_loaded_at: Option<Instant>,
    /// "GalaxyStudio.SettingsChanged" (broadcast by Cosmos Settings after it edited our settings.json).
    settings_msg: u32,
    /// Spotify Web API (the heart on the Now Bar card).
    spotify: crate::spotify::Spotify,
    /// The Spotify title last looked up.
    spotify_title: String,
    /// Album-art textures on the GPU: (art key, thumb texture id, background texture id), ≤ 4.
    art_tex: Vec<(u64, u64, u64)>,
    art_next: u64,
    /// Now Bar pill colour cross-fade: from, to, start.
    /// Now Bar card morph: when it started, opening (else closing); pill and card rects in the
    /// card window (points).
    now_morph: (Instant, bool),
    now_geom: (Rect, Rect, usize, usize),
}

/// What the right-side panel shows: notifications (clock), Control Center (status icons), or both.
#[derive(Clone, Copy, PartialEq, Debug)]
enum PanelMode { Notifications, Control, Both }

#[derive(PartialEq)]
enum IndexState { Idle, Searching, Error(String), Done }

/// The monitor under a screen point (full rect).
fn monitor_at(pt: windows::Win32::Foundation::POINT) -> RECT {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut mi); }
    mi.rcMonitor
}

fn rect_px(r: Rect, s: f32) -> RECT {
    RECT { left: (r.left() * s).round() as i32, top: (r.top() * s).round() as i32, right: (r.right() * s).round() as i32, bottom: (r.bottom() * s).round() as i32 }
}

/// Windows 11 materials and corners for one of our windows.
pub fn apply_backdrop(hwnd: HWND, b: Option<Backdrop>, round: bool, extend: bool) {
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let t = match b { Some(Backdrop::Mica) => DWMSBT_MAINWINDOW, Some(Backdrop::Acrylic) => DWMSBT_TRANSIENTWINDOW, _ => DWMSBT_NONE };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &t as *const _ as _, 4);
        let c = if round { DWMWCP_ROUND } else { DWMWCP_DONOTROUND };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
        if extend {
            // a frameless popup only gets the material where the frame is: extend it over everything
            let v = if b.is_some_and(|b| b != Backdrop::Solid) { -1 } else { 0 };
            let m = crate::ffi::MARGINS { left: v, right: v, top: v, bottom: v };
            let _ = crate::ffi::DwmExtendFrameIntoClientArea(hwnd, &m);
        }
    }
}

/// The Windows account picture (largest available size) for the Control Center header.
fn account_picture() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let sid = crate::launcher::user_sid()?;
    let key = windows::core::HSTRING::from(format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{sid}"));
    for v in ["Image192", "Image96", "Image448", "Image64"] {
        let mut buf = [0u16; 520];
        let mut n = (buf.len() * 2) as u32;
        let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, &key, &windows::core::HSTRING::from(v), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) }.is_ok();
        if ok {
            let s = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]);
            if std::path::Path::new(&s).is_file() { return Some(s); }
        }
    }
    None
}

/// Win+N if Windows lets us have it (not while Explorer owns it), else Ctrl+Alt+N.
fn register_panel_hotkey(bar: HWND) -> &'static str {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        if RegisterHotKey(Some(bar), HOTKEY_PANEL, MOD_WIN | MOD_NOREPEAT, 'N' as u32).is_ok() { return "Win+N"; }
        if RegisterHotKey(Some(bar), HOTKEY_PANEL, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'N' as u32).is_ok() { return "Ctrl+Alt+N"; }
    }
    "clock only"
}

/// Shell mode only (Explorer owns these otherwise): Win+E, Win+D, Win+R, Ctrl+Shift+Esc.
fn register_shell_hotkeys(bar: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        let _ = RegisterHotKey(Some(bar), HK_FILES, MOD_WIN | MOD_NOREPEAT, 'E' as u32);
        let _ = RegisterHotKey(Some(bar), HK_DESKTOP, MOD_WIN | MOD_NOREPEAT, 'D' as u32);
        let _ = RegisterHotKey(Some(bar), HK_RUN, MOD_WIN | MOD_NOREPEAT, 'R' as u32);
        let _ = RegisterHotKey(Some(bar), HK_TASKMGR, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_ESCAPE.0 as u32);
        let _ = RegisterHotKey(Some(bar), HK_SETTINGS, MOD_WIN | MOD_NOREPEAT, 'I' as u32);
        let _ = RegisterHotKey(Some(bar), HK_WINX, MOD_WIN | MOD_NOREPEAT, 'X' as u32);
        // emergency: Explorer as the shell for this session
        let _ = RegisterHotKey(Some(bar), HK_EMERGENCY, MOD_CONTROL | MOD_SHIFT | MOD_ALT | MOD_NOREPEAT, 'E' as u32);
        for n in 1..=9u32 { let _ = RegisterHotKey(Some(bar), HK_NUM + n as i32 - 1, MOD_WIN | MOD_NOREPEAT, '0' as u32 + n); }
        let _ = RegisterHotKey(Some(bar), HK_WIN_A, MOD_WIN | MOD_NOREPEAT, 'A' as u32);
        // only if nothing else owns it (then Windows' own Win+Shift+S keeps working)
        let snip = RegisterHotKey(Some(bar), HK_SNIP, MOD_WIN | MOD_SHIFT | MOD_NOREPEAT, 'S' as u32).is_ok();
        crate::modules::log(&format!("shell: Win+Shift+S {}", if snip { "starts the screen clip from the bar" } else { "stays with Windows" }));
        // (Win+L is the system's own and always locks; Win+V and Win+. stay with Windows)
    }
    crate::modules::log("shell: Win+E/D/R/I/X/A, Win+1…9, Ctrl+Shift+Esc and Ctrl+Shift+Alt+E (emergency Explorer) registered");
}

/// Windows' "Animation effects" setting (off = instant popups, no glide or fade).
/// Measure the wallpaper's brightness off the UI thread; brighter = more tint for readable text.
fn measure_wallpaper(bar: HWND) {
    let b = bar.0 as isize;
    let _ = std::thread::Builder::new().name("glass-wallpaper".into()).spawn(move || {
        crate::power::eco_thread();
        let l = crate::glass::wallpaper_luminance().unwrap_or(0.3);
        ui::set_boost((l - 0.45) / 0.4);
        unsafe { let _ = PostMessageW(Some(HWND(b as _)), WM_GLASS, WPARAM(0), LPARAM(0)); }
    });
}

pub(crate) fn animations_on() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    on.as_bool()
}

fn set_timer(h: HWND, id: usize, ms: u32) { unsafe { SetTimer(Some(h), id, ms, None); } }
fn kill_timer(h: HWND, id: usize) { unsafe { let _ = KillTimer(Some(h), id); } }

impl App {
    pub fn new(w: Windows, started: Instant) -> Result<Self, String> {
        crate::keys::start_thread();
        let dev = Device::new().map_err(|e| format!("Direct3D: {e}"))?;
        let mut steps = vec![("Direct3D", started.elapsed().as_millis())];
        let look = SuiteLook::load();
        ui::set_palette(look.palette_index());
        // (the floating bar keeps its composition backdrop too: see glass_bar)
        let mut bar = Surface::make_glass_surface(&dev, w.bar, "bar", true)?;
        // the bar's transparent margins catch clicks flung at the screen edge: never cut it
        bar.clip_to_card = false;
        let peek = Surface::make_glass_surface(&dev, w.peek, "peek", false)?;
        let menu = Surface::make_glass_surface(&dev, w.menu, "menu", true)?;
        let launch = Surface::make_glass_surface(&dev, w.launcher, "search", true)?;
        let mut banner = Surface::make_glass_surface(&dev, w.banner, "banner", false)?;
        banner.live_blur = true;
        let start = Surface::make_glass_surface(&dev, w.start, "start", true)?;
        let switcher = switcher::Switcher::new(Surface::make_glass_surface(&dev, w.switcher, "switcher", false)?);
        steps.push(("windows", started.elapsed().as_millis()));
        let cfg = Config::load();
        if cfg.safe_mode { crate::modules::set_safe(); }
        ui::set_accent_white(!cfg.accent.eq_ignore_ascii_case("blue"));
        let hooks = Hooks::install(w.bar, WM_REFRESH);
        power::register_notifications(w.bar);
        crate::perfmode::watch(w.bar, WM_CONTROL);
        crate::kblight::watch(w.bar, WM_CONTROL);
        crate::sysload::init(w.bar, WM_LOAD);
        let mut app = App {
            appbar: AppBar::new(w.bar, WM_APPBAR),
            icons: Icons::new(w.bar, WM_ICONS),
            network: Network::new(w.bar, WM_NET),
            volume: Volume::new(WM_VOLUME),
            dev, bar, peek, menu, settings: None, guard: w.guard, cfg, look, geo: Geo::default(),
            tasks: Tasks::default(), hooks, clock: Clock::now(), power: power::read(), net: Net::Offline, vol: None,
            bar_state: Default::default(), hover: None, peek_kind: None, switcher, thumbs: Vec::new(), menu_open: None,
            slide: 1.0, slide_anim: None, fullscreen: false, full_logs: 0, select_logs: 0, min_logs: 0, print_key: false, print_refused: false, fly_logs: 0, flown: Vec::new(),
            taskbar_created: unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) },
            started: Instant::now(),
            select_exe: crate::config::sibling_exe("GalaxySelect").map(|p| p.to_string_lossy().to_string()),
            perf: if Perf::enabled() { Perf::new(started) } else { None },
            launcher: Launcher::new(w.bar, WM_LAUNCHER),
            launch, launcher_open: false, query: String::new(), focus_query: false, search_pill: false, search_cursor: (0, 0), recent_search: Default::default(), alt_space_conflict: false, query_gen: 0, search_sel: 0, updates: crate::updates::ready(), banner_restart: None, started_ok: false, rec: None, glass_state: None, host_glass: false, index: IndexState::Idle, files_gen: 0, files: Ok(Default::default()), hits: Vec::new(),
            link: crate::link::Link::start(w.bar, WM_LINK),
            winn: crate::winnotif::WinNotifs::start(w.bar, WM_WINNOTIF),
            panel: None, panel_open: false, panel_opened: Instant::now(), panel_refocused: false, cc_height: 520.0, cc_grow: (0.0, 0.0, 0.0, Instant::now()), account_pic: None, panel_state: Default::default(), banner, banner_item: None, toast: None,
            panel_hotkey: register_panel_hotkey(w.bar), own_notifications: false, banner_win: None, call: None,
            tray_hwnd: w.tray, tray_open: false, tray_logs: 0, tray_place: (Rect::NOTHING, 0), osd: None, desktop_shown: Vec::new(),
            touch: unsafe { GetSystemMetrics(SM_MAXIMUMTOUCHES) } > 0,
            control: crate::control::Control::start(w.bar, WM_CONTROL), cc_state: Default::default(), panel_mode: PanelMode::Notifications,
            networks: Vec::new(), dark: crate::control::dark_mode(), battery: Default::default(),
            peek_glide: None, peek_fade: None, peek_alpha: 1.0, appbar_settle: Some(Instant::now() + std::time::Duration::from_secs(3)), search_h: 360.0, activating: None,
            notif_h: (420.0, 420.0, 420.0, Instant::now()), display_view: None, display_read: Instant::now(), monitors_read: Some(Instant::now()), display_want: None, sound_view: None, buds_open: false, bt_read: Instant::now(), others: Vec::new(), popup_host: None, wa_tries: 0, wa_wait: false, no_tray_host: false,
            start, start_open: false, start_host: None, start_prev: None, last_front: None, win_tapped: None, start_closed: None, stock_looks: 0, popup_opened: Instant::now(), bar_pressed: None, panel_outside: false, start_h: 560.0, start_grow: (560.0, 560.0, Instant::now()), start_anchor: Rect::NOTHING, start_page_h: 560.0, start_state: Default::default(), start_data: crate::startmenu::StartData::new(), start_loaded_at: None,
            settings_msg: unsafe { RegisterWindowMessageW(windows::core::w!("GalaxyStudio.SettingsChanged")) },
            spotify: crate::spotify::Spotify::start(w.bar, WM_SPOTIFY), spotify_title: String::new(), art_tex: Vec::new(), art_next: 1 << 60,
            now_morph: (Instant::now(), false), now_geom: (Rect::NOTHING, Rect::NOTHING, 0, 0),
            live: Vec::new(), lockbar: None, now_visible: crate::nowbar::Visible::new(), win_media: crate::nowbar::watch_media(w.bar, WM_MEDIA), now_sel: 0, locked: false, screen_off: false, now_expand: Default::default(), now_h: 0.0, now_pick: None, now_playing: Vec::new(), now_replace: false, web_volume_at: Instant::now(), now_grow: (0.0, 0.0, Instant::now()), now_open: false, now_dismissed: Default::default(),
        };
        steps.push(("parts", started.elapsed().as_millis()));
        app.on_live_changed();
        // the Start-menu app list (icons for the Now Bar's players, search); no Index server
        app.launcher.load_apps_only();
        app.recent_search = crate::search_recent::Recent::load(&app.cfg.recent);
        app.cc_state.expanded = app.cfg.cc_expanded;
        app.panel_state.cal_expanded = !app.cfg.calendar_collapsed;
        app.probe_alt_space();
        // blur: composition on this thread and the wallpaper's brightness
        app.host_glass = crate::glass::init();
        measure_wallpaper(w.bar);
        app.update_glass();
        steps.push(("glass", started.elapsed().as_millis()));
        // hosted modules: their own "start with Windows" entries would start second copies
        if app.cfg.host_select && cfg!(feature = "select") { crate::modules::take_over_autostart("Cosmos Select"); }
        if app.cfg.host_share && cfg!(feature = "share") && !crate::modules::safe() {
            crate::modules::take_over_autostart("Cosmos Share");
            crate::sharehost::start(w.bar);
        }
        if app.cfg.host_record && cfg!(feature = "record") && !crate::modules::safe() {
            crate::modules::take_over_autostart("Cosmos Record");
            crate::recordhost::start(w.bar);
        }
        crate::modules::set_bar(w.bar);
        if !crate::modules::safe() { crate::updates::maybe_check(w.bar); }
        set_timer(w.bar, T_UPDATE, 6 * 3_600_000); // the rules allow at most one check a day
        if crate::shellmode::active() {
            register_shell_hotkeys(w.bar);
            crate::snap::start();
            // nobody else starts the startup programs without Explorer
            crate::startup::run_once_per_sign_in();
            // (as soon as the bar is drawn: until then there are no icons and widgets)
            set_timer(w.bar, T_SHELL_DESKTOP, 1000);
        }
        steps.push(("modules", started.elapsed().as_millis()));
        app.register_control_hotkey();
        safety::remove_center_policy();
        app.apply_notifications();
        crate::modules::log(&format!("taskbar: version {}", env!("CARGO_PKG_VERSION")));
        crate::flight::heal();
        steps.push(("notifications", started.elapsed().as_millis()));
        app.configure_keys();
        steps.push(("keys", started.elapsed().as_millis()));
        // right after a sign-in Windows' network parts can take seconds to answer: the bar comes
        // first, its Wi-Fi symbol a moment later
        if crate::shellmode::active() { crate::status::read_soon(); } else { app.net = app.network.read(); }
        app.vol = app.volume.read();
        app.apply_windows_taskbar();
        app.place();
        app.rebuild();
        crate::shellmode::check_shell_value();
        set_timer(app.bar.hwnd, T_CLOCK, Clock::ms_to_next_minute());
        if app.perf.is_some() { set_timer(app.bar.hwnd, T_PERF, 1000); }
        steps.push(("rest", started.elapsed().as_millis()));
        if crate::shellmode::active() { crate::modules::log(&format!("shell: taskbar loaded, ms since its start: {}", steps.iter().map(|(n, t)| format!("{n} {t}")).collect::<Vec<_>>().join(", "))); }
        Ok(app)
    }

    fn configure_keys(&self) {
        crate::keys::set_extra(self.cfg.select_key.filter(|_| self.select_available()));
        crate::keys::configure(self.bar.hwnd, self.cfg.rctrl_select && self.select_available(), self.cfg.print_select && self.select_available(), crate::keys::logging(), self.cfg.alt_space, self.cfg.galaxy_start, self.own_notifications && self.panel_hotkey != "Win+N", self.cfg.alt_tab);
    }

    /// Our banners and list instead of Windows': only while we can really read Windows' list, so
    /// no notification can get lost. Called at start, when the access is known and on changes.
    fn apply_notifications(&mut self) {
        let on = self.cfg.disable_windows_center && self.cfg.notification_panel && self.winn.allowed();
        if on {
            crate::wintoast::enable();
            // (also later: Windows' or Cosmos Settings' switch may be turned off while we run)
            if safety::turn_on_toasts() { crate::modules::log("notifications: Windows' main switch was off; on while Cosmos Taskbar runs"); self.winn.refresh(); }
        }
        if on == self.own_notifications { return; }
        self.own_notifications = on;
        if on { crate::modules::log(&format!("notifications: ours replace Windows' (Windows' setting {})", crate::winnotif::windows_setting())); }
        else { safety::restore_windows_notifications(); }
        self.configure_keys();
    }

    /// The shortcut that opens our notification center, for Settings.
    fn panel_shortcut(&self) -> &'static str { if self.own_notifications { "Win+N" } else { self.panel_hotkey } }

    /// Does another program own Alt+Space as a hotkey? (Ours is in the keyboard hook, which runs
    /// first, so we still win; Settings says so once.)
    fn probe_alt_space(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        const PROBE: i32 = 90;
        unsafe {
            if RegisterHotKey(Some(self.bar.hwnd), PROBE, MOD_ALT | MOD_NOREPEAT, VK_SPACE.0 as u32).is_ok() {
                let _ = UnregisterHotKey(Some(self.bar.hwnd), PROBE);
            } else {
                self.alt_space_conflict = true;
                crate::modules::log("keys: another program has Alt+Space as a hotkey (PowerToys Run?); Left Alt+Space still opens Cosmos search first");
            }
        }
    }

    fn own(&self) -> Vec<HWND> {
        let mut v = vec![self.bar.hwnd, self.peek.hwnd, self.menu.hwnd, self.guard, self.launch.hwnd, self.start.hwnd, self.switcher.hwnd()];
        if let Some(s) = &self.settings { v.push(s.hwnd); }
        v.extend(self.others.iter().map(|b| b.hwnd()));
        v
    }

    fn apply_windows_taskbar(&self) {
        crate::hang::mark("apply_windows_taskbar");
        if crate::shellmode::active() { return; } // there is no Windows taskbar to hide
        // auto-hide keeps the work area ours; hiding the windows stops the edge pop-up
        if self.cfg.hide_windows_taskbar { safety::hide_stock_taskbar(); safety::hide_tray_windows(); } else { safety::restore_stock_taskbar(false); }
        // with Windows' taskbar gone, its hidden icons are ours to show
        crate::trayhost::set(self.cfg.hide_windows_taskbar && !self.no_tray_host, self.bar.hwnd);
    }

    // ------------------------------------------------------------------ placement

    fn material(&self) -> bool { self.look.backdrop != Backdrop::Solid && !ui::glass_on() }

    /// Frosted glass on or off (Settings switch, Transparency effects, Battery saver) and the
    /// bar's blur. Cheap; called at start, on setting/power changes and once a minute.
    fn update_glass(&mut self) {
        crate::glass::set_method(crate::glass::Method::parse(&self.cfg.glass_popup));
        ui::set_tint_override(self.cfg.glass_tint.filter(|t| t.is_finite()));
        // the accent methods don't need Windows.UI.Composition, only the host backdrop does
        let comp_ok = self.host_glass || matches!(crate::glass::method(), crate::glass::Method::Accent | crate::glass::Method::BlurBehind);
        let on = self.cfg.frosted && comp_ok && !crate::glass::broken() && crate::glass::transparency_on() && !crate::glass::battery_saver() && !power::saving();
        let floating = self.cfg.shape == crate::config::Shape::Floating;
        let accent = match self.cfg.glass_bar.as_str() { "accent" => true, "backdrop" => false, _ => !floating };
        let a = (ui::tint_alpha(ui::Level::Bar) * 255.0) as u8;
        let state = (on, accent, a);
        if self.glass_state == Some(state) { return; }
        let was_on = self.glass_state.is_some_and(|s| s.0);
        self.glass_state = Some(state);
        ui::set_glass(on, accent);
        self.bar.allow_backdrop = on && !accent;
        if !(on && accent) || was_on != on { crate::glass::set_accent(self.bar.hwnd, None); }
        let bar_ok = !(on && accent) || crate::glass::set_accent(self.bar.hwnd, Some(((a as u32) << 24) | 0x000B_0B0F));
        if !bar_ok {
            crate::modules::log("Frosted glass: the bar's acrylic accent is unavailable; using the composition backdrop");
            self.bar.allow_backdrop = true;
            ui::set_glass(on, false);
        }
        self.glass_others();
        crate::modules::log(&format!("glass: bar method={} tint={:.2} ok={bar_ok} (popups: {}{})",
            if !on { "solid" } else if accent && bar_ok { "accent" } else { "hostbackdrop" }, a as f32 / 255.0, crate::glass::method().name(),
            self.cfg.glass_tint.map(|t| format!(", glass_tint override {t:.2}")).unwrap_or_default()));
        if was_on != on {
            for s in [&mut self.bar, &mut self.peek, &mut self.menu, &mut self.launch, &mut self.start, &mut self.banner, self.switcher.surface()] { crate::ui::apply_visuals(&s.ctx); s.request(); }
            if let Some(p) = &mut self.panel { crate::ui::apply_visuals(&p.ctx); p.request(); }
            self.place();
        }
        self.bar.request();
    }

    /// Lay out and position the bar, its edge guard and the reserved strip.
    fn place(&mut self) {
        crate::hang::mark("place");
        let mon = appbar::primary_monitor();
        let scale = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.bar.hwnd) }.max(96) as f32 / 96.0;
        let geo = appbar::compute(&self.cfg, self.material(), mon, scale);
        let reserve = if self.cfg.autohide { 0 } else { geo.reserve };
        let bottom = if crate::shellmode::active() {
            crate::shellmode::set_work_area(RECT { bottom: mon.bottom - reserve, ..mon });
            mon.bottom
        } else if self.settle_appbar(mon, reserve) {
            // the Windows taskbar hasn't let go of the bottom edge yet: place the bar without
            // reserving anything and try again shortly (see settle_appbar)
            mon.bottom
        } else {
            let b = self.appbar.set_pos(mon, reserve);
            self.check_work_area(b - reserve, reserve);
            b
        };
        let dy = if self.cfg.autohide { 0 } else { bottom - mon.bottom };
        let mut win = geo.win;
        win.top += dy;
        win.bottom += dy;
        // auto-hide slides the whole window below the screen edge
        let off = ((1.0 - self.slide) * (mon.bottom - win.top) as f32).round() as i32;
        let material = if self.material() { Some(self.look.backdrop) } else { None };
        if !ui::glass_on() || self.glass_state.is_none() { apply_backdrop(self.bar.hwnd, if geo.material { material } else { None }, geo.material && geo.floating, true); }
        else { apply_backdrop(self.bar.hwnd, None, false, true); }
        unsafe {
            // full-screen apps (games, F11 video, streams): drop below them, come back after
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let z = if self.fullscreen { HWND_BOTTOM } else { HWND_TOPMOST };
            // the guard catches the screen's bottom pixel row so the hidden Windows taskbar
            // doesn't pop up there, and reveals ours in auto-hide mode
            let _ = SetWindowPos(self.guard, Some(z), mon.left, mon.bottom - 2, mon.right - mon.left, 2, flags);
            let _ = SetWindowPos(self.bar.hwnd, Some(z), win.left, win.top + off, win.right - win.left, win.bottom - win.top, flags);
        }
        self.bar.clamp = (!geo.material).then_some(geo.pill);
        self.geo = geo;
        self.bar.request();
        self.sync_others();
    }

    /// After reserving the strip, the work area must end at its top (0.3.4 after a crash: "strip
    /// 1020..1080; work area now 0..1080", so maximized windows went under the bar). If it
    /// doesn't: try again in 1 s; if it still doesn't, register the AppBar anew and set the work
    /// area ourselves. Each outcome is logged.
    fn check_work_area(&mut self, strip_top: i32, reserve: i32) {
        if reserve <= 0 { self.wa_tries = 0; return; }
        let mut wa = RECT::default();
        unsafe { let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default()); }
        if wa.bottom <= strip_top {
            if self.wa_tries > 0 { crate::modules::log(&format!("appbar: work area fixed ({}..{} x {}..{})", wa.left, wa.right, wa.top, wa.bottom)); }
            self.wa_tries = 0;
            return;
        }
        if self.wa_wait { return; }
        match self.wa_tries {
            0 => {
                crate::modules::log(&format!("appbar: work area ends at {} but the strip starts at {strip_top}; trying again in 1 s", wa.bottom));
                self.wa_tries = 1;
                self.wa_wait = true;
                set_timer(self.bar.hwnd, T_WORKAREA, 1000);
            }
            1 => {
                self.wa_tries = 2;
                crate::modules::log("appbar: still not reserved; registering the bar again and setting the work area directly");
                // remove first: dropping the old one after the new ABM_NEW would unregister the same window
            self.appbar.remove();
            self.appbar = AppBar::new(self.bar.hwnd, WM_APPBAR);
                let mon = appbar::primary_monitor();
                self.appbar.set_pos(mon, reserve);
                let want = RECT { bottom: strip_top.min(wa.bottom), ..wa };
                crate::shellmode::set_work_area(want);
                self.wa_wait = true;
                set_timer(self.bar.hwnd, T_WORKAREA, 1000);
            }
            2 if crate::trayhost::on() => {
                self.wa_tries = 3;
                // maximized windows matter more than our own hidden icons: ^ opens Windows' then
                crate::modules::log("appbar: still not reserved; trying without our window for the hidden icons");
                self.no_tray_host = true;
                crate::trayhost::set(false, self.bar.hwnd);
                self.wa_wait = true;
                set_timer(self.bar.hwnd, T_WORKAREA, 1000);
            }
            _ => {
                if self.wa_tries < 4 { crate::modules::log(&format!("appbar: work area still {}..{}; giving up until the next display change", wa.top, wa.bottom)); }
                self.wa_tries = 4;
            }
        }
    }

    // ------------------------------------------------------------------ other monitors

    /// One simple bar per non-primary monitor (Settings: "Taskbar on other screens"), created and
    /// destroyed as monitors come and go, re-placed on resolution/DPI changes. A single screen
    /// has none, and then window moves aren't even followed.
    fn sync_others(&mut self) {
        let want = self.cfg.other_screens == crate::config::OtherScreens::Simple;
        let mons: Vec<(isize, RECT)> = if want { appbar::monitors().into_iter().filter(|m| !m.3).map(|m| (m.0, m.1)).collect() } else { Vec::new() };
        let before = self.others.len();
        self.others.retain(|b| mons.iter().any(|m| m.0 == b.mon));
        let mut created = false;
        for (m, _) in &mons {
            if self.others.iter().any(|b| b.mon == *m) { continue; }
            if let Some(b) = crate::secondary::SecBar::new(&self.dev, *m, WM_APPBAR2) { self.others.push(b); created = true; }
        }
        if self.others.len() != before || created { crate::modules::log(&format!("other screens: {} simple bar(s)", self.others.len())); }
        let size = self.cfg.size as f32;
        for b in &mut self.others {
            if let Some((_, r)) = mons.iter().find(|m| m.0 == b.mon) { b.place(*r, size); }
        }
        if created { self.glass_others(); }
        if self.popup_host.is_some_and(|m| !self.others.iter().any(|b| b.mon == m)) { self.popup_host = None; }
        self.hooks.track_moves(!self.others.is_empty());
        self.regroup_others();
    }

    /// The bar's glass on every simple bar.
    fn glass_others(&mut self) {
        let Some((on, accent, a)) = self.glass_state else { return };
        let accent = on && accent && !self.bar.allow_backdrop;
        for b in &mut self.others { b.apply_glass(on, accent, ((a as u32) << 24) | 0x000B_0B0F); }
    }

    /// Put each window's app on the bar of the monitor it is on now.
    fn regroup_others(&mut self) {
        for b in &mut self.others { b.regroup(&self.tasks.groups); }
    }

    fn draw_others(&mut self) {
        for i in 0..self.others.len() {
            if self.others[i].shown_clock != self.clock.time { self.others[i].surf.request(); }
            if !self.others[i].surf.due() { continue; }
            let s = self.others[i].scale();
            let h = (self.others[i].win.bottom - self.others[i].win.top) as f32 / s;
            let px = (((h - 8.0).max(28.0) * 0.6).round() * s).round() as u32;
            let icons: Vec<Option<egui::TextureId>> = self.others[i].items.iter().map(|it| {
                let g = self.tasks.group(&it.key);
                self.icons.get(&it.key, g.and_then(|g| g.aumid.as_deref()), g.and_then(|g| g.exe.as_deref()), it.hwnds.first().copied().unwrap_or(0), px)
            }).collect();
            let mut acts = Vec::new();
            let b = &mut self.others[i];
            b.shown_clock = self.clock.time.clone();
            let view = crate::secondary::View { items: &b.items, icons: &icons, active: self.tasks.active, clock: &self.clock, centered: self.cfg.align == crate::config::Align::Center };
            let items = b.items.clone();
            let mon = b.mon;
            b.surf.frame(&self.dev, &self.icons.textures, |ui| crate::secondary::draw(ui, &view, &mut b.places, &mut acts));
            for a in acts {
                use crate::secondary::Act;
                // popups from this bar open on its monitor
                self.popup_host = Some(mon);
                match a {
                    Act::Start(x) => { self.hide_peek(); if self.cfg.galaxy_start || crate::shellmode::active() { self.start_at(Some((mon, x))) } else { shell::start() } }
                    Act::StartMenu(x) => { let m = self.winx_menu(); self.show_menu(m, x) }
                    Act::Activate(n) => if let Some(it) = items.get(n) { self.activate_windows(&it.key, &it.hwnds) },
                    Act::NewInstance(k) => self.launch_group(&k),
                    Act::Menu(k, x) => { if let Some(m) = self.group_menu(&k) { self.show_menu(m, x) } }
                    Act::Clock => self.open_panel(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Notifications }),
                }
            }
        }
    }

    /// A tap on an app of a simple bar: like the full bar, but only with that monitor's windows.
    fn activate_windows(&mut self, key: &str, hwnds: &[isize]) {
        self.hide_peek();
        match hwnds.len() {
            0 => self.launch_group(key),
            1 => {
                let h = HWND(hwnds[0] as _);
                if shell::is_front(h) { self.minimize_window(h) } else { self.activate_window(h) }
            }
            n => {
                let target = match hwnds.iter().position(|w| *w == self.tasks.active) {
                    Some(i) => hwnds[(i + 1) % n],
                    None => self.tasks.group(key).and_then(|g| self.tasks.mru_in(g)).filter(|h| hwnds.contains(h)).unwrap_or(hwnds[0]),
                };
                self.activate_window(HWND(target as _));
            }
        }
    }

    /// Where popups go: the bar that was clicked (its window rect on screen, its bar shape in its
    /// own points, its monitor and DPI scale); the full bar unless a simple bar opened them.
    fn host(&self) -> (RECT, Rect, RECT, f32) {
        if let Some(b) = self.popup_host.and_then(|m| self.others.iter().find(|b| b.mon == m)) {
            let s = b.scale();
            let pill = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2((b.win.right - b.win.left) as f32 / s, (b.win.bottom - b.win.top) as f32 / s));
            return (b.win, pill, b.mon_rect, s);
        }
        (self.bar_screen(), self.geo.pill, appbar::primary_monitor(), self.bar.scale)
    }

    /// Right after start the Windows taskbar still holds its strip for a moment after we set it
    /// to auto-hide, so ABM_QUERYPOS would grant a strip one taskbar higher (0.3.0 reserved
    /// y 960..1020 first and corrected it a second later, which resized maximized windows twice).
    /// For up to 3 s after start, while the hidden Windows taskbar is still in the way, nothing
    /// is reserved and placement is retried every 150 ms; then exactly one ABM_SETPOS with the
    /// final strip. True = wait (don't reserve yet).
    fn settle_appbar(&mut self, mon: RECT, reserve: i32) -> bool {
        let Some(deadline) = self.appbar_settle else { return false };
        if !self.cfg.hide_windows_taskbar || Instant::now() >= deadline || self.appbar.query(mon, reserve) == mon.bottom {
            if Instant::now() >= deadline { crate::modules::log("appbar: the Windows taskbar still holds the bottom edge after 3 s; reserving what Windows grants"); }
            self.appbar_settle = None;
            return false;
        }
        set_timer(self.bar.hwnd, T_REPLACE, 150);
        true
    }

    /// The desktop (Win+D, a click on the wallpaper or a Cosmos Desktop widget, Show desktop) came
    /// to the front: the bar must be on top and take clicks, whatever Windows said about full screen.
    fn desktop_in_front(&mut self) {
        if !shell::is_desktop_window(unsafe { GetForegroundWindow() }) { return; }
        self.check_fullscreen();
        self.raise();
    }

    /// Each bar steps behind a full-screen app on its own monitor and comes back after it.
    fn check_fullscreen(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        self.print_hotkey();
        self.hooks.follow(fg);
        self.front_changed();
        let full = crate::fullscreen::monitors();
        let main = crate::secondary::on_monitor(self.bar.hwnd.0 as isize);
        // while Cosmos Start is open over a full-screen app, that monitor's bar is there too
        let start = self.start_open.then(|| self.start_host.unwrap_or(main));
        let on = |m: isize| full.iter().find(|f| f.0 == m && start != Some(m)).map(|f| f.1);
        for b in &mut self.others {
            let now = on(b.mon).is_some();
            if now == b.fullscreen { continue; }
            b.fullscreen = now;
            unsafe { let _ = SetWindowPos(b.hwnd(), Some(if now { HWND_BOTTOM } else { HWND_TOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
        }
        let app = on(main);
        if app.is_some() == self.fullscreen { return; }
        self.fullscreen = app.is_some();
        self.tell_visible();
        if self.full_logs < 20 {
            self.full_logs += 1;
            crate::modules::log(&match app {
                Some(h) => format!("bar: behind a full-screen app: {} ({})", shell::window_exe(h).rsplit('\\').next().unwrap_or("?"), shell::class_of(h)),
                None => "bar: back, no full-screen app any more".into(),
            });
        }
        if self.fullscreen { self.hide_peek(); if self.banner_item.is_some() { self.drop_banner(); } }
        self.place();
    }

    /// Print as an ordinary shortcut as well: it arrives when the keyboard hook didn't get the key
    /// (which keeps it from here when it did). Not while another PC's desktop has the keyboard.
    fn print_hotkey(&mut self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_SNAPSHOT};
        let want = self.cfg.print_select && self.select_available() && !crate::keys::remote_in_front();
        if want == self.print_key { return; }
        let bar = Some(self.bar.hwnd);
        if !want { unsafe { let _ = UnregisterHotKey(bar, HK_PRINT); } self.print_key = false; return; }
        match unsafe { RegisterHotKey(bar, HK_PRINT, MOD_NOREPEAT, VK_SNAPSHOT.0 as u32) } {
            Ok(()) => self.print_key = true,
            Err(e) => if !self.print_refused { self.print_refused = true; crate::modules::log(&format!("keys: another program has Print as its shortcut ({e})")); }
        }
    }

    /// Put the bar (and its edge guard) back on top without moving it.
    fn raise(&self) {
        if self.fullscreen { return; }
        let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        unsafe {
            let _ = SetWindowPos(self.guard, Some(HWND_TOPMOST), 0, 0, 0, 0, f);
            let _ = SetWindowPos(self.bar.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, f);
        }
    }

    fn slide_to(&mut self, target: f32) {
        if (self.slide - target).abs() < 1e-3 && self.slide_anim.is_none() { return; }
        self.slide_anim = Some((self.slide, target, Instant::now()));
    }

    /// Advance the auto-hide slide; true while it is still moving.
    fn animate_slide(&mut self) -> bool {
        let Some((from, to, t0)) = self.slide_anim else { return false };
        let t = (t0.elapsed().as_secs_f32() / 0.16).min(1.0);
        let e = 1.0 - (1.0 - t).powi(3); // ease-out
        self.slide = from + (to - from) * e;
        // (drawn once more in its place: the performance item measures only while the bar is there)
        if t >= 1.0 { self.slide_anim = None; self.bar.request(); self.tell_visible(); }
        let mon = appbar::primary_monitor();
        let win = self.geo.win;
        let off = ((1.0 - self.slide) * (mon.bottom - win.top) as f32).round() as i32;
        unsafe { let _ = SetWindowPos(self.bar.hwnd, Some(HWND_TOPMOST), win.left, win.top + off, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE); }
        self.slide_anim.is_some()
    }

    // ------------------------------------------------------------------ window list

    fn rebuild(&mut self) {
        let t0 = Instant::now();
        let own = self.own();
        self.tasks.rebuild(&self.cfg.pins, &own);
        // an app updated on disk (new exe) gets its new icon
        let exes: Vec<(String, String)> = self.tasks.groups.iter().filter_map(|g| g.exe.clone().map(|e| (g.key.clone(), e))).collect();
        self.icons.refresh_changed(&exes.iter().map(|(k, e)| (k.as_str(), e.as_str())).collect::<Vec<_>>());
        hooks::set_tracked(self.tasks.tracked());
        let live: Vec<&str> = self.tasks.groups.iter().map(|g| g.key.as_str()).collect();
        self.icons.trim(&live);
        if let Some(p) = &mut self.perf { p.rebuild(t0.elapsed().as_secs_f32() * 1000.0); }
        self.bar.request();
        self.regroup_others();
        self.refresh_preview();
    }

    /// Re-lay out an open preview after the group's windows changed.
    fn refresh_preview(&mut self) {
        if let Some(PeekKind::Preview { key, anchor, .. }) = &self.peek_kind {
            let (key, anchor) = (key.clone(), *anchor);
            match self.tasks.group(&key) {
                Some(g) if !g.windows.is_empty() => self.show_preview(&key, anchor),
                _ => self.hide_peek(),
            }
        }
    }

    // ------------------------------------------------------------------ popups

    fn bar_screen(&self) -> RECT {
        let mut r = RECT::default();
        unsafe { let _ = GetWindowRect(self.bar.hwnd, &mut r); }
        r
    }

    /// Windows asks where a window goes when it is minimized, or comes from.
    fn min_rect(&mut self, l: LPARAM) -> bool {
        let Some(info) = shell::MinRect::at(l) else { return false };
        let (rect, found) = self.button_of(info.window());
        if self.min_logs < 4 {
            self.min_logs += 1;
            crate::modules::log(&format!("minimize: Windows asked for a button, {} at {},{}", if found { "found" } else { "none" }, rect.left, rect.top));
        }
        info.answer(rect);
        true
    }

    /// False: no flight, and `act` is still to be done.
    fn start_flight(&mut self, h: isize, down: bool, act: crate::flight::Act) -> bool {
        let r = if crate::modules::safe() { Err("safe mode") }
            // both animations at once look like it plays twice: then only Windows' own
            else if !crate::flight::hush() { Err("no animation, or only Windows' own") }
            else { let (at, look) = (self.icon_of(h), self.look_of(h)); crate::flight::start(h, at, down, hooks::last_place(h), look, act) };
        if r.is_err() && !self.flown.iter().any(|f| f.2.elapsed().as_millis() < 700) { crate::flight::unhush(true); }
        set_timer(self.bar.hwnd, T_HUSH, 800);
        self.flown.retain(|f| f.0 != h && f.2.elapsed().as_millis() < 2000);
        self.flown.push((h, down, Instant::now()));
        if self.fly_logs < 24 {
            self.fly_logs += 1;
            crate::modules::log(&format!("minimize: {} {} ({} ms)", if down { "window to its button:" } else { "button to its window:" }, r.err().unwrap_or("flies"), self.started.elapsed().as_millis()));
        }
        r.is_ok()
    }

    /// Minimize a window: first its picture lies over it, then it goes.
    fn minimize_window(&mut self, h: HWND) {
        let w = h.0 as isize;
        // (the second look at one just brought back would bring it back again)
        if self.activating.as_ref().is_some_and(|a| a.0.hwnd == w) { self.activating = None; }
        if !self.start_flight(w, true, Box::new(move |_| shell::minimize(HWND(w as _)))) { shell::minimize(h); }
    }

    /// Where a window's icon is on the screen: in the middle of its button, one point up (ui/bar.rs).
    fn icon_of(&self, h: isize) -> RECT {
        let (b, found) = self.button_of(h);
        if !found { return b; }
        let scale = self.others.iter().find(|o| o.mon == crate::secondary::on_monitor(h)).map_or(self.bar.scale, |o| o.surf.scale);
        let r = (((b.bottom - b.top) as f32 / scale * 0.6).round() * scale / 2.0).round() as i32;
        let (x, y) = ((b.left + b.right) / 2, (b.top + b.bottom) / 2 - scale.round() as i32);
        RECT { left: x - r, top: y - r, right: x + r, bottom: y + r }
    }

    /// What a window needs to turn into its icon: the bar's own icon, or a sharper one if it is here.
    fn look_of(&mut self, h: isize) -> Option<crate::morph::Look> {
        let g = self.tasks.groups.iter().find(|g| g.windows.iter().any(|w| w.hwnd == h))?;
        let (key, big) = (g.key.clone(), format!("fly:{}", g.key));
        // (asked for now, there from the next flight on)
        let t = self.icons.get(&big, g.aumid.as_deref(), g.exe.as_deref(), h, 160).or_else(|| self.icons.peek(&key))?;
        let egui::TextureId::User(id) = t else { return None };
        Some(crate::morph::Look { dxgi: self.dev.dxgi.clone(), ctx: self.dev.ctx.clone(), icon: self.icons.textures.get(&id)?.clone() })
    }

    /// Where a window's button is on the screen, on the bar of its monitor; and whether it has one.
    fn button_of(&self, h: isize) -> (RECT, bool) {
        let scaled = |win: &RECT, s: f32, r: Rect| {
            let px = |v: f32| (v * s).round() as i32;
            RECT { left: win.left + px(r.left()), top: win.top + px(r.top()), right: win.left + px(r.right()), bottom: win.top + px(r.bottom()) }
        };
        let other = self.others.iter().find(|b| b.mon == crate::secondary::on_monitor(h));
        let button = match other {
            Some(b) => b.items.iter().position(|i| i.hwnds.contains(&h)).and_then(|n| b.places.get(n)).map(|r| scaled(&b.win, b.surf.scale, *r)),
            None => self.tasks.groups.iter().find(|g| g.windows.iter().any(|w| w.hwnd == h))
                .and_then(|g| self.bar_state.places.iter().find(|p| p.0 == g.key)).map(|p| scaled(&self.geo.win, self.bar.scale, p.1)),
        };
        // no button (too many apps, or a window that has none): the middle of the bar
        let rect = button.unwrap_or_else(|| {
            let w = other.map_or(self.geo.win, |b| b.win);
            let (x, r) = ((w.left + w.right) / 2, (w.bottom - w.top) / 4);
            RECT { left: x - r, top: w.bottom - 3 * r, right: x + r, bottom: w.bottom - r }
        });
        (rect, button.is_some())
    }

    /// Position a popup (size in points incl. its transparent margin) above `anchor` (bar points).
    /// Move the hover popup: glide from where it is when it's already showing (and Windows
    /// animations are on), else jump.
    fn place_peek(&mut self, size: egui::Vec2, anchor: Rect) -> f32 {
        let (to, s) = self.popup_rect(size, anchor);
        let mut from = RECT::default();
        let visible = unsafe { IsWindowVisible(self.peek.hwnd).as_bool() };
        unsafe { let _ = GetWindowRect(self.peek.hwnd, &mut from); }
        if visible && animations_on() && from != to {
            // keep it at least as big as the target during the glide so nothing is cut off
            self.peek_glide = Some((from, to, Instant::now()));
        } else {
            self.peek_glide = None;
            unsafe { let _ = SetWindowPos(self.peek.hwnd, Some(HWND_TOPMOST), to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_SHOWWINDOW | SWP_NOACTIVATE); }
        }
        s
    }

    fn popup_rect(&self, size: egui::Vec2, anchor: Rect) -> (RECT, f32) {
        let s = self.bar.scale;
        let br = self.bar_screen();
        let mon = appbar::primary_monitor();
        let (w, h) = ((size.x * s).round() as i32, (size.y * s).round() as i32);
        let cx = br.left + (anchor.center().x * s) as i32;
        let x = (cx - w / 2).min(mon.right - w).max(mon.left);
        let card_bottom = br.top + (self.geo.pill.top() * s) as i32 - (6.0 * s) as i32;
        let y = card_bottom - h + (peek::MARGIN * s) as i32;
        (RECT { left: x, top: y, right: x + w, bottom: y + h }, s)
    }

    // (popups: `min` then `max`, not `clamp`, which panics when one is wider than a small upright screen)
    fn place_popup(&self, hwnd: HWND, size: egui::Vec2, anchor: Rect, activate: bool) -> f32 {
        // on the monitor of the bar that opened it (see host)
        let (br, pill, mon, s) = self.host();
        let (w, h) = ((size.x * s).round() as i32, (size.y * s).round() as i32);
        let cx = br.left + (anchor.center().x * s) as i32;
        let x = (cx - w / 2).min(mon.right - w).max(mon.left);
        let card_bottom = br.top + (pill.top() * s) as i32 - (6.0 * s) as i32;
        let y = card_bottom - h + (peek::MARGIN * s) as i32;
        let flags = if activate { SWP_SHOWWINDOW } else { SWP_SHOWWINDOW | SWP_NOACTIVATE };
        unsafe { let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, flags); }
        s
    }

    fn tooltip_text(&self, hit: &Hit) -> String {
        match hit {
            Hit::Start => "Start".into(),
            Hit::Search => "Search".into(),
            Hit::Select => "Cosmos Select: search your screen".into(),
            Hit::Group(k) => self.tasks.group(k).map(|g| g.name.clone()).unwrap_or_default(),
            Hit::Overflow if crate::shellmode::active() => "Tray icons".into(),
            Hit::Overflow => match self.cfg.tray_action { TrayAction::Overflow => "Hidden icons".into(), TrayAction::QuickSettings => "Quick settings".into() },
            Hit::Net => match &self.net {
                Net::Wifi { ssid, internet, signal, band, .. } => {
                    let mut t = if ssid.is_empty() { "Wi-Fi".to_string() } else { ssid.clone() };
                    if self.link.state.lock().unwrap().hotspot { t += " (phone hotspot)"; }
                    if let Some(q) = signal { t += &format!(" · {q}%"); }
                    if let Some(b) = band { t += &format!(" · {b}"); }
                    t + if *internet { " · Internet access" } else { " · No internet" }
                }
                Net::Ethernet { internet } => if *internet { "Ethernet · Internet access".into() } else { "Ethernet · No internet".into() },
                Net::Mobile { internet } => if *internet { "Mobile data · Internet access".into() } else { "Mobile data · No internet".into() },
                Net::Other { internet } => if *internet { "Connected · Internet access".into() } else { "Connected · No internet".into() },
                Net::Offline => "Not connected".into(),
            },
            Hit::Volume => match self.vol { Some((_, true)) => "Muted".into(), Some((v, _)) => format!("Volume {:.0}%  (scroll to change)", v * 100.0), None => "No audio device".into() },
            Hit::Battery => match self.power.percent {
                Some(p) => format!("Battery {p}%{}", if self.power.charging { " · charging" } else if self.power.on_ac { " · plugged in" } else if self.power.saver { " · energy saver" } else { "" }),
                None => "No battery".into(),
            },
            Hit::Clock => format!("{}  {}", self.clock.long_date, self.clock.time),
            Hit::ShowDesktop => "Show desktop".into(),
            Hit::Keyboard => "Touch keyboard".into(),
            Hit::Recording => "Recording with Cosmos Record".into(),
            Hit::NowButton(label) => label.clone(),
            Hit::Phone => crate::sharehost::state().map(|s| format!("{}{}", if s.phone_name.is_empty() { "Phone".into() } else { s.phone_name }, s.phone_battery.map(|b| format!(" · {b}%{}", if s.phone_charging { " · charging" } else { "" })).unwrap_or_default())).unwrap_or_default(),
            Hit::Now => self.activities().get(self.now_sel).map(|a| if a.text.is_empty() { a.title.clone() } else { format!("{} · {}", a.title, a.text) }).unwrap_or_default(),
        }
    }

    fn show_tooltip(&mut self, text: String, anchor: Rect) {
        self.begin_crossfade(Vec::new());
        let size = peek::tooltip_size(&self.bar.ctx, &text);
        self.place_peek(size, anchor);
        self.peek_kind = Some(PeekKind::Tooltip(text));
        self.peek.request();
    }

    fn unregister_thumbs(&mut self) {
        for t in self.thumbs.drain(..) { unsafe { let _ = DwmUnregisterThumbnail(t); } }
    }

    fn show_preview(&mut self, key: &str, anchor: Rect) {
        crate::hang::mark("preview:thumbnails");
        let Some(g) = self.tasks.group(key) else { return };
        let wins: Vec<(isize, String)> = g.windows.iter().map(|w| (w.hwnd, w.title.clone())).collect();
        // register the new thumbnails first (invisible), fade them in, then drop the old ones
        let mut fresh = Vec::new();
        let mut srcs = Vec::new();
        for (h, title) in &wins {
            let Ok(t) = (unsafe { DwmRegisterThumbnail(self.peek.hwnd, HWND(*h as _)) }) else { continue };
            let sz = unsafe { DwmQueryThumbnailSourceSize(t) }.unwrap_or_default();
            fresh.push(t);
            srcs.push((*h, title.clone(), (sz.cx.max(1) as f32, sz.cy.max(1) as f32)));
        }
        let animate = self.peek_kind.is_some() && animations_on();
        self.begin_crossfade(fresh);
        if srcs.is_empty() { return self.show_tooltip(self.tooltip_text(&Hit::Group(key.into())), anchor); }
        let mon = appbar::primary_monitor();
        let max_w = (mon.right - mon.left) as f32 / self.bar.scale - 16.0;
        let layout = peek::layout(&srcs, max_w);
        let s = self.place_peek(layout.size, anchor);
        for ((t, it), src) in self.thumbs.iter().zip(&layout.items).zip(&srcs) {
            let rc_src = switcher::crop(src.2, it.hole.width() / it.hole.height());
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: rect_px(it.hole, s), rcSource: rc_src, opacity: if animate { 0 } else { 255 }, fVisible: true.into(), fSourceClientAreaOnly: false.into(),
            };
            unsafe { let _ = DwmUpdateThumbnailProperties(*t, &props); }
        }
        self.peek_kind = Some(PeekKind::Preview { key: key.into(), layout, anchor });
        self.peek.request();
        self.bar.request();
    }

    fn show_peek_for(&mut self, hit: Hit, anchor: Rect) {
        if self.menu_open.is_some() { return; }
        match &hit {
            Hit::Group(k) if !crate::modules::safe() && self.tasks.group(k).is_some_and(|g| !g.windows.is_empty()) => { let k = k.clone(); self.show_preview(&k, anchor) }
            _ => { let t = self.tooltip_text(&hit); self.show_tooltip(t, anchor) }
        }
    }

    /// Swap in new thumbnails: with animations the old ones fade out while the new fade in.
    fn begin_crossfade(&mut self, fresh: Vec<isize>) {
        let old = std::mem::replace(&mut self.thumbs, fresh);
        let mut outgoing = self.peek_fade.take().map(|f| f.1).unwrap_or_default();
        outgoing.extend(old);
        if self.peek_kind.is_some() && animations_on() {
            self.peek_fade = Some((Instant::now(), outgoing, false));
            self.peek_alpha = 0.0;
        } else {
            for t in outgoing { unsafe { let _ = DwmUnregisterThumbnail(t); } }
            self.peek_alpha = 1.0;
        }
    }

    /// The pointer left the bar and the popup: quick fade-out, then hide.
    fn fade_out_peek(&mut self) {
        if self.peek_kind.is_none() { return; }
        if !animations_on() { return self.hide_peek(); }
        let mut outgoing = self.peek_fade.take().map(|f| f.1).unwrap_or_default();
        outgoing.extend(std::mem::take(&mut self.thumbs));
        self.peek_fade = Some((Instant::now(), outgoing, true));
    }

    /// Advance the popup glide and crossfade; true while moving.
    fn animate_peek(&mut self) -> bool {
        let mut busy = false;
        if let Some((from, to, t0)) = self.peek_glide {
            let t = (t0.elapsed().as_secs_f32() / 0.15).min(1.0);
            let e = 1.0 - (1.0 - t).powi(3);
            let l = |a: i32, b: i32| a + ((b - a) as f32 * e).round() as i32;
            let (x, y, r, b) = (l(from.left, to.left), l(from.top, to.top), l(from.right, to.right), l(from.bottom, to.bottom));
            unsafe { let _ = SetWindowPos(self.peek.hwnd, Some(HWND_TOPMOST), x, y, r - x, b - y, SWP_SHOWWINDOW | SWP_NOACTIVATE); }
            if t >= 1.0 { self.peek_glide = None; } else { busy = true; }
            self.peek.request();
        }
        if let Some((t0, _, closing)) = &self.peek_fade {
            let (t0, closing) = (*t0, *closing);
            let t = (t0.elapsed().as_secs_f32() / if closing { 0.1 } else { 0.12 }).min(1.0);
            let set = |th: isize, a: f32| {
                let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_OPACITY, opacity: (a * 255.0) as u8, ..Default::default() };
                unsafe { let _ = DwmUpdateThumbnailProperties(th, &p); }
            };
            let incoming = if closing { 0.0 } else { t };
            for &th in &self.thumbs { set(th, incoming); }
            if let Some((_, old, _)) = &self.peek_fade { for &th in old { set(th, 1.0 - t); } }
            self.peek_alpha = if closing { 1.0 - t } else { t };
            self.peek.request();
            if t >= 1.0 {
                if let Some((_, old, _)) = self.peek_fade.take() { for th in old { unsafe { let _ = DwmUnregisterThumbnail(th); } } }
                if closing { self.peek_alpha = 1.0; self.hide_peek(); }
            } else { busy = true; }
        }
        busy
    }

    fn hide_peek(&mut self) {
        self.peek_glide = None;
        if let Some((_, old, _)) = self.peek_fade.take() { for th in old { unsafe { let _ = DwmUnregisterThumbnail(th); } } }
        self.peek_alpha = 1.0;
        if self.peek_kind.take().is_some() {
            self.unregister_thumbs();
            unsafe { let _ = ShowWindow(self.peek.hwnd, SW_HIDE); }
            self.bar.request();
        }
    }

    /// Menu at the pointer (launcher items).
    fn show_menu_at_cursor(&mut self, m: Menu) {
        self.end_now_card();
        self.hide_peek();
        let mut pt = windows::Win32::Foundation::POINT::default();
        unsafe { let _ = GetCursorPos(&mut pt); }
        let s = self.bar.scale;
        let (w, h) = ((m.size().x * s) as i32, (m.size().y * s) as i32);
        let mon = monitor_at(pt);
        let x = (pt.x - (peek::MARGIN * s) as i32).min(mon.right - w).max(mon.left);
        let y = (pt.y - (peek::MARGIN * s) as i32).min(mon.bottom - h).max(mon.top);
        unsafe { let _ = SetWindowPos(self.menu.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW); }
        shell::focus_own(self.menu.hwnd);
        // it grows from the pointer
        let mut m = m;
        m.origin = Some(egui::pos2((pt.x - x) as f32 / s, (pt.y - y) as f32 / s));
        self.popup_opened = Instant::now();
        self.menu_open = Some(m);
        self.menu.request();
    }

    fn show_menu(&mut self, m: Menu, x: f32) {
        self.end_now_card();
        self.hide_peek();
        let (br, pill, _, s) = self.host();
        let anchor = Rect::from_center_size(egui::pos2(x, pill.center().y), egui::vec2(1.0, 1.0));
        self.place_popup(self.menu.hwnd, m.size(), anchor, true);
        // it grows from the click on the bar: the bottom edge, at the click's x
        let mut m = m;
        let mut wr = RECT::default();
        unsafe { let _ = GetWindowRect(self.menu.hwnd, &mut wr); }
        let cx = (br.left as f32 + x * s - wr.left as f32) / s;
        m.origin = Some(egui::pos2(cx, m.size().y));
        // the click on the bar was the last input, so we may take the foreground for the menu
        shell::focus_own(self.menu.hwnd);
        self.popup_opened = Instant::now();
        self.menu_open = Some(m);
        self.menu.request();
    }

    fn hide_menu(&mut self) {
        // the Now Bar card shrinks back into its pill first (draw_now_card hides it at the end)
        if self.now_open {
            if self.now_morph.1 { self.now_morph = (Instant::now(), false); self.menu.request(); }
            return;
        }
        let was = self.menu_open.take().is_some() | std::mem::take(&mut self.tray_open) | std::mem::take(&mut self.now_open);
        if was { unsafe { let _ = ShowWindow(self.menu.hwnd, SW_HIDE); } }
        if self.cfg.autohide { set_timer(self.bar.hwnd, T_AUTOHIDE, 700); }
    }

    fn group_menu(&self, key: &str) -> Option<Menu> {
        let g = self.tasks.group(key)?;
        let mut e = Vec::new();
        if g.aumid.is_some() || g.exe.is_some() {
            e.push(Some(Entry { icon: ic::NEW_WINDOW, label: if g.windows.is_empty() { "Open".into() } else { "Open new window".into() }, cmd: Cmd::NewWindow(key.into()), danger: false }));
        }
        e.push(Some(if g.pin.is_some() {
            Entry { icon: ic::UNPIN, label: "Unpin from taskbar".into(), cmd: Cmd::Unpin(key.into()), danger: false }
        } else {
            Entry { icon: ic::PIN, label: "Pin to taskbar".into(), cmd: Cmd::Pin(key.into()), danger: false }
        }));
        if let Some(exe) = &g.exe { e.push(Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(exe.clone()), danger: false })); }
        if !g.windows.is_empty() {
            e.push(None);
            let label = if g.windows.len() > 1 { format!("Close all {} windows", g.windows.len()) } else { "Close window".into() };
            e.push(Some(Entry { icon: ic::CLOSE, label, cmd: Cmd::CloseGroup(key.into()), danger: true }));
            if !crate::tasks::endable(g.hwnds()).is_empty() { e.push(Some(Entry { icon: "\u{E71A}", label: "End task".into(), cmd: Cmd::EndTask(key.into()), danger: true })); }
        }
        // the real shell menu stays reachable, last, behind our own
        if let Some(exe) = &g.exe { e.push(None); e.push(Some(Entry { icon: ic::MORE, label: "Show more options".into(), cmd: Cmd::MoreOptions(exe.clone()), danger: false })); }
        let icon = self.icons.peek(key);
        Some(Menu::new(Some(g.name.clone()), icon, e))
    }

    fn bar_menu(&self) -> Menu {
        let hidden = safety::stock_hidden_by_us();
        let mut e = vec![Some(Entry { icon: ic::SETTINGS, label: "Taskbar settings".into(), cmd: Cmd::Settings, danger: false })];
        if crate::config::sibling_exe("GalaxySettings").is_some() {
            e.push(Some(Entry { icon: "\u{E713}", label: "More in Cosmos Settings".into(), cmd: Cmd::GalaxySettingsTaskbar, danger: false }));
        }
        e.push(Some(Entry { icon: ic::TASK_MANAGER, label: "Task Manager".into(), cmd: Cmd::TaskManager, danger: false }));
        if crate::config::sibling_exe("GalaxyTasks").is_some() {
            e.push(Some(Entry { icon: "\u{E9F5}", label: "Cosmos Tasks".into(), cmd: Cmd::GalaxyTasks, danger: false }));
        }
        e.push(Some(Entry { icon: "\u{E9D9}", label: if self.cfg.now_perf { "Hide performance in the Now Bar" } else { "Show performance in the Now Bar" }.into(), cmd: Cmd::NowPerformance, danger: false }));
        e.push(None);
        e.push(Some(Entry { icon: ic::RESTORE, label: if hidden { "Show Windows taskbar".into() } else { "Hide Windows taskbar".into() }, cmd: Cmd::ToggleWindowsTaskbar, danger: false }));
        e.push(Some(Entry { icon: ic::POWER, label: if crate::shellmode::active() { "Quit and switch to Explorer".into() } else { "Quit and restore Windows taskbar".into() }, cmd: Cmd::Quit, danger: true }));
        if crate::shellmode::enabled() { e.push(Some(Entry { icon: ic::RESTORE, label: "Restore Explorer as shell".into(), cmd: Cmd::RestoreExplorer, danger: false })); }
        Menu::new(None, None, e)
    }

    // ------------------------------------------------------------------ actions

    fn launch_group(&mut self, key: &str) {
        let Some(g) = self.tasks.group(key) else { return };
        let now = self.bar.ctx.input(|i| i.time);
        self.bar_state.bounce.insert(key.to_string(), now);
        self.bar.request();
        let (aumid, exe) = (g.aumid.clone(), g.exe.clone());
        shell::launch(aumid.as_deref(), exe.as_deref());
    }

    fn activate_group(&mut self, key: &str) {
        self.hide_peek();
        let Some(g) = self.tasks.group(key) else { return };
        match g.windows.len() {
            0 => self.launch_group(key),
            1 => {
                // toggle only when it really is in front and not minimized (a minimized window can
                // still be the "last active" one; minimizing it again made restoring impossible)
                let h = HWND(g.windows[0].hwnd as _);
                if shell::is_front(h) { self.minimize_window(h) } else { self.activate_window(h) }
            }
            _ => {
                // several windows: cycle through them, starting with the one used last
                let target = match g.windows.iter().position(|w| w.hwnd == self.tasks.active) {
                    Some(i) => g.windows[(i + 1) % g.windows.len()].hwnd,
                    None => self.tasks.mru_in(g).unwrap_or(g.windows[0].hwnd),
                };
                self.activate_window(HWND(target as _));
            }
        }
    }

    /// Switch to a window from the bar or a preview; a minimized one is checked again after
    /// 150 and 400 ms (see shell::verify_restore) and one taskbar.log line says what happened.
    fn activate_window(&mut self, h: HWND) {
        let w = h.0 as isize;
        if unsafe { IsIconic(h) }.as_bool() {
            // (on its way already: a second click changes nothing)
            if self.flown.iter().any(|f| f.0 == w && !f.1 && f.2.elapsed().as_millis() < 400) { return; }
            let bar = self.bar.hwnd.0 as isize;
            let back: crate::flight::Act = Box::new(move |shown| unsafe { let _ = PostMessageW(Some(HWND(bar as _)), WM_FLOWN, WPARAM(shown as usize), LPARAM(w)); });
            if self.start_flight(w, false, back) { return; }
        }
        self.bring_back(h);
    }

    /// The window itself, after its flight.
    fn bring_back(&mut self, h: HWND) {
        let r = shell::activate(h);
        if r.iconic {
            self.activating = Some((r, false));
            set_timer(self.bar.hwnd, T_ACTIVATE, 150);
        } else {
            crate::modules::log(&format!("activate: {} iconic=false fg={}", shell::class_of(h), if unsafe { GetForegroundWindow() } == h { "ok" } else { "denied" }));
        }
    }

    fn save_cfg(&self) { self.cfg.save(); }

    fn run_bar_actions(&mut self, actions: Vec<Action>) {
        // popups from the full bar open on the primary monitor
        if !actions.is_empty() { self.popup_host = None; }
        for a in actions {
            match a {
                Action::Start => { self.hide_peek(); if self.cfg.galaxy_start || crate::shellmode::active() { self.toggle_start() } else { shell::start() } }
                Action::StartMenu(x) => { let m = self.winx_menu(); self.show_menu(m, x) }
                Action::Search => {
                    self.hide_peek();
                    match self.cfg.search_action { SearchAction::Launcher => self.toggle_launcher(), SearchAction::WindowsSearch => shell::search() }
                }
                Action::Select => { self.hide_peek(); self.run_select(); }
                Action::Activate(k) => self.activate_group(&k),
                Action::NewInstance(k) => { self.hide_peek(); self.launch_group(&k) }
                Action::GroupMenu(k, x) => { if let Some(m) = self.group_menu(&k) { self.show_menu(m, x) } }
                Action::BarMenu(x) => { let m = self.bar_menu(); self.show_menu(m, x) }
                Action::NowOpen => self.open_now_card(),
                Action::NowButton(id) => {
                    let acts = self.activities();
                    if let Some(a) = acts.get(self.now_sel.min(acts.len().saturating_sub(1))).cloned() { self.now_action(&a, &id); }
                }
                Action::NowCycle(d) => {
                    let acts = self.activities();
                    self.now_sel = (self.now_sel as i32 + d).rem_euclid(acts.len().max(1) as i32) as usize;
                    self.now_pick = acts.get(self.now_sel).map(now_key);
                    self.bar.request();
                }
                Action::Keyboard => { self.hide_peek(); crate::shellmode::toggle_touch_keyboard(); }
                Action::Overflow if crate::shellmode::active() => { self.hide_peek(); self.show_tray(); }
                Action::Overflow => {
                    self.hide_peek();
                    match self.cfg.tray_action {
                        TrayAction::QuickSettings => shell::quick_settings(),
                        TrayAction::Overflow if !crate::trayhost::icons().shown().is_empty() => self.show_tray(),
                        TrayAction::Overflow => {
                            // ours is off or got no icon: Windows' own.
                            // other apps' tray icons live in Windows' hidden taskbar: let Explorer
                            // have it back for a moment (still transparent)
                            if safety::trays_hidden() { safety::lend_tray_windows(); set_timer(self.bar.hwnd, T_REHIDE, 12_000); }
                            shell::tray_focus();
                            set_timer(self.bar.hwnd, T_TRAY_ENTER, 300);
                        }
                    }
                }
                Action::QuickSettings => {
                    let on_volume = matches!(self.hover.as_ref().map(|h| &h.0), Some(Hit::Volume));
                    self.hide_peek();
                    let mode = if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Control };
                    self.open_panel(mode);
                    // the speaker icon: straight into the Sound popup, growing from the bottom corner
                    if on_volume && self.panel_open && let Some(p) = &self.panel {
                        let t0 = p.ctx.input(|i| i.time);
                        let size = self.panel_size(mode);
                        let from = Rect::from_center_size(egui::pos2(size.x - 70.0, size.y - 60.0), egui::vec2(44.0, 44.0));
                        self.cc_state.list = ui::control::List::Sound;
                        self.cc_state.detail = Some(ui::control::Detail { list: ui::control::List::Sound, from, t0, closing: false });
                        self.refresh_sound();
                    }
                }
                Action::Clock => { self.hide_peek(); if self.cfg.notification_panel { self.open_panel(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Notifications }) } else { shell::notifications() } }
                Action::ShowDesktop => { self.hide_peek(); shell::show_desktop() }
                Action::Volume(n) => {
                    if self.volume.nudge(n * 0.02).is_some() {
                        self.vol = self.volume.read();
                        if let Some((_, r)) = self.hover.clone() { self.show_tooltip(self.tooltip_text(&Hit::Volume), r); }
                    }
                }
                Action::Move { key, target } => self.move_item(&key, &target),
                Action::DragEnd => self.save_cfg(),
            }
        }
    }

    fn move_item(&mut self, key: &str, target: &str) {
        let (Some(a), Some(b)) = (self.tasks.group(key), self.tasks.group(target)) else { return };
        match (a.pin, b.pin) {
            (Some(i), Some(j)) => {
                let p = self.cfg.pins.remove(i);
                self.cfg.pins.insert(j.min(self.cfg.pins.len()), p);
                self.rebuild();
            }
            (None, None) => { self.tasks.move_unpinned(key, target); self.bar.request(); }
            _ => {}
        }
    }

    fn run_menu_cmd(&mut self, c: Cmd) {
        self.hide_menu();
        match c.clone() {
            Cmd::NewWindow(k) => self.launch_group(&k),
            Cmd::Pin(k) => {
                if let Some(g) = self.tasks.group(&k) {
                    self.cfg.pins.push(Pin { name: g.name.clone(), aumid: g.aumid.clone(), path: g.exe.clone(), suite: false });
                    self.save_cfg();
                    self.rebuild();
                }
            }
            Cmd::Unpin(k) => {
                if let Some(i) = self.tasks.group(&k).and_then(|g| g.pin) {
                    self.cfg.pins.remove(i);
                    self.save_cfg();
                    self.rebuild();
                }
            }
            Cmd::OpenLocation(exe) => shell::open_file_location(&exe),
            Cmd::OpenRecent(kind, id) => self.open_recent(kind, &id),
            Cmd::RemoveRecent(kind, id) => self.recent_search.remove(kind, &id),
            Cmd::EndTask(k) => {
                let Some(g) = self.tasks.group(&k) else { return };
                let (name, pids) = (g.name.clone(), crate::tasks::endable(g.hwnds()));
                let refused = pids.iter().filter(|p| !crate::tasks::end(**p)).count();
                crate::modules::log(&format!("end task: {name}, {} process(es), {refused} refused", pids.len()));
                if refused > 0 { self.show_banner((name, false, "Couldn't end this app".into(), "It runs as administrator. Use Task Manager.".into()), None); }
            }
            Cmd::CloseGroup(k) => { if let Some(g) = self.tasks.group(&k) { for h in g.hwnds() { shell::close(h); } } }
            Cmd::Settings => self.open_settings(),
            Cmd::TaskManager => shell::task_manager(),
            Cmd::ToggleWindowsTaskbar => {
                self.cfg.hide_windows_taskbar = !safety::stock_hidden_by_us();
                self.save_cfg();
                self.apply_windows_taskbar();
                self.place();
            }
            Cmd::Quit => quit("Quit in the taskbar's menu"),
            Cmd::MoreOptions(path) => shell::shell_context_menu(self.bar.hwnd, &path),
            Cmd::Sleep => crate::control::sleep(),
            Cmd::SignOut => crate::control::sign_out(),
            Cmd::Restart => crate::control::restart(),
            Cmd::ShutDown => crate::control::shut_down(),
            Cmd::AskRestart | Cmd::AskShutDown => {
                // confirm first (a second One UI menu)
                let restart = matches!(c, Cmd::AskRestart);
                let e = vec![
                    Some(Entry { icon: if restart { "\u{E777}" } else { ic::POWER }, label: if restart { "Restart now".into() } else { "Shut down now".into() }, cmd: if restart { Cmd::Restart } else { Cmd::ShutDown }, danger: true }),
                    Some(Entry { icon: ic::CLOSE, label: "Cancel".into(), cmd: Cmd::Cancel, danger: false }),
                ];
                self.show_menu_at_cursor(Menu::new(Some(if restart { "Restart?".into() } else { "Shut down?".into() }), None, e));
            }
            Cmd::Cancel => {}
            Cmd::PinStart { name, id } => {
                if !self.cfg.start_pins.iter().any(|p| p.id == id) { self.cfg.start_pins.push(crate::startmenu::StartPin { name, id }); self.save_cfg(); }
            }
            Cmd::UnpinStart(i) => { if i < self.cfg.start_pins.len() { self.cfg.start_pins.remove(i); self.save_cfg(); } }
            Cmd::Uninstall(name) => {
                // never uninstall silently: Cosmos Settings' Apps page, else Windows' installed apps
                crate::modules::log(&format!("start: uninstall {name} → apps page"));
                match crate::config::sibling_exe("GalaxySettings") { Some(e) => shell::run(&e.to_string_lossy(), "--page apps"), None => shell::open_path("ms-settings:appsfeatures") }
            }
            Cmd::Lock => crate::startmenu::winx("lock"),
            Cmd::WinX("search") => self.toggle_launcher(),
            Cmd::WinX(c) => crate::startmenu::winx(c),
            Cmd::PowerMenu => { let m = Self::power_menu(); self.show_menu_at_cursor(m); }
            Cmd::GalaxySettingsTaskbar => { if let Some(e) = crate::config::sibling_exe("GalaxySettings") { shell::run(&e.to_string_lossy(), "--page taskbar"); } }
            Cmd::NowPerformance => self.set_now_perf(!self.cfg.now_perf),
            Cmd::GalaxyTasks => { if let Some(e) = crate::config::sibling_exe("GalaxyTasks") { shell::run(&e.to_string_lossy(), ""); } }
            Cmd::LaunchApp(id) => Self::launch_id(&id),
            Cmd::PinApp { name, id } => {
                let is_exe = std::path::Path::new(&id).is_absolute(); // (else a Start-menu id)
                let (aumid, path) = if is_exe { (None, Some(id)) } else { (Some(id), None) };
                self.cfg.pins.push(Pin { name, aumid, path, suite: false });
                self.save_cfg();
                self.rebuild();
            }
            Cmd::RestoreExplorer => { crate::shellmode::disable(); safety::message_async("Explorer will be the Windows shell again from your next sign-in.", false); }
        }
    }

    /// Cosmos Select: hosted in this process (started on first use, freed 60 s after the last),
    /// or the separate GalaxySelect.exe when "Run separately" is chosen.
    fn run_select(&mut self) {
        if crate::modules::safe() { return; }
        if self.select_logs < 40 {
            self.select_logs += 1;
            crate::modules::log(&format!("select: asked for{}", if crate::modules::select::running() { " (already running)" } else { "" }));
        }
        if self.cfg.host_select && cfg!(feature = "select") {
            if crate::modules::select::trigger() {
                set_timer(self.bar.hwnd, T_SELECT_IDLE, 60_000);
            } else {
                self.module_stopped(crate::modules::SELECT);
            }
        } else if let Some(e) = &self.select_exe { shell::run(e, "--now"); }
    }

    fn select_available(&self) -> bool { if crate::modules::safe() { return false; } (self.cfg.host_select && cfg!(feature = "select")) || self.select_exe.is_some() }

    /// A hosted module stopped twice: say so, with Restart on the banner.
    fn module_stopped(&mut self, module: usize) {
        let name = match module { crate::modules::SELECT => "Cosmos Select", crate::modules::RECORD => "Cosmos Record", _ => "Quick Share" };
        self.show_banner((name.into(), false, "stopped after a problem".into(), "Click to restart it".into()), Some(module));
    }

    // ------------------------------------------------------------------ search panel

    fn toggle_launcher(&mut self) {
        if self.launcher_open { return self.hide_launcher(); }
        // one bar popup at a time
        self.hide_start();
        self.hide_panel();
        self.hide_menu();
        self.launcher.load_apps();
        // just above the search box / button, like Windows' compact search flyout; typed in the box
        let anchor = self.bar_state.search_rect.unwrap_or(Rect::from_center_size(self.geo.pill.center(), egui::vec2(1.0, 1.0)));
        self.search_pill = self.cfg.search_box && self.bar_state.search_boxed;
        self.search_cursor = (0, 0);
        self.hide_peek();
        self.bar.request();
        self.place_popup(self.launch.hwnd, ui::launcher::size(self.search_h), anchor, true);
        self.launch.animate_open(crate::surface::OpenAnim::Slide);
        shell::focus_own(self.launch.hwnd);
        self.popup_opened = Instant::now();
        self.launcher_open = true;
        self.focus_query = true;
        self.query.clear();
        self.search_sel = 0;
        self.index = IndexState::Idle;
        self.hits.clear();
        self.files = Ok(Default::default());
        self.launch.request();
    }

    fn hide_launcher(&mut self) {
        if !self.launcher_open { return; }
        self.launcher_open = false;
        self.launch.animate_close(crate::surface::OpenAnim::Slide);
        // the box shows "Search" again at once; the panel keeps its layout and text while it
        // slides away (clearing them here made the close animation draw the panel with its own
        // field: the "old search panel" flashing up) and is reset when the motion has ended
        self.bar.request();
    }

    /// The search panel finished closing: forget its text and mode.
    fn launcher_closed(&mut self) {
        unsafe { let _ = ShowWindow(self.launch.hwnd, SW_HIDE); }
        if self.launcher_open { return; } // opened again meanwhile
        self.search_pill = false;
        self.query.clear();
        self.hits.clear();
        self.files = Ok(Default::default());
        self.index = IndexState::Idle;
    }

    /// Launch an app by its search id: an AUMID / Apps-folder parsing name, or an exe path.
    fn launch_id(id: &str) {
        if std::path::Path::new(id).is_absolute() { shell::launch(None, Some(id)); } else { shell::launch(Some(id), None); }
    }

    fn launcher_results_arrived(&mut self) {
        let (res, files, on) = { let mut s = self.launcher.shared.lock().unwrap(); (s.results.take(), s.files.take(), s.find_on.take()) };
        if let Some((g, r)) = files && g == self.files_gen {
            // the list is still being made: ask again soon
            if self.launcher_open && matches!(r, Err(crate::launcher::FindError::Building)) { set_timer(self.bar.hwnd, T_FILES, 1000); }
            self.files = r;
        }
        match on {
            Some(Ok(())) => self.show_osd("\u{E721}", "Instant file search is on".into(), None),
            Some(Err(crate::launcher::FindError::Declined)) | None => {}
            Some(Err(e)) => crate::safety::message_async(&e.to_string(), true),
        }
        if let Some((g, r)) = res
            && g == self.query_gen {
                match r { Ok(h) => { self.hits = h; self.index = IndexState::Done; } Err(e) => { self.hits.clear(); self.index = IndexState::Error(e); } }
            }
        self.launch.request();
        // the Start menu lists the same apps
        if self.start_open { self.start.request(); }
    }

    /// Remember something opened from the search (unless the history is off in Settings).
    fn remember(&mut self, kind: crate::search_recent::Kind, id: &str, title: &str) {
        if self.cfg.search_history { self.recent_search.add(kind, id, title); }
    }

    /// Photo / Document / File, by extension (for history entries of opened files).
    fn file_kind(path: &str) -> crate::search_recent::Kind {
        use crate::search_recent::Kind;
        if crate::settings_find::is(path) { return Kind::Action; } // (older versions skip actions they don't know)
        let ext = std::path::Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "srw" | "dng" | "arw" | "cr2" | "nef" => Kind::Photo,
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" => Kind::Document,
            _ => Kind::File,
        }
    }

    /// Open a history entry again (from its right-click menu).
    fn open_recent(&mut self, kind: crate::search_recent::Kind, id: &str) {
        use crate::search_recent::Kind;
        let title = self.recent_search.items.iter().find(|i| i.kind == kind && i.id == id).map(|i| i.title.clone()).unwrap_or_default();
        match kind {
            Kind::App => Self::launch_id(id),
            Kind::Action => self.run_action(id),
            _ => shell::open_path(id),
        }
        self.remember(kind, id, &title);
    }

    /// Built-in actions (title, search words, glyph).
    fn actions(&self) -> Vec<(&'static str, &'static str, &'static str, &'static str)> {
        let mut v = vec![
            ("screenshot", "Take a screenshot", "screenshot capture snip select region", "\u{E722}"),
            ("mic", "Mute microphone input", "microphone mic mute input", "\u{E720}"),
            ("arrange", "Arrange windows on screen", "arrange snap windows layout", "\u{E737}"),
            ("dark", "Switch dark mode", "dark light mode theme", "\u{E708}"),
            ("wifi-settings", "Wi-Fi settings", "wifi wlan network internet", "\u{E701}"),
            ("bt-settings", "Bluetooth settings", "bluetooth buds headphones pair", "\u{E702}"),
            ("display-settings", "Display settings", "display screen brightness resolution", "\u{E7F4}"),
            ("sound-settings", "Sound settings", "sound audio speaker output", "\u{E767}"),
        ];
        if crate::recordhost::hosted() || crate::config::sibling_exe("GalaxyRecord").is_some() { v.insert(1, ("record", "Record the screen", "record video screen capture", "\u{E7C8}")); }
        if crate::sharehost::hosted() || crate::config::sibling_exe("GalaxyShare").is_some() { v.push(("share", "Send with Quick Share", "quick share send nearby phone", "\u{E72D}")); }
        if self.link.state.lock().unwrap().pipe_up { v.push(("findphone", "Find my phone", "find phone ring lost", "\u{E8EA}")); }
        if crate::config::sibling_exe("GalaxyDisplay").is_some() { v.push(("display", "Cosmos Display on/off", "galaxy display tablet second screen", "\u{E7F4}")); }
        v.push(("settings", "Cosmos Settings", "settings preferences", "\u{E713}"));
        v
    }

    fn run_action(&mut self, id: &str) {
        match id {
            FIND_ON => self.launcher.turn_on_find(),
            _ if crate::settings_find::is(id) => crate::settings_find::open(id),
            "screenshot" => self.run_select(),
            "record" => { if !crate::recordhost::show_toolbar() && let Some(e) = crate::config::sibling_exe("GalaxyRecord") { shell::run(&e.to_string_lossy(), ""); } }
            "mic" => { if let Some(m) = self.volume.toggle_mic() { self.show_osd("\u{E720}", if m { "Microphone off".into() } else { "Microphone on".into() }, None); } }
            "arrange" => { shell::win_key(Some('Z')); }
            "dark" => { self.dark = !crate::control::dark_mode(); crate::control::set_dark_mode(self.dark); }
            "wifi-settings" => shell::open_path("ms-settings:network-wifi"),
            "bt-settings" => shell::open_path("ms-settings:bluetooth"),
            "display-settings" => shell::open_path("ms-settings:display"),
            "sound-settings" => shell::open_path("ms-settings:sound"),
            "share" => crate::sharehost::open(crate::sharehost::OpenPage::Home),
            "findphone" => self.link.send(serde_json::json!({"t": "find_phone"})),
            "display" => self.display_tile(),
            _ => { match crate::config::sibling_exe("GalaxySettings") { Some(e) => shell::run(&e.to_string_lossy(), ""), None => shell::open_path("ms-settings:") } }
        }
    }

    /// Ask the file search for what is typed now.
    fn ask_files(&mut self) {
        self.files_gen = self.launcher.search_files(&self.query);
        if self.query.trim().is_empty() { self.files = Ok(Default::default()); }
    }

    fn draw_launcher(&mut self) {
        use ui::launcher::{Icon, Row, Target};
        let px = (28.0 * self.launch.scale) as u32;
        let q = self.query.trim().to_string();
        let mut rows: Vec<Row> = Vec::new();
        let apps: Vec<crate::launcher::AppEntry> = self.launcher.shared.lock().unwrap().apps.clone().unwrap_or_default();
        // ids are AUMIDs / Apps-folder names, or exe paths (pins, older history): the icon loader
        // tries the Apps folder first, then the exe's own icon
        let app_icon = |me: &mut Self, id: &str, name: &str| match me.icons.get(&format!("app:{id}"), Some(id), std::path::Path::new(id).is_absolute().then_some(id), 0, px) {
            Some(t) => Icon::Tex(t, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))),
            None => Icon::Letter(name.chars().next().unwrap_or('?')),
        };
        let actions = self.actions();
        let tpx = (56.0 * self.launch.scale) as u32;
        let mut top: Vec<ui::launcher::Tile> = Vec::new();
        let mut quick: Vec<(&'static str, &'static str, &'static str)> = Vec::new();
        if q.is_empty() {
            // what was opened from the search lately, newest first; a few actions when there's none
            use crate::search_recent::Kind;
            let shown = if self.cfg.search_history { self.recent_search.shown(8) } else { Vec::new() };
            for it in shown {
                let setting = it.kind == Kind::Action && crate::settings_find::is(&it.id);
                let sub = format!("{} · {}", crate::search_recent::ago(it.at_ms), if setting { "Setting" } else { it.kind.label() });
                let (icon, target) = match it.kind {
                    Kind::App => (app_icon(self, &it.id, &it.title), Target::App(it.id.clone())),
                    Kind::Action if setting => (Icon::Glyph(crate::settings_find::glyph(&it.id)), Target::Open(it.id.clone())),
                    Kind::Action => match actions.iter().find(|a| a.0 == it.id) { Some(a) => (Icon::Glyph(a.3), Target::Action(a.0)), None => continue },
                    Kind::Photo => (self.icons.get_thumb(&it.id, tpx).map(|t| Icon::Tex(t, self.icons.square_uv(t))).unwrap_or(Icon::Glyph("\u{EB9F}")), Target::Open(it.id.clone())),
                    Kind::Document => (Icon::Glyph("\u{EA90}"), Target::Open(it.id.clone())),
                    Kind::File => (Icon::Glyph("\u{E8A5}"), Target::Open(it.id.clone())),
                };
                rows.push(Row { icon, title: it.title.clone(), subtitle: sub, action: false, target, recent: true, group: "" });
            }
            // Top apps: the bar's pins, then the apps opened most recently from the search
            let mut seen = std::collections::HashSet::new();
            let pinned: Vec<(String, String)> = self.cfg.pins.iter().filter_map(|p| p.aumid.clone().or_else(|| p.path.clone()).map(|id| (id, p.name.clone()))).collect();
            let used: Vec<(String, String)> = self.recent_search.items.iter().filter(|i| i.kind == Kind::App).map(|i| (i.id.clone(), i.title.clone())).collect();
            for (id, name) in pinned.into_iter().chain(used) {
                if top.len() >= 12 || !seen.insert(name.to_lowercase()) { continue; }
                let icon = app_icon(self, &id, &name);
                top.push(ui::launcher::Tile { icon, name, id });
            }
            // fill a short first row with Start menu apps (alphabetical), so there are always six
            if top.len() < 6 {
                for a in apps.iter() {
                    if top.len() >= 6 { break; }
                    if !seen.insert(a.name.to_lowercase()) { continue; }
                    let icon = app_icon(self, &a.id, &a.name);
                    top.push(ui::launcher::Tile { icon, name: a.name.clone(), id: a.id.clone() });
                }
            }
            quick = actions.iter().take(6).map(|(id, title, _, g)| (*id, *title, *g)).collect();
        } else {
            // one ranked list: apps, actions, then Cosmos Index hits (they stream in later)
            let mut scored: Vec<(u32, Row)> = Vec::new();
            for a in apps.iter() {
                if let Some(sc) = crate::launcher::score(&a.name, &q) {
                    let icon = app_icon(self, &a.id, &a.name);
                    // used from the search before: a little higher
                    let boost = self.recent_search.contains(crate::search_recent::Kind::App, &a.id) as u32;
                    scored.push(((sc * 2 + 1).saturating_sub(boost * 2), Row { icon, title: a.name.clone(), subtitle: "App".into(), action: false, target: Target::App(a.id.clone()), recent: false, group: "" }));
                }
            }
            // (the settings among them come from the full list below)
            for (id, title, words, g) in actions.iter().filter(|a| !a.0.ends_with("-settings")) {
                let best = crate::launcher::score(title, &q).or_else(|| words.split(' ').any(|w| w.starts_with(&q.to_lowercase())).then_some(2));
                let boost = self.recent_search.contains(crate::search_recent::Kind::Action, id) as u32;
                if let Some(sc) = best { scored.push(((sc * 2 + 2).saturating_sub(boost * 2), Row { icon: Icon::Glyph(g), title: (*title).into(), subtitle: String::new(), action: true, target: Target::Action(id), recent: false, group: "" })); }
            }
            // settings: Cosmos Settings' rows and Windows' pages (English and German words)
            for f in crate::settings_find::find(&q, crate::config::sibling_exe("GalaxySettings").is_some(), 4) {
                let boost = self.recent_search.contains(crate::search_recent::Kind::Action, &f.id) as u32;
                scored.push((f.rank.saturating_sub(boost * 2), Row { icon: Icon::Glyph(f.glyph), title: f.title, subtitle: f.subtitle, action: false, target: Target::Open(f.id), recent: false, group: "" }));
            }
            scored.sort_by_key(|x| x.0);
            rows.extend(scored.into_iter().map(|x| x.1).take(12));
            let files = match &self.files {
                Ok(f) => {
                    for h in &f.hits {
                        use crate::search_recent::Kind;
                        let path = h.path.to_string_lossy().to_string();
                        let title = h.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
                        let icon = match Self::file_kind(&path) {
                            _ if h.is_dir() => Icon::Glyph(ic::FOLDER),
                            Kind::Photo => self.icons.get_thumb(&path, tpx).map(|t| Icon::Tex(t, self.icons.square_uv(t))).unwrap_or(Icon::Glyph("\u{EB9F}")),
                            Kind::Document => Icon::Glyph("\u{EA90}"),
                            _ => Icon::Glyph("\u{E8A5}"),
                        };
                        let subtitle = h.path.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                        rows.push(Row { icon, title, subtitle, action: false, target: Target::Open(path), recent: false, group: "Files" });
                    }
                    f.hits.iter().map(|h| h.path.clone()).collect::<Vec<_>>()
                }
                Err(crate::launcher::FindError::Off) if crate::launcher::OFFER_FIND => {
                    rows.push(Row { icon: Icon::Glyph("\u{E721}"), title: "Turn on instant file search".into(), subtitle: "Finds any file by its name. Windows asks for permission once.".into(), action: false, target: Target::Action(FIND_ON), recent: false, group: "Files" });
                    Vec::new()
                }
                Err(_) => Vec::new(),
            };
            // (what stands above already isn't shown twice)
            for h in self.hits.clone().into_iter().filter(|h| !files.iter().any(|f| f.as_os_str().eq_ignore_ascii_case(h.path.as_os_str()))) {
                let path = h.path.to_string_lossy().to_string();
                let name = h.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
                let date = std::fs::metadata(&h.path).ok().and_then(|m| m.modified().ok()).map(|t| {
                    let ms = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                    let (y, m, d) = ui::panel::civil_from_days((ms + Self::local_offset_ms()).div_euclid(86_400_000));
                    format!("{d:02}.{m:02}.{y}")
                }).unwrap_or_default();
                let (icon, subtitle) = match h.kind {
                    crate::launcher::Kind::Image => {
                        let thumb = h.thumb.as_ref().map(|t| t.to_string_lossy().to_string()).unwrap_or_else(|| path.clone());
                        let icon = self.icons.get_thumb(&thumb, tpx).map(|t| Icon::Tex(t, self.icons.square_uv(t))).unwrap_or(Icon::Glyph("\u{EB9F}"));
                        let why = match h.why.as_deref() { Some(w) if w.contains("content") => " • matches the picture", Some(w) if w.contains("text") => " • text in the picture", _ => "" };
                        (icon, format!("Photo • {date}{why}"))
                    }
                    crate::launcher::Kind::Pdf => (Icon::Glyph("\u{EA90}"), h.snippet.clone().unwrap_or_else(|| format!("PDF • {date}"))),
                    crate::launcher::Kind::File => (Icon::Glyph("\u{E8A5}"), h.snippet.clone().unwrap_or_else(|| format!("File • {date}"))),
                };
                rows.push(Row { icon, title: name, subtitle, action: false, target: Target::Open(path), recent: false, group: if files.is_empty() { "" } else { "Photos and documents" } });
            }
        }
        let view = ui::launcher::View { rows: &rows, busy: self.index == IndexState::Searching, note: (!q.is_empty() && matches!(self.files, Err(crate::launcher::FindError::Building))).then_some("The list of your files is being made. It takes some seconds."), pill: self.search_pill, home: q.is_empty(), top: &top, quick: &quick };
        let mut acts = Vec::new();
        let mut res = None;
        let (qm, f, sel) = (&mut self.query, &mut self.focus_query, &mut self.search_sel);
        self.launch.frame(&self.dev, &self.icons.textures, |ui| { res = Some(ui::launcher::draw(ui, qm, f, sel, &view, &mut acts)); });
        let changed = res.as_ref().is_some_and(|r| r.changed);
        if let Some(r) = &res {
            // the bar's search box draws the text and caret
            if self.search_pill && (r.changed || r.cursor != self.search_cursor) { self.search_cursor = r.cursor; self.bar.request(); }
            // the card is exactly as tall as its content (bottom stays on the bar, grows upwards)
            let want = r.want_h.clamp(ui::launcher::MIN_H, ui::launcher::MAX_H).ceil();
            if self.launcher_open && (want - self.search_h).abs() > 1.0 {
                self.search_h = want;
                let anchor = self.bar_state.search_rect.unwrap_or(Rect::from_center_size(self.geo.pill.center(), egui::vec2(1.0, 1.0)));
                self.place_popup(self.launch.hwnd, ui::launcher::size(want), anchor, false);
                self.launch.request();
            }
        }
        if changed {
            // debounce: ask Cosmos Index 250 ms after the last keystroke
            set_timer(self.bar.hwnd, T_QUERY, 250);
            // (the file search answers at once; its last hits stay until then)
            self.ask_files();
            self.launch.request();
        }
        if self.launch.closing() { acts.clear(); } // no clicks on a panel that's going away
        for a in acts {
            use ui::launcher::Act;
            match a {
                Act::Run(t) => {
                    self.hide_launcher();
                    let name = rows.iter().find(|r| r.target == t).map(|r| r.title.clone()).unwrap_or_default();
                    match t {
                        Target::App(id) => {
                            let name = if name.is_empty() { top.iter().find(|t| t.id == id).map(|t| t.name.clone()).unwrap_or_default() } else { name };
                            self.remember(crate::search_recent::Kind::App, &id, &name);
                            Self::launch_id(&id);
                        }
                        Target::Action(FIND_ON) => self.run_action(FIND_ON),
                        Target::Action(id) => { self.remember(crate::search_recent::Kind::Action, id, &name); self.run_action(id); }
                        Target::Open(path) => { self.remember(Self::file_kind(&path), &path, &name); if crate::settings_find::is(&path) { crate::settings_find::open(&path); } else { shell::open_path(&path); } }
                    }
                }
                Act::Close => self.hide_launcher(),
                Act::ClearRecent => { self.recent_search.clear(); self.launch.request(); }
                Act::RecentMenu(i) => {
                    use crate::search_recent::Kind;
                    let Some(row) = rows.get(i) else { continue };
                    let (kind, id) = match &row.target {
                        Target::App(id) => (Kind::App, id.clone()),
                        Target::Action(id) => (Kind::Action, id.to_string()),
                        Target::Open(p) => (Self::file_kind(p), p.clone()),
                    };
                    self.hide_launcher();
                    let mut e = vec![Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::OpenRecent(kind, id.clone()), danger: false })];
                    if kind == Kind::App { e.push(Some(Entry { icon: ic::PIN, label: "Pin to taskbar".into(), cmd: Cmd::PinApp { name: row.title.clone(), id: id.clone() }, danger: false })); }
                    if kind.is_file() { e.push(Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(id.clone()), danger: false })); }
                    e.push(None);
                    e.push(Some(Entry { icon: ic::CLOSE, label: "Remove from recent".into(), cmd: Cmd::RemoveRecent(kind, id), danger: false }));
                    self.show_menu_at_cursor(Menu::new(Some(row.title.clone()), None, e));
                }
                Act::FileMenu(i) => {
                    let Some(Row { target: Target::Open(path), title, .. }) = rows.get(i) else { continue };
                    self.hide_launcher();
                    let e = vec![
                        Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::OpenRecent(Self::file_kind(path), path.clone()), danger: false }),
                        Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(path.clone()), danger: false }),
                    ];
                    self.show_menu_at_cursor(Menu::new(Some(title.clone()), None, e));
                }
                Act::Context(id, name) => {
                    self.hide_launcher();
                    let mut e = vec![
                        Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::LaunchApp(id.clone()), danger: false }),
                        Some(Entry { icon: ic::PIN, label: "Pin to taskbar".into(), cmd: Cmd::PinApp { name: name.clone(), id: id.clone() }, danger: false }),
                    ];
                    if std::path::Path::new(&id).is_absolute() { e.push(Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(id.clone()), danger: false })); }
                    e.push(None);
                    e.push(Some(Entry { icon: ic::MORE, label: "Show more options".into(), cmd: Cmd::MoreOptions(if std::path::Path::new(&id).is_absolute() { id.clone() } else { format!(r"shell:AppsFolder\{id}") }), danger: false }));
                    let icon = self.icons.peek(&format!("app:{id}"));
                    self.show_menu_at_cursor(Menu::new(Some(name), icon, e));
                }
            }
        }
    }

    // ------------------------------------------------------------------ shell mode: tray, OSD, keys

    fn show_tray(&mut self) {
        self.end_now_card();
        if self.tray_open { return self.hide_menu(); } // a second click closes
        crate::trayfind::again();
        let n = { let mut t = crate::trayhost::icons(); t.prune(); t.shown().len() };
        let anchor = self.bar_state.hover.clone().map(|h| h.1).unwrap_or(Rect::from_center_size(egui::pos2(self.geo.pill.right() - 200.0, self.geo.pill.center().y), egui::vec2(1.0, 1.0)));
        self.tray_place = (anchor, n);
        self.place_popup(self.menu.hwnd, ui::tray::size(n), anchor, true);
        self.menu.animate_open(crate::surface::OpenAnim::Scale);
        shell::focus_own(self.menu.hwnd);
        self.popup_opened = Instant::now();
        self.tray_open = true;
        self.menu.request();
    }

    fn show_osd(&mut self, glyph: &'static str, label: String, level: Option<f32>) {
        // (the volume keys don't take a ringing call away)
        if self.ringing() { return; }
        // pop-ups for keys go above the full bar
        self.popup_host = None;
        if self.banner_item.is_some() { self.drop_banner(); }
        let size = egui::vec2(300.0 + 2.0 * peek::MARGIN, 52.0 + 2.0 * peek::MARGIN);
        let anchor = Rect::from_center_size(egui::pos2(self.geo.pill.center().x, self.geo.pill.center().y), egui::vec2(1.0, 1.0));
        self.place_popup(self.banner.hwnd, size, anchor, false);
        self.banner.frame_active();
        self.osd = Some((glyph, label, level));
        self.banner.request();
        set_timer(self.bar.hwnd, T_OSD, 1500);
    }

    /// App commands (Fn media/volume/mic keys) that Explorer would handle; shell mode only.
    fn app_command(&mut self, cmd: u32) {
        crate::keys::log("shell", crate::keys::appcommand_name(cmd));
        if !crate::shellmode::active() { return; } // Explorer handles them
        match cmd {
            8 => { if let Some(m) = self.volume.toggle_mute() { self.vol = self.volume.read(); self.show_osd(if m { ic::MUTE } else { ic::VOLUME[3] }, if m { "Muted".into() } else { "Sound on".into() }, None); } }
            9 | 10 => {
                if let Some(v) = self.volume.nudge(if cmd == 10 { 0.02 } else { -0.02 }) {
                    self.vol = self.volume.read();
                    self.show_osd(ic::VOLUME[((v * 3.0).ceil() as usize).min(3)], format!("{:.0}", v * 100.0), Some(v));
                }
            }
            24 | 44 => { if let Some(m) = self.volume.toggle_mic() { self.show_osd("\u{E720}", if m { "Microphone off".into() } else { "Microphone on".into() }, None); } }
            11..=14 | 46 | 47 => crate::shellmode::media_command(cmd),
            _ => {}
        }
        self.bar.request();
    }

    fn shell_hotkey(&mut self, id: i32) {
        match id {
            HK_FILES => match crate::config::sibling_exe("GalaxyFiles") { Some(e) => shell::run(&e.to_string_lossy(), ""), None => shell::run_explorer() },
            HK_RUN => crate::shellmode::run_dialog(self.bar.hwnd),
            HK_TASKMGR => shell::task_manager(),
            HK_SETTINGS => crate::startmenu::winx("settings"),
            HK_WINX => { let m = self.winx_menu(); let x = self.bar_state.start_rect.map_or(self.geo.pill.left() + 40.0, |r| r.center().x); self.show_menu(m, x); }
            HK_EMERGENCY => { crate::modules::log("shell: Ctrl+Shift+Alt+E → Explorer takes over"); unsafe { PostQuitMessage(0) } }
            HK_WIN_A => self.open_panel_here(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Control }),
            HK_SNIP => { crate::modules::log("keys: Win+Shift+S"); shell::open_path("ms-screenclip:") }
            n if (HK_NUM..HK_NUM + 9).contains(&n) => {
                // Win+number: the n-th app on the bar (Cosmos group first, like it's drawn)
                let order: Vec<String> = self.tasks.groups.iter().filter(|g| g.suite).chain(self.tasks.groups.iter().filter(|g| !g.suite)).map(|g| g.key.clone()).collect();
                if let Some(k) = order.get((n - HK_NUM) as usize) { self.activate_group(k); }
            }
            HK_DESKTOP => {
                // show desktop: minimize every app window; the next Win+D brings them back
                if self.desktop_shown.is_empty() {
                    for h in self.tasks.tracked().collect::<Vec<_>>() {
                        if unsafe { !IsIconic(HWND(h as _)).as_bool() } { self.minimize_window(HWND(h as _)); self.desktop_shown.push(h); }
                    }
                } else {
                    for h in self.desktop_shown.drain(..) { unsafe { let _ = ShowWindowAsync(HWND(h as _), SW_RESTORE); } }
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ Now Bar

    /// Everything live right now, most important first (calls > recording > progress > media).
    fn activities(&self) -> Vec<crate::nowbar::Activity> {
        use crate::nowbar::{Activity, Source};
        let mut v: Vec<Activity> = self.live.clone();
        let media_actions = |playing: bool| vec![("prev".to_string(), "\u{E892}".to_string()), ("toggle".into(), if playing { "\u{E769}".into() } else { "\u{E768}".into() }), ("next".into(), "\u{E893}".into())];
        let mut session = false; // Cosmos Music's own
        let players = self.win_media.shared.lock().unwrap().clone();
        for mut m in players {
            let own = crate::musicbar::is_music(&m.info.app);
            session |= own;
            if own { m.info.music = crate::musicbar::info(); } else { crate::web::dress(&mut m, &self.tasks.groups); }
            v.push(Activity { id: format!("winmedia:{}", m.title), source: Source::WinMedia, icon: "\u{E8D6}".into(), title: m.title, text: m.artist,
                progress: None, accent: None, actions: media_actions(m.playing), urgent: false, playing: m.playing, expires_ms: None, low: false, media: Some(m.info), rec: None, load: None, busy: false });
        }
        if !session && let Some(i) = crate::musicbar::info().filter(|i| i.elsewhere()) {
            v.push(crate::musicbar::activity(&i, self.bar.hwnd, WM_MEDIA, media_actions(i.playing)));
        }
        let link = self.link.state.lock().unwrap();
        if let Some(pm) = link.media.clone() {
            let label = if pm.label.is_empty() { crate::nowbar::app_name(&pm.app) } else { pm.label.clone() };
            let info = crate::nowbar::MediaInfo {
                app: pm.app.clone(), app_name: label, pos_ms: pm.pos_ms, dur_ms: pm.dur_ms, at: pm.at,
                caps: crate::nowbar::Caps { play_pause: true, next: true, prev: true, ..Default::default() },
                art: pm.art.clone(), custom: pm.actions.clone(), phone: true, ..Default::default()
            };
            v.push(Activity { id: format!("phonemedia:{}", pm.title), source: Source::PhoneMedia, icon: "\u{E8EA}".into(), title: pm.title, text: pm.artist,
                progress: None, accent: None, actions: media_actions(pm.playing), urgent: false, playing: pm.playing, expires_ms: None, low: false, media: Some(info), rec: None, load: None, busy: false });
        }
        for n in link.notifs.iter().filter(|n| crate::link::is_call(n)) {
            v.push(Activity { id: format!("call:{}", n.key), source: Source::PhoneCall(n.key.clone()), icon: "\u{E717}".into(), title: n.title.clone(), text: n.text.clone(),
                progress: None, accent: None, actions: n.actions.iter().map(|a| (a.id.clone(), a.title.clone())).collect(), urgent: true, playing: false, expires_ms: None, low: false, media: None, rec: None, load: None, busy: false });
        }
        drop(link);
        if !self.updates.is_empty() {
            let n = self.updates.len();
            v.push(Activity { id: format!("updates:{n}"), source: Source::App("Update".into()), icon: "\u{E895}".into(), title: format!("Updates ready ({n})"),
                text: self.updates.iter().map(|u| format!("{} {}", if u.name.is_empty() { &u.app } else { &u.name }, u.version)).collect::<Vec<_>>().join(", "), progress: None, accent: None,
                actions: vec![("install".into(), "Install".into())], urgent: false, playing: false, expires_ms: None, low: true, media: None, rec: None, load: None, busy: false });
        }
        v.retain(|a| !self.now_dismissed.contains(&a.id));
        let load = self.cfg.now_perf.then(|| {
            use crate::sysload::{Kind, load};
            let (load, pins) = (load(), self.perf_pins());
            let text = pins.iter().map(|k: &Kind| format!("{} {}", k.short(), k.text(load.now(*k)))).collect::<Vec<_>>().join("  ");
            Activity { id: "load".into(), source: Source::Load, icon: "\u{E9D9}".into(), title: "Performance".into(), text, progress: None, accent: None, actions: Vec::new(), urgent: false,
                playing: false, expires_ms: None, low: false, media: None, rec: None, load: Some(crate::sysload::Item { load, pins }), busy: false }
        });
        // low-priority items only when nothing else is going on
        if v.iter().any(|a| !a.low) { v.retain(|a| !a.low); }
        v.extend(load);
        v.sort_by_key(|a| a.rank());
        v
    }

    /// The performance values on the pill.
    fn perf_pins(&self) -> Vec<crate::sysload::Kind> { self.cfg.now_perf_pins.iter().filter_map(|p| crate::sysload::Kind::of(p)).collect() }

    fn set_now_perf(&mut self, on: bool) {
        self.cfg.now_perf = on;
        self.save_cfg();
        // just switched on: show it, also while music plays
        (self.now_sel, self.now_pick) = (0, on.then(|| "load".to_string()));
        self.bar.request();
    }

    /// Say what has to be measured: only the values someone can see now.
    fn want_load(&self, on_pill: bool) {
        let seen = on_pill && !self.fullscreen && self.slide > 0.5 && !self.locked && !self.screen_off && !self.now_open;
        crate::sysload::bar(if seen { crate::sysload::mask(&self.perf_pins()) } else { 0 });
        if !self.now_open { crate::sysload::card(false); }
    }

    /// The PC can be seen again. Whatever says so counts: after modern standby Windows' message that
    /// the screen is on can be missing or come before "off" (0.3.27: the numbers stood still).
    fn seen_again(&mut self) {
        if !self.locked && !self.screen_off { return; }
        (self.locked, self.screen_off) = (false, false);
        self.bar.request();
        if self.now_open { self.menu.request(); }
    }

    /// Can the Now Bar be seen (an empty one counts: the next item would be)?
    fn tell_visible(&mut self) {
        let room = self.bar_state.now_rect.is_some() || self.activities().is_empty();
        self.now_visible.set(room && !self.fullscreen && self.slide > 0.5);
    }

    fn now_shows_load(&self) -> bool { self.cfg.now_perf && self.activities().get(self.now_sel).is_some_and(|a| a.load.is_some()) }

    /// Something changed in a Start menu folder (FindFirstChangeNotification in the main loop).
    pub fn on_start_menu_changed(&mut self) { set_timer(self.bar.hwnd, T_APPS, 2000); }

    /// Something changed in Cosmos Music's folder.
    pub fn on_music_changed(&mut self) {
        if !crate::musicbar::changed() { return; }
        self.publish_lock();
        self.bar.request();
        if self.now_open { self.menu.request(); }
    }

    /// The live folder changed: re-read it and arm one timer for the next expiry (if any).
    pub fn on_live_changed(&mut self) {
        let now = Self::now_ms();
        let live = crate::nowbar::read_live(now);
        // a recording or Cosmos AI just started, or it has a question: show that, whatever the pill showed before
        let new = |f: fn(&crate::nowbar::Activity) -> bool| live.iter().any(|a| f(a) && !self.live.iter().any(|b| b.id == a.id && f(b)));
        if new(|a| a.rec.is_some()) || new(|a| a.stoppable()) || new(|a| a.agent() && a.urgent) { (self.now_sel, self.now_pick) = (0, None); }
        self.live = live;
        // the widget's marker lies in the same folder
        if crate::lockbar::wanted() != self.lockbar.is_some() { self.lockbar = if self.lockbar.is_some() { None } else { Some(crate::lockbar::Publisher::new()) }; }
        self.publish_lock();
        kill_timer(self.bar.hwnd, T_LIVE_EXPIRE);
        if let Some(next) = self.live.iter().filter_map(|a| a.expires_ms).min() {
            set_timer(self.bar.hwnd, T_LIVE_EXPIRE, (next - now).clamp(50, 86_400_000) as u32);
        }
        self.bar.request();
        if self.now_open { self.menu.request(); }
    }

    /// The Now Bar on Windows' lock screen, while that widget is in use.
    fn publish_lock(&mut self) {
        if self.lockbar.is_none() { return; }
        let shown = crate::lockbar::pick(&self.activities(), crate::lockbar::local_clock);
        if let Some(p) = &mut self.lockbar { p.show(shown); }
    }

    fn open_now_card(&mut self) {
        let acts = self.activities();
        if acts.is_empty() || self.bar_state.now_rect.is_none() { return; }
        if self.now_open && self.now_morph.1 { return self.hide_menu(); } // a second tap closes
        self.hide_peek();
        self.hide_panel();
        self.hide_launcher();
        self.menu_open = None;
        self.tray_open = false;
        self.now_sel = self.now_sel.min(acts.len() - 1);
        self.now_expand = Default::default();
        match acts[self.now_sel].media.as_ref().and_then(|m| m.music.as_ref()) {
            Some(m) if m.browser.is_empty() => crate::musicbar::send("refresh"),
            Some(m) => { crate::web::refresh_volume(&m.browser); self.web_volume_at = Instant::now(); }
            None => {}
        }
        if !self.place_now_card(&acts) { return; }
        self.now_grow = (self.now_h, self.now_h, Instant::now());
        shell::focus_own(self.menu.hwnd);
        self.popup_opened = Instant::now();
        self.now_open = true;
        self.now_morph = (Instant::now(), true);
        self.menu.request();
        self.bar.request();
    }

    /// Size and place the card window: the card above the pill (left edges aligned at the left
    /// edge, right edges next to the status icons), the window covering the card *and* the pill
    /// so the card can grow out of it. Stores the pill and card rects (window points).
    fn place_now_card(&mut self, acts: &[crate::nowbar::Activity]) -> bool {
        let Some(pr) = self.bar_state.now_rect else { return false };
        let s = self.bar.scale;
        let br = self.bar_screen();
        let mon = appbar::primary_monitor();
        self.now_h = ui::nowbar::card_h(acts, self.now_sel, self.now_expand);
        let (cw, ch) = (ui::nowbar::CARD_W * s, self.now_h * s);
        let pill = [br.left as f32 + pr.left() * s, br.top as f32 + pr.top() * s, br.left as f32 + pr.right() * s, br.top as f32 + pr.bottom() * s];
        let left = self.cfg.now_bar_pos == crate::config::NowBarPos::Left;
        let cx0 = (if left { pill[0] } else { pill[2] - cw }).min(mon.right as f32 - cw - 8.0 * s).max(mon.left as f32 + 8.0 * s);
        let cy1 = br.top as f32 + self.geo.pill.top() * s - 8.0 * s;
        let card = [cx0, cy1 - ch, cx0 + cw, cy1];
        let m = peek::MARGIN * s;
        let win = RECT {
            left: ((card[0].min(pill[0]) - m).floor() as i32).max(mon.left),
            top: ((card[1] - m).floor() as i32).max(mon.top),
            right: ((card[2].max(pill[2]) + m).ceil() as i32).min(mon.right),
            bottom: ((pill[3] + 2.0).ceil() as i32).min(mon.bottom),
        };
        let to_pt = |r: [f32; 4]| Rect::from_min_max(egui::pos2((r[0] - win.left as f32) / s, (r[1] - win.top as f32) / s), egui::pos2((r[2] - win.left as f32) / s, (r[3] - win.top as f32) / s));
        self.now_geom = (to_pt(pill), to_pt(card), acts.len(), self.now_sel);
        unsafe { let _ = SetWindowPos(self.menu.hwnd, Some(HWND_TOPMOST), win.left, win.top, win.right - win.left, win.bottom - win.top, SWP_SHOWWINDOW); }
        true
    }

    /// Close the Now Bar card at once (another menu needs the window).
    fn end_now_card(&mut self) {
        if !std::mem::take(&mut self.now_open) { return; }
        crate::sysload::card(false);
        unsafe { let _ = ShowWindow(self.menu.hwnd, SW_HIDE); }
        self.bar.request();
    }

    /// GPU textures for an album cover (cached by its key, at most four).
    fn art_tex(&mut self, art: &crate::art::Art) -> Option<(egui::TextureId, egui::TextureId)> {
        let u = egui::TextureId::User;
        if let Some(e) = self.art_tex.iter().find(|e| e.0 == art.key) { return Some((u(e.1), u(e.2))); }
        let t = crate::gfx::texture_from_rgba(&self.dev, art.thumb.0, art.thumb.1, &art.thumb.2)?;
        let b = crate::gfx::texture_from_rgba(&self.dev, art.bg.0, art.bg.1, &art.bg.2)?;
        let (ti, bi) = (self.art_next, self.art_next + 1);
        self.art_next += 2;
        self.icons.textures.insert(ti, t);
        self.icons.textures.insert(bi, b);
        self.art_tex.push((art.key, ti, bi));
        if self.art_tex.len() > 4 {
            let (_, a, b) = self.art_tex.remove(0);
            self.icons.textures.remove(&a);
            self.icons.textures.remove(&b);
        }
        Some((u(ti), u(bi)))
    }

    /// The icon of an activity's player (Windows app or phone app), if known.
    fn activity_icon(&mut self, a: &crate::nowbar::Activity, px: u32) -> Option<egui::TextureId> {
        let m = a.media.as_ref()?;
        if m.phone {
            let key = self.link.state.lock().unwrap().media.as_ref().and_then(|p| p.icon_key.clone())?;
            let path = crate::link::icon_path(&key);
            return path.is_file().then(|| self.icons.get_thumb(&path.to_string_lossy(), px)).flatten();
        }
        if let Some(b) = m.music.as_ref().map(|m| m.browser.as_str()).filter(|b| !b.is_empty())
            && let Some(exe) = self.tasks.groups.iter().filter_map(|g| g.exe.clone()).find(|e| crate::web::is_exe(e, b)) {
            return self.icons.get(&format!("app:{exe}"), None, Some(&exe), 0, px);
        }
        // a Store/Start-menu entry with the player's name gives the best icon (Spotify's AUMID
        // "Spotify.exe" has none of its own)
        let entry = self.launcher.shared.lock().unwrap().apps.as_ref()
            .and_then(|l| l.iter().find(|e| e.name.eq_ignore_ascii_case(&m.app_name)).map(|e| e.id.clone()));
        let id = entry.unwrap_or_else(|| m.app.clone());
        let exe = std::path::Path::new(&id).is_absolute().then_some(id.as_str());
        self.icons.get(&format!("app:{id}"), Some(&id), exe, 0, px)
    }

    /// Spotify heart: shown when the Web API is connected and knows the playing track.
    fn spotify_liked(&self, a: &crate::nowbar::Activity) -> Option<bool> {
        let m = a.media.as_ref()?;
        if m.phone || !crate::nowbar::plays_spotify(&m.app) { return None; }
        let s = self.spotify.shared.lock().unwrap();
        s.track.as_ref().filter(|t| s.connected && t.title == a.title).map(|t| t.liked)
    }

    /// Items changed places: stay on the one chosen by hand.
    fn follow_pick(&mut self, acts: &[crate::nowbar::Activity]) {
        let Some(k) = &self.now_pick else { return };
        match acts.iter().position(|a| now_key(a) == *k) { Some(i) => self.now_sel = i, None => (self.now_sel, self.now_pick) = (0, None) }
    }

    /// Jump in what a Windows media session plays. Shown at once: the player's answer takes a moment.
    fn seek_media(&mut self, key: &str, ms: i64) {
        self.win_media.send(key, crate::nowbar::MediaCmd::Seek(ms));
        if let Some(m) = self.win_media.shared.lock().unwrap().iter_mut().find(|m| m.info.key == key) { m.info.pos_ms = ms; m.info.at = Some(Instant::now()); }
        self.bar.request();
    }

    fn now_action(&mut self, a: &crate::nowbar::Activity, action: &str) {
        use crate::nowbar::{MediaCmd, Source};
        use ui::nowbar::Expand;
        if let Some(l) = action.strip_prefix("expand:") {
            let l = if l == "queue" { Expand::Queue } else { Expand::Devices };
            self.now_expand = if self.now_expand == l { Expand::None } else { l };
            return;
        }
        if let Some(m) = a.media.as_ref().and_then(|m| m.music.as_ref()).filter(|m| !m.browser.is_empty()) {
            if action == "music:open" {
                self.hide_menu();
                if let Some(h) = crate::web::window(&m.browser, &a.title, &self.tasks) { self.activate_window(HWND(h as _)); }
                return;
            }
            if let Some(v) = action.strip_prefix("music:volume:").and_then(|v| v.parse().ok()) { return crate::web::set_volume(&m.browser, v); }
        }
        if let Some(by) = action.strip_prefix("skip:").and_then(|v| v.parse().ok()) {
            if let Some(m) = &a.media { self.seek_media(&m.key, crate::web::skip(m, a.playing, by)); }
            return;
        }
        if let Some(c) = action.strip_prefix("music:") {
            crate::musicbar::send(c);
            if c == "open" { self.hide_menu(); }
            return;
        }
        let m = a.media.clone().unwrap_or_default();
        match &a.source {
            Source::App(app) if a.id.starts_with("updates:") => { let _ = app; if crate::updates::install(&self.updates) { quit("installing updates") } }
            Source::App(app) => {
                crate::nowbar::send_action(app, &a.id, action);
                // (sharing the screen: Lounge comes up, and what to share is picked there)
                if (a.agent() || a.call()) && action == "open" || a.call() && action.starts_with("screen_") { self.hide_menu(); }
            }
            Source::WinMedia => match action {
                "like" => self.spotify.toggle(),
                "shuffle" => self.win_media.send(&m.key, MediaCmd::Shuffle(m.shuffle != Some(true))),
                // off → all → one → off, like Spotify and Media Player
                "repeat" => self.win_media.send(&m.key, MediaCmd::Repeat(match m.repeat { Some(0) | None => 2, Some(2) => 1, _ => 0 })),
                "prev" => self.win_media.send(&m.key, MediaCmd::Prev),
                "next" => self.win_media.send(&m.key, MediaCmd::Next),
                _ => self.win_media.send(&m.key, MediaCmd::Toggle),
            },
            Source::Load => {
                if let Some(id) = action.strip_prefix("pin:") {
                    let pins = &mut self.cfg.now_perf_pins;
                    match pins.iter().position(|p| p == id) {
                        // one always stays, more than three don't fit
                        Some(i) => if pins.len() > 1 { pins.remove(i); },
                        None => { if pins.len() >= 3 { pins.remove(0); } pins.push(id.into()); }
                    }
                    self.save_cfg();
                    self.bar.request();
                } else if let Some(m) = action.strip_prefix("mode:").and_then(|i| i.parse().ok()).and_then(|i: usize| crate::perfmode::Mode::ALL.get(i)) { self.set_perf(*m); }
                else if action == "tasks" { self.hide_menu(); if let Some(e) = crate::config::sibling_exe("GalaxyTasks") { shell::run(&e.to_string_lossy(), ""); } }
            }
            Source::Music => crate::musicbar::send(match action { "prev" => "prev", "next" => "next", _ => "toggle" }),
            Source::PhoneMedia => {
                if let Some(id) = action.strip_prefix("custom:") { self.link.send(serde_json::json!({"t": "media_action", "action": id})); return; }
                let cmd = match action { "prev" => "prev", "next" => "next", _ => if a.playing { "pause" } else { "play" } };
                self.link.send(serde_json::json!({"t": "media_cmd", "cmd": cmd}));
            }
            Source::PhoneCall(key) => self.link.action(key, action, None),
        }
    }

    fn draw_now_card(&mut self) {
        let acts = self.activities();
        if acts.is_empty() { self.end_now_card(); return; }
        self.follow_pick(&acts);
        let sel = self.now_sel.min(acts.len() - 1);
        // the stack changed (an activity came or went, another was selected): new size, no motion
        let full = crate::surface::motion::full();
        let want = ui::nowbar::card_h(&acts, sel, self.now_expand);
        if self.now_geom.2 != acts.len() || self.now_geom.3 != sel {
            // another item, or one more or less in the stack: its height glides too, and in the end
            // the window is placed again (the pill has another width)
            self.now_sel = sel;
            (self.now_geom.2, self.now_geom.3) = (acts.len(), sel);
            self.now_grow = (glide_h(self.now_grow).0, want, Instant::now());
            self.now_replace = true;
            if want > self.now_h && !self.place_now_card(&acts) { self.end_now_card(); return; }
        } else if self.now_grow.1 != want {
            // the card gets taller or shorter: it glides there. The window grows first and
            // shrinks last
            self.now_grow = (glide_h(self.now_grow).0, want, Instant::now());
            if want > self.now_h && !self.place_now_card(&acts) { self.end_now_card(); return; }
        }
        let (h, still) = glide_h(self.now_grow);
        if still && (self.now_h != want || std::mem::take(&mut self.now_replace)) && !self.place_now_card(&acts) { self.end_now_card(); return; }
        let (t0, opening) = self.now_morph;
        let dur = if !full { crate::surface::motion::REDUCED_S } else if opening { crate::surface::motion::OPEN_S } else { crate::surface::motion::CLOSE_S };
        let t = (t0.elapsed().as_secs_f32() / dur).min(1.0);
        let e = match (opening, full) {
            (true, true) => crate::surface::motion::decelerate(t),
            (false, true) => 1.0 - crate::surface::motion::accelerate(t),
            (true, false) => t,
            (false, false) => 1.0 - t,
        };
        if !opening && t >= 1.0 { self.end_now_card(); return; }
        let a = acts[sel].clone();
        let px = (16.0 * self.menu.scale) as u32;
        let mut look = ui::nowbar::CardLook { icon: self.activity_icon(&a, px.max(32)), liked: self.spotify_liked(&a), reduced: !full, snap: e < 0.6, ..Default::default() };
        if let Some(art) = a.media.as_ref().and_then(|m| m.art.clone()) {
            if let Some((th, bg)) = self.art_tex(&art) { look.thumb = Some((th, art.thumb.0 as f32 / art.thumb.1.max(1) as f32)); look.bg = Some(bg); }
            look.waves = Some(art.waves);
        }
        if let Some(m) = a.media.as_ref().and_then(|m| m.music.clone()) {
            look.expand = self.now_expand;
            if !m.browser.is_empty() && self.web_volume_at.elapsed() > std::time::Duration::from_millis(1500) {
                self.web_volume_at = Instant::now();
                crate::web::refresh_volume(&m.browser);
            }
            look.queue = m.queue.iter().map(|q| q.cover.as_ref().and_then(|c| self.icons.get_thumb(c, 96))).collect();
        }
        if a.load.is_some() {
            look.mode = crate::perfmode::read(&self.power).filter(|n| !n.saver);
            look.tasks = crate::config::sibling_exe("GalaxyTasks").is_some();
        }
        // all values for its card; for its row under another item only those on the pill
        let here = self.cfg.now_perf && opening && !self.locked && !self.screen_off;
        crate::sysload::card(here && a.load.is_some());
        crate::sysload::bar(if here { crate::sysload::mask(&self.perf_pins()) } else { 0 });
        let mut to = self.now_geom.1;
        to.min.y = to.max.y - h;
        let morph = ui::nowbar::Morph { from: self.now_geom.0, to, e, fade_only: !full };
        let mut res = None;
        self.menu.frame(&self.dev, &self.icons.textures, |ui| res = ui::nowbar::card(ui, &acts, sel, morph, &look));
        if t < 1.0 || !still { self.menu.request(); }
        if !opening { return; } // no clicks on a card that's going away
        match res {
            Some(ui::nowbar::CardAct::Select(i)) => { self.now_sel = i; self.now_pick = acts.get(i).map(now_key); self.menu.request(); self.bar.request(); }
            Some(ui::nowbar::CardAct::Dismiss(i)) => {
                // (the performance item is switched off, it wouldn't come back by itself)
                if acts[i].load.is_some() { self.cfg.now_perf = false; self.save_cfg(); } else { self.now_dismissed.insert(acts[i].id.clone()); }
                (self.now_sel, self.now_pick) = (0, None);
                if acts.len() <= 1 { self.hide_menu(); }
                self.bar.request();
                self.menu.request();
            }
            Some(ui::nowbar::CardAct::Action(i, id)) => { let a = acts[i].clone(); self.now_action(&a, &id); self.menu.request(); }
            Some(ui::nowbar::CardAct::Seek(i, ms)) => {
                match acts[i].source {
                    crate::nowbar::Source::WinMedia => { let k = acts[i].media.as_ref().map_or("", |m| m.key.as_str()); self.seek_media(k, ms) }
                    crate::nowbar::Source::Music => crate::musicbar::send(&format!("seek:{ms}")),
                    _ => self.link.send(serde_json::json!({"t": "media_seek", "pos_ms": ms})),
                }
            }
            Some(ui::nowbar::CardAct::Close) => self.hide_menu(),
            None => {}
        }
    }

    // ------------------------------------------------------------------ Start menu

    /// The Win key and the full bar's Start button: on the primary monitor.
    fn toggle_start(&mut self) { self.popup_host = None; self.start_at(None) }

    /// Open Cosmos Start at a Start button, or close it with a second press. `at`: the simple bar's
    /// monitor and the button's x there; None = the full bar.
    fn start_at(&mut self, at: Option<(isize, f32)>) {
        let there = at.map(|a| a.0);
        // open on another monitor: it moves over to this one
        if self.start_open && (at.is_none() || self.start_host == there) { return self.close_start(); }
        if !self.start_open {
            self.start_prev = self.front_app();
        }
        self.start_host = there;
        self.popup_opened = Instant::now();
        self.hide_launcher();
        self.hide_panel();
        self.hide_menu();
        self.hide_peek();
        // its data: shortcuts, recent files, account (off the UI thread, at most once a minute)
        if self.start_loaded_at.is_none_or(|t| t.elapsed().as_secs() > 60) {
            self.start_loaded_at = Some(Instant::now());
            self.start_data.refresh(self.bar.hwnd, WM_START_DATA);
        }
        self.launcher.load_apps_only();
        self.start_state = Default::default();
        // (closing other popups may have changed it)
        self.popup_host = there;
        let full = self.bar_state.start_rect.unwrap_or(Rect::from_center_size(self.geo.pill.center(), egui::vec2(1.0, 1.0)));
        let anchor = at.map_or(full, |(_, x)| Rect::from_center_size(egui::pos2(x, full.center().y), egui::vec2(1.0, 1.0)));
        // as high as last time; draw_start corrects it when there is more or less to show
        self.start_h = self.start_page_h;
        self.start_grow = (self.start_h, self.start_h, Instant::now());
        self.start_anchor = anchor;
        self.place_popup(self.start.hwnd, ui::start::size(self.start_h), anchor, true);
        self.start.animate_open(crate::surface::OpenAnim::Slide);
        shell::focus_own(self.start.hwnd);
        self.start_open = true;
        self.start.request();
        self.check_fullscreen();
    }

    /// Close Cosmos Start and give the keyboard back to the app that had it.
    fn close_start(&mut self) {
        let prev = self.start_prev.take();
        self.hide_start();
        let Some((h, full)) = prev.map(|p| (HWND(p.0 as _), p.1)) else { return };
        unsafe {
            if !IsWindow(Some(h)).as_bool() { return; }
            // an exclusive full-screen game minimizes itself when it loses the keyboard
            if full && IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
            let _ = SetForegroundWindow(h);
        }
        set_timer(self.bar.hwnd, T_FULL, 150);
    }

    /// The app in front (behind Windows' Start, if that just came up), and whether it's full-screen.
    fn front_app(&self) -> Option<(isize, bool)> {
        let f = unsafe { GetForegroundWindow() };
        if f.is_invalid() || crate::wintrace::is_stock(f) { return self.last_front; }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(f, Some(&mut pid)); }
        (pid != std::process::id()).then(|| (f.0 as isize, crate::fullscreen::window_is_full(f)))
    }

    fn own_start(&self) -> bool { self.cfg.galaxy_start || crate::shellmode::active() }

    /// Another window may have come to the front. Windows' Start without a Win press that reached us: a
    /// program that runs as administrator was in front, there Windows doesn't call our hook.
    fn front_changed(&mut self) {
        let f = unsafe { GetForegroundWindow() };
        if f.is_invalid() { return; }
        if !crate::wintrace::is_stock(f) {
            if let Some(a) = self.front_app() { self.last_front = Some(a); }
        } else if self.own_start() && self.win_tapped.is_none_or(|t| t.elapsed().as_millis() > 700) {
            self.stock_looks = 0;
            set_timer(self.bar.hwnd, T_STOCK, 20);
        }
    }

    /// Put Cosmos Start in the place of Windows'.
    fn replace_stock_start(&mut self) {
        let app = self.last_front.map(|f| HWND(f.0 as _));
        // ours was open and closed because Windows' came to the front: that press meant "close"
        let close = self.start_open || self.start_closed.is_some_and(|t| t.elapsed().as_millis() < 700);
        crate::modules::log(&format!("keys: Windows' Start opened and no Win press reached us; {}; in front before: {}", if close { "closing it" } else { "Cosmos Start takes over" },
            app.map(|h| shell::window_exe(h).rsplit('\\').next().unwrap_or("?").to_string()).unwrap_or_default()));
        crate::keys::renew(); // (it may be gone; harmless when an administrator's app kept the key from it)
        self.win_tapped = Some(Instant::now());
        if close {
            crate::keys::send_escape();
            self.start_prev = None;
            self.hide_start();
        } else {
            self.win_tap();
            // still there in half a second? then it gets an Esc
            set_timer(self.bar.hwnd, T_WIN_CHECK, 500);
        }
    }

    /// After standby or the lock screen: Windows may have dropped our keyboard hook without a word
    /// (it does when a hook answers too late, easily so around standby), and the clock is behind.
    fn back_from_pause(&mut self) {
        crate::keys::renew();
        self.clock = Clock::now();
        self.bar.request();
        set_timer(self.bar.hwnd, T_CLOCK, Clock::ms_to_next_minute());
        self.check_fullscreen();
    }

    fn popup_open(&self) -> bool { self.start_open || self.launcher_open || self.panel_open || self.tray_open || self.now_open || self.menu_open.is_some() }

    /// While a pop-up is open, clicks elsewhere are watched (see outside.rs).
    pub fn watch_outside(&self) { crate::outside::watch(self.bar.hwnd, self.popup_open() || self.peek_kind.is_some() || self.switcher.offering()); }

    fn is_bar(&self, h: HWND) -> bool { h == self.bar.hwnd || self.others.iter().any(|b| b.hwnd() == h) }

    /// A mouse button went down over `h` while a pop-up is open.
    fn pressed_at(&mut self, h: HWND, left: bool) {
        if self.switcher.offering() && h != self.switcher.hwnd() { self.offer_end(); }
        if self.is_bar(h) || h == self.peek.hwnd { return; } // the bar: see bar_click_done
        self.hide_peek();
        let on_panel = self.panel.as_ref().is_some_and(|p| p.hwnd == h);
        if (h == self.menu.hwnd) || h == self.launch.hwnd || h == self.start.hwnd || crate::outside::belongs(h) { return; }
        if on_panel { return self.hide_menu(); }
        self.close_popups(left);
    }

    /// `held`: a left press that may be the start of dragging a file onto the panel, which stays
    /// until the button is released.
    fn close_popups(&mut self, held: bool) {
        self.start_prev = None;
        self.hide_start();
        self.hide_launcher();
        self.hide_menu();
        if self.panel_open && held {
            self.panel_outside = true;
            self.panel_refocused = true; // it was a click, nobody stole the focus
            set_timer(self.bar.hwnd, T_PANEL_HELD, 100);
        } else { self.hide_panel(); }
    }

    /// After a click on a bar: whatever was open before it and is still open goes, unless the click
    /// was in the search box whose results are showing.
    fn bar_click_done(&mut self) {
        let Some(t) = self.bar_pressed.take() else { return };
        if !self.popup_open() || self.popup_opened >= t { return; }
        if self.launcher_open && self.hover.as_ref().is_some_and(|h| matches!(h.0, Hit::Search)) { return; }
        self.close_popups(false);
    }

    /// The Win key: Start opens on the main monitor, or over the full-screen app in front if that is
    /// on another monitor with a bar of its own.
    fn win_tap(&mut self) {
        if !self.start_open && let Some((f, true)) = self.front_app() {
            let m = crate::secondary::on_monitor(f);
            if let Some(b) = self.others.iter().find(|b| b.mon == m) {
                let x = (b.win.right - b.win.left) as f32 / b.scale() / 2.0;
                return self.start_at(Some((m, x)));
            }
        }
        self.toggle_start();
    }

    fn hide_start(&mut self) {
        if !std::mem::take(&mut self.start_open) { return; }
        self.start_closed = Some(Instant::now());
        // (the bar steps back behind a full-screen app once the focus has settled)
        set_timer(self.bar.hwnd, T_FULL, 150);
        self.start.animate_close(crate::surface::OpenAnim::Slide);
    }

    fn power_menu() -> Menu {
        Menu::new(None, None, vec![
            Some(Entry { icon: "\u{E72E}", label: "Lock".into(), cmd: Cmd::Lock, danger: false }),
            Some(Entry { icon: "\u{E748}", label: "Sign out".into(), cmd: Cmd::SignOut, danger: false }),
            None,
            Some(Entry { icon: "\u{E708}", label: "Sleep".into(), cmd: Cmd::Sleep, danger: false }),
            Some(Entry { icon: ic::POWER, label: "Shut down…".into(), cmd: Cmd::AskShutDown, danger: false }),
            Some(Entry { icon: "\u{E777}", label: "Restart…".into(), cmd: Cmd::AskRestart, danger: false }),
        ])
    }

    /// The Start button's right-click menu (like Windows' Win+X).
    fn winx_menu(&self) -> Menu {
        let e = |icon: &'static str, label: &str, c: &'static str| Some(Entry { icon, label: label.into(), cmd: Cmd::WinX(c), danger: false });
        let tasks = if crate::config::sibling_exe("GalaxyTasks").is_some() { "Cosmos Tasks" } else { "Task Manager" };
        let settings = if crate::config::sibling_exe("GalaxySettings").is_some() { "Cosmos Settings" } else { "Settings" };
        let files = if crate::config::sibling_exe("GalaxyFiles").is_some() { "Cosmos Files" } else { "File Explorer" };
        Menu::new(None, None, vec![
            e("\u{E71D}", "Installed apps", "apps"), e("\u{E7E8}", "Power options", "power"), e("\u{E7BA}", "Event Viewer", "events"),
            e("\u{E7F8}", "System", "system"), e("\u{E772}", "Device Manager", "devices"), e("\u{E839}", "Network connections", "network"),
            e("\u{EDA2}", "Disk Management", "disks"), e("\u{E977}", "Computer Management", "computer"),
            None,
            e("\u{E756}", "Terminal", "terminal"), e("\u{E7EF}", "Terminal (Admin)", "terminal-admin"),
            None,
            e("\u{E9D9}", tasks, "taskmgr"), e(ic::SETTINGS, settings, "settings"), e(ic::FOLDER, files, "files"),
            Some(Entry { icon: ic::SEARCH, label: "Search".into(), cmd: Cmd::WinX("search"), danger: false }),
            e("\u{E7C4}", "Run", "run"),
            None,
            Some(Entry { icon: ic::POWER, label: "Shut down or sign out  \u{E76C}".into(), cmd: Cmd::PowerMenu, danger: false }),
            e("\u{E7F4}", "Desktop", "desktop"),
        ])
    }

    fn draw_start(&mut self) {
        // the default pins, once the app list is there
        let apps: Vec<crate::launcher::AppEntry> = self.launcher.shared.lock().unwrap().apps.clone().unwrap_or_default();
        if !self.cfg.start_seeded && !apps.is_empty() {
            self.cfg.start_pins = crate::startmenu::default_pins(&apps);
            self.cfg.start_seeded = true;
            self.save_cfg();
        }
        let s = self.start.scale;
        let (gpx, lpx) = ((40.0 * s) as u32, (28.0 * s) as u32);
        let icon = |me: &mut Self, id: &str, px: u32| me.icons.get(&format!("app:{id}"), Some(id), std::path::Path::new(id).is_absolute().then_some(id), 0, px);
        let pins = self.cfg.start_pins.clone();
        let pin_icons: Vec<Option<egui::TextureId>> = pins.iter().map(|p| icon(self, &p.id, gpx)).collect();
        let app_icons: Vec<Option<egui::TextureId>> = apps.iter().map(|a| icon(self, &a.id, lpx)).collect();
        // Recommended: what was opened lately from the search and Windows' recent files
        let mut rec: Vec<(i64, ui::start::Recommended)> = Vec::new();
        if self.cfg.start_recommended {
            for it in self.recent_search.shown(6) {
                use crate::search_recent::Kind;
                let (glyph, app) = match it.kind { Kind::App => ("\u{E71D}", true), Kind::Photo => ("\u{EB9F}", false), Kind::Document => ("\u{EA90}", false), Kind::File => ("\u{E8A5}", false), Kind::Action => continue };
                let ic = if app { icon(self, &it.id, lpx) } else { None };
                rec.push((it.at_ms, ui::start::Recommended { title: it.title.clone(), sub: crate::search_recent::ago(it.at_ms), target: it.id.clone(), icon: ic, glyph, app }));
            }
            for f in self.start_data.shared.lock().unwrap().recent_files.clone() {
                if rec.iter().any(|r| r.1.target.eq_ignore_ascii_case(&f.path)) { continue; }
                let kind = Self::file_kind(&f.path);
                let glyph = match kind { crate::search_recent::Kind::Photo => "\u{EB9F}", crate::search_recent::Kind::Document => "\u{EA90}", _ => "\u{E8A5}" };
                rec.push((f.at_ms, ui::start::Recommended { title: f.name, sub: crate::search_recent::ago(f.at_ms), target: f.path, icon: None, glyph, app: false }));
            }
            rec.sort_by(|a, b| b.0.cmp(&a.0));
            rec.truncate(6);
        }
        let rec: Vec<ui::start::Recommended> = rec.into_iter().map(|r| r.1).collect();
        let (account, loaded) = { let d = self.start_data.shared.lock().unwrap(); (d.account.clone(), d.loaded) };
        if self.account_pic.is_none() { self.account_pic = Some(account_picture()); }
        let account_pic = self.account_pic.clone().flatten().and_then(|p| self.icons.get_thumb(&p, (32.0 * s) as u32));
        let (h, still) = glide_h(self.start_grow);
        let view = ui::start::View {
            pins: pins.iter().zip(&pin_icons).map(|(p, i)| ui::start::Item { name: &p.name, id: &p.id, icon: *i }).collect(),
            apps: apps.iter().zip(&app_icons).map(|(a, i)| ui::start::Item { name: &a.name, id: &a.id, icon: *i }).collect(),
            loading: apps.is_empty() || !loaded,
            h,
            recommended: self.cfg.start_recommended.then_some(rec.as_slice()),
            account: if account.is_empty() { "You" } else { &account },
            account_pic,
        };
        let mut acts = Vec::new();
        let st = &mut self.start_state;
        self.start.frame(&self.dev, &self.icons.textures, |ui| ui::start::draw(ui, st, &view, &mut acts));
        if self.start.closing() { return; }
        // the card is as high as what it shows; the window grows first and shrinks last
        let want = self.start_state.want_h;
        if self.start_state.page == ui::start::Page::Pinned { self.start_page_h = want; }
        let place = |me: &mut Self, h: f32| {
            me.start_h = h;
            me.popup_host = me.start_host;
            me.place_popup(me.start.hwnd, ui::start::size(h), me.start_anchor, false);
            me.start.request();
        };
        if (want - self.start_grow.1).abs() > 1.0 {
            // (just opened: at once, it is only just appearing)
            let from = if self.popup_opened.elapsed().as_millis() < 120 { want } else { h };
            self.start_grow = (from, want, Instant::now());
            if want > self.start_h || from == want { place(self, want); }
            self.start.request();
        } else if !still { self.start.request(); }
        else if (self.start_h - want).abs() > 1.0 { place(self, want); }
        let links = self.start_data.shared.lock().unwrap().links.clone();
        let location = |id: &str, name: &str| -> Option<String> {
            if std::path::Path::new(id).is_absolute() { return Some(id.to_string()); }
            links.get(&name.to_lowercase()).map(|p| p.to_string_lossy().to_string())
        };
        for a in acts {
            use ui::start::Act;
            match a {
                Act::Search(t) => {
                    self.hide_start();
                    self.toggle_launcher();
                    self.query = t;
                    self.focus_query = true;
                    set_timer(self.bar.hwnd, T_QUERY, 250);
                    self.ask_files();
                    self.bar.request();
                }
                Act::Launch(id, name) => { self.hide_start(); self.remember(crate::search_recent::Kind::App, &id, &name); Self::launch_id(&id); }
                Act::Open(path) => { self.hide_start(); self.remember(Self::file_kind(&path), &path, &std::path::Path::new(&path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()); shell::open_path(&path); }
                Act::Move(i, j) => {
                    if i < self.cfg.start_pins.len() && j < self.cfg.start_pins.len() { let p = self.cfg.start_pins.remove(i); self.cfg.start_pins.insert(j, p); self.save_cfg(); }
                    self.start.request();
                }
                Act::PinMenu(i) => {
                    let Some(p) = self.cfg.start_pins.get(i).cloned() else { continue };
                    let mut e = vec![
                        Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::LaunchApp(p.id.clone()), danger: false }),
                        Some(Entry { icon: ic::UNPIN, label: "Unpin from Start".into(), cmd: Cmd::UnpinStart(i), danger: false }),
                        Some(Entry { icon: ic::PIN, label: "Pin to taskbar".into(), cmd: Cmd::PinApp { name: p.name.clone(), id: p.id.clone() }, danger: false }),
                    ];
                    if let Some(l) = location(&p.id, &p.name) { e.push(Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(l), danger: false })); }
                    e.push(None);
                    e.push(Some(Entry { icon: "\u{E74D}", label: "Uninstall".into(), cmd: Cmd::Uninstall(p.name.clone()), danger: true }));
                    let icon = self.icons.peek(&format!("app:{}", p.id));
                    self.show_menu_at_cursor(Menu::new(Some(p.name.clone()), icon, e));
                }
                Act::AppMenu(id, name) => {
                    let pinned = self.cfg.start_pins.iter().position(|p| p.id == id);
                    let mut e = vec![Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::LaunchApp(id.clone()), danger: false })];
                    e.push(Some(match pinned {
                        Some(i) => Entry { icon: ic::UNPIN, label: "Unpin from Start".into(), cmd: Cmd::UnpinStart(i), danger: false },
                        None => Entry { icon: ic::PIN, label: "Pin to Start".into(), cmd: Cmd::PinStart { name: name.clone(), id: id.clone() }, danger: false },
                    }));
                    e.push(Some(Entry { icon: ic::PIN, label: "Pin to taskbar".into(), cmd: Cmd::PinApp { name: name.clone(), id: id.clone() }, danger: false }));
                    if let Some(l) = location(&id, &name) { e.push(Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(l), danger: false })); }
                    e.push(None);
                    e.push(Some(Entry { icon: "\u{E74D}", label: "Uninstall".into(), cmd: Cmd::Uninstall(name.clone()), danger: true }));
                    let icon = self.icons.peek(&format!("app:{id}"));
                    self.show_menu_at_cursor(Menu::new(Some(name), icon, e));
                }
                Act::RecentMenu(path) => {
                    let e = vec![
                        Some(Entry { icon: ic::NEW_WINDOW, label: "Open".into(), cmd: Cmd::OpenRecent(Self::file_kind(&path), path.clone()), danger: false }),
                        Some(Entry { icon: ic::FOLDER, label: "Open file location".into(), cmd: Cmd::OpenLocation(path.clone()), danger: false }),
                    ];
                    self.show_menu_at_cursor(Menu::new(None, None, e));
                }
                Act::Account => { self.hide_start(); shell::open_path("ms-settings:accounts"); }
                Act::Power => { let m = Self::power_menu(); self.show_menu_at_cursor(m); }
                Act::Close => self.close_start(),
            }
        }
    }

    // ------------------------------------------------------------------ notification center

    fn register_control_hotkey(&self) {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        unsafe {
            let _ = UnregisterHotKey(Some(self.bar.hwnd), HK_CONTROL);
            if self.cfg.cc_hotkey { let _ = RegisterHotKey(Some(self.bar.hwnd), HK_CONTROL, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'A' as u32); }
        }
    }

    fn panel_size(&self, mode: PanelMode) -> egui::Vec2 {
        // up to 10 pt below the screen's top edge (the window's transparent margin may reach past it)
        let (_, pill, mon, s) = self.host();
        let max_h = (mon.bottom - mon.top) as f32 / s - pill.height() - 16.0 + 2.0 * peek::MARGIN;
        // the Control Center fits its content (it grows when the toggles are expanded)
        let h = match mode { PanelMode::Notifications => self.notif_h.0, PanelMode::Control => self.cc_height, PanelMode::Both => 1400.0 + 2.0 * peek::MARGIN };
        egui::vec2(ui::panel::SIZE.x, h.min(max_h))
    }

    /// A shortcut opens the panel on the full bar's monitor.
    fn open_panel_here(&mut self, mode: PanelMode) { self.popup_host = None; self.open_panel(mode) }

    /// Cosmos Share asked to be seen: the Control Center with its pages open.
    fn open_share_panel(&mut self) {
        self.cc_state.want_share = true;
        let mode = if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Control };
        if !(self.panel_open && self.panel_mode == mode) { self.open_panel_here(mode); }
        if let Some(p) = &mut self.panel { p.request(); }
    }

    /// Cosmos Share's pages leave the screen: it stops looking for phones and pairing.
    fn close_share(&mut self) { if let Some(s) = &mut self.cc_state.share { s.set_open(false); } }

    /// Open the right-side panel in a mode; the same click again closes it.
    fn open_panel(&mut self, mode: PanelMode) {
        // a Sound popup from last time may have left the Control Center taller than its content
        if !self.panel_open { self.cc_height -= self.cc_grow.0; self.cc_grow = (0.0, 0.0, 0.0, Instant::now()); self.cc_state.sound_h = 0.0; }
        if self.panel_open && self.panel_mode == mode { return self.hide_panel(); }
        // one bar popup at a time
        self.hide_start();
        self.hide_launcher();
        self.hide_menu();
        kill_timer(self.bar.hwnd, T_PANEL_DESTROY);
        if self.panel.is_none() {
            let Some(h) = crate::create_panel_window() else { return };
            match Surface::make_glass_surface(&self.dev, h, "panel", true) { Ok(s) => self.panel = Some(s), Err(_) => { unsafe { let _ = DestroyWindow(h); } return; } }
        }
        self.panel_mode = mode;
        self.popup_opened = Instant::now();
        self.panel_outside = false;
        // always starts on its first page (a popup left open would also carry the old clock's time)
        self.cc_state.detail = None;
        self.cc_state.list = ui::control::List::None;
        let h = self.panel.as_ref().unwrap().hwnd;
        let size = self.panel_size(mode);
        // anchored at the right, above the status icons and clock
        let anchor = { let pill = self.host().1; Rect::from_center_size(egui::pos2(pill.right() - size.x / 2.0 + 8.0, pill.center().y), egui::vec2(1.0, 1.0)) };
        self.place_popup(h, size, anchor, true);
        if let Some(p) = &mut self.panel { p.animate_open(crate::surface::OpenAnim::Slide); }
        shell::focus_own(h);
        if mode != PanelMode::Control { self.winn.refresh(); }
        if mode != PanelMode::Notifications {
            self.control.refresh();
            // connected Bluetooth devices for the pill's subtitle
            self.control.load_bt_devices();
            self.dark = crate::control::dark_mode();
            self.battery = crate::control::battery();
            self.vol = self.volume.read();
            self.monitors_read = None;
            self.refresh_display(true);
        }
        self.hide_banner();
        self.panel_open = true;
        self.panel_opened = Instant::now();
        self.panel_refocused = false;
        if unsafe { GetForegroundWindow() } != h { crate::modules::log(&format!("panel: opened {mode:?} without the foreground")); }
        self.panel_state.editor = None;
        if let Some(p) = &mut self.panel { p.request(); }
    }

    fn hide_panel(&mut self) {
        if !self.panel_open { return; }
        self.panel_open = false;
        self.close_share();
        crate::speedtest::stop();
        crate::buds::leave();
        // slides back down into the bar; tick() hides the window when the motion ends
        if let Some(p) = &mut self.panel { p.animate_close(crate::surface::OpenAnim::Slide); }
        // give the window and its GPU memory back if it stays closed
        set_timer(self.bar.hwnd, T_PANEL_DESTROY, 30_000);
    }

    /// Textures of the phone apps' icons (cached files from Cosmos Link), by app name.
    fn phone_icons(&mut self, notifs: &[crate::link::PhoneNotif], px: u32) -> std::collections::HashMap<String, egui::TextureId> {
        let mut m = std::collections::HashMap::new();
        for n in notifs {
            if m.contains_key(&n.app) { continue; }
            let Some(k) = &n.icon_key else { continue };
            let path = crate::link::icon_path(k);
            if path.is_file() && let Some(t) = self.icons.get_thumb(&path.to_string_lossy(), px) { m.insert(n.app.clone(), t); }
        }
        m
    }

    /// The icon of the app a Windows notification came from.
    fn win_icon(&mut self, aumid: &str, px: u32) -> Option<egui::TextureId> {
        if aumid.is_empty() { return None; }
        self.icons.get(&format!("notif:{aumid}"), Some(aumid), None, 0, px)
    }

    fn local_offset_ms() -> i64 {
        use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
        let (l, u) = unsafe { (GetLocalTime(), GetSystemTime()) };
        let ms = |t: windows::Win32::Foundation::SYSTEMTIME| ui::panel::days_from_civil(t.wYear as i64, t.wMonth as u32, t.wDay as u32) * 86_400_000
            + (t.wHour as i64 * 3600 + t.wMinute as i64 * 60) * 1000;
        ((ms(l) - ms(u)) as f64 / 900_000.0).round() as i64 * 900_000 // whole quarter hours
    }

    fn now_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

    fn draw_panel(&mut self) {
        let offset = Self::local_offset_ms();
        let today = (Self::now_ms() + offset).div_euclid(86_400_000);
        let (phone, phone_up, phone_name, cals, events) = {
            let s = self.link.state.lock().unwrap();
            (s.notifs.clone(), s.pipe_up, s.phone_name.clone(), s.cal.calendars.clone(), s.cal.events.clone())
        };
        let (win, access) = { let s = self.winn.shared.lock().unwrap(); (s.list.clone(), s.access.clone()) };
        let toast = self.toast.clone();
        let ipx = (32.0 * self.panel.as_ref().map_or(1.0, |p| p.scale)) as u32;
        let phone_icons = self.phone_icons(&phone, ipx);
        let mut win_icons = std::collections::HashMap::new();
        for n in &win { if !win_icons.contains_key(&n.app) && let Some(t) = self.win_icon(&n.aumid, ipx) { win_icons.insert(n.app.clone(), t); } }
        let view = ui::panel::View {
            phone_icons: &phone_icons, win_icons: &win_icons,
            phone: &phone, phone_up, phone_name: &phone_name, win: &win, win_access: access, calendars: &cals, events: &events,
            offset_ms: offset, today, toast: toast.as_deref(),
            max_h: { let (_, pill, mon, s) = self.host(); (mon.bottom - mon.top) as f32 / s - pill.height() - 24.0 - 2.0 * peek::MARGIN - 32.0 },
        };
        let mode = self.panel_mode;
        // the Sound popup follows apps starting/stopping sound and other volume changes
        if self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Sound && !d.closing)
            && self.sound_view.as_ref().is_none_or(|s| s.1.elapsed().as_millis() > 1500) { self.refresh_sound(); }
        // the Buds' settings channel is only open while the popup is
        let sound = self.panel_open && self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Sound && !d.closing);
        if sound { crate::buds::watch(); } else if self.buds_open { crate::buds::leave(); }
        self.buds_open = sound;
        // the Bluetooth popup: battery levels once a minute (connections come as watcher events)
        if self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Bluetooth && !d.closing) && self.bt_read.elapsed().as_secs() >= 60 {
            self.bt_read = Instant::now();
            self.control.load_bt_devices();
        }
        // Second screen: Cosmos Display writes its status when it changes; monitors come and go
        if mode == PanelMode::Control {
            let open = self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Display && !d.closing);
            if self.display_read.elapsed().as_millis() > if open { 400 } else { 1500 } { self.refresh_display(open); }
            if let Some(e) = crate::display::failed() { self.toast = Some(e); }
        }
        // Cosmos Share's pages exist while it runs in here
        if !crate::sharehost::hosted() { self.close_share(); self.cc_state.share = None; } else if self.cc_state.share.is_none() { self.cc_state.share = crate::sharehost::Page::new(); }
        // the speed test belongs to the open Wi-Fi popup
        if !self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Wifi && !d.closing) { crate::speedtest::stop(); }
        // Control Center view
        let (wifi, bt, brightness, bt_devices) = { let c = self.control.shared.lock().unwrap(); (c.wifi, c.bluetooth, c.brightness, c.bt_devices.clone()) };
        let perf = crate::perfmode::read(&self.power);
        let kblight = crate::kblight::read();
        let installed = |stem: &str| crate::config::sibling_exe(stem).is_some();
        let order = ui::control::order(&self.cfg.cc_order);
        let available = |id: &str| match id {
            "record" => crate::recordhost::hosted() || installed("GalaxyRecord"), "select" => self.select_available(), "share" => !crate::sharehost::hosted() && installed("GalaxyShare"), "display" => self.display_view.as_ref().is_some_and(|d| d.installed || d.monitors.names.len() > 1),
            "wifi" => wifi.is_some(), "bluetooth" => bt.is_some(), "quickshare" => crate::sharehost::hosted(), "perf" => perf.is_some(), "kblight" => kblight.is_some(),
            "link" => crate::sharehost::hosted() || installed("GalaxyShare"), _ => true,
        };
        let airplane = wifi == Some(false) && bt != Some(true);
        let share = crate::sharehost::state();
        let state = |id: &str| match id {
            "wifi" => wifi, "bluetooth" => bt, "airplane" => Some(airplane), "saver" => Some(self.power.saver), "dark" => Some(self.dark),
            // lit when it is not on Windows' standard
            "perf" => perf.map(|n| !n.saver && n.mode != Some(crate::perfmode::Mode::Balanced)),
            "kblight" => kblight.map(|k| k.level > 0),
            "dnd" => Some(self.panel_state.dnd), "quickshare" => share.as_ref().map(|s| s.visible),
            "display" => self.display_view.as_ref().filter(|d| d.installed).map(|d| d.lit()), _ => None,
        };
        let tiles: Vec<(&str, Option<bool>)> = order.iter().filter(|id| available(id) && !self.cfg.cc_hidden.contains(id)).map(|id| (id.as_str(), state(id))).collect();
        let hidden: Vec<&str> = order.iter().filter(|id| available(id) && self.cfg.cc_hidden.contains(id)).map(|s| s.as_str()).collect();
        let phone_card = { let l = self.link.state.lock().unwrap(); l.pipe_up.then(|| (if l.phone_name.is_empty() { "Phone".to_string() } else { l.phone_name.clone() }, l.battery.map(|b| b.0))) };
        // the two big pills: state + the network / connected device under the name
        let wifi_pill = wifi.map(|on| (on, match (&self.net, on) {
            (_, false) => "Off".to_string(),
            (Net::Wifi { ssid, .. }, true) => ssid.clone(),
            (Net::Ethernet { .. }, true) => "Ethernet".to_string(),
            (Net::Mobile { .. }, true) => "Mobile data".to_string(),
            _ => "Not connected".to_string(),
        }));
        // One UI: the connected device's name, "2 devices", or "On" / "Off"
        let bt_pill = bt.map(|on| (on, if !on { "Off".to_string() } else {
            let conn: Vec<&crate::control::BtDevice> = bt_devices.iter().filter(|d| d.connected).collect();
            match conn.len() { 0 => "On".to_string(), 1 => conn[0].name.clone(), n => format!("{n} devices") }
        }));
        if self.account_pic.is_none() { self.account_pic = Some(account_picture()); }
        let apx = (36.0 * self.panel.as_ref().map_or(1.0, |p| p.scale)) as u32;
        let account = self.account_pic.clone().flatten().and_then(|p| self.icons.get_thumb(&p, apx));
        let account_initial = std::env::var("USERNAME").ok().and_then(|u| u.chars().next()).map(|c| c.to_ascii_uppercase()).unwrap_or('?');
        let cview = ui::control::View {
            wifi: wifi_pill, bluetooth: bt_pill, account, account_initial,
            tiles, hidden, brightness, volume: self.vol, networks: &self.networks, bt_devices: &bt_devices, speed: crate::speedtest::view(), phone: phone_card, battery: self.battery,
            share: share.is_some(), updates: self.updates.len(),
            display: self.display_view.clone(), perf, kblight, now_perf: self.cfg.now_perf,
            sound: self.sound_view.as_ref().map(|s| s.0.clone()), buds: crate::buds::view(),
        };
        let mut acts = Vec::new();
        let mut cacts = Vec::new();
        let (st, cst) = (&mut self.panel_state, &mut self.cc_state);
        let mut cc_content = None;
        let Some(p) = &mut self.panel else { return };
        p.frame(&self.dev, &self.icons.textures, |ui| {
            let (mut inner, card) = ui::panel::card_frame(ui);
            let ui = &mut inner;
            // a Control Center popup (Wi-Fi, Bluetooth, …) floats over the panel's own content,
            // which is blurred and dimmed behind it: mark where that content starts
            let e = ui::control::detail_progress(ui, cst);
            if e > 0.0 { ui.painter().add(crate::gfx::painter::BlurMark::Begin.shape(card)); }
            match mode {
                PanelMode::Notifications => ui::panel::content(ui, st, &view, &mut acts),
                PanelMode::Control => {
                    if cst.detail.is_none() && ui.input(|i| i.key_pressed(egui::Key::Escape)) { acts.push(ui::panel::Act::Close); }
                    // the list runs to the card's edge, with the padding inside it: content taller
                    // than the screen allows scrolls out under the edge instead of being cut above it
                    let mut full = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(ui.max_rect().min, egui::pos2(ui.max_rect().right(), card.bottom()))));
                    let o = egui::ScrollArea::vertical().id_salt("cc").show(&mut full, |ui| {
                        ui::control::content(ui, cst, &cview, &mut cacts);
                        ui.add_space(ui::panel::PAD);
                    });
                    cc_content = Some(o.content_size.y);
                    ui::control::detail(ui, cst, &cview, card, e, &mut cacts);
                }
                PanelMode::Both => {
                    egui::ScrollArea::vertical().id_salt("both").show(ui, |ui| {
                        ui::control::content(ui, cst, &cview, &mut cacts);
                        ui.separator();
                        ui::panel::content(ui, st, &view, &mut acts);
                    });
                    // Esc closes the popup first, the panel only after
                    if cst.detail.is_some() { acts.retain(|a| !matches!(a, ui::panel::Act::Close)); }
                    ui::control::detail(ui, cst, &cview, card, e, &mut cacts);
                }
            }
        });
        if self.panel.as_ref().is_some_and(|p| p.closing()) { cacts.clear(); acts.clear(); cc_content = None; }
        // the notification panel: exactly as tall as its content; height changes glide (200 ms
        // decelerate), the bottom stays on the bar and the top moves
        if mode == PanelMode::Notifications && !self.panel.as_ref().is_some_and(|p| p.closing()) {
            let want = (self.panel_state.content_h + 32.0 + 2.0 * peek::MARGIN).ceil();
            let (cur, _, to, _) = self.notif_h;
            if (want - to).abs() > 1.0 { self.notif_h = (cur, cur, want, Instant::now()); }
            let (_, from, to, t0) = self.notif_h;
            let full = crate::surface::motion::full();
            let t = (t0.elapsed().as_secs_f32() / if full { 0.2 } else { 0.0001 }).min(1.0);
            let h = from + (to - from) * crate::surface::motion::decelerate(t);
            if (h - self.notif_h.0).abs() > 0.5 {
                self.notif_h.0 = h;
                if let Some(hw) = self.panel.as_ref().map(|p| p.hwnd) {
                    let size = self.panel_size(mode);
                    let anchor = { let pill = self.host().1; Rect::from_center_size(egui::pos2(pill.right() - size.x / 2.0 + 8.0, pill.center().y), egui::vec2(1.0, 1.0)) };
                    self.place_popup(hw, size, anchor, false);
                }
            }
            if t < 1.0 && let Some(p) = &mut self.panel { p.request(); }
        }
        // fit the window to the Control Center's content (bottom stays put, it grows upwards)
        if let Some(ch) = cc_content.filter(|_| mode == PanelMode::Control) {
            let base = (ch + ui::panel::PAD + 2.0 * peek::MARGIN).ceil();
            // the Sound popup may need more room than the panel behind it: that glides
            let need = if self.cc_state.detail.is_some_and(|d| d.list == ui::control::List::Sound) { self.cc_state.sound_h + 2.0 * peek::MARGIN } else { self.cc_state.sound_h = 0.0; 0.0 };
            let mut to = (need - base).max(0.0).ceil();
            // never smaller while the popup is open: its rows would move away under the pointer
            if need > 0.0 { to = to.max(self.cc_grow.2); }
            if (to - self.cc_grow.2).abs() > 1.0 { self.cc_grow = (self.cc_grow.0, self.cc_grow.0, to, Instant::now()); }
            let (_, from, to, t0) = self.cc_grow;
            let t = (t0.elapsed().as_secs_f32() / if crate::surface::motion::full() { 0.2 } else { 0.0001 }).min(1.0);
            self.cc_grow.0 = from + (to - from) * crate::surface::motion::decelerate(t);
            if t < 1.0 && let Some(p) = &mut self.panel { p.request(); }
            let want = base + self.cc_grow.0;
            if (want - self.cc_height).abs() > if t < 1.0 { 0.5 } else { 1.0 } {
                self.cc_height = want;
                if let Some(h) = self.panel.as_ref().map(|p| p.hwnd) {
                    let size = self.panel_size(mode);
                    let anchor = { let pill = self.host().1; Rect::from_center_size(egui::pos2(pill.right() - size.x / 2.0 + 8.0, pill.center().y), egui::vec2(1.0, 1.0)) };
                    self.place_popup(h, size, anchor, false);
                    if let Some(p) = &mut self.panel { p.request(); }
                }
            }
        }
        let share_on = self.panel_open && self.panel_mode != PanelMode::Notifications && self.cc_state.share_open();
        if let Some(s) = &mut self.cc_state.share { s.set_open(share_on); }
        for a in cacts { self.control_action(a, wifi, bt, airplane); }
        let dismissed = !acts.is_empty();
        for a in acts {
            use ui::panel::Act;
            match a {
                Act::DismissPhone(k) => self.link.dismiss(&k),
                Act::DismissWin(id) => self.winn.remove(id),
                Act::OpenWin(id) => { self.winn.open(id); self.hide_panel(); }
                Act::ClearAll => {
                    for n in &phone { self.link.dismiss(&n.key); }
                    for n in &win { self.winn.remove(n.id); }
                }
                Act::PhoneAction { key, action, reply } => self.link.action(&key, &action, reply.as_deref()),
                Act::SaveEvent(ed) => match ui::panel::editor_times(&ed, offset) {
                    Some((s, e)) => {
                        let mut v = serde_json::json!({"cal_id": ed.cal_id, "title": ed.title, "start_ms": s, "end_ms": e, "all_day": ed.all_day, "location": ed.location});
                        match &ed.id { Some(id) => { v["t"] = "cal_update".into(); v["id"] = id.clone().into(); } None => v["t"] = "cal_create".into() }
                        self.link.send(v);
                        self.toast = Some("Sending to your phone…".into());
                        self.panel_state.editor = None;
                    }
                    None => self.toast = Some("Check the date (YYYY-MM-DD) and times (HH:MM).".into()),
                },
                Act::CalExpanded(e) => { self.cfg.calendar_collapsed = !e; self.save_cfg(); }
                Act::DeleteEvent(id) => { self.link.send(serde_json::json!({"t": "cal_delete", "id": id})); self.panel_state.editor = None; }
                Act::Close => { if self.panel_state.editor.take().is_none() { self.hide_panel(); } }
            }
            if let Some(p) = &mut self.panel { p.request(); }
        }
        if dismissed { self.publish_unread(); }
    }

    fn control_action(&mut self, a: ui::control::Act, wifi: Option<bool>, bt: Option<bool>, airplane: bool) {
        use ui::control::Act as C;
        use windows::Devices::Radios::RadioKind;
        let open = |me: &mut Self, what: &str| { me.hide_panel(); shell::open_path(what); };
        let run = |me: &mut Self, stem: &str, args: &str| { me.hide_panel(); if let Some(e) = crate::config::sibling_exe(stem) { shell::run(&e.to_string_lossy(), args); } };
        match a {
            C::Tile(id) => match id.as_str() {
                "wifi" => self.control.set_radio(RadioKind::WiFi, wifi != Some(true)),
                "bluetooth" => self.control.set_radio(RadioKind::Bluetooth, bt != Some(true)),
                "airplane" => self.control.airplane(!airplane),
                "saver" => open(self, "ms-settings:batterysaver"),
                "dark" => { self.dark = !self.dark; crate::control::set_dark_mode(self.dark); }
                "night" => open(self, "ms-settings:nightlight"),
                "dnd" => self.panel_state.dnd = !self.panel_state.dnd,
                "hotspot" => open(self, "ms-settings:network-mobilehotspot"),
                "record" => { self.hide_panel(); if !crate::recordhost::show_toolbar() { run(self, "GalaxyRecord", ""); } }
                "select" => { self.hide_panel(); self.run_select(); }
                "share" => run(self, "GalaxyShare", ""),
                "quickshare" => { let on = crate::sharehost::state().map(|s| s.visible).unwrap_or(false); crate::sharehost::set_visible(!on); }
                "display" => self.display_tile(),
                "perf" => if let Some(n) = crate::perfmode::read(&self.power) { self.set_perf(n.mode.map_or(crate::perfmode::Mode::Balanced, |m| m.next())); },
                "kblight" => if let Some(k) = crate::kblight::read() { self.set_kblight((k.level + 1) % 4); },
                "location" => open(self, "ms-settings:privacy-location"),
                "link" => if crate::sharehost::hosted() { crate::sharehost::open(crate::sharehost::OpenPage::Phone) } else { run(self, "GalaxyShare", "") },
                "keyboard" => { self.hide_panel(); crate::shellmode::toggle_touch_keyboard(); }
                _ => open(self, "ms-settings:display"),
            },
            C::OpenList(ui::control::List::Wifi) => { self.network.scan(); self.networks = self.network.networks(); }
            C::OpenList(ui::control::List::Bluetooth) => { self.bt_read = Instant::now(); self.control.load_bt_devices(); }
            C::OpenList(ui::control::List::Display) => { crate::display::refresh(); self.monitors_read = None; self.refresh_display(true); }
            C::DisplayConnect(id) => self.display_switch(true, &id),
            C::DisplayDisconnect => self.display_switch(false, ""),
            C::Perf(m) => self.set_perf(m),
            C::NowPerf(on) => self.set_now_perf(on),
            C::DisplayPair => { self.hide_panel(); crate::display::run("--pair"); }
            C::DisplayDriver => if let Some(s) = self.display_view.as_ref().and_then(|d| d.status.clone()) {
                if s.driver_can_install { self.hide_panel(); crate::display::run("--install-driver"); } else { open(self, &s.driver_url); }
            },
            // the screen the panel is on may go away with this
            C::Monitors(t) => { self.hide_panel(); crate::display::set_topology(t); }
            C::OpenList(ui::control::List::Sound) => self.refresh_sound(),
            C::DefaultOut(id) | C::DefaultIn(id) => {
                match crate::sound::set_default(&id) {
                    Ok(()) => { crate::modules::log("sound: default device switched"); self.vol = self.volume.read(); }
                    Err(e) => { crate::modules::log(&format!("sound: switching the default device failed ({e}); opening Sound settings")); self.toast = Some("Couldn't switch it here: opening Sound settings".into()); shell::open_path("ms-settings:sound"); }
                }
                self.refresh_sound();
            }
            C::AppVolume(pid, v) => { crate::sound::set_app(pid, Some(v), (v > 0.0).then_some(false)); self.refresh_sound(); }
            C::AppMute(pid, m) => { crate::sound::set_app(pid, None, Some(m)); self.refresh_sound(); }
            C::OpenList(_) => {}
            C::Buds(id, v) => crate::buds::set(id, v),
            C::BudsMore => if let Some(e) = crate::config::sibling_exe("GalaxySettings") { self.hide_panel(); shell::run(&e.to_string_lossy(), "--page sound --card \"Galaxy Buds\"") },
            C::Details(ui::control::List::Sound) => match crate::config::sibling_exe("GalaxySettings") { Some(e) => { self.hide_panel(); shell::run(&e.to_string_lossy(), "--page sound") } None => open(self, "ms-settings:sound") },
            C::Details(ui::control::List::Wifi) => open(self, "ms-settings:network-wifi"),
            C::Details(ui::control::List::Bluetooth) => open(self, "ms-settings:bluetooth"),
            C::Details(ui::control::List::Display) => if crate::config::sibling_exe("GalaxyDisplay").is_some() { self.hide_panel(); crate::display::run("--show"); } else { open(self, "ms-settings:display") },
            C::KbLight(l) => self.set_kblight(l),
            C::Details(ui::control::List::KbLight) => open(self, "samsungsettings15:-Cat-Keyboard"),
            C::Details(ui::control::List::Perf) => open(self, "ms-settings:powersleep"),
            C::Details(_) => { self.hide_panel(); crate::sharehost::open(crate::sharehost::OpenPage::Home); }
            C::LocationSettings => open(self, "ms-settings:privacy-location"),
            C::DisplaySet(k, v) => {
                crate::display::run(&format!("--set {k}={v}"));
                self.display_read = Instant::now() + std::time::Duration::from_millis(1200);
                // show it at once; Cosmos Display saves it a moment later
                if let Some(d) = &mut self.display_view {
                    let cap = |v: &str| { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() };
                    match k { "mode" => d.mode = cap(v), "arrange" => d.arrange = cap(v), "input" => d.input = v == "on", _ => d.preset = cap(v) }
                }
            }
            C::Move(id, d) => {
                let mut o = ui::control::order(&self.cfg.cc_order);
                if let Some(i) = o.iter().position(|x| *x == id) {
                    let j = (i as i32 + d).clamp(0, o.len() as i32 - 1) as usize;
                    o.swap(i, j);
                }
                self.cfg.cc_order = o;
                self.save_cfg();
            }
            C::ToggleHidden(id) => {
                if let Some(i) = self.cfg.cc_hidden.iter().position(|x| *x == id) { self.cfg.cc_hidden.remove(i); } else { self.cfg.cc_hidden.push(id); }
                self.save_cfg();
            }
            C::Brightness(v) => self.control.set_brightness(v),
            C::Volume(x) => { self.volume.set(x); self.vol = self.volume.read(); self.bar.request(); }
            C::Mute => { self.volume.toggle_mute(); self.vol = self.volume.read(); self.bar.request(); }
            C::InstallUpdates => { self.hide_panel(); if crate::updates::install(&self.updates) { quit("installing updates") } }
            C::Connect(n) => { if !self.network.connect(&n.profile) { open(self, "ms-settings:network-wifi"); } }
            C::BluetoothSettings => open(self, "ms-settings:bluetooth"),
            C::BtConnect(container, on) => self.control.bt_connect(container, on),
            C::SpeedTest(confirmed) => crate::speedtest::start(confirmed),
            C::SpeedStop => crate::speedtest::stop(),
            C::FindPhone => self.link.send(serde_json::json!({"t": "find_phone"})),
            C::SendClipboard => { if let Some(t) = crate::surface::clipboard_text() { self.link.send(serde_json::json!({"t": "clip", "text": t})); self.toast = Some("Clipboard sent to your phone".into()); } }
            C::Account => open(self, "ms-settings:accounts"),
            C::Expanded(e) => { self.cfg.cc_expanded = e; self.save_cfg(); }
            C::Settings => { if crate::config::sibling_exe("GalaxySettings").is_some() { run(self, "GalaxySettings", "") } else { open(self, "ms-settings:") } }
            C::Power => {
                let e = vec![
                    Some(Entry { icon: "\u{E72E}", label: "Lock".into(), cmd: Cmd::Lock, danger: false }),
                    Some(Entry { icon: "\u{E708}", label: "Sleep".into(), cmd: Cmd::Sleep, danger: false }),
                    Some(Entry { icon: "\u{E777}", label: "Restart…".into(), cmd: Cmd::AskRestart, danger: false }),
                    Some(Entry { icon: ic::POWER, label: "Shut down…".into(), cmd: Cmd::AskShutDown, danger: false }),
                    None,
                    Some(Entry { icon: "\u{E748}", label: "Sign out".into(), cmd: Cmd::SignOut, danger: false }),
                ];
                self.show_menu_at_cursor(Menu::new(None, None, e));
            }
        }
        if let Some(p) = &mut self.panel { p.request(); }
    }

    /// Files dropped on the bar: send them with Quick Share (opens its send page with nearby phones).
    fn files_dropped(&mut self, w: WPARAM) {
        let files = dropped(w);
        if files.is_empty() { return; }
        if crate::sharehost::hosted() { crate::sharehost::send_files(files); }
        else if let Some(e) = crate::config::sibling_exe("GalaxyShare") {
            let mut c = std::process::Command::new(e);
            c.arg("--send");
            for f in &files { c.arg(f); }
            let _ = c.spawn();
        }
    }

    /// Tell Cosmos Lock which apps have notifications (names and icon files only).
    fn publish_unread(&self) {
        let mut apps: Vec<(String, Option<String>)> = Vec::new();
        let phone: Vec<(String, Option<String>)> = self.link.state.lock().unwrap().notifs.iter()
            .map(|n| (n.app.clone(), n.icon_key.as_ref().map(|k| crate::link::icon_path(k)).filter(|p| p.is_file()).map(|p| p.to_string_lossy().to_string()))).collect();
        let win: Vec<String> = self.winn.shared.lock().unwrap().list.iter().map(|n| n.app.clone()).collect();
        for (name, icon) in phone.into_iter().chain(win.into_iter().map(|n| (n, None))) {
            if name.is_empty() { continue; }
            match apps.iter_mut().find(|a| a.0 == name) {
                Some(a) => { if a.1.is_none() { a.1 = icon; } }
                None => apps.push((name, icon)),
            }
        }
        crate::unread::publish(apps);
    }

    /// New notifications from the phone or Windows: banner above the taskbar for 5 s.
    fn new_notifications(&mut self) {
        self.publish_unread();
        let fresh_phone: Vec<String> = std::mem::take(&mut self.link.state.lock().unwrap().fresh);
        let fresh_win: Vec<u32> = std::mem::take(&mut self.winn.shared.lock().unwrap().fresh);
        if let Some(t) = self.link.state.lock().unwrap().last_ack.take() { self.toast = Some(t); }
        if let Some(p) = &mut self.panel { p.request(); }
        // a call that ended (or was answered on the phone) takes its card along
        if self.ringing() && !self.banner_win.is_some_and(|id| self.winn.shared.lock().unwrap().list.iter().any(|n| n.id == id)) { self.hide_banner(); }
        if self.panel_open || self.panel_state.dnd || self.fullscreen { return; }
        let ring = { let s = self.winn.shared.lock().unwrap(); s.calls.iter().rev().find(|c| fresh_win.contains(&c.0)).and_then(|c| Some((c.clone(), s.list.iter().find(|n| n.id == c.0)?.clone()))) };
        if let Some(((id, call), n)) = ring { return self.show_call(id, call, (n.app, false, n.title, n.text)); }
        let win_id = fresh_win.last().copied().filter(|_| fresh_phone.is_empty());
        let item = fresh_phone.last().and_then(|k| self.link.state.lock().unwrap().notifs.iter().find(|n| &n.key == k).map(|n| (n.app.clone(), true, n.title.clone(), n.text.clone())))
            .or_else(|| fresh_win.last().and_then(|id| self.winn.shared.lock().unwrap().list.iter().find(|n| n.id == *id).map(|n| (n.app.clone(), false, n.title.clone(), n.text.clone()))));
        let Some(item) = item else { return };
        // (a message doesn't cover a ringing call; it waits in the panel)
        if self.ringing() { return; }
        self.show_banner(item, None);
        self.banner_win = win_id;
    }

    fn ringing(&self) -> bool { self.call.is_some() && !self.banner.closing() }

    /// A call rings in Messenger: a card with its buttons, until it ends.
    fn show_call(&mut self, id: u32, call: crate::toast_logic::Call, item: (String, bool, String, String)) {
        self.open_banner(item, None, ui::panel::CALL_SIZE);
        self.banner_win = Some(id);
        self.call = Some((call, Instant::now()));
        kill_timer(self.bar.hwnd, T_BANNER);
        set_timer(self.bar.hwnd, T_CALL, 1000);
        crate::modules::log("notifications: a call rings in Messenger");
    }

    /// One UI banner pill above the bar for 5 s. `restart`: clicking restarts that module.
    fn show_banner(&mut self, item: (String, bool, String, String), restart: Option<usize>) {
        self.open_banner(item, restart, egui::vec2(380.0, 56.0));
    }

    fn open_banner(&mut self, item: (String, bool, String, String), restart: Option<usize>, size: egui::Vec2) {
        self.osd = None;
        self.call = None;
        let size = size + egui::vec2(2.0 * peek::MARGIN, 2.0 * peek::MARGIN);
        let pill = self.host().1;
        let anchor = Rect::from_center_size(egui::pos2(pill.right() - size.x / 2.0, pill.center().y), egui::vec2(1.0, 1.0));
        self.place_popup(self.banner.hwnd, size, anchor, false);
        self.banner.frame_active();
        self.banner.animate_open(crate::surface::OpenAnim::Slide);
        self.banner_item = Some(item);
        self.banner_restart = restart;
        self.banner_win = None;
        self.banner.request();
        set_timer(self.bar.hwnd, T_BANNER, if restart.is_some() { 12_000 } else { 5000 });
    }

    /// The banner slides back down (OSDs just go); the window hides when the motion ended.
    fn hide_banner(&mut self) {
        if self.banner_item.is_some() { self.banner.animate_close(crate::surface::OpenAnim::Slide); return; }
        if self.osd.take().is_some() { unsafe { let _ = ShowWindow(self.banner.hwnd, SW_HIDE); } }
    }

    /// Hide the banner at once (another banner or an OSD takes the window).
    fn drop_banner(&mut self) {
        self.call = None;
        let was = self.banner_item.take().is_some() || self.osd.take().is_some();
        if was { unsafe { let _ = ShowWindow(self.banner.hwnd, SW_HIDE); } }
    }

    fn draw_banner(&mut self) {
        if self.banner_item.is_none() {
            if let Some((g, l, lv)) = self.osd.clone() { self.banner.frame(&self.dev, &self.icons.textures, |ui| ui::tray::draw_osd(ui, g, &l, lv)); }
            return;
        }
        let Some((app, phone, title, text)) = self.banner_item.clone() else { return };
        let mut clicked = false;
        let icon = if phone {
            let notifs = self.link.state.lock().unwrap().notifs.clone();
            self.phone_icons(&notifs, (32.0 * self.banner.scale) as u32).get(&app).copied()
        } else {
            let aumid = self.banner_win.and_then(|id| self.winn.shared.lock().unwrap().list.iter().find(|n| n.id == id).map(|n| n.aumid.clone()));
            aumid.and_then(|a| self.win_icon(&a, (32.0 * self.banner.scale) as u32))
        };
        if let Some((call, _)) = self.call.clone() {
            let mut act = None;
            self.banner.frame(&self.dev, &self.icons.textures, |ui| act = ui::panel::draw_call(ui, &app, &title, &text, icon, &call));
            if let Some(a) = act && self.ringing() {
                let link = match a { ui::panel::CallClick::Open => Some(&call.open), ui::panel::CallClick::Silence => call.silence.as_ref() };
                if let Some((_, l)) = link { shell::open_path(l); }
                self.hide_banner();
            }
            return;
        }
        self.banner.frame(&self.dev, &self.icons.textures, |ui| clicked = ui::panel::draw_banner(ui, &app, phone, &title, &text, icon));
        if clicked {
            self.hide_banner();
            match self.banner_restart.take() {
                Some(m) if m == crate::modules::SELECT => { crate::modules::reset_panics(m); self.run_select(); }
                Some(m) if m == crate::modules::RECORD => { crate::recordhost::stop(); crate::recordhost::start(self.bar.hwnd); }
                Some(m) => { crate::modules::reset_panics(m); crate::sharehost::stop(); crate::sharehost::start(self.bar.hwnd); }
                None => match self.banner_win.take() {
                    Some(id) => self.winn.open(id),
                    None => self.open_panel(PanelMode::Notifications),
                },
            }
        }
    }

    // ------------------------------------------------------------------ settings window

    pub fn open_settings(&mut self) {
        if let Some(s) = &self.settings {
            unsafe { let _ = ShowWindow(s.hwnd, SW_RESTORE); let _ = SetForegroundWindow(s.hwnd); }
            return;
        }
        let Some(hwnd) = crate::create_settings_window() else { return };
        let Ok(mut s) = Surface::new(&self.dev, hwnd) else { unsafe { let _ = DestroyWindow(hwnd); } return };
        apply_backdrop(hwnd, Some(self.look.backdrop), true, false);
        let mon = appbar::primary_monitor();
        let (w, h) = ((560.0 * s.scale) as i32, (720.0 * s.scale) as i32);
        let (x, y) = (mon.left + (mon.right - mon.left - w) / 2, mon.top + ((mon.bottom - mon.top - h) / 2).max(0));
        unsafe {
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
        s.request();
        self.settings = Some(s);
    }

    fn close_settings(&mut self) {
        crate::keys::pick(false);
        if let Some(s) = self.settings.take() { unsafe { let _ = DestroyWindow(s.hwnd); } }
    }

    fn run_settings_cmds(&mut self, cmds: Vec<ui::settings::Cmd>) {
        use ui::settings::Cmd as S;
        for c in cmds {
            match c {
                S::Changed => { self.save_cfg(); self.slide = if self.cfg.autohide { 0.0 } else { 1.0 }; self.configure_keys(); self.register_control_hotkey(); self.place(); }
                S::ShellMode(true) => match crate::shellmode::enable() {
                    Ok(()) => { crate::modules::log("shell: Cosmos Shell switched on for the next sign-in"); safety::message_async("Cosmos Shell will replace Explorer from your next sign-in.\n\nTo undo: Settings → Restore Explorer as shell, the \"Restore Windows shell\" shortcut on your desktop, or GalaxyTaskbar.exe --restore-explorer.", false) }
                    Err(e) => { crate::modules::log(&format!("shell: couldn't switch Cosmos Shell on: {e}")); safety::message_async(&format!("Couldn't switch the shell: {e}"), true) }
                },
                S::ShellMode(false) => { crate::shellmode::disable(); crate::modules::log("shell: Explorer is the shell again from the next sign-in"); safety::message_async("Explorer will be the Windows shell again from your next sign-in.", false); }
                S::WindowsCenter => { self.save_cfg(); self.apply_notifications(); }
                S::KeyLog(on) => crate::keys::configure(self.bar.hwnd, self.cfg.rctrl_select && self.select_available(), self.cfg.print_select && self.select_available(), on, self.cfg.alt_space, self.cfg.galaxy_start, self.own_notifications && self.panel_hotkey != "Win+N", self.cfg.alt_tab),
                S::HostSelect(on) => {
                    self.cfg.host_select = on;
                    self.save_cfg();
                    if on { crate::modules::take_over_autostart("Cosmos Select"); } else { crate::modules::select::idle(); crate::modules::give_back_autostart("Cosmos Select"); }
                }
                S::SafeMode(on) => { self.cfg.safe_mode = on; self.save_cfg(); }
                S::Frosted(on) => { self.cfg.frosted = on; self.save_cfg(); self.update_glass(); }
                S::HostRecord(on) => {
                    self.cfg.host_record = on;
                    self.save_cfg();
                    if on { crate::modules::take_over_autostart("Cosmos Record"); crate::recordhost::start(self.bar.hwnd); }
                    else { crate::recordhost::stop(); crate::modules::give_back_autostart("Cosmos Record"); }
                }
                S::HostShare(on) => {
                    self.cfg.host_share = on;
                    self.save_cfg();
                    if on { crate::modules::take_over_autostart("Cosmos Share"); crate::sharehost::start(self.bar.hwnd); }
                    else { crate::sharehost::stop(); crate::modules::give_back_autostart("Cosmos Share"); }
                }
                S::LookChanged => { self.look.save(); self.apply_look(); }
                S::Autostart(on) => safety::set_autostart(on),
                S::WindowsTaskbar(hide) => { self.cfg.hide_windows_taskbar = hide; self.save_cfg(); self.apply_windows_taskbar(); self.place(); }
                S::SearchHistory(on) => {
                    self.cfg.search_history = on;
                    if !on { self.recent_search.clear(); }
                    self.save_cfg();
                }
                S::ImportPins => {
                    let n = self.cfg.import_windows_pins();
                    crate::modules::log(&format!("settings: imported {n} Windows taskbar pins"));
                    if n > 0 { self.save_cfg(); self.rebuild(); }
                    let text = match n { 0 => "Nothing new to import.".to_string(), 1 => "1 app added.".to_string(), n => format!("{n} apps added.") };
                    self.show_banner(("Cosmos Taskbar".into(), false, "Windows taskbar pins".into(), text), None);
                }
                S::RemovePin(i) => { if i < self.cfg.pins.len() { self.cfg.pins.remove(i); self.save_cfg(); self.rebuild(); } }
                S::Quit => quit("Quit in the settings"),
                S::SpotifyConnect => { self.save_cfg(); self.spotify.connect(&self.cfg.spotify_client_id.clone()); }
                S::SpotifyDisconnect => self.spotify.disconnect(),
            }
        }
    }

    /// Cosmos Settings edited settings.json: take it over live (layout, glass, keys, pins).
    fn settings_changed_elsewhere(&mut self) {
        let Some(c) = Config::reload() else { return };
        crate::modules::log("settings: changed by Cosmos Settings; applied");
        let old = std::mem::replace(&mut self.cfg, c);
        ui::set_accent_white(!self.cfg.accent.eq_ignore_ascii_case("blue"));
        self.apply_look();
        // the same side effects as the bar's own Settings window
        if old.host_select != self.cfg.host_select {
            if self.cfg.host_select { crate::modules::take_over_autostart("Cosmos Select"); } else { crate::modules::select::idle(); crate::modules::give_back_autostart("Cosmos Select"); }
        }
        if old.host_share != self.cfg.host_share {
            if self.cfg.host_share { crate::modules::take_over_autostart("Cosmos Share"); crate::sharehost::start(self.bar.hwnd); }
            else { crate::sharehost::stop(); crate::modules::give_back_autostart("Cosmos Share"); }
        }
        if old.host_record != self.cfg.host_record {
            if self.cfg.host_record { crate::modules::take_over_autostart("Cosmos Record"); crate::recordhost::start(self.bar.hwnd); }
            else { crate::recordhost::stop(); crate::modules::give_back_autostart("Cosmos Record"); }
        }
        self.apply_notifications();
        if old.galaxy_shell != self.cfg.galaxy_shell && let Some(on) = self.cfg.galaxy_shell { self.set_galaxy_shell(on); }
        // "Clear search history" in Cosmos Settings empties search_recent.json
        self.recent_search = crate::search_recent::Recent::load(&self.cfg.recent);
        if !self.cfg.search_history { self.recent_search.clear(); }
        self.panel_state.cal_expanded = !self.cfg.calendar_collapsed;
        self.cc_state.expanded = self.cfg.cc_expanded;
        self.slide = if self.cfg.autohide { 0.0 } else { 1.0 };
        crate::glass::set_method(crate::glass::Method::parse(&self.cfg.glass_popup));
        self.glass_state = None;
        self.update_glass();
        self.configure_keys();
        self.register_control_hotkey();
        self.apply_windows_taskbar();
        self.place();
        self.rebuild();
        if let Some(s) = &mut self.settings { s.request(); }
    }

    /// Devices and the app mixer for the Sound popup.
    fn refresh_sound(&mut self) {
        let px = (24.0 * self.panel.as_ref().map_or(1.0, |p| p.scale)) as u32;
        let apps = crate::sound::sessions().into_iter().map(|a| {
            let icon = a.exe.as_deref().and_then(|e| self.icons.get(&format!("app:{e}"), None, Some(e), 0, px));
            (a.pid, a.name, icon, a.volume, a.muted, a.system)
        }).collect();
        let dev = |input: bool| crate::sound::devices(input).into_iter().map(|d| (d.id, d.name, d.default)).collect();
        self.sound_view = Some((ui::control::SoundView { outputs: dev(false), inputs: dev(true), apps }, Instant::now()));
    }

    /// Read the second screen again; the popup asks once more while it is open.
    fn refresh_display(&mut self, monitors: bool) {
        let mut d = self.read_display();
        d.monitors = match &self.display_view { Some(v) if !monitors || self.monitors_read.is_some_and(|t| t.elapsed().as_secs() < 2) => v.monitors.clone(), _ => { self.monitors_read = Some(Instant::now()); crate::display::monitors() } };
        // a press shows at once, until Cosmos Display reports it or 2 s passed
        if let (Some((at, on)), Some(s)) = (self.display_want, &mut d.status) {
            let is = s.on();
            if is == on || at.elapsed().as_secs() >= 2 { self.display_want = None; }
            else { *s = crate::display::Status { state: if on { "waiting" } else if s.tablets.iter().any(|t| t.connected) { "connected" } else { "off" }.into(), title: String::new(), text: String::new(), message: None, ..s.clone() }; }
        }
        self.display_read = Instant::now();
        self.display_view = Some(d);
    }

    fn set_perf(&mut self, m: crate::perfmode::Mode) {
        crate::perfmode::set(m, self.power.on_ac);
        if let Some(p) = &mut self.panel { p.request(); }
        if self.now_open { self.menu.request(); }
    }

    fn set_kblight(&mut self, level: u8) {
        crate::kblight::set(level);
        if let Some(p) = &mut self.panel { p.request(); }
    }

    /// The Second screen toggle: connect or disconnect, whichever is due.
    fn display_tile(&mut self) {
        let d = self.read_display();
        match d.status {
            Some(s) if matches!(s.state.as_str(), "starting" | "streaming" | "connected") => self.display_switch(s.state == "connected", "any"),
            // no tablet: the page says what to do (from the launcher; the tile opens it by itself)
            Some(_) => {
                let mode = if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Control };
                if !(self.panel_open && self.panel_mode == mode) { self.open_panel(mode); }
                if let Some(t0) = self.panel.as_ref().map(|p| p.ctx.input(|i| i.time)) {
                    let size = self.panel_size(mode);
                    self.cc_state.open_detail(ui::control::List::Display, Rect::from_center_size(egui::pos2(size.x / 2.0, size.y / 2.0), egui::vec2(56.0, 56.0)), t0);
                    crate::display::refresh();
                }
            }
            // before 0.2.7 it only knows "the other way round"
            None if d.installed => crate::display::run("--toggle"),
            None => shell::open_path("ms-settings:display"),
        }
    }

    /// Show the screen on a tablet ("any" = whichever answers), or stop.
    fn display_switch(&mut self, on: bool, id: &str) {
        crate::display::run(&if on { format!("--connect {id}") } else { "--disconnect".to_string() });
        self.display_want = Some((Instant::now(), on));
        self.refresh_display(false);
    }

    /// Cosmos Display's status.json, else its settings.json and its live activity (tablet connected / showing).
    fn read_display(&self) -> ui::control::DisplayView {
        let v: serde_json::Value = std::fs::read(crate::config::suite_dir().join("Display").join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let s = |k: &str, d: &str| v[k].as_str().unwrap_or(d).to_string();
        let on_ac = self.power.on_ac;
        let live = self.live.iter().find(|a| matches!(&a.source, crate::nowbar::Source::App(x) if x == "Display"));
        let installed = crate::config::sibling_exe("GalaxyDisplay").is_some();
        if let Some(st) = crate::display::status().filter(|_| installed) {
            let cap = |v: &str, d: &str| { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(d.into()) };
            return ui::control::DisplayView {
                tablet: None, streaming: st.state == "streaming", mode: cap(&st.mode, "Extend"), arrange: cap(&st.arrange, "Right"), preset: cap(&st.preset, "Balanced"),
                input: st.input, on_ac, installed, status: Some(st), monitors: Default::default(),
            };
        }
        ui::control::DisplayView {
            installed, status: None, monitors: Default::default(),
            tablet: live.map(|a| (a.title.clone(), a.text.clone())),
            streaming: live.is_some_and(|a| a.title.starts_with("Showing")),
            mode: s("mode", "Extend"), arrange: s("arrange", "Right"),
            preset: if on_ac { s("preset_ac", "Balanced") } else { s("preset_battery", "Battery") },
            input: v["input"].as_bool().unwrap_or(true), on_ac,
        }
    }

    /// Cosmos Shell on/off for the next sign-in (from Cosmos Settings' "galaxy_shell" key).
    fn set_galaxy_shell(&mut self, on: bool) {
        if on == crate::shellmode::enabled() { return; }
        if on {
            match crate::shellmode::enable() {
                Ok(()) => crate::modules::log("shell: Cosmos Shell switched on for the next sign-in (from Cosmos Settings)"),
                Err(e) => crate::modules::log(&format!("shell: couldn't switch Cosmos Shell on: {e}")),
            }
        } else {
            crate::shellmode::disable();
            crate::modules::log("shell: Explorer is the shell again from the next sign-in (from Cosmos Settings)");
        }
    }

    /// suite.json changed (here or in another Cosmos Studio app): re-theme everything.
    fn apply_look(&mut self) {
        ui::set_palette(self.look.palette_index());
        for s in [&mut self.bar, &mut self.peek, &mut self.menu, &mut self.launch, &mut self.start, &mut self.banner, self.switcher.surface()].into_iter().chain(self.settings.as_mut()).chain(self.panel.as_mut()).chain(self.others.iter_mut().map(|b| &mut b.surf)) {
            ui::apply_visuals(&s.ctx);
            s.request();
        }
        if let Some(s) = &self.settings { apply_backdrop(s.hwnd, Some(self.look.backdrop), true, false); }
        self.place();
    }

    pub fn on_suite_file_changed(&mut self) {
        let l = SuiteLook::load();
        if l.backdrop != self.look.backdrop || l.palette != self.look.palette {
            self.look = l;
            self.apply_look();
        }
    }

    // ------------------------------------------------------------------ messages

    pub fn on_message(&mut self, h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if let Some(p) = &mut self.perf { p.event(); }
        // input for one of our egui windows
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP) && self.is_bar(h) {
            if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) { self.bar_pressed = Some(Instant::now()); }
            else if self.popup_open() { set_timer(self.bar.hwnd, T_BAR_CLICK, 150); }
        }
        if h == self.bar.hwnd && self.bar.on_message(msg, w, l) {
            // the mouse at the bottom edge is what brings Explorer's taskbar up: look right then
            if msg == WM_MOUSEMOVE && safety::tray_came_back().is_some() { hooks::post(hooks::REHIDE); }
            if msg == WM_MOUSEMOVE { self.seen_again(); }
            if msg == WM_MOUSEMOVE && self.cfg.autohide { kill_timer(h, T_AUTOHIDE); self.slide_to(1.0); }
            if msg == WM_MOUSELEAVE {
                set_timer(h, T_HIDE_PEEK, 300);
                if self.cfg.autohide { set_timer(h, T_AUTOHIDE, 700); }
            }
            return Some(LRESULT(0));
        }
        if h == self.peek.hwnd && self.peek.on_message(msg, w, l) {
            if msg == WM_MOUSELEAVE { set_timer(self.bar.hwnd, T_HIDE_PEEK, 300); }
            if msg == WM_MOUSEMOVE { kill_timer(self.bar.hwnd, T_HIDE_PEEK); kill_timer(self.bar.hwnd, T_AUTOHIDE); }
            return Some(LRESULT(0));
        }
        if h == self.menu.hwnd && self.menu.on_message(msg, w, l) { return Some(LRESULT(0)); }
        if h == self.launch.hwnd && self.launch.on_message(msg, w, l) { return Some(LRESULT(0)); }
        if h == self.switcher.hwnd() && self.switcher.surface().on_message(msg, w, l) { return Some(LRESULT(0)); }
        if h == self.start.hwnd && self.start.on_message(msg, w, l) { return Some(LRESULT(0)); }
        if h == self.banner.hwnd && self.banner.on_message(msg, w, l) {
            if msg == WM_MOUSEMOVE { kill_timer(self.bar.hwnd, T_BANNER); }
            if msg == WM_MOUSELEAVE && self.call.is_none() { set_timer(self.bar.hwnd, T_BANNER, 2500); }
            return Some(LRESULT(0));
        }
        if let Some(p) = &mut self.panel && h == p.hwnd && p.on_message(msg, w, l) { return Some(LRESULT(0)); }
        if let Some(b) = self.others.iter_mut().find(|b| b.hwnd() == h) {
            if b.surf.on_message(msg, w, l) { return Some(LRESULT(0)); }
            match msg {
                // its monitor's DPI or resolution changed: place every bar again
                WM_DPICHANGED | WM_DISPLAYCHANGE => { set_timer(self.bar.hwnd, T_REPLACE, 60); return Some(LRESULT(0)); }
                WM_APPBAR2 => {
                    match w.0 as u32 {
                        ABN_POSCHANGED => set_timer(self.bar.hwnd, T_REPLACE, 60),
                        // a full-screen game or video on that monitor: the simple bar steps behind it
                        ABN_FULLSCREENAPP => {
                            self.check_fullscreen();
                            set_timer(self.bar.hwnd, T_FULL, 300);
                        }
                        _ => {}
                    }
                    return Some(LRESULT(0));
                }
                _ => {}
            }
        }
        if let Some(s) = &mut self.settings
            && h == s.hwnd && s.on_message(msg, w, l) { return Some(LRESULT(0)); }
        if h == self.guard && msg == WM_MOUSEMOVE {
            if self.cfg.autohide && !self.fullscreen { kill_timer(self.bar.hwnd, T_AUTOHIDE); self.slide_to(1.0); set_timer(self.bar.hwnd, T_AUTOHIDE, 1500); }
            return Some(LRESULT(0));
        }
        if msg == self.hooks.shell_msg && h == self.bar.hwnd {
            match w.0 as u32 {
                0x8006 => { self.tasks.set_flashing(l.0, true); self.bar.request(); } // HSHELL_FLASH
                HSHELL_WINDOWACTIVATED | 0x8004 => hooks::post(hooks::ACTIVE),     // + HSHELL_RUDEAPPACTIVATED
                HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWREPLACED => hooks::post(hooks::LIST),
                HSHELL_REDRAW => hooks::post(hooks::TITLES),
                HSHELL_GETMINRECT => return Some(LRESULT(self.min_rect(l) as isize)),
                HSHELL_APPCOMMAND => self.app_command(((l.0 >> 16) & 0x0fff) as u32),
                _ => {}
            }
            return Some(LRESULT(0));
        }
        if msg == self.taskbar_created && msg != 0 {
            // (or our tray host asked the apps for their icons: nothing to do for us)
            if crate::trayhost::asked_just_now() { return Some(LRESULT(0)); }
            // Explorer restarted: register again and re-apply our taskbar state
            // remove first: dropping the old one after the new ABM_NEW would unregister the same window
            self.appbar.remove();
            self.appbar = AppBar::new(self.bar.hwnd, WM_APPBAR);
            // the simple bars register again too (place() makes them anew)
            self.others.clear();
            self.apply_windows_taskbar();
            self.place();
            self.rebuild();
            return Some(LRESULT(0));
        }
        match msg {
            WM_REFRESH => {
                let f = hooks::take();
                if f & hooks::LIST != 0 { self.rebuild(); self.switch_changed(); }
                else if f & hooks::ACTIVE != 0 { self.tasks.update_active(); self.bar.request(); self.peek.request(); }
                // simple bars: the active window's indicator, and windows that moved to another monitor
                if f & (hooks::ACTIVE | hooks::MOVED) != 0 && !self.others.is_empty() {
                    if f & hooks::MOVED != 0 { self.regroup_others(); }
                    for b in &mut self.others { b.surf.request(); }
                }
                if f & (hooks::ACTIVE | hooks::LIST | hooks::MOVED | hooks::FULL) != 0 {
                    self.check_fullscreen();
                    set_timer(self.bar.hwnd, T_FULL, 300);
                }
                if f & (hooks::ACTIVE | hooks::LIST) != 0 { self.desktop_in_front(); crate::shelldesk::keep_last(); }
                // the swipe from the right edge opened Windows' center (invisible): show ours. Taking
                // the foreground closes Windows' by itself.
                if f & hooks::CENTER != 0 && self.own_notifications && !(self.panel_open && self.panel_mode != PanelMode::Control) {
                    self.open_panel_here(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Notifications });
                }
                if f & hooks::TITLES != 0 { self.tasks.update_titles(); self.refresh_preview_titles(); }
                if f & hooks::REHIDE != 0 && self.cfg.hide_windows_taskbar && !crate::shellmode::active() {
                    let came = safety::tray_came_back();
                    safety::hide_tray_windows();
                    crate::trayhost::raise();
                    // the first few times: enough to tell what Explorer does on this laptop
                    if let Some(transparent) = came && self.tray_logs < 20 {
                        self.tray_logs += 1;
                        crate::modules::log(&format!("windows taskbar: Explorer showed it ({}), hidden again: {}", if transparent { "transparent" } else { "VISIBLE" }, if safety::tray_came_back().is_none() { "yes" } else { "NO" }));
                    }
                }
            }
            WM_ICONS => {
                for (k, n) in self.icons.collect(&self.dev) {
                    let n = crate::config::shown_name(&n);
                    for g in self.tasks.groups.iter_mut().filter(|g| g.key == k && g.pin.is_none()) { g.name = n.clone(); }
                    self.tasks.names.insert(k, n);
                }
                self.bar.request();
                self.peek.request();
            }
            WM_NET if crate::status::not_yet() => {}
            WM_NET => {
                let n = self.network.read();
                if n != self.net { self.net = n; self.bar.request(); }
                if self.panel_open && self.cc_state.list == ui::control::List::Wifi { self.networks = self.network.networks(); if let Some(p) = &mut self.panel { p.request(); } }
            }
            WM_VOLUME => {
                let v = self.volume.read();
                if v != self.vol {
                    // shell mode: Explorer's volume pop-up is gone, so show ours (never on the first read)
                    if crate::shellmode::active() && self.vol.is_some() && let Some((lvl, muted)) = v {
                        let g = if muted { ic::MUTE } else { ic::VOLUME[((lvl * 3.0).ceil() as usize).min(3)] };
                        self.show_osd(g, if muted { "Muted".into() } else { format!("{:.0}", lvl * 100.0) }, (!muted).then_some(lvl));
                    }
                    self.vol = v;
                    self.bar.request();
                }
            }
            WM_POWERBROADCAST => {
                power::note_saver(w.0, l.0);
                if let Some(on) = power::display_change(w.0, l.0) {
                    if self.cfg.now_perf && self.screen_off == on { crate::modules::log(if on { "performance: screen on" } else { "performance: screen off, pausing" }); }
                    self.screen_off = !on;
                    if on { self.bar.request(); if self.now_open { self.menu.request(); } } else { crate::sysload::card(false); self.want_load(false); }
                }
                if let Some(b) = power::brightness_change(w.0, l.0) {
                    let before = self.control.shared.lock().unwrap().brightness.replace(b);
                    // Cosmos Shell: Explorer isn't there to show its brightness pop-up, so we do
                    // (not for the value Windows reports right after registering)
                    if crate::shellmode::active() && before.is_some_and(|x| x != b) {
                        self.show_osd("\u{E706}", format!("{b}"), Some(b as f32 / 100.0));
                    }
                    if let Some(p) = &mut self.panel { p.request(); }
                    return Some(LRESULT(1));
                }
                if matches!(w.0 as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) { self.back_from_pause(); }
                self.update_glass(); // Battery saver
                let p = power::read();
                if p != self.power { self.power = p; self.bar.request(); }
                return Some(LRESULT(1));
            }
            WM_APPBAR => match w.0 as u32 {
                ABN_POSCHANGED => set_timer(self.bar.hwnd, T_REPLACE, 60),
                ABN_FULLSCREENAPP => {
                    // Explorer saw a full-screen app come or go. It also says so for the desktop itself
                    // (Cosmos Desktop's monitor-sized window, Progman) and misses borderless windows: we
                    // look ourselves.
                    self.check_fullscreen();
                    self.raise();
                    set_timer(self.bar.hwnd, T_FULL, 300);
                }
                _ => {}
            },
            WM_TIMER => self.on_timer(w.0),
            WM_DISPLAYCHANGE | WM_DPICHANGED if h == self.bar.hwnd => {
                set_timer(self.bar.hwnd, T_REPLACE, 60);
                // a new monitor or mode may change the refresh rate animations run at
                crate::surface::motion::refresh_timing();
                self.wa_tries = 0;
                // a new monitor brings a new Shell_SecondaryTrayWnd
                if self.cfg.hide_windows_taskbar && !crate::shellmode::active() { safety::hide_tray_windows(); }
            }
            WM_WTSSESSION_CHANGE => {
                const WTS_SESSION_LOCK: usize = 7;
                const WTS_SESSION_UNLOCK: usize = 8;
                if w.0 == WTS_SESSION_LOCK { self.locked = true; crate::sysload::card(false); self.want_load(false); }
                if w.0 == WTS_SESSION_UNLOCK { self.seen_again(); self.back_from_pause(); }
            }
            WM_TIMECHANGE => { self.clock = Clock::now(); self.bar.request(); }
            WM_SETTINGCHANGE => {
                // regional format changes ("intl") change the clock text and the first day of the week
                self.clock = Clock::now();
                ui::panel::refresh_first_day();
                self.bar.request();
                // SPI_SETDESKWALLPAPER: measure the new wallpaper; any change may be Transparency effects
                if w.0 == 0x0014 { measure_wallpaper(self.bar.hwnd); }
                // SPI_SETWORKAREA: someone changed the work area; ours must still be kept free
                if w.0 == 0x002F && h == self.bar.hwnd && !crate::shellmode::active() { set_timer(self.bar.hwnd, T_REPLACE, 300); }
                self.update_glass();
            }
            WM_FLOWN => {
                if w.0 != 0 { crate::flight::hush(); } else { crate::flight::unhush(true); }
                set_timer(self.bar.hwnd, T_HUSH, 800);
                self.bring_back(HWND(l.0 as _));
            }
            WM_GLASS => self.update_glass(),
            // wParam: 0 = everything, 1 = Taskbar (2 Desktop, 3 suite, 4 Index, 5 Update, 6 Share aren't ours)
            m if m == self.settings_msg && m != 0 && h == self.bar.hwnd && (w.0 == 0 || w.0 == 1) => self.settings_changed_elsewhere(),
            WM_ACTIVATE if h == self.menu.hwnd => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE { self.hide_menu(); }
            }
            WM_ACTIVATE if h == self.launch.hwnd => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE { self.hide_launcher(); } else { self.launch.focus_events(true); }
            }
            WM_LAUNCHER => self.launcher_results_arrived(),
            WM_LINK | WM_WINNOTIF => { if msg == WM_WINNOTIF { self.apply_notifications(); } self.new_notifications(); self.publish_lock(); self.bar.request(); if self.now_open { self.menu.request(); } }
            WM_MEDIA => {
                // a browser plays: its volume is there when the card opens
                let players = self.win_media.shared.lock().unwrap().clone();
                if let Some((exe, _)) = players.iter().find_map(|m| crate::web::browser(&m.info.app, &self.tasks.groups)) { crate::web::refresh_volume(&exe); }
                // what starts to play comes to the front, else the one chosen stays
                let playing: Vec<String> = players.iter().filter(|m| m.playing).map(|m| m.info.key.clone()).collect();
                if playing.iter().any(|k| !self.now_playing.contains(k)) { self.now_pick = None; self.now_sel = 0; }
                self.now_playing = playing;
                // Spotify on this PC: look the new track up for the heart (debounced on its worker)
                let sp = players.into_iter().find(|m| crate::nowbar::plays_spotify(&m.info.app)).map(|m| m.title);
                if let Some(t) = sp.filter(|t| *t != self.spotify_title) {
                    if self.spotify.connected() { self.spotify.track_changed(&t); }
                    self.spotify_title = t;
                }
                self.publish_lock();
                self.bar.request();
                if self.now_open { self.menu.request(); }
            }
            WM_SPOTIFY => {
                if self.now_open { self.menu.request(); }
                if let Some(s) = &mut self.settings { s.request(); }
                // just connected while a Spotify song plays: look it up now
                if self.spotify.connected() && self.spotify.shared.lock().unwrap().track.is_none() && !self.spotify_title.is_empty() {
                    let t = self.spotify_title.clone();
                    self.spotify_title.clear();
                    self.spotify.track_changed(&t);
                    self.spotify_title = t;
                }
            }
            WM_HOTKEY if w.0 as i32 == HOTKEY_PANEL => self.open_panel_here(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Notifications }),
            WM_HOTKEY if w.0 as i32 == HK_CONTROL => self.open_panel_here(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Control }),
            crate::modules::WM_MODULE_TOAST => {
                let t = crate::modules::TOASTS.lock().unwrap().pop();
                if let Some((title, text)) = t { self.show_banner(("Cosmos Select".into(), false, title, text), None); }
            }
            crate::modules::WM_MODULE_PANIC => {
                // first problem: the module restarts on its next use; second: tell the user
                if w.0 == crate::modules::RECORD || crate::modules::panics(w.0) >= 2 { self.module_stopped(w.0); }
            }
            crate::recordhost::WM_RECORD => { self.rec = crate::recordhost::state(); self.bar.request(); }
            crate::updates::WM_UPDATES => { self.updates = crate::updates::ready(); self.bar.request(); if let Some(p) = &mut self.panel { p.request(); } }
            crate::sharehost::WM_SHARE_OPEN => self.open_share_panel(),
            crate::sharehost::WM_SHARE => { self.bar.request(); if let Some(p) = &mut self.panel { p.request(); } }
            WM_DROPFILES if h == self.bar.hwnd => { self.files_dropped(w); }
            // files dropped on the Control Center's Quick Share tile: Share opens with them
            WM_DROPFILES if self.panel.as_ref().is_some_and(|p| p.hwnd == h) => {
                use windows::Win32::UI::Shell::{DragFinish, DragQueryPoint, HDROP};
                let mut pt = windows::Win32::Foundation::POINT::default();
                let _ = unsafe { DragQueryPoint(HDROP(w.0 as _), &mut pt) };
                let s_ = self.panel.as_ref().map_or(1.0, |p| p.scale);
                let on_tile = self.cc_state.share_tile.is_some_and(|r| r.expand(6.0).contains(egui::pos2(pt.x as f32 / s_, pt.y as f32 / s_)));
                if self.cc_state.share_open() {
                    let files = dropped(w);
                    if let Some(s) = &mut self.cc_state.share && !files.is_empty() { s.drop_files(files, egui::pos2(pt.x as f32 / s_, pt.y as f32 / s_)); }
                    if let Some(p) = &mut self.panel { p.request(); }
                } else if on_tile && self.cc_state.detail.is_none() { self.files_dropped(w); }
                else { unsafe { DragFinish(HDROP(w.0 as _)); } }
            }
            WM_LOAD => {
                // (behind a full-screen app nothing is drawn, so nothing would stop the measuring)
                if self.now_open { self.menu.request(); } else if self.fullscreen || self.slide <= 0.5 || !self.now_shows_load() { self.want_load(false); } else { self.bar.request(); }
            }
            WM_CONTROL => {
                if let Some(e) = crate::perfmode::take_error().or_else(crate::kblight::take_error) { self.toast = Some(e); }
                if self.now_open { self.menu.request(); }
                if let Some(p) = &mut self.panel { p.request(); } self.bar.request(); }
            WM_HOTKEY if w.0 as i32 == HK_PRINT => {
                crate::modules::log("keys: Print came as a shortcut, the keyboard hook had missed it");
                crate::keys::renew();
                self.run_select();
            }
            WM_HOTKEY => self.shell_hotkey(w.0 as i32),
            crate::keys::WM_WIN_TAP => {
                let front = |h: HWND| std::path::Path::new(&shell::window_exe(h)).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                crate::wintrace::note("our bar gets the tap");
                self.win_tapped = Some(Instant::now());
                let was = self.start_open;
                let before = front(unsafe { GetForegroundWindow() });
                self.win_tap();
                crate::wintrace::note(if was { "Cosmos Start closed" } else { "Cosmos Start opened" });
                crate::modules::log(&format!("keys: lone Win, Cosmos Start {}, in front before {before}, now {}; {}", if was { "closes" } else { "opens" }, front(unsafe { GetForegroundWindow() }), crate::keys::win_report()));
                set_timer(self.bar.hwnd, T_WIN_CHECK, 500);
            }
            crate::trayhost::WM_TRAY => { crate::trayfind::save(); if self.tray_open { self.menu.request(); } }
            crate::outside::WM_PRESSED => self.pressed_at(HWND(l.0 as _), w.0 == 1),
            crate::keys::WM_ALT_SPACE => self.toggle_launcher(),
            crate::keys::WM_WIN_N => self.open_panel_here(if self.cfg.combine_panels { PanelMode::Both } else { PanelMode::Notifications }),
            WM_START_DATA => { if self.start_open { self.start.request(); } }
            WM_ACTIVATE if h == self.start.hwnd => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE { self.hide_start(); } else { self.start.focus_events(true); }
            }
            WM_COPYDATA if Some(h) == self.tray_hwnd => {
                let cds = unsafe { &*(l.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT) };
                let (r, changed) = crate::trayhost::icons().on_copydata(cds, false);
                if changed { crate::trayfind::save(); if self.tray_open { self.menu.request(); } }
                for (owner, title, text) in std::mem::take(&mut crate::trayhost::icons().balloons) {
                    let exe = shell::window_exe(HWND(owner as _));
                    let app = std::path::Path::new(&exe).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    self.winn.push_local(app, title, text);
                }
                return Some(r);
            }
            WM_ACTIVATE if self.panel.as_ref().is_some_and(|p| p.hwnd == h) => {
                if (w.0 & 0xffff) as u32 == WA_INACTIVE {
                    // Another window grabbed the foreground right after the panel opened: nobody
                    // clicks elsewhere within 400 ms, so it's an app or tool stealing focus (seen
                    // with injected clicks). Take it back once, a moment later, instead of closing.
                    if self.panel_open && !self.panel_refocused && self.panel_opened.elapsed().as_millis() < PANEL_GRACE_MS {
                        self.panel_refocused = true;
                        crate::modules::log(&format!("panel: lost the foreground after {} ms; taking it back once", self.panel_opened.elapsed().as_millis()));
                        set_timer(self.bar.hwnd, T_PANEL_REFOCUS, 50);
                    } else if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32) } < 0 {
                        // a press in another window: maybe the start of a file drag onto the
                        // Quick Share tile. Stay open until the button is released.
                        set_timer(self.bar.hwnd, T_PANEL_HELD, 100);
                    } else {
                        self.hide_panel();
                    }
                } else if let Some(p) = &mut self.panel { p.focus_events(true); }
            }
            crate::snap::WM_OFFER => self.offer_open(),
            crate::keys::WM_SWITCH => if let Some(a) = crate::keys_logic::SwitchAct::ALL.get(w.0) { self.switch_key(*a); },
            crate::keys::WM_RCTRL_TAP => self.run_select(),
            crate::keys::WM_PICKED => {
                match crate::keys::picked() {
                    // (Print itself has its own switch)
                    Some(k) if k.vk == 0x2C => self.cfg.print_select = true,
                    Some(k) => { crate::modules::log(&format!("keys: Cosmos Select also opens with {} (0x{:02X}, scan 0x{:02X})", k.name(), k.vk, k.scan)); self.cfg.select_key = Some(k); }
                    None => {}
                }
                self.save_cfg();
                self.configure_keys();
                if let Some(s) = &mut self.settings { s.request(); }
            }
            crate::keys::WM_KEYLOG => { if let Some(s) = &mut self.settings { s.request(); } }
            WM_APPCOMMAND => crate::keys::log("window", crate::keys::appcommand_name(((l.0 >> 16) & 0x0fff) as u32)),
            WM_CLOSE => {
                if self.settings.as_ref().is_some_and(|s| s.hwnd == h) { self.close_settings(); }
                else if h == self.bar.hwnd { quit("another program closed our window") } // e.g. "End task"
                return Some(LRESULT(0));
            }
            WM_SIZE => { if let Some(s) = &mut self.settings && s.hwnd == h { s.request(); } }
            // Windows' app host starts the startup programs, an old "start with Windows" entry of ours
            // among them: that second start is not a wish to see Settings
            WM_CMD_SETTINGS if crate::shellmode::active() && self.started.elapsed().as_secs() < 180 => crate::modules::log("shell: a second start of Cosmos Taskbar ignored"),
            WM_CMD_SETTINGS => self.open_settings(),
            WM_CMD_QUIT => quit("asked by another GalaxyTaskbar.exe (an update, --quit or --restore)"),
            WM_ENDSESSION if w.0 != 0 => {
                // sign-out / shutdown: leave Windows with its own taskbar; the next start hides it again
                crate::modules::log("taskbar: ends: sign-out or shutdown");
                safety::emergency_restore();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn refresh_preview_titles(&mut self) {
        if let Some(PeekKind::Preview { key, layout, .. }) = &mut self.peek_kind {
            if let Some(g) = self.tasks.groups.iter().find(|g| &g.key == key) {
                for it in &mut layout.items {
                    if let Some(w) = g.windows.iter().find(|w| w.hwnd == it.hwnd) { it.title = w.title.clone(); }
                }
            }
            self.peek.request();
        }
    }

    fn on_timer(&mut self, id: usize) {
        let bar = self.bar.hwnd;
        match id {
            T_CLOCK => {
                if let Some(t) = self.tray_hwnd { crate::shellmode::keep_tray_first(t); }
                crate::shellmode::check_shell_value();
                self.update_glass();
                // Wi-Fi bars without location access come from the connection profile, which has
                // no change event for the signal: refresh once a minute (cheap, no scan)
                let n = self.network.read();
                if n != self.net { self.net = n; }
                self.clock = Clock::now();
                // someone used the PC within the last minute: it is neither locked nor dark
                if (self.locked || self.screen_off) && power::idle_ms() < 60_000 { crate::modules::log("performance: in use again without a message, measuring goes on"); self.seen_again(); }
                self.bar.request();
                set_timer(bar, T_CLOCK, Clock::ms_to_next_minute());
            }
            T_HOVER => {
                kill_timer(bar, T_HOVER);
                if let Some((hit, r)) = self.hover.clone() { self.show_peek_for(hit, r); }
            }
            T_HIDE_PEEK => {
                kill_timer(bar, T_HIDE_PEEK);
                if self.hover.is_none() && self.peek.pointer.is_none() { self.fade_out_peek(); }
            }
            T_AUTOHIDE => {
                kill_timer(bar, T_AUTOHIDE);
                if self.cfg.autohide && self.bar.pointer.is_none() && self.peek.pointer.is_none() && self.menu_open.is_none() {
                    self.hide_peek();
                    self.slide_to(0.0);
                }
            }
            T_TRAY_ENTER => {
                kill_timer(bar, T_TRAY_ENTER);
                // only if Win+B really put the focus on the Windows tray, never into an app
                let fg = unsafe { GetForegroundWindow() };
                let mut cls = [0u16; 32];
                let n = unsafe { GetClassNameW(fg, &mut cls) } as usize;
                if String::from_utf16_lossy(&cls[..n]) == "Shell_TrayWnd" { shell::press_enter(); }
            }
            T_SWITCH => self.switch_timer(),
            T_REPLACE => { kill_timer(bar, T_REPLACE); self.place(); }
            T_WORKAREA => {
                kill_timer(bar, T_WORKAREA);
                self.wa_wait = false;
                // forget the last strip so ABM_SETPOS really goes out again
                self.appbar.forget();
                self.place();
            }
            T_PANEL_HELD => {
                if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32) } >= 0 {
                    kill_timer(bar, T_PANEL_HELD);
                    // released: a drop on the tile has been handled by now; anything else closes it
                    let fg = unsafe { GetForegroundWindow() };
                    let mut p = windows::Win32::Foundation::POINT::default();
                    unsafe { let _ = GetCursorPos(&mut p); }
                    let over = crate::outside::under(p);
                    let outside = std::mem::take(&mut self.panel_outside);
                    if self.panel_open && self.panel.as_ref().is_none_or(|p| p.hwnd != fg || (outside && p.hwnd != over)) { self.hide_panel(); }
                }
            }
            T_APPS => {
                kill_timer(bar, T_APPS);
                crate::modules::log("start menu: folders changed, reading the app list again");
                self.launcher.apps_changed();
            }
            T_SHELL_DESKTOP => {
                kill_timer(bar, T_SHELL_DESKTOP);
                if let Some(t) = self.tray_hwnd { crate::shellmode::keep_tray_first(t); }
                if let Some(e) = crate::config::sibling_exe("GalaxyDesktop") {
                    if shell::any_window_class_prefix("GalaxyStudio.Desktop") { crate::modules::log("shell: Cosmos Desktop is running"); }
                    else { crate::modules::log("shell: starting Cosmos Desktop (the desktop and wallpaper)"); shell::run(&e.to_string_lossy(), ""); }
                } else { crate::modules::log("shell: Cosmos Desktop isn't installed; no desktop icons or widgets"); }
            }
            T_ACTIVATE => {
                kill_timer(bar, T_ACTIVATE);
                if let Some((r, second)) = self.activating.take() {
                    let line = shell::verify_restore(&r);
                    if second { crate::modules::log(&line); } else { self.activating = Some((r, true)); set_timer(bar, T_ACTIVATE, 250); }
                }
            }
            T_PERF => { if let Some(p) = &mut self.perf { p.write(); } }
            T_WIN_CHECK => {
                // did Windows' own Start (or its search) come up after all? Say so in the log and
                // close it: Esc goes to the window in front, which is exactly that one
                kill_timer(bar, T_WIN_CHECK);
                let f = unsafe { GetForegroundWindow() };
                if crate::wintrace::is_stock(f) {
                    let exe = shell::window_exe(f);
                    crate::modules::log(&format!("keys: Windows' Start opened after a lone Win ({}); closing it; {}", exe.rsplit('\\').next().unwrap_or(""), crate::keys::win_report()));
                    crate::keys::send_escape();
                }
            }
            T_STOCK => {
                self.stock_looks += 1;
                let stock = crate::wintrace::is_stock(unsafe { GetForegroundWindow() });
                let start = stock && crate::wintrace::stock_start_shown();
                if start || !stock || self.stock_looks > 15 { kill_timer(bar, T_STOCK); }
                if start { self.replace_stock_start(); }
            }
            T_BAR_CLICK => { kill_timer(bar, T_BAR_CLICK); self.bar_click_done(); }
            T_FULL => { kill_timer(bar, T_FULL); self.check_fullscreen(); }
            T_BANNER => { kill_timer(bar, T_BANNER); self.hide_banner(); }
            T_LIVE_EXPIRE => self.on_live_changed(),
            T_SELECT_IDLE => {
                if crate::modules::select::running() { crate::modules::select::idle(); }
                // still open (overlay or settings)? check again later; else stop the timer
                if !crate::modules::select::running() { kill_timer(bar, T_SELECT_IDLE); }
            }
            T_UPDATE => if !crate::modules::safe() { crate::updates::maybe_check(bar) },
            T_REHIDE => { kill_timer(bar, T_REHIDE); if self.cfg.hide_windows_taskbar && !crate::shellmode::active() { safety::hide_tray_windows(); } }
            T_OSD => { kill_timer(bar, T_OSD); if self.osd.is_some() { self.hide_banner(); } }
            T_PANEL_REFOCUS => {
                kill_timer(bar, T_PANEL_REFOCUS);
                // still not ours (the foreground lock refused): close it, as before, rather than
                // leave an inactive panel that a click elsewhere could no longer dismiss
                let h = self.panel.as_ref().filter(|_| self.panel_open).map(|p| p.hwnd);
                if let Some(h) = h {
                    shell::focus_own(h);
                    if unsafe { GetForegroundWindow() } != h { crate::modules::log("panel: foreground refused; closing"); self.hide_panel(); }
                }
            }
            T_PANEL_DESTROY => {
                kill_timer(bar, T_PANEL_DESTROY);
                if !self.panel_open && let Some(p) = self.panel.take() { unsafe { let _ = DestroyWindow(p.hwnd); } }
            }
            T_CALL => match &self.call {
                Some((_, since)) if since.elapsed().as_secs() < CALL_MAX_S => self.winn.refresh(),
                _ => { kill_timer(bar, T_CALL); if self.ringing() { self.hide_banner(); } }
            },
            T_HUSH => if !crate::flight::unhush(false) { kill_timer(bar, T_HUSH); },
            T_FILES => { kill_timer(bar, T_FILES); if self.launcher_open { self.ask_files(); } }
            T_QUERY => {
                kill_timer(bar, T_QUERY);
                if self.launcher_open && self.launcher.index_exe.is_some() && !self.query.trim().is_empty() {
                    self.query_gen = self.launcher.search(&self.query);
                    self.index = IndexState::Searching;
                    self.launch.request();
                } else { self.index = IndexState::Idle; self.hits.clear(); }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ drawing

    /// Draw whatever is due. Returns when the next frame is needed (None = idle).
    pub fn tick(&mut self) -> Option<Instant> {
        if self.dev.lost() {
            crate::hang::mark("tick:new-graphics-device");
            if !self.renew_gfx() { return Some(Instant::now() + std::time::Duration::from_secs(1)); }
        }
        crate::hang::mark("tick:animate");
        let sliding = self.animate_slide() | self.animate_peek();
        if self.bar.due() { self.draw_bar(); }
        if !self.others.is_empty() { crate::hang::mark("draw:other-screens"); self.draw_others(); }
        if self.peek_kind.is_some() && self.peek.due() { crate::hang::mark("draw:peek"); self.draw_peek(); }
        if self.switcher.repaint_at().is_some_and(|t| t <= Instant::now()) { crate::hang::mark("draw:switcher"); self.draw_switcher(); }
        if (self.menu_open.is_some() || self.tray_open || self.now_open) && self.menu.due() { crate::hang::mark("draw:menu"); self.draw_menu(); }
        if self.settings.as_ref().is_some_and(|s| s.due()) { crate::hang::mark("draw:settings"); self.draw_settings(); }
        if (self.launcher_open || self.launch.closing()) && self.launch.due() { crate::hang::mark("draw:search"); self.draw_launcher(); }
        if self.launch.take_closed() { self.launcher_closed(); }
        if (self.start_open || self.start.closing()) && self.start.due() { crate::hang::mark("draw:start"); self.draw_start(); }
        if self.start.take_closed() { unsafe { let _ = ShowWindow(self.start.hwnd, SW_HIDE); } }
        if self.panel.as_ref().is_some_and(|p| (self.panel_open || p.closing()) && p.due()) { crate::hang::mark("draw:panel"); self.draw_panel(); }
        if let Some(p) = &mut self.panel && p.take_closed() { unsafe { let _ = ShowWindow(p.hwnd, SW_HIDE); } }
        if (self.banner_item.is_some() || self.osd.is_some()) && self.banner.due() { crate::hang::mark("draw:banner"); self.draw_banner(); }
        if self.banner.take_closed() { self.drop_banner(); }
        crate::hang::mark("tick:end");
        let mut next = [Some(&self.bar), self.peek_kind.as_ref().map(|_| &self.peek), (self.menu_open.is_some() || self.tray_open || self.now_open).then_some(&self.menu), self.settings.as_ref(), (self.launcher_open || self.launch.closing()).then_some(&self.launch), (self.start_open || self.start.closing()).then_some(&self.start),
            self.panel.as_ref().filter(|p| self.panel_open || p.closing()), (self.banner_item.is_some() || self.osd.is_some()).then_some(&self.banner)]
            .into_iter().flatten().filter_map(|s| s.repaint_at).min();
        if let Some(t) = self.others.iter().filter_map(|b| b.surf.repaint_at).min() { next = Some(next.map_or(t, |n| n.min(t))); }
        if let Some(t) = self.switcher.repaint_at() { next = Some(next.map_or(t, |n| n.min(t))); }
        if sliding { next = Some(Instant::now()); }
        next
    }

    /// The graphics driver was updated or restarted: a new device, and everything made with the old
    /// one again. False = not possible yet (the driver is still coming up).
    fn renew_gfx(&mut self) -> bool {
        let Ok(dev) = Device::new() else { return false };
        let all = [&mut self.bar, &mut self.peek, &mut self.menu, &mut self.launch, &mut self.start, &mut self.banner, self.switcher.surface()].into_iter()
            .chain(self.settings.as_mut()).chain(self.panel.as_mut()).chain(self.others.iter_mut().map(|b| &mut b.surf));
        for s in all { if s.renew(&dev).is_err() { return false; } }
        self.dev = dev;
        self.icons.renew();
        self.art_tex.clear();
        crate::modules::log("display: the graphics driver was restarted; the taskbar is drawn with the new one");
        true
    }

    fn draw_bar(&mut self) {
        let t0 = Instant::now();
        crate::hang::mark("draw:icons");
        let scale = self.bar.scale;
        let cell = (self.geo.pill.height() - 8.0).max(28.0);
        let px = ((cell * 0.6).round() * scale).round() as u32;
        let icons: Vec<Option<egui::TextureId>> = self.tasks.groups.iter()
            .map(|g| self.icons.get(&g.key, g.aumid.as_deref(), g.exe.as_deref(), g.windows.first().map_or(0, |w| w.hwnd), px)).collect();
        crate::hang::mark("draw:activities");
        let acts = self.activities();
        self.follow_pick(&acts);
        let shown = acts.get(self.now_sel.min(acts.len().saturating_sub(1))).cloned();
        self.want_load(shown.as_ref().is_some_and(|a| a.load.is_some()));
        let ipx = ((cell - 12.0) * scale).round() as u32;
        let cover = shown.as_ref().and_then(|a| a.media.as_ref()).filter(|m| m.music.is_some()).and_then(|m| m.art.clone()).and_then(|a| Some((self.art_tex(&a)?.0, a.thumb.0 as f32 / a.thumb.1.max(1) as f32)));
        let on_battery = self.power.percent.is_some() && !self.power.on_ac;
        let now_look = ui::nowbar::PillLook {
            cover,
            icon: shown.as_ref().and_then(|a| self.activity_icon(a, ipx.max(24))),
            fill: shown.as_ref().and_then(|a| a.media.as_ref()?.art.as_ref()).map(|x| egui::Color32::from_rgb(x.color[0], x.color[1], x.color[2])),
            reduced: !crate::surface::motion::full() || self.fullscreen,
            waves: shown.as_ref().and_then(|a| Some(a.media.as_ref()?.art.as_ref()?.waves)),
            fps: if on_battery { 20.0 } else { 30.0 },
        };
        // read Control Center state ONCE: two `.lock()`s of the same std Mutex inside one statement
        // keep the first guard alive until the `;` and the second one deadlocks the UI thread
        crate::hang::mark("draw:control-state");
        let (bt_on, airplane) = { let c = self.control.shared.lock().unwrap(); (c.bluetooth == Some(true), c.wifi == Some(false) && c.bluetooth != Some(true)) };
        crate::hang::mark("draw:share-state");
        // the phone's battery in the status area only when switched on (More settings); the
        // Control Center's Cosmos Link card always shows it
        let phone = crate::sharehost::state().filter(|s| s.phone_connected && self.cfg.show_phone_battery).map(|s| (s.phone_battery, s.phone_charging));
        let hotspot = self.link.state.lock().unwrap().hotspot;
        let peek_key = match &self.peek_kind { Some(PeekKind::Preview { key, .. }) => Some(key.as_str()), _ => None };
        let view = bar::View {
            groups: &self.tasks.groups, icons: &icons, active: self.tasks.active, clock: &self.clock, power: self.power,
            net: &self.net, vol: self.vol, cfg: &self.cfg, pill: self.geo.pill, radius: self.geo.radius,
            translucent: self.geo.material, floating: self.geo.floating, wheel: self.bar.wheel, peek: peek_key,
            select: self.select_available() && self.cfg.show_select_button, keyboard: self.touch && self.cfg.show_keyboard_button,
            now: acts.get(self.now_sel.min(acts.len().saturating_sub(1))), now_count: acts.len(),
            now_look, now_hidden: self.now_open, now_left: self.cfg.now_bar_pos == crate::config::NowBarPos::Left,
            pulse: !self.fullscreen && self.slide > 0.5,
            bt_on,
            // (only while the Now Bar doesn't show the recorder itself)
            recording: self.rec.as_ref().filter(|s| crate::recordhost::recording(s) && !acts.iter().any(|a| a.rec.is_some() && !a.call())).map(|s| s.elapsed_secs),
            phone, airplane, hotspot,
            search_box: self.cfg.search_box,
            search_text: (self.launcher_open && self.search_pill).then_some((self.query.as_str(), self.search_cursor.0, self.search_cursor.1)),
        };
        let mut actions = Vec::new();
        let st = &mut self.bar_state;
        crate::hang::mark("draw:bar-frame");
        self.bar.frame(&self.dev, &self.icons.textures, |ui| bar::draw(ui, &view, st, &mut actions));
        self.tell_visible();
        // A tap on the status icons or the clock must always open its panel, also when egui saw
        // no click (the laptop: injected clicks on Wi-Fi/sound/battery showed only the tooltip).
        if let Some(t) = self.bar.last_tap.take() {
            let st = &self.bar_state;
            let has = |a: &Vec<Action>, f: fn(&Action) -> bool| a.iter().any(f);
            if st.status_rect.is_some_and(|r| r.contains(t)) && !has(&actions, |a| matches!(a, Action::QuickSettings)) {
                crate::modules::log("bar: status tap without an egui click → Control Center");
                actions.push(Action::QuickSettings);
            } else if st.clock_rect.is_some_and(|r| r.contains(t)) && !has(&actions, |a| matches!(a, Action::Clock)) {
                crate::modules::log("bar: clock tap without an egui click → notification center");
                actions.push(Action::Clock);
            }
        }
        if let Some(p) = &mut self.perf { p.frame(t0.elapsed().as_secs_f32() * 1000.0); }
        crate::hang::mark("draw:after-frame");
        if !self.started_ok { self.started_ok = true; galaxy_update::mark_started_ok(crate::updates::APP_ID); }

        // hover → tooltip / preview after a short delay (150 ms for previews, like Windows)
        let new = self.bar_state.hover.clone();
        if new.as_ref().map(|h| &h.0) != self.hover.as_ref().map(|h| &h.0) {
            self.hover = new.clone();
            match new {
                Some((hit, r)) => {
                    kill_timer(self.bar.hwnd, T_HIDE_PEEK);
                    if self.peek_kind.is_some() { self.show_peek_for(hit, r); }
                    else {
                        let previews = matches!(&hit, Hit::Group(k) if self.tasks.group(k).is_some_and(|g| !g.windows.is_empty()));
                        set_timer(self.bar.hwnd, T_HOVER, if previews { 150 } else { 450 });
                    }
                }
                None => { kill_timer(self.bar.hwnd, T_HOVER); set_timer(self.bar.hwnd, T_HIDE_PEEK, 300); }
            }
        }
        if !actions.is_empty() { crate::hang::mark("bar:actions"); self.run_bar_actions(actions); }
    }

    fn draw_peek(&mut self) {
        let mut acts = Vec::new();
        let kind = &self.peek_kind;
        let icon = match kind { Some(PeekKind::Preview { key, .. }) => self.icons.peek(key), _ => None };
        let active = self.tasks.active;
        let alpha = self.peek_alpha;
        self.peek.frame(&self.dev, &self.icons.textures, |ui| match kind {
            Some(PeekKind::Tooltip(t)) => { ui.multiply_opacity(alpha.max(0.02)); peek::draw_tooltip(ui, t) }
            Some(PeekKind::Preview { layout, .. }) => { ui.multiply_opacity(alpha.max(0.02)); peek::draw_previews(ui, layout, icon, active, &mut acts) }
            None => {}
        });
        for a in acts {
            match a {
                PeekAction::Activate(h) => { self.hide_peek(); self.activate_window(HWND(h as _)); }
                PeekAction::Close(h) => shell::close(HWND(h as _)),
            }
        }
    }

    fn draw_tray(&mut self) {
        // an app added or removed its icon while the flyout is open: fit the window to it
        let host = crate::trayhost::icons();
        let visible = host.shown();
        let n = visible.len();
        if n != self.tray_place.1 {
            self.tray_place.1 = n;
            self.place_popup(self.menu.hwnd, ui::tray::size(n), self.tray_place.0, false);
        }
        let mut items = Vec::new();
        let px = (24.0 * self.menu.scale) as u32;
        for &i in &visible {
            let t = &host.icons[i];
            let tex = if t.hicon != 0 { self.icons.from_hicon(&self.dev, &format!("tray:{}:{}:{}", t.hwnd, t.uid, t.rev), t.hicon) } else { None };
            // (no picture of its own: the program's)
            let tex = tex.or_else(|| if t.exe.is_empty() { None } else { self.icons.get(&format!("exe:{}", t.exe), None, Some(&t.exe), 0, px) });
            items.push((tex, t.tip.clone()));
        }
        drop(host);
        let mut hit = None;
        let mut escape = false;
        self.menu.frame(&self.dev, &self.icons.textures, |ui| {
            hit = ui::tray::draw(ui, &items);
            escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if escape { self.hide_menu(); }
        if let Some((n, click)) = hit {
            let mut pt = windows::Win32::Foundation::POINT::default();
            unsafe { let _ = GetCursorPos(&mut pt); }
            // the flyout stays until the app's window or menu takes the front (a double click needs
            // its second click)
            let host = crate::trayhost::icons();
            let mut only_open = None;
            if let Some(t) = visible.get(n).and_then(|&i| host.icons.get(i)) {
                if t.cb_msg == 0 && t.found { only_open = Some((t.hwnd, t.exe.clone())); } else { crate::tray::Tray::click(t, click, pt); }
            }
            drop(host);
            if let Some((h, exe)) = only_open { self.hide_menu(); crate::trayfind::open(h, &exe); }
        }
    }

    fn draw_menu(&mut self) {
        if self.now_open { return self.draw_now_card(); }
        if self.tray_open { return self.draw_tray(); }
        let mut cmd = None;
        let mut escape = false;
        let m = &self.menu_open;
        self.menu.frame(&self.dev, &self.icons.textures, |ui| {
            if let Some(m) = m { menu::draw(ui, m, &mut cmd); }
            escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if escape { self.hide_menu(); }
        if let Some(c) = cmd { self.run_menu_cmd(c); }
    }

    fn draw_settings(&mut self) {
        let select_available = self.select_available();
        let (hotkey, listener) = (self.panel_shortcut(), self.winn.allowed());
        let Some(s) = &mut self.settings else { return };
        let mut cmds = Vec::new();
        let c = ui::settings::Ctx {
            autostart: safety::autostart_enabled(), translucent: self.look.backdrop != Backdrop::Solid,
            select_installed: select_available, key_log: crate::keys::logging(), picking: crate::keys::picking(),
            shell_enabled: crate::shellmode::enabled(), shell_active: crate::shellmode::active(),
            trays_hidden: safety::trays_hidden(),
            host_select: self.cfg.host_select, host_share: self.cfg.host_share, host_record: self.cfg.host_record, safe_mode: self.cfg.safe_mode, frosted: self.cfg.frosted,
            alt_space_conflict: self.alt_space_conflict,
            spotify: { let sp = self.spotify.shared.lock().unwrap(); (sp.connected, sp.status.clone()) },
            about: if crate::sharehost::hosted() { crate::sharehost::ABOUT } else { "" },
            hotkey, listener,
        };
        let (cfg, look) = (&mut self.cfg, &mut self.look);
        s.frame(&self.dev, &self.icons.textures, |ui| ui::settings::draw(ui, cfg, look, &c, &mut cmds));
        if !cmds.is_empty() { self.run_settings_cmds(cmds); }
    }

    /// Quit: give Windows its taskbar and the reserved strip back.
    pub fn shutdown(&mut self) {
        crate::flight::unhush(true);
        // pins and order as they are now (e.g. a drag that never reported its end)
        self.save_cfg();
        if crate::shellmode::active() { crate::shellmode::set_work_area(appbar::primary_monitor()); }
        crate::keys::configure(self.bar.hwnd, false, false, false, false, false, false, false);
        self.unregister_thumbs();
        crate::trayhost::set(false, self.bar.hwnd);
        self.appbar.remove();
        self.others.clear();
        safety::restore_stock_taskbar(false);
        self.close_settings();
    }
}

/// The files of a WM_DROPFILES message (and the message's memory is freed).
fn dropped(w: WPARAM) -> Vec<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
    let hd = HDROP(w.0 as _);
    let mut files = Vec::new();
    unsafe {
        let n = DragQueryFileW(hd, u32::MAX, None);
        for i in 0..n {
            let mut buf = [0u16; 1024];
            let len = DragQueryFileW(hd, i, Some(&mut buf)) as usize;
            files.push(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])));
        }
        DragFinish(hd);
    }
    files
}

/// End the taskbar, with the reason in the log (in Cosmos Shell this also ends the shell).
fn quit(why: &str) {
    crate::modules::log(&format!("taskbar: ends: {why}"));
    unsafe { PostQuitMessage(0) }
}

/// A card's height on its way (from, to, since when), and whether it has arrived.
fn glide_h(g: (f32, f32, Instant)) -> (f32, bool) {
    let t = if crate::surface::motion::full() { (g.2.elapsed().as_secs_f32() / crate::surface::motion::OPEN_S).min(1.0) } else { 1.0 };
    (egui::lerp(g.0..=g.1, crate::surface::motion::decelerate(t)), t >= 1.0)
}

/// An item of the Now Bar, whatever it plays or says at the moment.
fn now_key(a: &crate::nowbar::Activity) -> String { a.media.as_ref().map_or_else(|| a.id.clone(), |m| format!("{:?}{}", a.source, m.key)) }
