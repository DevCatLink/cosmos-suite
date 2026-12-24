//! The desktop's state and event handling (one thread). Everything is event-driven: Windows
//! messages, worker results (`jobs`), WinEvent hooks (`cover`), shell change notifications and
//! folder watches. `tick` returns when the next timed thing is due (clock minute, weather
//! refresh, system-monitor sample while visible…); with nothing due the thread sleeps.

use std::time::{Duration, Instant};

use egui::{Rect, pos2, vec2};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, w};

use crate::cells::CellGrid;
use crate::config::{Config, Kind, SuiteLook, WallMode, WidgetCfg};
use crate::desk::{self, Monitor, Out};
use crate::gfx::Device;
use crate::grid::{self, Grid, shell};
use crate::jobs::{self, Update, Worker};
use crate::perf::Perf;
use crate::settings_ui::{self, Page};
use crate::surface::Surface;
use crate::textures::Textures;
use crate::widgets::{self, Action, Data, media::Media};
use crate::{KIND_HUB, KIND_SCREEN, KIND_SETTINGS, KIND_WALL, WM_CMD, cover, layer, power, safety, theme, util, wallpaper};

const WM_SHELLCHANGE: u32 = WM_APP + 4;
const WM_REBUILD: u32 = WM_APP + 5;

struct Screen { mon: Monitor, surface: Surface, covered: bool, region: Option<Vec<RECT>> }

struct Wall { hwnd: HWND, surface: Option<Surface>, video: Option<wallpaper::Video>, origin: (i32, i32), extra: Vec<ExtraVideo> }

/// The video wallpaper on a monitor other than the primary one (two 1440p screens on the
/// desktop PC): its own window on the wallpaper layer with its own player, so each screen gets the
/// whole video ("cover") instead of one video cut across both.
struct ExtraVideo { hwnd: HWND, video: wallpaper::Video, mon: String }

/// Modal Windows UI run by the loop with the app not borrowed.
pub type ModalJob = Box<dyn FnOnce() -> ModalRes>;
pub enum ModalRes {
    /// Windows' own menu closed; true: "Rename" was picked.
    Menu(bool),
    Folder(u32, Option<String>),
    Video(Option<String>),
    /// A drag ended (Windows swallowed the mouse-up).
    Dragged,
    Done,
}

/// What a Cosmos menu is about.
enum MenuCtx { Widget(u32), Items(Vec<shell::Item>), Background }

/// An open Cosmos menu (its own topmost popup window).
struct Popup { surface: Surface, menu: crate::menu::Menu, ctx: MenuCtx, pt: POINT, backdrop: Option<crate::glass::Backdrop> }

// Cosmos menu ids
const M_EDIT: u32 = 1;
const M_OPTIONS: u32 = 2;
const M_REMOVE: u32 = 3;
const M_NEXT_PHOTO: u32 = 4;
const M_REFRESH_WEATHER: u32 = 5;
const M_ADD_WIDGETS: u32 = 11;
const M_AUTO: u32 = 12;
const M_REFRESH: u32 = 13;
const M_SETTINGS: u32 = 14;
const M_WALLPAPER: u32 = 15;
const M_PASTE: u32 = 16;
const M_DISPLAY: u32 = 17;
const M_MORE: u32 = 18;
const M_LARGE: u32 = 20;
const M_MEDIUM: u32 = 21;
const M_SMALL: u32 = 22;
const M_SORT: u32 = 30;
const M_NEW_FOLDER: u32 = 40;
const M_NEW_TEXT: u32 = 41;
const M_OPEN: u32 = 50;
const M_SHARE: u32 = 51;
const M_COPY: u32 = 52;
const M_CUT: u32 = 53;
const M_RENAME: u32 = 54;
const M_DELETE: u32 = 55;
const M_PROPERTIES: u32 = 56;
const M_OPEN_AS: u32 = 58;
const M_HANDLER: u32 = 1000;

/// Explorer's desktop has to be gone this long before our icons take over (a restarting Explorer is
/// back sooner). When Cosmos Shell's desktop is there, they take over at once.
const NO_EXPLORER_AFTER: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Watch { Suite, Mail, Recent, Desktop, Downloads }

pub struct App {
    dev: Device,
    tex: Textures,
    hub: HWND,
    parent: Option<HWND>,
    /// AddClipboardFormatListener is on (a Clipboard widget exists).
    clip_listening: bool,
    screens: Vec<Screen>,
    monitors: Vec<Monitor>,
    settings: Option<Surface>,
    st: settings_ui::State,
    wall: Option<Wall>,
    cfg: Config,
    look: SuiteLook,
    data: Data,
    grid: Grid,
    edit: desk::Edit,
    net: Worker,
    local: Worker,
    icons: Worker,
    /// Recent files and photo frames: their files may be on a network drive that takes its time.
    files: Worker,
    /// Cosmos Index requests (they can wait seconds for its server to start).
    search: Worker,
    media: Media,
    _hooks: cover::Hooks,
    perf: Option<Perf>,
    perf_at: Option<Instant>,
    taskbar_created: u32,
    /// "GalaxyStudio.SettingsChanged" (SUITE.md "Settings change contract"): Cosmos Settings edited
    /// desktop.json (wParam 2) or suite.json (3); 0 = everything.
    settings_changed: u32,
    shell_watch: u32,
    /// Explorer's desktop isn't there (Cosmos Shell runs instead): our icons show whatever
    /// "Replace desktop icons" says. The saved setting is never changed because of this.
    no_explorer: bool,
    /// Explorer's desktop went missing at this time (or isn't up yet); not decided yet.
    no_defview_since: Option<Instant>,
    shell_at: Option<Instant>,
    watches: Vec<(HANDLE, Watch)>,
    next_weather: Option<Instant>,
    next_sys: Option<Instant>,
    recent_dirty: bool,
    recent_at: Option<Instant>,
    /// Downloads widget: its folder changed / when it was last read (at most once a minute).
    downloads_dirty: bool,
    downloads_at: Option<Instant>,
    /// Internet widget: next ping round (every 5 s while seen), on its own thread.
    next_ping: Option<Instant>,
    ping: Worker,
    save_at: Option<Instant>,
    cover_at: Option<Instant>,
    grid_at: Option<Instant>,
    rebuild_at: Option<Instant>,
    /// Look for watched folders again (one was deleted).
    rewatch_at: Option<Instant>,
    /// The graphics device is gone: make a new one.
    gpu_at: Option<Instant>,
    modal: Option<ModalJob>,
    autostart: bool,
    quitting: bool,
    /// Pixel size the grid icons were loaded at (reload when size or DPI changes).
    grid_px: u32,
    /// `--no-cover-check`: never treat the desktop as covered (testing).
    no_cover_check: bool,
    /// When to hand idle memory back to Windows (after drawing stops).
    idle_trim_at: Option<Instant>,
    popup: Option<Popup>,
    /// The popup lost focus: close it on the next tick.
    popup_close: bool,
    /// "Open with" apps of the item menu that is open.
    popup_handlers: Vec<(String, windows::Win32::UI::Shell::IAssocHandler)>,
}

fn rect_w(r: &RECT) -> i32 { r.right - r.left }
fn rect_h(r: &RECT) -> i32 { r.bottom - r.top }

fn monitors() -> Vec<Monitor> {
    let mut out: Vec<Monitor> = Vec::new();
    unsafe extern "system" fn each(hm: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let out = unsafe { &mut *(l.0 as *mut Vec<Monitor>) };
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hm, &mut mi as *mut _ as *mut MONITORINFO) }.as_bool() {
            let r = mi.monitorInfo.rcMonitor;
            let name = util::from_wide(&mi.szDevice);
            out.push(Monitor { key: format!("{name} {}x{}", rect_w(&r), rect_h(&r)), rect: r, work: mi.monitorInfo.rcWork, primary: mi.monitorInfo.dwFlags & 1 != 0 });
        }
        BOOL(1)
    }
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut _ as isize)); }
    out.sort_by_key(|m| !m.primary);
    out
}

fn virtual_screen() -> RECT {
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }
    }
}

fn watch_dir(p: &std::path::Path) -> Option<HANDLE> { watch_for(p, FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME) }

fn watch_for(p: &std::path::Path, what: FILE_NOTIFY_CHANGE) -> Option<HANDLE> {
    if !p.is_dir() { return None; }
    unsafe { FindFirstChangeNotificationW(&HSTRING::from(p.as_os_str()), false, what) }.ok().filter(|h| !h.is_invalid())
}

