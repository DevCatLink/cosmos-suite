//! App state and behaviour: the Discord view, our title bar, hiding to the tray, notifications,
//! the unread badge, downloads, zoom, full screen, log out and updates. Lives on the UI thread; see
//! events.rs for why WebView2 callbacks reach it only through the queue.
use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use galaxy_update::controller::Exit;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::call::{self, Calls, Press, Seen};
use crate::check::Check;
use crate::config::{self, Settings, ZOOM_MAX, ZOOM_MIN};
use crate::events::{Cmd, Ev};
use crate::notify::{self, Badge, Tray};
use crate::perf::Perf;
use crate::policy;
use crate::recover::Recover;
use crate::sheet::{self, Act};
use crate::titlebar::{self, Hit, Renderer, TITLE_H, View};
use crate::util::{self, file_name};
use crate::web::{self, Web};

pub const TIMER_HINT: usize = 1;
/// Posted by Cosmos Update when a check/download finishes (refreshes the chip and the sheet).
pub const TIMER_UPDATE: usize = 2;
pub const TIMER_PERF: usize = 3;
/// No connection (e.g. started with Windows before the Wi-Fi was up): load Discord again.
const TIMER_RETRY: usize = 4;
/// Hidden for a while: time to let the runtime trim memory, unless a call is running.
const TIMER_TRIM: usize = 5;
const TRIM_AFTER_MS: u32 = 120_000;
/// The browser profile didn't answer before the first page load: load it anyway.
const TIMER_HOME: usize = 6;
/// The previous version's browser process is still closing: start WebView2 again.
const TIMER_ENV: usize = 7;
/// Tries of TIMER_ENV, 500 ms apart, before WebView2 is started without the Cosmos look.
const ENV_TRIES: u32 = 20;

/// The tray icon couldn't be added (right after signing in, Explorer may still be busy): try again.
const TIMER_TRAY: usize = 9;
/// A mention came in the background: Discord's notification for it should have arrived by now.
const TIMER_NOTIF: usize = 10;
const NOTIF_WAIT_MS: u32 = 3_000;
/// Right after loading, the page counts up to the mentions that were already there: those send no notification.
const TITLE_SETTLE: Duration = Duration::from_secs(30);
/// We say at most this often (and once per run) that Discord's own switch looks off.
const NOTIF_HINTS: u32 = 3;
/// `--check`: the page has had time to draw itself, or nothing came at all.
const TIMER_CHECK: usize = 8;
/// The next look at Discord's call buttons.
const TIMER_CALL: usize = 11;
const CHECK_DRAW_MS: u32 = 8_000;
pub const CHECK_LIMIT_MS: u32 = 60_000;

/// Wait before the n-th attempt to load the page or to add the tray icon again: 5, 10, 20, 40, then every 60 s.
fn retry_delay_ms(n: u32) -> u32 { (5_000 << n.min(4)).min(60_000) }

/// Tray menu item ids.
pub const MENU_OPEN: u32 = 1;
pub const MENU_AUTOSTART: u32 = 2;
pub const MENU_QUIT: u32 = 3;
pub const MENU_MUTE: u32 = 4;

thread_local! {
    /// What WM_NCHITTEST / WM_NCCALCSIZE need, readable while the App is borrowed: (full screen, update chip).
    pub static CHROME: Cell<(bool, bool)> = const { Cell::new((false, false)) };
}

pub enum Popup {
    /// The settings sheet under ⋯: anchor (screen px, its top-right corner) and what it shows.
    Sheet { right: i32, top: i32, model: sheet::Model },
    TrayMenu { x: i32, y: i32, autostart: bool, muted: bool },
    Error(String),
}

/// A notification Discord asked to show, kept so a toast click can be reported back to the page
/// (which then opens that chat). Only the page's tag is kept, never the text.
struct Notif { id: u64, tag: String, n: ICoreWebView2Notification }

pub struct App {
    pub hwnd: HWND,
    /// Size, position and maximized state, restored on the next start (apps/common/window_state).
    pub ws: galaxy_window_state::WindowState,
    pub cfg: Settings,
    /// Cosmos Update: the chip, the Updates row; installs on exit.
    pub upd: galaxy_update::Controller,
    /// Random per run: toast clicks from an earlier run are ignored.
    session: String,
    env: Option<ICoreWebView2Environment>,
    web: Option<Web>,
    native_notifs: bool,
    look_ok: bool,
    env_tries: u32,
    /// Discord has loaded once: the webview is shown instead of the skeleton.
    page_shown: bool,
    /// Log out: the profile is cleared once about:blank has loaded.
    pending_clear: bool,
    /// Attempts to load the page since the connection was missing; None = it isn't.
    offline: Option<u32>,
    browser_restarts: Vec<Instant>,
    recover: Recover,
    renderer: Option<Renderer>,
    pub dpi: u32,
    /// The window is on screen (false = hidden to the tray).
    pub visible: bool,
    minimized: bool,
    active: bool,
    /// Full screen (F11): the placement and style to go back to.
    fullscreen: Option<(WINDOWPLACEMENT, i32)>,
    unread: u32,
    /// The page plays sound (a call, a stream, a video).
    audio: bool,
    /// A call in the Now Bar (call.rs).
    calls: Calls,
    /// The camera was to be switched on for the Now Bar: the next look says whether it is.
    camera_asked: bool,
    /// Full screen was entered by the page (a stream or video), not with F11.
    page_fullscreen: bool,
    hover: Hit,
    pressed: Hit,
    tracking: bool,
    tracking_nc: bool,
    /// Started in the tray with a saved maximized window: the first show maximizes.
    start_max: bool,
    hint: Option<String>,
    tray: Tray,
    /// Failed attempts to add the tray icon.
    tray_tries: u32,
    badge: Badge,
    notifs: VecDeque<Notif>,
    next_id: u64,
    /// When the page was loaded last.
    loaded_at: Option<Instant>,
    notif_hinted: bool,
    downloads: VecDeque<(u64, PathBuf)>,
    confirm_logout: bool,
    sheet_closed_at: Option<Instant>,
    pub perf: Option<Perf>,
    quitting: bool,
    /// Set for `--check` (check.rs).
    pub check: Option<Check>,
    trim_waiting: bool,
    trimmed: bool,
}