impl App {
    pub fn new(hub: HWND, parent: Option<HWND>, started: Instant) -> Result<Self, String> {
        let dev = Device::new().map_err(|e| format!("Direct3D: {e}"))?;
        let look = SuiteLook::load().unwrap_or_default();
        theme::set_palette(look.palette_index());
        let mut cfg = Config::load();
        if !cfg.seeded { seed(&mut cfg); }
        let perf = if Perf::enabled() { Perf::new(started) } else { None };
        power::register_notifications(hub);
        let mut data = Data { power: power::read(), mail_installed: util::sibling_exe("GalaxyMail").is_some(), ..Default::default() };
        data.weather.data = widgets::weather::load_cache();
        data.metered = data.weather.data.as_ref().is_some_and(|d| d.metered);
        data.toggles.dark = widgets::toggles::is_dark();
        data.apps = widgets::apps::installed();
        data.index_installed = widgets::search::installed();
        data.phone.present = crate::link::PRESENT.load(std::sync::atomic::Ordering::Relaxed);
        if data.mail_installed { data.mail_unread = widgets::apps::read_unread(); }
        // a previous run that died with our icons hidden: give Explorer's icons back
        if !cfg.icon_grid && safety::icons_hidden_by_us() && layer::defview().is_some() { safety::restore_explorer_icons(false); }
        let mut app = App {
            dev, tex: Textures::default(), hub, parent, clip_listening: false, screens: Vec::new(), monitors: Vec::new(), settings: None, st: Default::default(),
            wall: None, cfg, look, data, grid: Grid::default(), edit: Default::default(),
            net: Worker::new("net", false), local: Worker::new("local", false), icons: Worker::new("icons", true), search: Worker::new("search", false), files: Worker::new("files", false), media: Media::start(),
            _hooks: cover::Hooks::install(hub), perf, perf_at: None,
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
            settings_changed: unsafe { RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged")) },
            shell_watch: 0, no_explorer: false, no_defview_since: None, shell_at: None, watches: Vec::new(), next_weather: Some(Instant::now()), next_sys: None, recent_dirty: true, recent_at: None,
            downloads_dirty: true, downloads_at: None, next_ping: None, ping: Worker::new("ping", false),
            save_at: None, cover_at: Some(Instant::now()), grid_at: None, rebuild_at: None, rewatch_at: None, gpu_at: None, modal: None, autostart: safety::autostart_enabled(),
            quitting: false, grid_px: 0,
            no_cover_check: std::env::args().any(|a| a == "--no-cover-check"), idle_trim_at: None,
            popup: None, popup_close: false, popup_handlers: Vec::new(),
        };
        if app.perf.is_some() { app.perf_at = Some(Instant::now() + Duration::from_secs(1)); }
        // weather from the cache is fresh enough? then wait for the normal interval
        if let Some(d) = &app.data.weather.data {
            let age = (util::now_unix() - d.fetched).max(0) as u64;
            let iv = widgets::weather::interval_s(d.metered);
            if age < iv { app.next_weather = Some(Instant::now() + Duration::from_secs(iv - age)); }
        }
        app.check_shell();
        app.build_screens();
        for s in &app.screens {
            util::log(&format!("start: {} rect {:?} work {:?} scale {:.2} widgets {}", s.mon.key, s.mon.rect, s.mon.work, s.surface.scale, app.cfg.widgets.len()));
        }
        if app.icons_on() { app.start_grid(); }
        app.apply_wallpaper();
        app.local.run(widgets::toggles::init_radios);
        app.local.run(|| jobs::send(Update::Brightness(widgets::toggles::read_brightness())));
        app.load_app_icons();
        crate::link::start();
        app.rewatch();
        Ok(app)
    }

    fn load_app_icons(&self) {
        for a in &self.data.apps {
            let (key, exe) = (widgets::apps::icon_key(a.stem), a.exe.to_string_lossy().to_string());
            self.icons.run(move || jobs::send(Update::Icon { key, img: crate::shellicon::from_path(&exe, 64, false) }));
        }
    }

    // ------------------------------------------------------------ windows & layers

    /// The graphics driver was updated or reset: a new device, new windows, and every picture again.
    fn renew_device(&mut self) {
        self.dev = match Device::new() {
            Ok(d) => d,
            Err(e) => {
                util::log(&format!("graphics device lost, no new one yet: {e}"));
                self.gpu_at = Some(Instant::now() + Duration::from_secs(3));
                return;
            }
        };
        util::log("graphics device lost: made a new one");
        self.close_popup();
        self.tex.clear();
        self.grid.tex.clear();
        self.grid.invalidate_icons();
        self.data.icons.clear();
        self.data.art = None;
        for s in self.data.photos.values_mut() { (s.tex, s.failed, s.next_at) = (None, false, None); }
        if let Some(old) = self.settings.take() {
            let h = old.hwnd;
            drop(old); // (its swap chain has to leave the window first)
            self.settings = Surface::new(&self.dev, h).ok();
            if self.settings.is_none() { unsafe { let _ = DestroyWindow(h); } }
        }
        self.load_app_icons();
        self.media.refresh();
        (self.recent_dirty, self.recent_at) = (true, None);
        for id in self.data.search.keys().copied().collect::<Vec<_>>() { self.load_search_icons(id); }
        self.rebuild();
    }

    /// (Re)create one desktop window per monitor, owned by the desktop so it stays right above it.
    fn build_screens(&mut self) {
        for s in self.screens.drain(..) { grid::dnd::revoke(s.surface.hwnd); unsafe { let _ = DestroyWindow(s.surface.hwnd); } }
        self.monitors = monitors();
        for m in self.monitors.clone() {
            let ex = WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
            let Some(h) = crate::create_window(crate::SCREEN_CLASS, w!("Cosmos Desktop"), ex, WS_POPUP, KIND_SCREEN, None) else { continue };
            layer::own_by_desktop(h);
            unsafe {
                // Stop at the work area's bottom (the taskbar's reserved strip): a window as big as
                // the monitor makes Windows report "full-screen app" whenever the desktop is in
                // front, and taskbars step behind it. Top/left stay the monitor's, so widget
                // coordinates (work_points) are unchanged.
                let bottom = if m.work.bottom > m.rect.top && m.work.bottom < m.rect.bottom { m.work.bottom } else { m.rect.bottom };
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), m.rect.left, m.rect.top, rect_w(&m.rect), bottom - m.rect.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            match Surface::new(&self.dev, h) {
                Ok(s) => self.screens.push(Screen { mon: m, surface: s, covered: false, region: None }),
                Err(_) => unsafe { let _ = DestroyWindow(h); },
            }
        }
        if self.icons_on() && let Some(s) = self.screens.first() { grid::dnd::register(s.surface.hwnd); }
        self.cover_at = Some(Instant::now() + Duration::from_millis(50));
    }

    /// Explorer restarted, or the display setup changed.
    fn rebuild(&mut self) {
        let had_icons = self.icons_on();
        self.check_shell();
        if had_icons && !self.icons_on() { self.stop_grid(); }
        self.build_screens();
        if self.icons_on() { self.start_grid(); }
        else if safety::icons_hidden_by_us() && layer::defview().is_some() { safety::restore_explorer_icons(false); }
        self.rewatch();
        self.apply_wallpaper();
    }

    /// Our icon grid is shown: chosen by the user, or nobody else would show the desktop's icons.
    fn icons_on(&self) -> bool { self.cfg.icon_grid || self.no_explorer }

    /// Does Explorer show the desktop, or does Cosmos Shell run without it? True when that changed
    /// (the windows have to be rebuilt). While it isn't clear yet, `shell_at` looks again.
    fn check_shell(&mut self) -> bool {
        self.shell_at = None;
        let now = Instant::now();
        let gone = if layer::defview_host().is_some() {
            // back after a gap (or up after us): settle a moment, then attach to it
            if self.no_defview_since.take().is_some() && !self.no_explorer { self.rebuild_at.get_or_insert(now + Duration::from_millis(1500)); }
            false
        } else if self.no_explorer || layer::shell_backdrop().is_some() {
            true
        } else {
            let since = *self.no_defview_since.get_or_insert(now);
            if now < since + NO_EXPLORER_AFTER { self.shell_at = Some(since + NO_EXPLORER_AFTER); }
            now >= since + NO_EXPLORER_AFTER
        };
        if gone { self.no_defview_since = None; }
        if gone == self.no_explorer { return false; }
        self.no_explorer = gone;
        self.st.no_explorer = gone;
        layer::NO_EXPLORER.store(gone, std::sync::atomic::Ordering::Relaxed);
        util::log(if gone { "desktop: Explorer isn't running, showing the icons ourselves" } else { "desktop: Explorer is back" });
        true
    }

    /// "Replace desktop icons" was switched.
    fn enable_grid(&mut self, on: bool) {
        let had_icons = self.icons_on();
        self.cfg.icon_grid = on;
        match (had_icons, self.icons_on()) {
            (false, true) => self.start_grid(),
            (true, false) => self.stop_grid(),
            _ => {}
        }
        if !on { safety::restore_explorer_icons(false); }
        self.repaint_all();
    }

    fn start_grid(&mut self) {
        if self.cfg.icon_grid { safety::hide_explorer_icons(); }
        if let Some(s) = self.screens.first() { grid::dnd::register(s.surface.hwnd); }
        shell::unwatch(self.shell_watch);
        self.shell_watch = shell::watch(self.hub, WM_SHELLCHANGE);
        self.reload_grid();
    }

    fn stop_grid(&mut self) {
        shell::unwatch(self.shell_watch);
        self.shell_watch = 0;
        if let Some(s) = self.screens.first() { grid::dnd::revoke(s.surface.hwnd); }
        for (_, t) in self.grid.tex.drain() { self.tex.free(Some(t)); }
        self.grid = Grid::default();
        self.repaint_all();
    }

    fn reload_grid(&mut self) {
        let t0 = Instant::now();
        let hwnd = self.screens.first().map(|s| s.surface.hwnd).unwrap_or(self.hub);
        for t in self.grid.set_items(shell::enumerate(hwnd), self.cfg.sort) { self.tex.free(Some(t)); }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.grid.loaded_ms = ms;
        if let Some(p) = &mut self.perf { p.op("icon_grid_list", ms); }
        let scale = self.screens.first().map(|s| s.surface.scale).unwrap_or(1.0);
        let px = (self.cfg.icon_size as f32 * scale).round() as u32;
        if px != self.grid_px { self.grid.invalidate_icons(); self.grid_px = px; }
        for it in self.grid.wanted_icons() {
            let key = format!("grid:{}", it.key);
            self.icons.run(move || jobs::send(Update::Icon { key, img: crate::shellicon::from_pidl(&it.pidl, px, true) }));
        }
        self.repaint_all();
    }

    fn apply_wallpaper(&mut self) {
        for s in &self.screens { layer::leave_wall(s.surface.hwnd); }
        if let Some(w) = self.wall.take() { Self::destroy_wall(w); }
        self.st.wall_status.clear();
        let mode = self.cfg.wallpaper.mode;
        if mode == WallMode::Windows { return; }
        if mode == WallMode::Video && !std::path::Path::new(&self.cfg.wallpaper.video).is_file() {
            self.st.wall_status = "Choose a video file.".into();
            return;
        }
        // without Explorer there is no WorkerW: a window of our own at the bottom
        let worker = if self.no_explorer { None } else { layer::wallpaper_worker() };
        if worker.is_none() && !self.no_explorer {
            self.st.wall_status = "Couldn't find the desktop's wallpaper layer (WorkerW). Your Windows wallpaper stays.".into();
            return;
        }
        let ex = WS_EX_NOREDIRECTIONBITMAP | if worker.is_none() { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE } else { WINDOW_EX_STYLE(0) };
        let place = |h: HWND, r: RECT| match worker { Some(w) => layer::attach_to_worker(h, w, r), None => layer::place_at_bottom(h, r) };
        let Some(h) = crate::create_window(crate::WALL_CLASS, w!(""), ex, WS_POPUP, KIND_WALL, None) else { return };
        // video covers the primary monitor, gradients every monitor
        let area = if mode == WallMode::Video { self.monitors.first().map(|m| m.rect).unwrap_or_else(virtual_screen) } else { virtual_screen() };
        if !place(h, area) {
            unsafe { let _ = DestroyWindow(h); }
            self.st.wall_status = "Windows refused to host the wallpaper window.".into();
            return;
        }
        safety::WALL.store(h.0 as isize, std::sync::atomic::Ordering::SeqCst);
        let layout = match worker { None => "without Explorer", Some(w) if layer::is_child_layout(w) => "Windows 11 24H2+ layout", _ => "classic layout" };
        let mut wall = Wall { hwnd: h, surface: None, video: None, origin: (area.left, area.top), extra: Vec::new() };
        match mode {
            WallMode::Gradient => wall.surface = Surface::new(&self.dev, h).ok(),
            WallMode::Video => match wallpaper::Video::new(h, self.hub, &self.cfg.wallpaper.video) {
                Ok(v) => {
                    wall.video = Some(v);
                    // every other monitor gets the same video in a window of its own
                    for m in self.monitors.iter().skip(1) {
                        let Some(eh) = crate::create_window(crate::WALL_CLASS, w!(""), ex, WS_POPUP, KIND_WALL, None) else { continue };
                        let video = if place(eh, m.rect) { wallpaper::Video::new(eh, self.hub, &self.cfg.wallpaper.video).ok() } else { None };
                        match video {
                            Some(video) => {
                                safety::add_extra_wall(eh.0 as isize);
                                wall.extra.push(ExtraVideo { hwnd: eh, video, mon: m.key.clone() });
                            }
                            None => unsafe { let _ = DestroyWindow(eh); },
                        }
                    }
                }
                Err(e) => self.st.wall_status = format!("Can't play this video: {e}"),
            },
            WallMode::Windows => {}
        }
        if self.st.wall_status.is_empty() { self.st.wall_status = format!("Wallpaper layer attached ({layout})."); }
        util::log(&format!("wallpaper: {}", self.st.wall_status));
        if self.no_explorer {
            for s in &self.screens {
                layer::own_by_wall(s.surface.hwnd, wall.extra.iter().find(|x| x.mon == s.mon.key).map_or(wall.hwnd, |x| x.hwnd));
            }
        }
        self.wall = Some(wall);
        self.update_video_pause();
        // (its first picture may come with a change of the window order)
        if self.no_explorer { self.cover_at = Some(Instant::now() + Duration::from_millis(500)); }
    }

    fn update_video_pause(&mut self) {
        let covered = self.screens.first().is_some_and(|s| s.covered);
        let battery = self.cfg.wallpaper.pause_on_battery && !self.data.power.on_ac;
        let Some(w) = self.wall.as_mut() else { return };
        if let Some(v) = w.video.as_mut() { v.set_paused(covered || battery); }
        // each extra screen pauses on its own when a full-screen window covers it
        for x in &mut w.extra {
            let covered = self.screens.iter().any(|s| s.mon.key == x.mon && s.covered);
            x.video.set_paused(covered || battery);
        }
    }

    fn destroy_wall(w: Wall) {
        drop(w.video);
        safety::WALL.store(0, std::sync::atomic::Ordering::SeqCst);
        unsafe { let _ = DestroyWindow(w.hwnd); }
        for x in w.extra {
            drop(x.video);
            unsafe { let _ = DestroyWindow(x.hwnd); }
        }
        safety::clear_extra_walls();
    }

    fn open_settings(&mut self, page: Option<Page>, focus: Option<u32>) {
        if let Some(p) = page { self.st.page = p; }
        if focus.is_some() { self.st.focus = focus; }
        if let Some(s) = &self.settings {
            unsafe { if IsIconic(s.hwnd).as_bool() { let _ = ShowWindow(s.hwnd, SW_RESTORE); } let _ = SetForegroundWindow(s.hwnd); }
            return;
        }
        let Some(h) = crate::create_window(crate::SETTINGS_CLASS, w!("Cosmos Desktop settings"), WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, KIND_SETTINGS, self.parent) else { return };
        let m = self.monitors.first().map(|m| m.work).unwrap_or_default();
        let scale = unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0;
        let (w, hh) = ((960.0 * scale) as i32, (680.0 * scale) as i32);
        let (w, hh) = (w.min(rect_w(&m)), hh.min(rect_h(&m)));
        unsafe {
            apply_backdrop(h, self.look.backdrop);
            let _ = SetWindowPos(h, None, m.left + (rect_w(&m) - w) / 2, m.top + (rect_h(&m) - hh) / 2, w, hh, SWP_NOZORDER);
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        }
        self.settings = Surface::new(&self.dev, h).ok();
        if self.settings.is_none() { unsafe { let _ = DestroyWindow(h); } }
    }

    fn repaint_all(&mut self) {
        for s in &mut self.screens { s.surface.request(); }
        if let Some(s) = &mut self.settings { s.request(); }
    }

    // ------------------------------------------------------------ messages

    pub fn on_message(&mut self, h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let k = crate::kind(h);
        if msg == self.settings_changed && self.settings_changed != 0 {
            // broadcast to every top-level window: the hub handles it once
            if k == KIND_HUB {
                if w.0 == 0 || w.0 == 2 { self.reload_cfg(); }
                if w.0 == 0 || w.0 == 3 { self.reload_look(); }
            }
            return Some(LRESULT(0));
        }
        if msg == self.taskbar_created && self.taskbar_created != 0 {
            // Explorer restarted: our owner and the WorkerW are gone; rebuild a moment later.
            // Cosmos Shell sends this too: nothing of ours hangs on it, so only see who it was.
            let at = Some(Instant::now() + Duration::from_millis(1500));
            if self.no_explorer { self.shell_at = at; } else { self.rebuild_at = at; }
            return Some(LRESULT(0));
        }
        match msg {
            jobs::WM_DATA => {
                self.on_data();
                // during a drag Windows runs its own loop (no tick): draw the drop highlight now
                if grid::dnd::dragging() { let _ = self.render_due(); }
                return Some(LRESULT(0));
            }
            cover::WM_COVER => { cover::ack(); self.cover_at = Some(Instant::now() + Duration::from_millis(150)); return Some(LRESULT(0)); }
            wallpaper::WM_VIDEO => {
                if let Some(wl) = &self.wall && let Some(v) = &wl.video {
                    if w.0 as u32 == windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 { self.st.wall_status = "This video can't be played.".into(); } else {
                        // the event doesn't say which player: fitting all of them is cheap
                        let fit = |h: HWND, v: &wallpaper::Video| { let mut r = RECT::default(); unsafe { let _ = GetClientRect(h, &mut r); } v.fit(r); };
                        fit(wl.hwnd, v);
                        for x in &wl.extra { fit(x.hwnd, &x.video); }
                    }
                }
                return Some(LRESULT(0));
            }
            WM_SHELLCHANGE => {
                let ev = l.0 as i32;
                if ev & (windows::Win32::UI::Shell::SHCNE_UPDATEITEM.0 | windows::Win32::UI::Shell::SHCNE_UPDATEIMAGE.0) as i32 != 0 { self.grid.invalidate_icons(); }
                self.grid_at = Some(Instant::now() + Duration::from_millis(250));
                return Some(LRESULT(0));
            }
            WM_CLIPBOARDUPDATE if k == KIND_HUB => {
                if self.clip_listening && let Some(t) = widgets::clipboard::read_text(self.hub) { self.data.clips.push(&t); self.repaint_all(); }
                return Some(LRESULT(0));
            }
            WM_REBUILD => { self.rebuild_at = Some(Instant::now() + Duration::from_millis(300)); return Some(LRESULT(0)); }
            WM_CMD => { self.command(w.0); return Some(LRESULT(0)); }
            WM_DISPLAYCHANGE => { self.rebuild_at = Some(Instant::now() + Duration::from_millis(500)); return None; }
            WM_SETTINGCHANGE if k == KIND_HUB => {
                if w.0 == SPI_SETWORKAREA.0 as usize { self.rebuild_at = Some(Instant::now() + Duration::from_millis(300)); }
                let dark = widgets::toggles::is_dark();
                if std::mem::replace(&mut self.data.toggles.dark, dark) != dark { self.repaint_all(); }
                return None;
            }
            // the clock was set, or the time zone changed
            WM_TIMECHANGE if k == KIND_HUB => { self.repaint_all(); return None; }
            // Windows signs out or shuts down: a note typed in the last second isn't saved yet
            WM_ENDSESSION if k == KIND_HUB && w.0 != 0 => { if self.save_at.take().is_some() { self.cfg.save(); } return None; }
            WM_POWERBROADCAST if k == KIND_HUB => {
                let was_saver = self.data.power.saver;
                self.data.power = power::read();
                if was_saver && !self.data.power.saver && self.next_weather.is_none() { self.next_weather = Some(Instant::now()); }
                self.update_video_pause();
                self.repaint_all();
                return Some(LRESULT(1));
            }
            // keep our monitor-sized rect (the suggested one would resize us); the surface reads the new DPI
            WM_DPICHANGED if k == KIND_SCREEN => {
                self.repaint_all();
                return Some(LRESULT(0));
            }
            // Alt+F4 on the desktop must not close it
            WM_CLOSE if k == KIND_SCREEN => return Some(LRESULT(0)),
            WM_DESTROY if k == KIND_SCREEN && !self.quitting => {
                // destroyed from outside (Explorer took our owner down): rebuild
                unsafe { let _ = PostMessageW(Some(self.hub), WM_REBUILD, WPARAM(0), LPARAM(0)); }
                return None;
            }
            WM_CLOSE if k == KIND_SETTINGS => {
                if let Some(s) = self.settings.take() { unsafe { let _ = DestroyWindow(s.hwnd); } }
                self.close_popup();
                self.save_at = Some(Instant::now());
                return Some(LRESULT(0));
            }
            WM_CLOSE if k == crate::KIND_MENU => { self.popup_close = true; return Some(LRESULT(0)); }
            WM_ACTIVATE if k == KIND_SETTINGS && w.0 & 0xffff != 0 => {
                // re-read the shared look when Settings comes to the front
                self.reload_look();
                return None;
            }
            WM_SIZE if k == KIND_SETTINGS => { if let Some(s) = &mut self.settings { s.request(); } return None; }
            WM_KEYDOWN if k == KIND_SCREEN && w.0 == 0x1B && self.edit.on => { self.set_edit(false); return Some(LRESULT(0)); }
            _ => {}
        }
        if k == crate::KIND_MENU {
            if msg == WM_ACTIVATE && w.0 & 0xffff == 0 { self.popup_close = true; }
            if let Some(p) = &mut self.popup && p.surface.hwnd == h && p.surface.on_message(msg, w, l) { return Some(LRESULT(0)); }
            return None;
        }
        // input → the egui surface of that window
        if k == KIND_SCREEN {
            if let Some(s) = self.screens.iter_mut().find(|s| s.surface.hwnd == h) {
                if msg == WM_LBUTTONDOWN || msg == WM_RBUTTONDOWN {
                    // the desktop takes focus on a click (keyboard for the grid, notes, rename)
                    unsafe { if GetForegroundWindow() != h { let _ = SetForegroundWindow(h); } let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(h)); }
                }
                if s.surface.on_message(msg, w, l) { return Some(LRESULT(0)); }
            }
        } else if k == KIND_SETTINGS && let Some(s) = &mut self.settings && s.on_message(msg, w, l) && msg != WM_SYSKEYDOWN && msg != WM_SYSKEYUP {
            // (Alt+F4 and Alt+Space are Windows' business)
            return Some(LRESULT(0));
        }
        None
    }

    fn command(&mut self, cmd: usize) {
        match cmd {
            crate::CMD_QUIT => self.quit(),
            crate::CMD_SETTINGS => self.open_settings(None, None),
            crate::CMD_EDIT => self.set_edit(true),
            crate::CMD_RESTORE => self.restore_windows(),
            _ => {}
        }
    }

    fn quit(&mut self) {
        self.cfg.save();
        unsafe { PostQuitMessage(0); }
    }

    /// "Restore Windows desktop": Explorer icons back, our wallpaper gone, no auto-start; quit.
    fn restore_windows(&mut self) {
        self.cfg.icon_grid = false;
        self.cfg.wallpaper.mode = WallMode::Windows;
        self.cfg.save();
        safety::restore_explorer_icons(true);
        safety::set_autostart(false);
        self.quit();
    }

    fn set_edit(&mut self, on: bool) {
        self.edit.on = on;
        if !on { self.edit.gallery = false; self.cfg.save(); }
        self.repaint_all();
    }

    /// desktop.json was changed by Cosmos Settings: take its options and apply what differs.
    /// A layout edit that isn't saved yet (a drag that just ended) is kept, and saved right after.
    fn reload_cfg(&mut self) {
        let Some(mut new) = Config::reload() else { return };
        let pending = self.save_at.is_some();
        if pending { new.widgets = self.cfg.widgets.clone(); new.icon_cells = self.cfg.icon_cells.clone(); }
        new.seeded = true;
        let old = std::mem::replace(&mut self.cfg, new);
        util::log("settings: desktop.json reloaded (changed in Cosmos Settings)");
        if old.icon_grid != self.cfg.icon_grid {
            let on = self.cfg.icon_grid;
            self.cfg.icon_grid = old.icon_grid;
            self.enable_grid(on);
        } else if self.icons_on() && (old.sort != self.cfg.sort || old.icon_size != self.cfg.icon_size || old.auto_arrange != self.cfg.auto_arrange || old.density != self.cfg.density) {
            self.reload_grid();
        }
        if old.wallpaper != self.cfg.wallpaper { self.apply_wallpaper(); }
        if old.weather != self.cfg.weather { self.next_weather = Some(Instant::now()); }
        if old.widgets != self.cfg.widgets {
            // widgets added in Cosmos Settings have no cell yet: the first free one, like "+ Widgets"
            let g = self.primary_grid().1;
            if let Some(mon) = self.screens.first().map(|s| s.mon.clone()) {
                for i in 0..self.cfg.widgets.len() {
                    if self.cfg.widgets[i].cell.is_some() { continue; }
                    let (k, w, h) = (self.cfg.widgets[i].kind, self.cfg.widgets[i].w, self.cfg.widgets[i].h);
                    let (min, _) = k.size_range();
                    if let Some((size, (c, r))) = [(w, h), min].into_iter().find_map(|sz| desk::free_cell(&self.cfg, &mon, &self.monitors, &g, sz).map(|p| (sz, p))) {
                        let wc = &mut self.cfg.widgets[i];
                        (wc.cell, wc.w, wc.h) = (Some([c, r]), size.0, size.1);
                        if wc.monitor.is_empty() { wc.monitor = mon.key.clone(); }
                    }
                }
            }
            let ids: Vec<u32> = self.cfg.widgets.iter().map(|w| w.id).collect();
            let gone: Vec<u32> = self.data.photos.keys().copied().filter(|id| !ids.contains(id)).collect();
            for id in gone { if let Some(s) = self.data.photos.remove(&id) { self.tex.free(s.tex); } }
            self.data.search.retain(|id, _| ids.contains(id));
            self.trim_search_icons();
            if self.cfg.widgets.iter().any(|w| w.kind == Kind::Recent) { self.recent_dirty = true; }
            if self.cfg.widgets.iter().any(|w| w.kind == Kind::Downloads) { (self.downloads_dirty, self.downloads_at) = (true, None); }
            self.rewatch();
            self.save_soon();
        } else if pending {
            self.save_soon();
        }
        self.repaint_all();
    }