impl App {
    pub fn new(hwnd: HWND, ws: galaxy_window_state::WindowState, cfg: Settings, perf: bool, visible: bool, start_max: bool) -> App {
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) }.max(96);
        let mut renderer = Renderer::new().ok();
        if let Some(r) = renderer.as_mut() { r.set_dpi(dpi); }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let session = format!("{:x}", (now as u64) ^ ((std::process::id() as u64) << 32));
        web::set_notifications(cfg.notifications);
        let mut app = App {
            hwnd, ws, cfg, session,
            upd: galaxy_update::Controller::new(util::APP, env!("CARGO_PKG_VERSION")),
            env: None, web: None, native_notifs: false, look_ok: true, env_tries: 0, page_shown: false, pending_clear: false, offline: None, browser_restarts: Vec::new(), recover: Recover::default(),
            renderer, dpi, visible, minimized: false, active: visible, fullscreen: None, unread: 0, audio: false, calls: Calls::new(), camera_asked: false, page_fullscreen: false,
            hover: Hit::None, pressed: Hit::None, tracking: false, tracking_nc: false, start_max, hint: None,
            tray: Tray::new(), tray_tries: 0, badge: Badge::new(), notifs: VecDeque::new(), next_id: 1, loaded_at: None, notif_hinted: false, downloads: VecDeque::new(),
            confirm_logout: false, sheet_closed_at: None, perf: perf.then(Perf::default), quitting: false,
            check: None, trim_waiting: false, trimmed: false,
        };
        let h = hwnd.0 as isize;
        app.upd.set_waker(move || unsafe {
            let _ = PostMessageW(Some(HWND(h as *mut _)), WM_TIMER, windows::Win32::Foundation::WPARAM(TIMER_UPDATE), windows::Win32::Foundation::LPARAM(0));
        });
        app.sync_chrome();
        app.update_tray();
        if app.perf.is_some() { unsafe { SetTimer(Some(hwnd), TIMER_PERF, 1000, None); } }
        app
    }

    // ---------- geometry ----------

    fn scale(&self) -> f32 { self.dpi as f32 / 96.0 }
    fn title_px(&self) -> i32 { if self.fullscreen.is_some() { 0 } else { (TITLE_H * self.scale()).round() as i32 } }
    fn client_px(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut rc); }
        (rc.right - rc.left, rc.bottom - rc.top)
    }
    fn width_dip(&self) -> f32 { self.client_px().0 as f32 / self.scale() }
    pub fn update_ready(&self) -> bool { self.upd.helper() && self.upd.ready().is_some() }
    pub fn is_fullscreen(&self) -> bool { self.fullscreen.is_some() }

    fn sync_chrome(&self) { CHROME.with(|c| c.set((self.fullscreen.is_some(), self.update_ready()))); }

    /// Minimum window size: server list, channels and chat stay usable from about 800 CSS px.
    pub fn min_size_px(&self) -> (i32, i32) {
        let s = self.scale();
        let w = (800.0 * self.cfg.zoom_pct as f32 / 100.0).clamp(560.0, 1100.0);
        ((w * s) as i32, (520.0 * s) as i32)
    }

    /// Webview below the title bar; shown once the page has loaded and while the window is on screen.
    /// Minimized and scaling are asked from Windows: their messages are missed when the App itself changed
    /// the window (`Ev::Layout` follows then).
    pub fn apply_layout(&mut self) {
        self.minimized = unsafe { IsIconic(self.hwnd) }.as_bool();
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(self.hwnd) }.max(96);
        if dpi != self.dpi { self.set_dpi(dpi); }
        let (w, h) = self.client_px();
        let on_screen = self.visible && !self.minimized;
        if let Some(web) = &self.web {
            // a minimized window has no client area: keep the page's size, so it isn't laid out twice for nothing
            if !self.minimized { web.set_bounds(RECT { left: 0, top: self.title_px(), right: w, bottom: h }); }
            web.set_visible(self.page_shown && on_screen);
        }
        if on_screen { self.stop_trim(); } else if !self.trim_waiting && self.web.is_some() {
            self.trim_waiting = true;
            unsafe { SetTimer(Some(self.hwnd), TIMER_TRIM, TRIM_AFTER_MS, None); }
        }
        if let (Some(r), false) = (self.renderer.as_mut(), self.minimized) { r.resize(self.hwnd); }
        self.invalidate();
    }

    /// Back on screen: full speed again.
    fn stop_trim(&mut self) {
        self.trim_waiting = false;
        unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_TRIM); }
        if std::mem::take(&mut self.trimmed) && let Some(w) = &self.web { w.set_low_memory(false); }
    }

    pub fn invalidate(&self) { unsafe { let _ = InvalidateRect(Some(self.hwnd), None, false); } }

    pub fn focus_page(&self) {
        if let (Some(w), true) = (&self.web, self.page_shown && self.visible) { w.focus(); }
    }

    fn show_hint(&mut self, text: String) {
        self.hint = Some(text);
        unsafe { SetTimer(Some(self.hwnd), TIMER_HINT, 2600, None); }
        self.invalidate();
    }

    // ---------- window: show, hide to tray, quit, full screen ----------

    /// Not in full screen: its size isn't the window's own, which was saved on entering it.
    fn save_window(&self) {
        if self.visible && self.fullscreen.is_none() { self.ws.save_now(); }
    }

    pub fn show_window(&mut self) {
        unsafe {
            if !self.visible {
                self.visible = true;
                let _ = ShowWindow(self.hwnd, if std::mem::take(&mut self.start_max) { SW_SHOWMAXIMIZED } else { SW_SHOW });
            }
            if IsIconic(self.hwnd).as_bool() { let _ = ShowWindow(self.hwnd, SW_RESTORE); }
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.upd.tick(); // an update may have been downloaded meanwhile
        self.sync_chrome();
        self.apply_layout();
        self.badge.forget();
        self.badge.set(self.hwnd, self.unread);
        self.focus_page();
    }

    /// Hide to the tray: Discord keeps running (no suspend), so calls, messages and notifications go on.
    pub fn hide_window(&mut self) {
        sheet::close();
        self.save_window();
        unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
        self.visible = false;
        self.apply_layout();
        if !self.cfg.tray_hint_shown {
            self.cfg.tray_hint_shown = true;
            config::save(&self.cfg);
            notify::show_info(&self.session, "Cosmos Lounge is still running",
                "Calls and messages go on. Open it from the tray icon; quit with Ctrl+Q or from the tray menu.");
        }
    }

    /// The window's close button, Alt+F4, the taskbar's Close.
    pub fn close_request(&mut self) {
        if self.cfg.close_to_tray && !self.quitting { self.hide_window(); } else { self.quit(); }
    }

    pub fn quit(&mut self) {
        if self.quitting { return; }
        self.quitting = true;
        sheet::close();
        self.calls.end();
        if self.fullscreen.is_some() && self.visible { self.toggle_fullscreen(); }
        config::save(&self.cfg);
        self.save_window();
        self.tray.update(self.hwnd, false, 0);
        if let Some(w) = self.web.take() { w.close(); }
        self.upd.on_exit(&[]); // install a downloaded update once we've exited (restart if asked)
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }

    /// Session end: keep what we know, the process is about to be ended.
    pub fn end_session(&mut self) {
        self.calls.end();
        config::save(&self.cfg);
        self.save_window();
    }

    pub fn toggle_fullscreen(&mut self) {
        unsafe {
            match self.fullscreen.take() {
                Some((wp, style)) => {
                    self.sync_chrome();
                    SetWindowLongW(self.hwnd, GWL_STYLE, style);
                    let _ = SetWindowPlacement(self.hwnd, &wp);
                    let _ = SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER);
                }
                None => {
                    if !self.visible { return; }
                    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    if GetWindowPlacement(self.hwnd, &mut wp).is_err() { return; }
                    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    if !GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return; }
                    let style = GetWindowLongW(self.hwnd, GWL_STYLE);
                    self.ws.save_now();
                    self.fullscreen = Some((wp, style));
                    self.sync_chrome();
                    sheet::close();
                    SetWindowLongW(self.hwnd, GWL_STYLE, (style & !(WS_OVERLAPPEDWINDOW.0 as i32)) | WS_POPUP.0 as i32);
                    let r = mi.rcMonitor;
                    let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
                }
            }
        }
        self.apply_layout();
        self.focus_page();
    }

    // ---------- settings ----------

    fn set_zoom(&mut self, pct: u32) {
        let pct = pct.clamp(ZOOM_MIN, ZOOM_MAX);
        if pct == self.cfg.zoom_pct { return; }
        self.cfg.zoom_pct = pct;
        if let Some(w) = &self.web { w.set_zoom(pct); }
        config::save(&self.cfg);
        self.show_hint(format!("Zoom {pct} %"));
        self.refresh_sheet();
    }

    /// Cosmos Settings (or another copy of us) changed settings.json: take it over.
    pub fn reload_settings(&mut self) {
        let new = config::load();
        if new == self.cfg { return; }
        let zoom = new.zoom_pct != self.cfg.zoom_pct;
        let look = new.galaxy_look != self.cfg.galaxy_look;
        self.cfg = new;
        if look { self.apply_look(); }
        self.apply_notifications();
        if zoom && let Some(w) = &self.web { w.set_zoom(self.cfg.zoom_pct); }
        self.update_tray();
        self.refresh_sheet();
    }

    /// Before the first page load there is nothing to do: `open_home` takes the setting from here.
    fn apply_look(&self) {
        if let (Some(w), true) = (&self.web, self.page_shown) { w.switch_look(self.cfg.galaxy_look); }
    }

    /// Silences everything the app plays (not the microphone). For this run only.
    fn toggle_mute(&mut self) {
        let Some(w) = &self.web else { return };
        let on = !w.muted();
        w.set_muted(on);
        self.show_hint(if on { "Sound is off" } else { "Sound is on" }.into());
    }

    pub fn muted(&self) -> bool { self.web.as_ref().is_some_and(|w| w.muted()) }

    fn open_home(&self) {
        let Some(w) = &self.web else { return };
        w.open_home(self.cfg.galaxy_look);
        unsafe { SetTimer(Some(self.hwnd), TIMER_HOME, 5000, None); }
    }

    fn apply_notifications(&self) {
        web::set_notifications(self.cfg.notifications);
        if let Some(w) = &self.web { w.set_notification_permission(|| {}); }
    }

    pub fn sheet_model(&self) -> sheet::Model {
        let (ok, line) = self.upd.status_line();
        sheet::Model {
            close_to_tray: self.cfg.close_to_tray,
            autostart: config::autostart_enabled(),
            notifications: self.cfg.notifications,
            native_notifications: self.native_notifs || self.web.is_none(),
            notif_setup: self.notif_setup(),
            galaxy_look: self.cfg.galaxy_look,
            look_ok: self.look_ok,
            zoom: self.cfg.zoom_pct,
            upd_line: line, upd_ok: ok,
            upd_busy: self.upd.busy().0.is_some_and(|b| !b.is_empty()),
            upd_ready: self.upd.ready().map(|r| r.version.clone()),
            upd_helper: self.upd.helper(),
            confirm_logout: self.confirm_logout,
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    /// The tray icon as the settings and the unread count say. A window hidden in the tray can't be reached
    /// without the icon, so adding it is tried until it works.
    fn update_tray(&mut self) {
        self.tray.update(self.hwnd, self.cfg.close_to_tray, self.unread);
        if self.cfg.close_to_tray && !self.tray.added() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_TRAY, retry_delay_ms(self.tray_tries), None); }
            self.tray_tries += 1;
        } else {
            self.tray_tries = 0;
        }
    }

    fn refresh_sheet(&self) { if sheet::is_open() { sheet::update(self.sheet_model()); } }

    /// ⋯ was clicked: open the sheet (or close it if it's open). A click on ⋯ while the sheet is open
    /// first deactivates (closes) it, so don't reopen right away.
    pub fn sheet_popup(&mut self) -> Option<Popup> {
        if sheet::is_open() { sheet::close(); return None; }
        if self.sheet_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) { return None; }
        self.confirm_logout = false;
        self.upd.tick();
        self.sync_chrome();
        let l = titlebar::layout(self.width_dip(), self.update_ready());
        let s = self.scale();
        let mut pt = POINT { x: ((l.more.x + l.more.w) * s).round() as i32, y: ((TITLE_H + 4.0) * s).round() as i32 };
        unsafe { let _ = ClientToScreen(self.hwnd, &mut pt); }
        Some(Popup::Sheet { right: pt.x, top: pt.y, model: self.sheet_model() })
    }

    fn on_sheet(&mut self, act: Act) -> Option<Popup> {
        match act {
            Act::CloseToTray => {
                self.cfg.close_to_tray = !self.cfg.close_to_tray;
                config::save(&self.cfg);
                self.update_tray();
            }
            Act::Autostart => config::set_autostart(!config::autostart_enabled()),
            Act::Notifications => {
                self.cfg.notifications = !self.cfg.notifications;
                self.apply_notifications();
                config::save(&self.cfg);
            }
            Act::NotifSettings => {
                sheet::close();
                self.open_notif_settings();
                return None;
            }
            Act::GalaxyLook => {
                self.cfg.galaxy_look = !self.cfg.galaxy_look;
                config::save(&self.cfg);
                self.apply_look();
            }
            Act::ZoomIn => self.set_zoom(self.cfg.zoom_pct + 10),
            Act::ZoomOut => self.set_zoom(self.cfg.zoom_pct.saturating_sub(10)),
            Act::ZoomReset => self.set_zoom(100),
            Act::CheckUpdates => self.upd.check_now(),
            Act::RestartToUpdate => { if self.upd.request(Exit::RestartToUpdate) { self.quit(); return None; } }
            Act::AskLogout => self.confirm_logout = true,
            Act::CancelLogout => self.confirm_logout = false,
            Act::Logout => {
                self.confirm_logout = false;
                sheet::close();
                self.log_out();
                return None;
            }
            Act::Close => { sheet::close(); return None; }
        }
        self.refresh_sheet();
        None
    }

    /// Remove the sign-in from this PC: leave the page, then clear the whole WebView2 profile.
    fn log_out(&mut self) {
        self.stop_retry();
        match &self.web {
            Some(w) => { self.pending_clear = true; w.navigate("about:blank"); }
            None => self.show_hint("Discord isn't loaded yet".into()),
        }
    }

    fn stop_retry(&mut self) {
        if self.offline.take().is_some() { unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_RETRY); } }
    }

    // ---------- events ----------

    pub fn handle(&mut self, ev: Ev) -> Option<Popup> {
        match ev {
            Ev::EnvReady(res) => match res {
                Ok(env) => {
                    if let Err(e) = web::create_controller(&env, self.hwnd) { return self.start_failed(e); }
                    self.env = Some(env);
                }
                Err(e) => return self.start_failed(e),
            },
            Ev::CtlReady(res) => match res.and_then(|ctl| Ok(Web { wv: unsafe { ctl.CoreWebView2()? }, ctl })) {
                Ok(w) => {
                    match web::setup(&w, self.cfg.zoom_pct) {
                        Ok(native) => self.native_notifs = native,
                        Err(e) => return Some(self.engine_error(&e.to_string())),
                    }
                    self.env_tries = 0;
                    if policy::own_page() && let Some(c) = &self.check { w.serve_check_page(&c.page_dir()); }
                    self.web = Some(w);
                    self.open_home();
                    self.apply_layout();
                }
                Err(e) => return self.start_failed(e),
            },
            Ev::LookDone(ok) => { self.look_ok = ok; self.refresh_sheet(); }
            Ev::Title(t) => {
                let n = util::unread_from_title(&t);
                if n != self.unread {
                    if n > self.unread { self.mentioned(); }
                    self.unread = n;
                    self.badge.set(self.hwnd, n);
                    self.update_tray();
                    self.invalidate();
                }
            }
            Ev::NavDone(offline) => {
                self.loaded_at = Some(Instant::now());
                if let Some(c) = self.check.as_mut() {
                    if c.first_page_ms.is_none() && !offline { c.first_page_ms = Some(c.started.elapsed().as_millis()); }
                    self.page_shown = true;
                    if let Some(w) = &self.web { w.set_visible(true); }
                    self.start_check_timer(CHECK_DRAW_MS);
                    return None;
                }
                if self.pending_clear {
                    self.pending_clear = false;
                    if !self.web.as_ref().is_some_and(|w| w.clear_profile()) {
                        self.show_hint("Couldn't sign out: WebView2 is too old".into());
                        if let Some(w) = &self.web { w.navigate(policy::home()); }
                    }
                } else if offline {
                    let n = self.offline.unwrap_or(0);
                    self.offline = Some(n + 1);
                    unsafe { SetTimer(Some(self.hwnd), TIMER_RETRY, retry_delay_ms(n), None); }
                    self.invalidate(); // the skeleton says so
                } else if !self.page_shown {
                    // shown even when the load failed: WebView2's own error page then says why
                    self.stop_retry();
                    self.page_shown = true;
                    if let Some(p) = self.perf.as_mut() { p.page_ready(); }
                    self.apply_layout();
                    if self.active { self.focus_page(); }
                } else {
                    self.stop_retry();
                }
            }
            Ev::Notification(n) => self.on_notification(n),
            Ev::NotifClosed(id) => {
                if let Some(i) = self.notifs.iter().position(|x| x.id == id) { self.notifs.remove(i); }
                notify::remove_message(id);
            }
            Ev::Downloaded(path) => {
                let id = self.next_id;
                self.next_id += 1;
                let p = PathBuf::from(&path);
                let name = file_name(&path);
                notify::show_download(&self.session, id, &name, !util::is_runnable(&p), util::can_share());
                self.downloads.push_back((id, p));
                while self.downloads.len() > 50 { self.downloads.pop_front(); }
                self.show_hint(format!("Saved {name}"));
            }
            Ev::DownloadFailed(path) => self.show_hint(format!("Download failed: {}", file_name(&path))),
            Ev::RendererGone { hung } => {
                let now = Instant::now();
                if if hung { self.recover.hanging(now) } else { self.recover.crashed(now) } {
                    if let Some(w) = &self.web { w.reload(); }
                    self.show_hint("Discord stopped working and was reloaded".into());
                } else if !hung {
                    self.show_hint("Discord keeps stopping. Ctrl+R loads it again".into());
                }
            }
            Ev::BrowserGone => return self.restart_browser(),
            Ev::Checked(picture) => self.finish_check(picture),
            Ev::Hint(t) => self.show_hint(t),
            Ev::Audio(on) => {
                self.audio = on;
                if on { self.watch_calls(call::LOOK_MS); }
                // a call starts while trimmed: no trimming until it is quiet again
                if on && self.trimmed {
                    self.stop_trim();
                    self.apply_layout();
                }
            }
            Ev::Call { seen, press } => self.call_seen(seen, press),
            Ev::PageFullscreen(on) => {
                // a stream or video fills the screen; leaving it goes back unless F11 was on before
                if on && self.fullscreen.is_none() { self.page_fullscreen = true; self.toggle_fullscreen(); }
                else if !on && std::mem::take(&mut self.page_fullscreen) && self.fullscreen.is_some() { self.toggle_fullscreen(); }
            }
            Ev::Cmd(c) => return self.run_cmd(c),
            Ev::Args(a) => self.handle_args(&a),
            Ev::Menu(id) => match id {
                MENU_OPEN => self.show_window(),
                MENU_AUTOSTART => { config::set_autostart(!config::autostart_enabled()); self.refresh_sheet(); }
                MENU_MUTE => self.toggle_mute(),
                MENU_QUIT => self.quit(),
                _ => {}
            },
            Ev::Sheet(a) => return self.on_sheet(a),
            Ev::SheetClosed => { self.sheet_closed_at = Some(Instant::now()); self.confirm_logout = false; self.invalidate(); }
            Ev::Close => self.close_request(),
            Ev::Cleared(ok) => {
                // nothing of the old session may stay: queued notifications, toasts, the badge
                self.notifs.clear();
                notify::clear_all();
                self.unread = 0;
                // Discord's own switch went with its data
                self.cfg.discord_notified = false;
                self.cfg.notif_hints = 0;
                self.notif_hinted = false;
                config::save(&self.cfg);
                self.badge.set(self.hwnd, 0);
                self.update_tray();
                self.open_home();
                self.show_hint(if ok { "Signed out on this PC" } else { "Couldn't remove everything. Please sign out again" }.into());
            }
            Ev::WindowActive(a) => {
                if a != self.active { self.active = a; self.invalidate(); }
            }
            Ev::Layout => { self.window_changed(); self.apply_layout(); }
            Ev::FocusPage => self.focus_page(),
        }
        None
    }

    pub fn start_check_timer(&self, ms: u32) { unsafe { SetTimer(Some(self.hwnd), TIMER_CHECK, ms, None); } }

    fn finish_check(&mut self, picture: bool) {
        let Some(c) = self.check.take() else { return };
        let page = self.web.as_ref().map(|w| w.address()).unwrap_or_default();
        c.write(serde_json::json!({
            "webview2": self.env.as_ref().map(web::runtime_version),
            "page_loaded": c.first_page_ms.is_some(),
            "page": page,
            "galaxy_look": self.look_ok,
            "own_notifications": self.native_notifs,
            "screen_sharing": self.web.as_ref().is_some_and(|w| w.can_share_screen()),
            "picture": picture,
        }));
        if let Some(w) = self.web.take() { w.close(); }
        unsafe { let _ = DestroyWindow(self.hwnd); }
    }

    fn engine_error(&self, detail: &str) -> Popup {
        if let Some(c) = &self.check { c.write(serde_json::json!({ "error": detail })); std::process::exit(1); }
        Popup::Error(format!(
            "Cosmos Lounge could not start Microsoft Edge WebView2, which shows Discord.\n\n\
             It is part of Windows 11; if it was removed, install the \"Evergreen\" WebView2 Runtime ({}) from Microsoft.\n\nDetails: {detail}",
            if cfg!(target_arch = "x86_64") { "x64" } else { "ARM64" }))
    }

    /// WebView2 can't start while a browser process with other options runs on the same profile. That
    /// happens for a moment after an update from a version without the Cosmos look: wait for it to end.
    /// If it stays, start with its options, so Discord works without the look.
    fn start_failed(&mut self, e: windows::core::Error) -> Option<Popup> {
        if !web::is_options_mismatch(&e) || self.env_tries > ENV_TRIES { return Some(self.engine_error(&e.to_string())); }
        self.env = None;
        self.env_tries += 1;
        unsafe { SetTimer(Some(self.hwnd), TIMER_ENV, 500, None); }
        None
    }

    /// The WebView2 browser process died (runtime update, crash): start a new one. Gives up after three
    /// restarts within a minute.
    fn restart_browser(&mut self) -> Option<Popup> {
        self.browser_restarts.retain(|t| t.elapsed() < Duration::from_secs(60));
        if self.browser_restarts.len() >= 3 { return Some(self.engine_error("the browser process keeps stopping")); }
        self.browser_restarts.push(Instant::now());
        if let Some(w) = self.web.take() { w.close(); }
        self.calls.end();
        self.env = None;
        self.stop_retry();
        self.page_shown = false;
        self.audio = false;
        self.trimmed = false;
        self.trim_waiting = false;
        if std::mem::take(&mut self.page_fullscreen) && self.fullscreen.is_some() { self.toggle_fullscreen(); }
        self.pending_clear = false;
        self.notifs.clear();
        self.invalidate();
        if let Err(e) = web::create_env(true) { return Some(self.engine_error(&e.to_string())); }
        None
    }

    /// Notifications are on here, but Discord never sent one: its own switch is probably still off.
    fn notif_setup(&self) -> bool { self.cfg.notifications && !self.cfg.discord_notified && self.web.as_ref().is_some_and(|w| w.signed_in()) }

    fn may_hint_notifs(&self) -> bool { !self.notif_hinted && self.cfg.notif_hints < NOTIF_HINTS && self.check.is_none() && self.notif_setup() }

    /// The number of mentions went up. In the background Discord also sends a notification then, unless they
    /// are switched off there; the page can't be asked, so wait a moment and see.
    fn mentioned(&self) {
        let away = !self.visible || self.minimized || !self.active;
        if away && self.loaded_at.is_some_and(|t| t.elapsed() > TITLE_SETTLE) && self.may_hint_notifs() {
            unsafe { SetTimer(Some(self.hwnd), TIMER_NOTIF, NOTIF_WAIT_MS, None); }
        }
    }

    /// Discord's page with the switch "Desktop Notifications". Loading it would end a call.
    fn open_notif_settings(&mut self) {
        match &self.web {
            Some(w) if !self.audio && !self.calls.on() => { w.navigate(policy::NOTIF_SETTINGS); self.focus_page(); }
            _ => self.show_hint("In Discord: User Settings > Notifications > Desktop Notifications".into()),
        }
    }

    fn on_notification(&mut self, n: ICoreWebView2Notification) {
        if !self.cfg.discord_notified && self.check.is_none() {
            self.cfg.discord_notified = true;
            config::save(&self.cfg);
            self.refresh_sheet();
        }
        if !self.cfg.notifications {
            unsafe { let _ = n.ReportClosed(); }
            return;
        }
        let (title, body, tag, silent) = web::notification_fields(&n);
        // the page re-used a tag: the new notification replaces the old one (web notification rules)
        if !tag.is_empty()
            && let Some(i) = self.notifs.iter().position(|x| x.tag == tag)
                && let Some(old) = self.notifs.remove(i) { notify::remove_message(old.id); }
        let id = self.next_id;
        self.next_id += 1;
        web::on_notification_closed(&n, id);
        let shown = notify::show_message(&self.session, id, &title, &body, silent)
            || self.tray.balloon(self.hwnd, &title, &body); // toasts unavailable: at least a tray balloon
        if let Some(c) = self.check.as_mut() { c.toast = Some(shown); }
        if shown {
            unsafe { let _ = n.ReportShown(); }
            self.notifs.push_back(Notif { id, tag, n });
            while self.notifs.len() > 64 { self.notifs.pop_front(); }
        } else {
            unsafe { let _ = n.ReportClosed(); }
        }
        // title and body are dropped here: never stored or logged
    }

    pub fn run_cmd(&mut self, c: Cmd) -> Option<Popup> {
        match c {
            Cmd::Hide => {
                if self.cfg.close_to_tray { self.hide_window(); } else { unsafe { let _ = ShowWindow(self.hwnd, SW_MINIMIZE); } }
            }
            Cmd::Quit => self.quit(),
            Cmd::Fullscreen => self.toggle_fullscreen(),
            Cmd::ZoomIn => self.set_zoom(self.cfg.zoom_pct + 10),
            Cmd::ZoomOut => self.set_zoom(self.cfg.zoom_pct.saturating_sub(10)),
            Cmd::ZoomReset => self.set_zoom(100),
            Cmd::Reload => { if let Some(w) = &self.web { w.reload(); } }
        }
        None
    }

    /// Looks for a call from now on, first after `ms`.
    fn watch_calls(&mut self, ms: u32) {
        if self.check.is_some() { return; }
        self.calls.heard();
        unsafe { SetTimer(Some(self.hwnd), TIMER_CALL, ms, None); }
    }

    /// A button of the call in the Now Bar.
    fn live_action(&mut self, action: &str) {
        let press = Press::from_action(action);
        // what to share is picked in Lounge's window, and the browser asks only while it can be seen
        if let Some(Press::Screen(_)) = press { self.show_window(); }
        match (press, &self.web) {
            (Some(p), Some(w)) if w.on_discord() => w.call_buttons(Some(p)),
            _ => self.show_window(),
        }
    }

    /// What Discord's call buttons say. `press`: one was to be pressed for the Now Bar.
    fn call_seen(&mut self, seen: Option<Seen>, press: Option<Press>) {
        let Some(press) = press else {
            // Discord wants to show a preview of the camera first: that is confirmed in its window
            if std::mem::take(&mut self.camera_asked) && seen.as_ref().is_some_and(|s| s.camera == Some(false)) { self.show_window(); }
            return self.calls.look(seen);
        };
        // Discord redraws its buttons a moment after the click
        self.watch_calls(call::SOON_MS);
        self.camera_asked = press == Press::Camera(true);
        if seen.is_some_and(|s| s.pressed) {
            if press == Press::HangUp { self.calls.hung_up(); }
        } else {
            self.show_window();
            self.show_hint("Discord's button wasn't there. Please use it here".into());
        }
    }

    /// A second launch: toast clicks (`galaxylounge:` URLs) or just starting the app again.
    pub fn handle_args(&mut self, args: &[String]) {
        if let [flag, id, action, ..] = args && flag == call::FLAG {
            if id == call::ID { self.live_action(action); }
            return;
        }
        let mut acted = false;
        for a in args {
            if a == notify::TEST_FLAG {
                notify::show_info(&self.session, "Test notification", "Notifications from Cosmos Lounge work.");
                acted = true;
                continue;
            }
            let Some((verb, id)) = notify::parse_action(a, &self.session) else {
                if a.starts_with(notify::PROTOCOL) { self.show_window(); acted = true; } // an old toast: just open
                continue;
            };
            acted = true;
            match verb.as_str() {
                "notif" => {
                    self.show_window();
                    if let Some(x) = self.notifs.iter().find(|x| x.id == id) { unsafe { let _ = x.n.ReportClicked(); } }
                }
                "notif-settings" => { self.show_window(); self.open_notif_settings(); }
                "open" => {
                    // only files this run downloaded, and never programs
                    if let Some((_, p)) = self.downloads.iter().find(|(i, _)| *i == id)
                        && p.is_file() && !util::is_runnable(p) { util::open_file(p); }
                }
                "show" => { if let Some((_, p)) = self.downloads.iter().find(|(i, _)| *i == id) { util::reveal(p); } }
                "share" => {
                    if let Some((_, p)) = self.downloads.iter().find(|(i, _)| *i == id) && p.is_file() { util::share(p); }
                }
                _ => self.show_window(),
            }
        }
        if !acted && !args.iter().any(|a| a == "--background") { self.show_window(); }
    }

    pub fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_HINT => { unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_HINT); } self.hint = None; self.invalidate(); }
            TIMER_RETRY => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_RETRY); }
                if let Some(w) = &self.web { w.navigate(policy::home()); }
            }
            TIMER_HOME => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_HOME); }
                if let Some(w) = &self.web { w.open_home_now(); }
            }
            TIMER_ENV => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_ENV); }
                if let Err(e) = web::create_env(self.env_tries <= ENV_TRIES) { web::post_start_error(e); }
            }
            TIMER_NOTIF => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_NOTIF); }
                if self.may_hint_notifs() && notify::show_switch_hint(&self.session) {
                    self.notif_hinted = true;
                    self.cfg.notif_hints += 1;
                    config::save(&self.cfg);
                }
            }
            TIMER_TRAY => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_TRAY); }
                self.update_tray();
            }
            TIMER_TRIM => {
                // the timer goes on while a call or stream is heard, and tries again later
                if let (false, Some(w)) = (self.audio || self.calls.on(), &self.web) {
                    w.set_low_memory(true);
                    self.trimmed = true;
                    self.trim_waiting = false;
                    unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_TRIM); }
                }
            }
            TIMER_CALL => {
                if self.audio { self.calls.heard(); }
                if self.calls.watching() { unsafe { SetTimer(Some(self.hwnd), TIMER_CALL, call::LOOK_MS, None); } } else { unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_CALL); } }
                match &self.web {
                    Some(w) if w.on_discord() => w.call_buttons(None),
                    _ => self.calls.look(None),
                }
            }
            TIMER_CHECK => {
                unsafe { let _ = KillTimer(Some(self.hwnd), TIMER_CHECK); }
                let path = self.check.as_ref().map(|c| c.picture());
                let asked = match (&self.web, path) {
                    (Some(w), Some(p)) if self.page_shown => w.capture(&p, |ok| crate::events::post(Ev::Checked(ok))).is_ok(),
                    _ => false,
                };
                if !asked { self.finish_check(false); }
            }
            TIMER_UPDATE => {
                self.upd.tick();
                self.sync_chrome();
                self.refresh_sheet();
                self.invalidate();
            }
            TIMER_PERF => {
                let pids = self.env.as_ref().map(web::process_ids).unwrap_or_default();
                let hidden = !self.visible || self.minimized;
                let unread = self.unread;
                if let Some(p) = self.perf.as_mut() { p.tick(hidden, unread, &pids); }
            }
            _ => {}
        }
    }

    // ---------- Explorer restarts ----------

    pub fn taskbar_created(&mut self) {
        self.tray.forget();
        self.update_tray();
    }

    pub fn taskbar_button_created(&mut self) {
        self.badge.forget();
        self.badge.set(self.hwnd, self.unread);
    }

    // ---------- mouse on our title bar ----------

    fn set_hover(&mut self, h: Hit) {
        if h != self.hover { self.hover = h; self.invalidate(); }
    }

    /// Client-area mouse (⋯ and the update chip are client; caption buttons are non-client).
    pub fn mouse_move(&mut self, px: i32, py: i32) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe { let _ = TrackMouseEvent(&mut tme); }
            self.tracking = true;
        }
        let s = self.scale();
        let h = match titlebar::hit(self.width_dip(), self.update_ready(), px as f32 / s, py as f32 / s) {
            h @ (Hit::More | Hit::Update) => h,
            _ => Hit::None,
        };
        self.set_hover(h);
    }

    pub fn mouse_leave(&mut self) { self.tracking = false; if matches!(self.hover, Hit::More | Hit::Update) { self.set_hover(Hit::None); } }

    pub fn mouse_down(&mut self, px: i32, py: i32) -> Option<Popup> {
        if self.fullscreen.is_some() { return None; }
        let s = self.scale();
        match titlebar::hit(self.width_dip(), self.update_ready(), px as f32 / s, py as f32 / s) {
            Hit::More => self.sheet_popup(),
            Hit::Update => {
                if self.upd.request(Exit::RestartToUpdate) { self.quit(); }
                None
            }
            _ => None,
        }
    }

    /// Non-client mouse over the caption buttons (WM_NCMOUSEMOVE with the hit-test code).
    pub fn nc_hover(&mut self, h: Hit) {
        if !self.tracking_nc {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe { let _ = TrackMouseEvent(&mut tme); }
            self.tracking_nc = true;
        }
        if h != self.pressed { self.pressed = Hit::None; }
        self.set_hover(h);
    }

    pub fn nc_leave(&mut self) {
        self.tracking_nc = false;
        self.pressed = Hit::None;
        if matches!(self.hover, Hit::Min | Hit::Max | Hit::Close) { self.set_hover(Hit::None); }
    }

    pub fn nc_down(&mut self, h: Hit) { self.pressed = h; self.invalidate(); }

    /// Released over a caption button: act if it was pressed there.
    pub fn nc_up(&mut self, h: Hit) {
        let was = std::mem::replace(&mut self.pressed, Hit::None);
        self.invalidate();
        if was != h { return; }
        unsafe {
            match h {
                Hit::Min => { let _ = ShowWindow(self.hwnd, SW_MINIMIZE); }
                Hit::Max => { let _ = ShowWindow(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
                Hit::Close => { let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, Default::default(), Default::default()); }
                _ => {}
            }
        }
    }

    // ---------- window messages ----------

    /// Remember the new size and position (saved a second later).
    fn window_changed(&self) {
        if self.visible && self.fullscreen.is_none() { self.ws.changed(); }
    }

    pub fn on_size(&mut self) {
        self.window_changed();
        self.apply_layout();
    }

    pub fn on_move(&self) {
        self.window_changed();
        if let Some(w) = &self.web { w.parent_moved(); }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi;
        if let Some(r) = self.renderer.as_mut() { r.set_dpi(dpi); }
    }

    pub fn paint(&mut self) {
        let t0 = Instant::now();
        let skeleton = (!self.page_shown).then_some(if self.offline.is_some() { "No internet connection. Trying again…" } else if self.web.is_some() { "Connecting to Discord…" } else { "Starting…" });
        let view = View {
            title_bar: self.fullscreen.is_none(),
            active: self.active,
            maximized: unsafe { IsZoomed(self.hwnd).as_bool() },
            unread: self.unread,
            hover: self.hover,
            pressed: self.pressed,
            update_ready: self.update_ready(),
            sheet_open: sheet::is_open(),
            hint: self.hint.as_deref(),
            skeleton,
        };
        if let Some(r) = self.renderer.as_mut() { let _ = r.paint(self.hwnd, &view); }
        if let Some(p) = self.perf.as_mut() { p.frame(t0.elapsed().as_secs_f64() * 1000.0); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_backoff() {
        let d: Vec<u32> = (0..7).map(retry_delay_ms).collect();
        assert_eq!(d, [5_000, 10_000, 20_000, 40_000, 60_000, 60_000, 60_000]);
    }
}