    fn reload_look(&mut self) {
        let Some(l) = SuiteLook::load() else { return };
        if l == self.look { return; }
        let backdrop_changed = l.backdrop != self.look.backdrop;
        self.look = l;
        theme::set_palette(self.look.palette_index());
        for s in &self.screens { theme::apply_visuals(&s.surface.ctx); }
        if let Some(s) = &self.settings {
            theme::apply_visuals(&s.ctx);
            if backdrop_changed { apply_backdrop(s.hwnd, self.look.backdrop); }
        }
        self.repaint_all();
    }

    pub fn wait_handles(&self) -> Vec<HANDLE> { self.watches.iter().map(|w| w.0).collect() }

    pub fn on_handle(&mut self, i: usize) {
        let Some(&(h, kind)) = self.watches.get(i) else { return };
        if unsafe { FindNextChangeNotification(h) }.is_err() {
            // the folder was deleted: its handle would report a change forever
            unsafe { let _ = FindCloseChangeNotification(h); }
            self.watches.remove(i);
            self.rewatch_at = Some(Instant::now() + Duration::from_secs(5));
        }
        match kind {
            Watch::Suite => self.reload_look(),
            Watch::Mail => { self.data.mail_unread = widgets::apps::read_unread(); self.repaint_all(); }
            Watch::Recent => self.recent_dirty = true,
            Watch::Downloads => self.downloads_dirty = true,
            Watch::Desktop => { self.grid.invalidate_icons(); self.grid_at.get_or_insert(Instant::now() + Duration::from_millis(700)); }
        }
    }

    /// Folder watches: suite.json always; Cosmos Mail's folder and Windows' Recent folder only
    /// while a widget needs them (the Recent folder changes whenever any app opens a file). The
    /// desktop's own folders only without Explorer, whose process sends the shell's change notices.
    pub fn rewatch(&mut self) {
        self.rewatch_at = None;
        for (h, _) in self.watches.drain(..) { unsafe { let _ = FindCloseChangeNotification(h); } }
        let suite = util::suite_dir();
        let _ = std::fs::create_dir_all(&suite);
        if let Some(h) = watch_dir(&suite) { self.watches.push((h, Watch::Suite)); }
        let has = |k: Kind| self.cfg.widgets.iter().any(|w| w.kind == k);
        if has(Kind::Mail) && let Some(h) = watch_dir(&suite.join("Mail")) { self.watches.push((h, Watch::Mail)); }
        if has(Kind::Recent) && let Some(h) = widgets::recent::folder().and_then(|f| watch_dir(&f)) { self.watches.push((h, Watch::Recent)); }
        if self.no_explorer {
            for d in shell::desktop_folders() {
                if let Some(h) = watch_for(&d, FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME) { self.watches.push((h, Watch::Desktop)); }
            }
        }
        let dirs: std::collections::BTreeSet<_> = self.cfg.widgets.iter()
            .filter(|w| w.kind == Kind::Downloads)
            .filter_map(|w| widgets::downloads::folder(&w.opts.folder)).collect();
        if self.data.downloads.sync(&dirs) {
            (self.downloads_dirty, self.downloads_at) = (!dirs.is_empty(), None);
            self.trim_file_icons();
        }
        // MsgWaitForMultipleObjectsEx reserves one of 64 slots for the message queue.
        self.data.downloads.poll = false;
        for dir in dirs {
            if self.watches.len() < 63 && let Some(h) = watch_dir(&dir) {
                self.watches.push((h, Watch::Downloads));
            } else {
                self.data.downloads.poll = true;
                self.downloads_dirty = true;
            }
        }
    }

    /// Icons of files shown by the Recent or Downloads widget stay; the rest are freed.
    fn trim_file_icons(&mut self) {
        let keep: Vec<String> = self.data.recent.iter().map(|i| widgets::recent::icon_key(&i.path))
            .chain(self.data.downloads.items.values().flatten().map(|i| widgets::recent::icon_key(&i.path))).collect();
        let gone: Vec<String> = self.data.icons.keys().filter(|k| k.starts_with("file:") && !keep.contains(k)).cloned().collect();
        for k in gone { let t = self.data.icons.remove(&k); self.tex.free(t); }
    }

    fn want_file_icons(&mut self, paths: Vec<std::path::PathBuf>) {
        for path in paths {
            let key = widgets::recent::icon_key(&path);
            if self.data.icons.contains_key(&key) { continue; }
            let p = path.to_string_lossy().to_string();
            self.icons.run(move || jobs::send(Update::Icon { key, img: crate::shellicon::from_path(&p, 32, false) }));
        }
    }

    // ------------------------------------------------------------ worker results

    fn on_data(&mut self) {
        // take the queue first: it re-arms the wake-up message, so a wake that comes after this
        // point posts a new one
        let updates = jobs::take();
        // Cosmos Update progress: redraw the Settings window (its Updates card)
        if settings_ui::UPD_WAKE.swap(false, std::sync::atomic::Ordering::AcqRel) && let Some(s) = &mut self.settings { s.request(); }
        let mut repaint = false;
        for u in updates {
            repaint = true;
            if let Some(p) = &mut self.perf { p.update(); }
            match u {
                Update::Weather(r) => {
                    self.data.weather.loading = false;
                    match r {
                        Ok(d) => { self.data.metered = d.metered; self.data.weather.data = Some(d); self.data.weather.error = None; }
                        Err(e) => self.data.weather.error = Some(e),
                    }
                    let iv = widgets::weather::interval_s(self.data.metered);
                    self.next_weather = Some(Instant::now() + Duration::from_secs(if self.data.weather.error.is_some() { iv.min(600) } else { iv }));
                }
                Update::Places(r) => {
                    self.data.weather.searching = false;
                    match r { Ok(p) => { self.data.weather.places = p; self.data.weather.error = None; } Err(e) => { self.data.weather.places.clear(); self.data.weather.error = Some(e); } }
                }
                Update::Photo { id, img, path } => {
                    if !self.cfg.widgets.iter().any(|w| w.id == id) { continue; } // removed meanwhile
                    let tex = img.and_then(|i| self.tex.upload(&self.dev, &i));
                    let iv = self.cfg.widgets.iter().find(|w| w.id == id).map(|w| w.opts.interval_min).unwrap_or(15);
                    let slot = self.data.photos.entry(id).or_default();
                    slot.loading = false;
                    if tex.is_some() { let old = slot.tex.take(); self.tex.free(old); slot.tex = tex; slot.path = path; }
                    slot.failed = slot.tex.is_none();
                    slot.next_at = (iv > 0).then(|| Instant::now() + Duration::from_secs(iv as u64 * 60));
                }
                Update::Media(m) => self.data.media = m,
                Update::MediaArt(img) => {
                    let old = self.data.art.take();
                    self.tex.free(old);
                    self.data.art = img.and_then(|i| self.tex.upload(&self.dev, &i));
                }
                Update::Recent(items) => {
                    self.want_file_icons(items.iter().map(|i| i.path.clone()).collect());
                    self.data.recent = items;
                    // bounded: forget icons of files that left both lists
                    self.trim_file_icons();
                }
                Update::Downloads(generation, dir, items) => {
                    let Some(slot) = self.data.downloads.slot(generation, &dir) else { continue };
                    *slot = items;
                    let items = &self.data.downloads.items[&dir];
                    self.want_file_icons(items.iter().map(|i| i.path.clone()).collect());
                    self.trim_file_icons();
                }
                Update::Ping { router, net } => self.data.ping.push(router, net),
                Update::Search { id, seq, r } => self.on_search(id, seq, r),
                Update::Brightness(b) => self.data.toggles.brightness = b,
                Update::Radios(r) => self.data.toggles.radios = r,
                Update::Link(e) => self.on_link(e),
                Update::Icon { key, img } => {
                    let tex = img.and_then(|i| self.tex.upload(&self.dev, &i));
                    if let Some(k) = key.strip_prefix("grid:") {
                        if let Some(t) = tex && let Some(old) = self.grid.tex.insert(k.to_string(), t) { self.tex.free(Some(old)); }
                    } else if let Some(t) = tex && let Some(old) = self.data.icons.insert(key, t) { self.tex.free(Some(old)); }
                }
                Update::Perf(name, ms) => if let Some(p) = &mut self.perf { p.op(name, ms) },
            }
        }
        // drops on the icon grid
        let drops: Vec<grid::dnd::Dropped> = std::mem::take(&mut *grid::dnd::DROPPED.lock().unwrap());
        for d in drops {
            let (sig, g) = self.primary_grid();
            match d {
                grid::dnd::Dropped::Move { pos } => { self.grid.move_selection(&mut self.cfg, &sig, &g, pos); self.save_soon(); }
                grid::dnd::Dropped::Placed { names, pos } => {
                    // several files: one cell below the other from the drop point
                    for (i, n) in names.into_iter().enumerate() { self.grid.pending.push((n, pos + vec2(0.0, i as f32 * g.pitch()), Instant::now())); }
                }
            }
        }
        if repaint { self.repaint_all(); }
    }

    /// A search widget's results: take them unless a newer search (or Clear) overtook them.
    fn on_search(&mut self, id: u32, seq: u32, r: Result<Vec<widgets::search::Hit>, String>) {
        let Some(st) = self.data.search.get_mut(&id).filter(|s| s.seq == seq) else { return };
        st.busy = false;
        st.hits.clear();
        match r {
            Ok(h) if h.is_empty() => st.note = Some("Nothing found".into()),
            Ok(h) => st.hits = h,
            Err(e) => st.note = Some(e),
        }
        self.trim_search_icons();
        self.load_search_icons(id);
    }

    fn load_search_icons(&self, id: u32) {
        let px = (34.0 * self.screens.iter().map(|s| s.surface.scale).fold(1.0, f32::max)).round() as u32;
        for h in &self.data.search[&id].hits {
            let key = widgets::search::icon_key(&h.path);
            if self.data.icons.contains_key(&key) { continue; }
            let (path, thumb) = (h.path.to_string_lossy().to_string(), h.thumb.clone());
            self.icons.run(move || {
                // Gallery's cached thumbnail (twice the size: it is cropped to a square), else the file's own icon
                let img = thumb.and_then(|t| crate::wic::load_file(&t, px * 2, px * 2)).or_else(|| crate::shellicon::from_path(&path, px, false));
                jobs::send(Update::Icon { key, img });
            });
        }
    }

    /// Bounded: forget the pictures of results that no search widget shows any more.
    fn trim_search_icons(&mut self) {
        let keep: std::collections::HashSet<String> = self.data.search.values().flat_map(|s| s.hits.iter().map(|h| widgets::search::icon_key(&h.path))).collect();
        let gone: Vec<String> = self.data.icons.keys().filter(|k| k.starts_with("search:") && !keep.contains(*k)).cloned().collect();
        for k in gone { let t = self.data.icons.remove(&k); self.tex.free(t); }
    }

    fn on_link(&mut self, e: crate::link::Event) {
        use crate::link::Event;
        let ph = &mut self.data.phone;
        match e {
            Event::Present(b) => { ph.present = b; if !b { ph.connected = false; ph.media = None; } }
            Event::State { connected, phone } => { ph.connected = connected; if !phone.is_empty() { ph.name = phone; } }
            Event::Battery { percent, charging } => ph.battery = Some((percent, charging)),
            Event::Media { title, artist, playing } => ph.media = (!title.is_empty()).then_some((title, artist, playing)),
            Event::Calendar(d) => self.data.agenda.apply(d),
        }
    }

    /// The primary monitor's key and home-screen cell grid.
    fn primary_grid(&self) -> (String, CellGrid) {
        match self.screens.first() {
            Some(s) => (s.mon.key.clone(), CellGrid::new(work_points(&s.mon, s.surface.scale), self.cfg.density)),
            None => (String::new(), CellGrid::new(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0)), self.cfg.density)),
        }
    }

    /// Listen to the clipboard only while a Clipboard widget exists; the history goes with the last one.
    fn sync_clip_listener(&mut self) {
        use windows::Win32::System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener};
        let want = self.cfg.widgets.iter().any(|w| w.kind == Kind::Clipboard);
        if want == self.clip_listening { return; }
        unsafe {
            if want {
                self.clip_listening = AddClipboardFormatListener(self.hub).is_ok();
                // what is on the clipboard now is the first entry
                if self.clip_listening && let Some(t) = widgets::clipboard::read_text(self.hub) { self.data.clips.push(&t); }
            } else {
                let _ = RemoveClipboardFormatListener(self.hub);
                self.clip_listening = false;
                self.data.clips.clear();
            }
        }
    }

    fn save_soon(&mut self) { self.save_at = Some(Instant::now() + Duration::from_millis(800)); }

    // ------------------------------------------------------------ timing

    /// Do what is due; return when to wake next (None = sleep until an event).
    pub fn tick(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let due = |t: Option<Instant>| t.is_some_and(|t| t <= now);
        if due(self.gpu_at) { self.gpu_at = None; self.renew_device(); }
        if due(self.rebuild_at) { self.rebuild_at = None; self.rebuild(); }
        // windows came or went (or a wait is over): did Explorer's desktop go or come back?
        if due(self.cover_at) || due(self.shell_at) {
            let had_icons = self.icons_on();
            if self.check_shell() {
                if had_icons && !self.icons_on() { self.stop_grid(); }
                self.rebuild();
            }
        }
        if due(self.cover_at) {
            self.cover_at = None;
            if self.no_explorer {
                let walls = self.wall.iter().flat_map(|w| std::iter::once(w.hwnd).chain(w.extra.iter().map(|x| x.hwnd)));
                layer::keep_order(&walls.chain(self.screens.iter().map(|s| s.surface.hwnd)).collect::<Vec<_>>());
            }
            self.check_cover();
        }
        if due(self.grid_at) { self.grid_at = None; if self.icons_on() { self.reload_grid(); } }
        if due(self.rewatch_at) { self.rewatch(); }
        // (couldn't be written, disk full: again in a while)
        if due(self.save_at) { self.save_at = if self.cfg.save() { None } else { Some(now + Duration::from_secs(30)) }; }
        if self.popup_close { self.close_popup(); }
        self.sync_clip_listener();
        // focus timers end on time whether they are seen or not
        if widgets::timer::tick_all(&mut self.cfg.widgets, crate::util::now_ms()) {
            widgets::timer::beep();
            self.save_soon();
            for s in &mut self.screens { s.surface.request(); }
        }
        let want_px = self.screens.first().map(|s| (self.cfg.icon_size as f32 * s.surface.scale).round() as u32);
        if self.icons_on() && want_px.is_some_and(|p| p != self.grid_px) {
            self.reload_grid(); // icon size or DPI changed: sharp icons at the new size
        }
        let visible = |k: Kind, this: &Self| this.screens.iter().any(|s| !s.covered && this.cfg.widgets.iter().any(|w| w.kind == k && desk::on_monitor(w, &s.mon, &this.monitors)));
        // weather: every 30 min (2 h metered), not with battery saver on, only if a weather widget exists
        if due(self.next_weather) && self.weather_wanted() {
            if self.data.power.saver { self.next_weather = None; } else {
                self.next_weather = Some(now + Duration::from_secs(600)); // replaced when the answer arrives
                self.data.weather.loading = true;
                let c = self.cfg.weather.clone();
                self.net.run(move || widgets::weather::fetch(c));
            }
        }
        // system monitor: every 2 s while visible
        if visible(Kind::System, self) {
            if self.next_sys.is_none_or(|t| t <= now) {
                self.data.sys.sample();
                self.next_sys = Some(now + Duration::from_millis(widgets::sysmon::PERIOD_MS));
                for s in &mut self.screens { s.surface.request(); }
            }
        } else { self.next_sys = None; }
        // recent files: on change, at most once a minute, while visible
        if self.recent_dirty && visible(Kind::Recent, self) && self.recent_at.is_none_or(|t| now.duration_since(t).as_secs() >= 60) {
            self.recent_dirty = false;
            self.recent_at = Some(now);
            self.files.run(widgets::recent::scan);
        }
        // downloads: on change, at most once a minute, while visible
        if self.downloads_dirty && visible(Kind::Downloads, self) && self.downloads_at.is_none_or(|t| now.duration_since(t).as_secs() >= 60) {
            self.downloads_dirty = self.data.downloads.poll;
            self.downloads_at = Some(now);
            let generation = self.data.downloads.generation;
            for dir in self.data.downloads.items.keys().cloned() {
                self.files.run(move || {
                    let items = widgets::downloads::scan(&dir, 12);
                    jobs::send(Update::Downloads(generation, dir, items));
                });
            }
        }
        // internet: one ping round every 5 s while visible (its own thread: a lost answer waits 1 s)
        if visible(Kind::Internet, self) {
            if self.next_ping.is_none_or(|t| t <= now) {
                self.next_ping = Some(now + Duration::from_secs(5));
                self.ping.run(|| { let (router, net) = widgets::internet::ping_once(); jobs::send(Update::Ping { router, net }); });
            }
        } else { self.next_ping = None; }
        // photo frames: next picture when due (only visible ones)
        let photo_ids: Vec<WidgetCfg> = self.cfg.widgets.iter().filter(|w| w.kind == Kind::Photo).cloned().collect();
        for w in photo_ids {
            let on_visible = self.screens.iter().any(|s| !s.covered && desk::on_monitor(&w, &s.mon, &self.monitors));
            let slot = self.data.photos.entry(w.id).or_default();
            let want = slot.tex.is_none() && !slot.loading && !slot.failed || slot.next_at.is_some_and(|t| t <= now);
            if want && on_visible { self.request_photo(w.id); }
        }
        // perf line once a second
        if due(self.perf_at) {
            let covered = self.screens.iter().all(|s| s.covered);
            let n = self.cfg.widgets.len();
            let icons = self.grid.items.len();
            let tl = self.tex.len();
            if let Some(p) = &mut self.perf { p.write(covered, n, icons, tl); }
            self.perf_at = Some(now + Duration::from_secs(1));
        }
        if self.render_due() {
            self.idle_trim_at = Some(now + Duration::from_secs(8));
            if self.gpu_at.is_none() && self.dev.lost() { self.gpu_at = Some(now); }
        }
        if due(self.idle_trim_at) { self.idle_trim_at = None; trim_working_set(); }

        // next wake-up
        let mut next: Vec<Option<Instant>> = vec![self.gpu_at, self.rebuild_at, self.rewatch_at, self.cover_at, self.shell_at, self.grid_at, self.save_at, self.perf_at, self.next_sys, self.idle_trim_at, self.next_ping];
        // a change seen while the minute isn't over yet is read when it is
        if self.downloads_dirty && let Some(t) = self.downloads_at && visible(Kind::Downloads, self) { next.push(Some(t + Duration::from_secs(60))); }
        if self.weather_wanted() && !self.data.power.saver { next.push(self.next_weather); }
        if let Some(end) = widgets::timer::next_end(&self.cfg.widgets) {
            next.push(Some(now + Duration::from_millis((end - crate::util::now_ms()).clamp(0, 86_400_000) as u64)));
        }
        for s in &mut self.screens {
            if s.covered { continue; }
            // clocks redraw on the minute (or second), and so does the calendar: events end, days change
            let clocks: Vec<&WidgetCfg> = self.cfg.widgets.iter().filter(|w| matches!(w.kind, Kind::Clock | Kind::WeatherClock | Kind::Agenda | Kind::Month | Kind::Countdown) && desk::on_monitor(w, &s.mon, &self.monitors)).collect();
            if !clocks.is_empty() {
                let secs = clocks.iter().any(|w| w.opts.seconds);
                s.surface.request_at(now + Duration::from_millis(widgets::clock::ms_to_next(secs)));
            }
            next.push(s.surface.repaint_at);
        }
        // photo frames wake us only while they can be seen: a covered frame whose picture is due
        // would otherwise turn the loop into a 60 Hz spin (it is served when the desktop shows again)
        for (id, slot) in &self.data.photos {
            let shown = self.cfg.widgets.iter().find(|w| w.id == *id)
                .is_some_and(|w| self.screens.iter().any(|s| !s.covered && desk::on_monitor(w, &s.mon, &self.monitors)));
            if shown { next.push(slot.next_at); }
        }
        if let Some(s) = &self.settings { next.push(s.repaint_at); }
        if let Some(p) = &self.popup { next.push(p.surface.repaint_at); }
        if let Some(w) = &self.wall && let Some(s) = &w.surface { next.push(s.repaint_at); }
        next.into_iter().flatten().min()
    }

    /// A weather widget exists and we know where.
    fn weather_wanted(&self) -> bool {
        self.cfg.widgets.iter().any(|w| w.kind.has_weather()) && (self.cfg.weather.use_windows_location || !self.cfg.weather.place.is_empty())
    }

    fn check_cover(&mut self) {
        if self.no_cover_check { return; }
        let rects: Vec<RECT> = self.screens.iter().map(|s| s.mon.rect).collect();
        let ours: Vec<HWND> = self.screens.iter().map(|s| s.surface.hwnd).collect();
        let cov = cover::covered(&rects, &ours);
        let mut log = Vec::new();
        for (s, c) in self.screens.iter_mut().zip(cov) {
            if s.covered != c.is_some() {
                s.covered = c.is_some();
                log.push(match &c { Some(by) => format!("{} covered by {by}", s.mon.key), None => format!("{} visible", s.mon.key) });
                if s.covered { s.surface.release(); } else { s.surface.request(); }
            }
        }
        for l in log { util::log(&l); }
        self.update_video_pause();
        if self.screens.iter().all(|s| s.covered) { self.idle_trim_at = Some(Instant::now() + Duration::from_secs(2)); }
    }

    fn request_photo(&mut self, id: u32) {
        let Some(w) = self.cfg.widgets.iter().find(|w| w.id == id).cloned() else { return };
        let scale = self.screens.first().map(|s| s.surface.scale).unwrap_or(1.0);
        let g = self.primary_grid().1;
        let (pw, ph) = ((g.span(w.w) * scale) as u32, (g.span(w.h) * scale) as u32);
        let slot = self.data.photos.entry(id).or_default();
        slot.loading = true;
        slot.next_at = None;
        let cur = slot.path.clone();
        self.files.run(move || widgets::photo::pick(id, w.opts.photo_source, w.opts.folder, pw, ph, cur));
    }

    // ------------------------------------------------------------ drawing

    /// Draw every window that is due. Returns true if anything was drawn.
    fn render_due(&mut self) -> bool {
        let mut drew = false;
        let mut outs: Vec<Out> = Vec::new();
        let monitors = self.monitors.clone();
        for i in 0..self.screens.len() {
            if self.screens[i].covered || !self.screens[i].surface.due() { continue; }
            let icons = self.icons_on();
            self.screens[i].surface.update_scale(); // (the layout below depends on it)
            let App { screens, cfg, data, grid, edit, dev, tex, perf, .. } = self;
            let s = &mut screens[i];
            let mon = s.mon.clone();
            let work = work_points(&mon, s.surface.scale);
            let mut hit = Vec::new();
            let mut grid_ref = (icons && mon.primary).then_some(grid);
            if mon.primary { grid::dnd::PPP.store(s.surface.scale.to_bits(), std::sync::atomic::Ordering::Relaxed); }
            let ms = s.surface.frame(dev, tex, |ui| {
                hit = desk::ui(ui, cfg, data, grid_ref.as_deref_mut(), edit, &mon, &monitors, work, &mut outs);
            });
            if let Some(p) = perf { p.frame(ms); }
            drew = true;
            // window region: with Explorer's icons, only the cards take clicks
            let want = if icons || edit.on { None } else {
                let sc = s.surface.scale;
                Some(hit.iter().map(|r| RECT { left: (r.left() * sc).floor() as i32, top: (r.top() * sc).floor() as i32, right: (r.right() * sc).ceil() as i32, bottom: (r.bottom() * sc).ceil() as i32 }).collect::<Vec<_>>())
            };
            if want != s.region { set_region(s.surface.hwnd, want.as_deref()); s.region = want; }
        }
        // the Cosmos menu
        if let Some(mut p) = self.popup.take() {
            let mut ev = None;
            if p.surface.due() {
                let Popup { surface, menu, backdrop, .. } = &mut p;
                surface.frame(&self.dev, &self.tex, |ui| ev = menu.ui(ui));
                // frosted glass: move the blur under the panels (no-op while they stay put)
                if let Some(b) = backdrop {
                    let sc = surface.scale;
                    for (i, d) in menu.drawn.iter().enumerate() {
                        match d {
                            Some((r, a)) => b.show(i, [r.left() * sc, r.top() * sc, r.right() * sc, r.bottom() * sc], 16.0 * sc, *a),
                            None => b.hide(i),
                        }
                    }
                }
            }
            match ev {
                Some(crate::menu::Event::Pick(id)) => { let pt = p.pt; unsafe { let _ = DestroyWindow(p.surface.hwnd); } self.on_menu(p.ctx, id, pt); }
                Some(crate::menu::Event::Close) => unsafe { let _ = DestroyWindow(p.surface.hwnd); },
                None => self.popup = Some(p),
            }
        }
        // settings window
        if let Some(mut s) = self.settings.take() {
            let mut so = Vec::new();
            if s.due() {
                let App { st, cfg, data, look, autostart, dev, tex, .. } = self;
                s.frame(dev, tex, |ui| settings_ui::ui(ui, st, cfg, data, look, *autostart, &mut so));
            }
            self.settings = Some(s);
            for o in so { self.on_settings(o); }
        }
        // gradient wallpaper (draws only when its window size changes)
        if let Some(wl) = &mut self.wall && let Some(s) = &mut wl.surface && s.due() {
            let style = self.cfg.wallpaper.gradient;
            let mons: Vec<RECT> = self.monitors.iter().map(|m| m.rect).collect();
            let origin = wl.origin;
            s.frame(&self.dev, &self.tex, |ui| {
                let sc = ui.ctx().pixels_per_point();
                for m in &mons {
                    let r = Rect::from_min_max(pos2((m.left - origin.0) as f32 / sc, (m.top - origin.1) as f32 / sc), pos2((m.right - origin.0) as f32 / sc, (m.bottom - origin.1) as f32 / sc));
                    wallpaper::paint(ui.painter(), r, style);
                }
            });
        }
        for o in outs { self.on_out(o); }
        drew
    }

    // ------------------------------------------------------------ actions

    fn on_out(&mut self, o: Out) {
        match o {
            Out::W(id, a) => self.on_action(id, a),
            Out::G(g) => self.on_grid(g),
            Out::Edit(on) => self.set_edit(on),
            Out::Gallery(on) => { self.edit.gallery = on; self.repaint_all(); }
            Out::Add(k) => self.add_widget(k),
            Out::Remove(id) => self.remove_widget(id),
            Out::Save => { self.save_soon(); self.repaint_all(); }
            Out::Settings => self.open_settings(Some(Page::Widgets), None),
            Out::Wallpaper => self.open_settings(Some(Page::Wallpaper), None),
        }
    }

    /// A Downloads widget's folder changed: read the new folder now and watch it instead of the old one.
    fn downloads_changed(&mut self) {
        (self.downloads_dirty, self.downloads_at) = (true, None);
        self.rewatch();
    }

    fn add_widget(&mut self, k: Kind) {
        let Some(s) = self.screens.first() else { return };
        let mon = s.mon.clone();
        let g = self.primary_grid().1;
        // the default size where it fits, else the smallest size; no room at all: nothing is added
        let (min, _) = k.size_range();
        let Some((size, (c, r))) = [k.default_size(), min].into_iter()
            .find_map(|sz| desk::free_cell(&self.cfg, &mon, &self.monitors, &g, sz).map(|p| (sz, p))) else {
            util::log(&format!("no free cells for a {} widget", k.name()));
            return;
        };
        let id = self.cfg.next_id();
        self.cfg.widgets.push(WidgetCfg { id, kind: k, cell: Some([c, r]), x: 0.0, y: 0.0, w: size.0, h: size.1, monitor: mon.key.clone(), opts: Default::default(), home: None });
        if k.has_weather() && self.cfg.weather.place.is_empty() && !self.cfg.weather.use_windows_location { self.open_settings(Some(Page::Weather), None); }
        if k.has_weather() { self.next_weather = Some(Instant::now()); }
        if k == Kind::Recent { self.recent_dirty = true; }
        if k == Kind::Downloads { (self.downloads_dirty, self.downloads_at) = (true, None); }
        self.edit.gallery = false;
        self.after_widgets_changed();
    }

    fn remove_widget(&mut self, id: u32) {
        self.cfg.widgets.retain(|w| w.id != id);
        if let Some(s) = self.data.photos.remove(&id) { self.tex.free(s.tex); }
        self.data.search.remove(&id);
        self.trim_search_icons();
        self.after_widgets_changed();
    }

    fn after_widgets_changed(&mut self) {
        self.rewatch();
        self.save_soon();
        self.repaint_all();
    }

    fn on_action(&mut self, id: u32, a: Action) {
        match a {
            Action::Open(s) => { util::open(&s, None); }
            Action::Sibling(stem, args) => { util::run_sibling(stem, &args); }
            Action::CopyClip(i) => if let Some(t) = self.data.clips.items.get(i).map(|c| c.text.clone()) {
                self.data.clips.copied_by_us(&t);
                util::set_clipboard_text(&t);
                self.repaint_all();
            },
            Action::CopyText(t) => util::set_clipboard_text(&t),
            Action::ClearClips => { self.data.clips.clear(); self.repaint_all(); }
            Action::Media(c) => self.media.cmd(c),
            Action::PhoneMedia(c) => crate::link::command(serde_json::json!({"t": "media_cmd", "cmd": c})),
            Action::RingPhone => crate::link::command(serde_json::json!({"t": "find_phone"})),
            Action::NextPhoto(i) => self.request_photo(i),
            Action::Brightness(v) => self.local.run(move || widgets::toggles::set_brightness(v)),
            Action::Radio(k, on) => self.local.run(move || widgets::toggles::set_radio(k, on)),
            Action::DarkMode(on) => { self.data.toggles.dark = on; self.local.run(move || widgets::toggles::set_dark(on)); }
            Action::Search { id, seq, query } => self.search.run(move || widgets::search::run(id, seq, query)),
            Action::RefreshWeather => { self.next_weather = Some(Instant::now()); }
            Action::Dirty => self.save_soon(),
            Action::Menu(wid) => self.widget_menu(wid),
            Action::Settings(focus) => {
                let page = match self.cfg.widgets.iter().find(|w| Some(w.id) == focus).map(|w| w.kind) { Some(k) if k.has_weather() => Page::Weather, _ => Page::Widgets };
                self.open_settings(Some(page), focus.or(Some(id)));
            }
        }
        self.repaint_all();
    }

    fn cursor() -> POINT { let mut p = POINT::default(); unsafe { let _ = GetCursorPos(&mut p); } p }

    fn widget_menu(&mut self, id: u32) {
        use crate::menu::Item;
        use crate::theme::ic;
        let Some(kind) = self.cfg.widgets.iter().find(|w| w.id == id).map(|w| w.kind) else { return };
        let mut items = vec![Item::new(M_EDIT, ic::EDIT, "Edit widgets"), Item::new(M_OPTIONS, ic::SETTINGS, "Widget options…")];
        if kind == Kind::Photo { items.push(Item::new(M_NEXT_PHOTO, "\u{E72C}", "Next photo")); }
        if kind.has_weather() { items.push(Item::new(M_REFRESH_WEATHER, "\u{E72C}", "Refresh weather")); }
        items.push(Item::sep());
        items.push(Item::new(M_REMOVE, "\u{E74D}", "Remove widget").danger());
        self.show_menu(MenuCtx::Widget(id), items, Self::cursor());
    }

    /// The Cosmos menu for the selected desktop icons: common actions first, then
    /// "Show more options" for the full shell menu (like Windows 11).
    fn item_menu(&mut self) {
        use crate::menu::Item;
        let sel: Vec<shell::Item> = self.grid.selection().into_iter().cloned().collect();
        if sel.is_empty() { return; }
        let single = sel.len() == 1;
        let file = sel.iter().all(|i| i.path.as_ref().is_some_and(|p| p.is_file()));
        let handlers = if single && file { sel[0].path.as_deref().map(shell::open_with).unwrap_or_default() } else { Vec::new() };
        let mut items = vec![Item::new(M_OPEN, "\u{E8E5}", "Open").shortcut("Enter")];
        if single && file {
            let mut sub: Vec<Item> = handlers.iter().enumerate().map(|(i, (n, _))| Item::new(M_HANDLER + i as u32, "\u{E737}", n.clone())).collect();
            if !sub.is_empty() { sub.push(Item::sep()); }
            sub.push(Item::new(M_OPEN_AS, "\u{E7AC}", "Choose another app"));
            items.push(Item::new(0, "\u{E7AC}", "Open with").sub(sub));
        }
        if file && util::sibling_exe("GalaxyShare").is_some() { items.push(Item::new(M_SHARE, "\u{E72D}", "Share with Cosmos Share")); }
        items.push(Item::sep());
        items.push(Item::new(M_CUT, "\u{E8C6}", "Cut").shortcut("Ctrl+X"));
        items.push(Item::new(M_COPY, "\u{E8C8}", "Copy").shortcut("Ctrl+C"));
        items.push(Item::new(M_RENAME, "\u{E8AC}", "Rename").shortcut("F2").enabled(single && sel[0].can_rename));
        items.push(Item::new(M_DELETE, "\u{E74D}", "Delete").shortcut("Del"));
        items.push(Item::sep());
        items.push(Item::new(M_PROPERTIES, "\u{E946}", "Properties").shortcut("Alt+Enter"));
        items.push(Item::new(M_MORE, "\u{E712}", "Show more options").shortcut("Shift+F10"));
        self.popup_handlers = handlers;
        self.show_menu(MenuCtx::Items(sel), items, Self::cursor());
    }

    /// The Cosmos menu for empty desktop space (own icons on).
    fn background_menu(&mut self) {
        use crate::config::SortBy;
        use crate::menu::Item;
        use crate::theme::ic;
        let sz = self.cfg.icon_size;
        let view = vec![
            Item::new(M_LARGE, "", "Large icons").checked(sz >= 64), Item::new(M_MEDIUM, "", "Medium icons").checked((48..64).contains(&sz)),
            Item::new(M_SMALL, "", "Small icons").checked(sz < 48), Item::sep(), Item::new(M_AUTO, "", "Auto arrange icons").checked(self.cfg.auto_arrange),
        ];
        let so = self.cfg.sort;
        let sort = vec![
            Item::new(M_SORT, "", "Name").checked(so == SortBy::Name), Item::new(M_SORT + 1, "", "Type").checked(so == SortBy::Type),
            Item::new(M_SORT + 2, "", "Date modified").checked(so == SortBy::Date), Item::new(M_SORT + 3, "", "Size").checked(so == SortBy::Size),
        ];
        let new = vec![Item::new(M_NEW_FOLDER, ic::FOLDER, "Folder"), Item::new(M_NEW_TEXT, "\u{E8A5}", "Text document")];
        let items = vec![
            Item::new(0, "\u{E8A9}", "View").sub(view), Item::new(0, "\u{E8CB}", "Sort by").sub(sort), Item::new(M_REFRESH, "\u{E72C}", "Refresh").shortcut("F5"),
            Item::sep(),
            Item::new(0, ic::ADD, "New").sub(new), Item::new(M_PASTE, "\u{E77F}", "Paste").shortcut("Ctrl+V"),
            Item::sep(),
            Item::new(M_EDIT, ic::EDIT, "Edit widgets"), Item::new(M_ADD_WIDGETS, ic::APPS, "Add widgets"), Item::new(M_WALLPAPER, ic::PHOTO, "Wallpaper"),
            Item::sep(),
            Item::new(M_DISPLAY, "\u{E7F4}", "Display settings"), Item::new(M_SETTINGS, ic::SETTINGS, "Cosmos Desktop settings"),
            Item::new(M_MORE, "\u{E712}", "Show more options").shortcut("Shift+F10"),
        ];
        self.show_menu(MenuCtx::Background, items, Self::cursor());
    }

    /// Open a Cosmos menu at screen point `pt` (kept on the monitor; submenus open to the side
    /// with room).
    fn show_menu(&mut self, ctx: MenuCtx, items: Vec<crate::menu::Item>, pt: POINT) {
        use crate::menu::{Menu, SUB_WIDTH, WIDTH};
        self.close_popup();
        let mut menu = Menu::new(items);
        let (work, scale) = unsafe {
            let hm = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(hm, &mut mi);
            let (mut dx, mut dy) = (96u32, 96u32);
            let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(hm, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            (mi.rcWork, dx.max(96) as f32 / 96.0)
        };
        let px = |v: f32| (v * scale).round() as i32;
        let main = menu.main_size();
        let (pad, gap) = (24.0, 6.0);
        let mut x = pt.x;
        let mut y = pt.y;
        if x + px(main.x) > work.right { x = (pt.x - px(main.x)).max(work.left); }
        if y + px(main.y) > work.bottom { y = (pt.y - px(main.y)).max(work.top); }
        menu.sub_left = x + px(main.x + gap + SUB_WIDTH) > work.right;
        let left = x - px(pad + SUB_WIDTH + gap);
        let top = y - px(pad);
        let w = px(pad * 2.0 + SUB_WIDTH * 2.0 + gap * 2.0 + WIDTH);
        let h = px(pad * 2.0 + main.y + menu.max_sub_height());
        menu.origin = pos2(pad + SUB_WIDTH + gap, pad);
        menu.anchor = pos2((pt.x - left) as f32 / scale, (pt.y - top) as f32 / scale);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let Some(hwnd) = crate::create_window(crate::MENU_CLASS, w!("Cosmos menu"), ex, WS_POPUP, crate::KIND_MENU, None) else { return };
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), left, top, w, h, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
        }
        // One UI 9 frosted menu when Windows allows transparency (else the solid look)
        let backdrop = if crate::glass::allowed() && crate::glass::init() { crate::glass::Backdrop::new(hwnd).ok() } else { None };
        menu.frosted = backdrop.is_some();
        match Surface::new(&self.dev, hwnd) {
            Ok(surface) => self.popup = Some(Popup { surface, menu, ctx, pt, backdrop }),
            Err(_) => unsafe { let _ = DestroyWindow(hwnd); },
        }
        self.popup_close = false;
    }

    fn close_popup(&mut self) {
        if let Some(p) = self.popup.take() { unsafe { let _ = DestroyWindow(p.surface.hwnd); } }
        self.popup_close = false;
    }

    /// A Cosmos menu item was picked.
    fn on_menu(&mut self, ctx: MenuCtx, id: u32, pt: POINT) {
        let hwnd = self.screens.first().map(|s| s.surface.hwnd).unwrap_or(self.hub);
        // the desktop gets the keyboard back (rename, Del, arrows)
        if !matches!(ctx, MenuCtx::Widget(_)) { unsafe { let _ = SetForegroundWindow(hwnd); } }
        match ctx {
            MenuCtx::Widget(wid) => match id {
                M_EDIT => self.set_edit(true),
                M_OPTIONS => self.on_action(wid, Action::Settings(Some(wid))),
                M_REMOVE => self.remove_widget(wid),
                M_NEXT_PHOTO => self.request_photo(wid),
                M_REFRESH_WEATHER => self.next_weather = Some(Instant::now()),
                _ => {}
            },
            MenuCtx::Items(items) => match id {
                M_OPEN => for it in &items { shell::open(hwnd, it) },
                M_SHARE => {
                    let args: Vec<String> = items.iter().filter_map(|i| i.path.as_ref()).map(|p| util::quote(&p.to_string_lossy())).collect();
                    util::run_sibling("GalaxyShare", &format!("--send {}", args.join(" ")));
                }
                M_CUT | M_COPY => { let r: Vec<&shell::Item> = items.iter().collect(); shell::clipboard(hwnd, &r, id == M_CUT); }
                M_RENAME => self.grid.start_rename(),
                M_DELETE => self.modal = Some(Box::new(move || { let r: Vec<&shell::Item> = items.iter().collect(); shell::recycle(hwnd, &r); ModalRes::Done })),
                M_PROPERTIES => { let r: Vec<&shell::Item> = items.iter().collect(); shell::invoke_verb(hwnd, &r, "properties"); }
                M_OPEN_AS => { let r: Vec<&shell::Item> = items.iter().collect(); shell::invoke_verb(hwnd, &r, "openas"); }
                M_MORE => self.modal = Some(Box::new(move || {
                    let r: Vec<&shell::Item> = items.iter().collect();
                    ModalRes::Menu(shell::context_menu(hwnd, &r, pt))
                })),
                h if h >= M_HANDLER => {
                    if let Some((_, handler)) = self.popup_handlers.get((h - M_HANDLER) as usize) {
                        let r: Vec<&shell::Item> = items.iter().collect();
                        shell::open_with_handler(hwnd, handler, &r);
                    }
                }
                _ => {}
            },
            MenuCtx::Background => match id {
                M_LARGE | M_MEDIUM | M_SMALL => { self.cfg.icon_size = match id { M_LARGE => 64, M_MEDIUM => 48, _ => 32 }; self.save_soon(); }
                M_AUTO => { self.cfg.auto_arrange = !self.cfg.auto_arrange; self.save_soon(); }
                s if (M_SORT..M_SORT + 4).contains(&s) => {
                    use crate::config::SortBy;
                    self.cfg.sort = [SortBy::Name, SortBy::Type, SortBy::Date, SortBy::Size][(s - M_SORT) as usize];
                    self.cfg.auto_arrange = true; // sorting re-flows the icons, like Explorer
                    self.save_soon();
                    self.reload_grid();
                }
                M_REFRESH => { self.grid.invalidate_icons(); self.reload_grid(); }
                M_NEW_FOLDER | M_NEW_TEXT => if let Some(name) = shell::new_item(id == M_NEW_FOLDER) {
                    self.grid.rename_new = Some(name.to_lowercase());
                    self.grid_at = Some(Instant::now() + Duration::from_millis(150));
                },
                M_PASTE => self.modal = Some(Box::new(move || { shell::background_verb(hwnd, "paste"); ModalRes::Done })),
                M_EDIT => self.set_edit(true),
                M_ADD_WIDGETS => { self.set_edit(true); self.edit.gallery = true; }
                M_WALLPAPER => self.open_settings(Some(Page::Wallpaper), None),
                M_DISPLAY => { util::open("ms-settings:display", None); }
                M_SETTINGS => self.open_settings(None, None),
                M_MORE => self.modal = Some(Box::new(move || ModalRes::Menu(shell::context_menu(hwnd, &[], pt)))),
                _ => {}
            },
        }
        self.repaint_all();
    }

    /// The selected icons, or the desktop itself when none is.
    fn selection_ctx(&self) -> MenuCtx {
        let sel: Vec<shell::Item> = self.grid.selection().into_iter().cloned().collect();
        if sel.is_empty() { MenuCtx::Background } else { MenuCtx::Items(sel) }
    }

    fn on_grid(&mut self, g: grid::Act) {
        let hwnd = self.screens.first().map(|s| s.surface.hwnd).unwrap_or(self.hub);
        match g {
            grid::Act::Open(k) => if let Some(it) = self.grid.items.iter().find(|i| i.key == k) { shell::open(hwnd, it) },
            grid::Act::Menu => self.item_menu(),
            grid::Act::BackgroundMenu => self.background_menu(),
            grid::Act::Properties => self.on_menu(self.selection_ctx(), M_PROPERTIES, Self::cursor()),
            grid::Act::MoreOptions => self.on_menu(self.selection_ctx(), M_MORE, Self::cursor()),
            grid::Act::Rename(key, name) => {
                if let Some(it) = self.grid.items.iter().find(|i| i.key == key).cloned() {
                    self.modal = Some(Box::new(move || { shell::rename(hwnd, &it, &name); ModalRes::Done }));
                }
            }
            grid::Act::Delete => {
                let items: Vec<shell::Item> = self.grid.selection().into_iter().cloned().collect();
                self.modal = Some(Box::new(move || { let r: Vec<&shell::Item> = items.iter().collect(); shell::recycle(hwnd, &r); ModalRes::Done }));
            }
            grid::Act::Clipboard { cut } => { let sel = self.grid.selection(); shell::clipboard(hwnd, &sel, cut); }
            grid::Act::Paste => self.modal = Some(Box::new(move || { shell::background_verb(hwnd, "paste"); ModalRes::Done })),
            grid::Act::StartDrag => {
                let sel = self.grid.selection();
                if let Some(d) = shell::data_object(hwnd, &sel) {
                    self.modal = Some(Box::new(move || { grid::dnd::drag_out(hwnd, &d); ModalRes::Dragged }));
                }
            }
            grid::Act::Refresh => { self.grid.invalidate_icons(); self.reload_grid(); }
            grid::Act::EditMode => self.set_edit(true),
        }
    }

    pub fn take_modal(&mut self) -> Option<ModalJob> { self.modal.take() }

    pub fn finish_modal(&mut self, r: ModalRes) {
        match r {
            ModalRes::Menu(true) => self.grid.start_rename(),
            ModalRes::Folder(id, Some(f)) => {
                let kind = self.cfg.widgets.iter_mut().find(|w| w.id == id).map(|w| { w.opts.folder = f; w.kind });
                self.save_soon();
                if kind == Some(Kind::Photo) { self.request_photo(id); }
                if kind == Some(Kind::Downloads) { self.downloads_changed(); }
            }
            ModalRes::Dragged => if let Some(s) = self.screens.first_mut() { s.surface.release_pointer(); },
            ModalRes::Video(Some(v)) => { self.cfg.wallpaper.video = v; self.save_soon(); self.apply_wallpaper(); }
            _ => {}
        }
        self.repaint_all();
    }

    fn on_settings(&mut self, o: settings_ui::Out) {
        use settings_ui::Out as S;
        let owner = self.settings.as_ref().map(|s| s.hwnd);
        match o {
            S::Save => self.save_soon(),
            S::Geocode(q) => { self.data.weather.searching = true; self.net.run(move || widgets::weather::geocode(q)); }
            S::Place(p) => {
                self.cfg.weather.place = if p.detail.is_empty() { p.name.clone() } else { format!("{}, {}", p.name, p.detail) };
                self.cfg.weather.lat = p.lat;
                self.cfg.weather.lon = p.lon;
                self.cfg.weather.use_windows_location = false;
                self.data.weather.places.clear();
                self.st.query.clear();
                self.save_soon();
                self.next_weather = Some(Instant::now());
                if !self.cfg.widgets.iter().any(|w| w.kind.has_weather()) { self.add_widget(Kind::Weather); }
            }
            S::PickFolder(id) => self.modal = Some(Box::new(move || ModalRes::Folder(id, pick(owner, true)))),
            S::PickVideo => self.modal = Some(Box::new(move || ModalRes::Video(pick(owner, false)))),
            S::Grid(on) => { self.enable_grid(on); self.save_soon(); }
            S::Wallpaper => self.apply_wallpaper(),
            S::Autostart(on) => { safety::set_autostart(on); self.autostart = safety::autostart_enabled(); }
            S::Restore => self.restore_windows(),
            S::Quit => self.quit(),
            S::Look(l) => { l.save(); self.reload_look(); }
            S::Add(k) => self.add_widget(k),
            S::Remove(id) => self.remove_widget(id),
            S::Downloads => self.downloads_changed(),
            S::Weather => self.next_weather = Some(Instant::now()),
            S::Photo(id) => self.request_photo(id),
        }
        self.repaint_all();
    }

    pub fn shutdown(&mut self) {
        self.quitting = true;
        self.cfg.save();
        // Cosmos Update: install a downloaded update once we're gone (restart if the user asked)
        if let Some(u) = &self.st.upd { u.on_exit(&[]); crate::UPDATE_HANDLED.store(true, std::sync::atomic::Ordering::SeqCst); }
        shell::unwatch(self.shell_watch);
        if let Some(w) = self.wall.take() { Self::destroy_wall(w); }
        if let Some(s) = self.settings.take() { unsafe { let _ = DestroyWindow(s.hwnd); } }
        for s in self.screens.drain(..) { grid::dnd::revoke(s.surface.hwnd); unsafe { let _ = DestroyWindow(s.surface.hwnd); } }
        for (h, _) in self.watches.drain(..) { unsafe { let _ = FindCloseChangeNotification(h); } }
        safety::restore_explorer_icons(false);
    }
}

/// Hand pages we are not using back to Windows once the desktop is idle (fonts, decoders and
/// start-up allocations); they come back on demand. Keeps the resting footprint small.
fn trim_working_set() {
    use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    unsafe { let _ = EmptyWorkingSet(GetCurrentProcess()); }
}

/// Work area of a monitor in points, relative to its desktop window.
fn work_points(m: &Monitor, scale: f32) -> Rect {
    Rect::from_min_max(
        pos2((m.work.left - m.rect.left) as f32 / scale, (m.work.top - m.rect.top) as f32 / scale),
        pos2((m.work.right - m.rect.left) as f32 / scale, (m.work.bottom - m.rect.top) as f32 / scale),
    )
}

fn set_region(h: HWND, rects: Option<&[RECT]>) {
    unsafe {
        match rects {
            None => { SetWindowRgn(h, None, true); }
            Some(rs) => {
                let rgn = CreateRectRgn(0, 0, 0, 0);
                for r in rs {
                    let one = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                    CombineRgn(Some(rgn), Some(rgn), Some(one), RGN_OR);
                    let _ = DeleteObject(one.into());
                }
                // the window owns the region from here on
                SetWindowRgn(h, Some(rgn), true);
            }
        }
    }
}

pub fn apply_backdrop(hwnd: HWND, b: crate::config::Backdrop) {
    use windows::Win32::Graphics::Dwm::*;
    use crate::config::Backdrop;
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let t = match b { Backdrop::Mica => DWMSBT_MAINWINDOW, Backdrop::Acrylic => DWMSBT_TRANSIENTWINDOW, Backdrop::Solid => DWMSBT_NONE };
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &t as *const _ as _, 4);
        // true-black caption to match the suite
        let cap: u32 = 0x0000_0000;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);
    }
}

/// Folder or video file picker (Windows' own dialog).
fn pick(owner: Option<HWND>, folder: bool) -> Option<String> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        if folder { let _ = d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM); }
        else {
            let specs = [COMDLG_FILTERSPEC { pszName: w!("Videos"), pszSpec: w!("*.mp4;*.mov;*.mkv;*.webm;*.wmv;*.m4v;*.avi") }];
            let _ = d.SetFileTypes(&specs);
            let _ = d.SetOptions(FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
        }
        d.Show(owner).ok()?;
        let item = d.GetResult().ok()?;
        let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

/// First start: a useful One UI layout on the right of the primary monitor (Explorer's icons
/// stay on the left).
fn seed(cfg: &mut Config) {
    let mons = monitors();
    let Some(m) = mons.first() else { return };
    // the primary monitor's own scale (150 % on the Galaxy Book S), not the system DPI
    let scale = unsafe {
        let hm = MonitorFromPoint(POINT { x: m.rect.left, y: m.rect.top }, MONITOR_DEFAULTTOPRIMARY);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(hm, windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        dx.max(96) as f32 / 96.0
    };
    // right-hand column of the home-screen grid; Explorer's icons stay on the left
    let g = CellGrid::new(work_points(m, scale), cfg.density);
    let right = g.cols - 4;
    let mut id = 1;
    let mut add = |kind: Kind, c: i32, r: i32, w: u8, h: u8| {
        cfg.widgets.push(WidgetCfg { id, kind, cell: Some([c.max(0), r]), x: 0.0, y: 0.0, w, h, monitor: m.key.clone(), opts: Default::default(), home: None });
        id += 1;
    };
    add(Kind::Clock, right, 0, 4, 2);
    add(Kind::Weather, right, 2, 4, 2);
    // a PC without a battery starts with the system monitor in that place
    add(if power::read().percent.is_some() { Kind::Battery } else { Kind::System }, right, 4, 2, 2);
    add(Kind::Toggles, right + 2, 4, 2, 2);
    cfg.seeded = true;
    cfg.save();
}
