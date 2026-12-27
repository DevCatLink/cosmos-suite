//! Cosmos Mail — a fast native e-mail client for Windows 11 (ARM laptops and x64 PCs), part of Cosmos Suite.
//! IMAP/SMTP in pure Rust (rustls), local SQLite cache with full-text search,
//! push via IMAP IDLE, egui UI on Direct3D 11 that only redraws when something changes.

#![windows_subsystem = "windows"]

mod app;
mod images;
mod keymap;
mod log;
mod mail;
mod notify;
mod perf;
#[allow(dead_code)] // shared with Cosmos Gallery verbatim
mod shortcuts;
mod sys;
mod ui;

use galaxy_power as power;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;

use app::App;
use mail::store::Scope;
use galaxy_gfx::{Gfx, Options, painter::Painter};

/// Set by the network-change callback (another thread); the UI thread reacts in `App::pump`.
pub static NET_CHANGED: AtomicBool = AtomicBool::new(false);


/// The view to reopen next time (apps/common/window_state view store, `view.json`).
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
struct View { scope: String }

struct Runtime {
    view: galaxy_window_state::view::Store<View>,
    view_scope: Scope,
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied: Option<(app::Backdrop, usize)>,
    /// None while the graphics device is gone (driver update or reset), until a new one works.
    gfx: Option<(Gfx, Painter)>,
    wake: Arc<dyn Fn() + Send + Sync>,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    next_repaint: Option<Instant>,
    last_look_check: Instant,
}

/// A fresh egui context for the window: fonts, theme and "repaint now" wake-ups.
fn new_egui(window: &Window, wake: &Arc<dyn Fn() + Send + Sync>) -> (egui::Context, egui_winit::State) {
    let egui = egui::Context::default();
    ui::apply_theme(&egui);
    let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, window, Some(window.scale_factor() as f32), None, Some(8192));
    // Only "now" wakes the loop. A delayed repaint (cursor blink, toast) is asked for during a frame, and
    // `frame` turns it into a timer; waking for it here would redraw nonstop while it's pending.
    let wake = wake.clone();
    egui.set_request_repaint_callback(move |i| if i.delay.is_zero() { wake(); });
    (egui, state)
}

/// `again`: the last device was lost.
fn new_gfx(hwnd: HWND, window: &Window, wake: &Arc<dyn Fn() + Send + Sync>, again: bool) -> Result<(Gfx, Painter), String> {
    let size = window.inner_size();
    galaxy_gfx::shader_cache::init(crate::mail::data_dir().join("shaders"));
    let make = if again { Gfx::again } else { Gfx::new };
    let mut gfx = make(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
    let painter = Painter::new(&gfx.device)?;
    let wake = wake.clone();
    gfx.watch(move || wake());
    Ok((gfx, painter))
}

static UPD_MARK: std::sync::Once = std::sync::Once::new();

struct Handler {
    rt: Option<Runtime>,
    error: Option<String>,
    proxy: EventLoopProxy<()>,
    started: Instant,
    background: bool,
    args: Vec<String>,
}

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, proxy: EventLoopProxy<()>, started: Instant, background: bool, args: &[String]) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Mail");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Mail")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_class_name(sys::AUMID)
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(420.0, 480.0))
            .with_visible(false) // placed where it was left (window_state), then shown unless started in the tray
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        if !background { window.set_visible(true); }
        ui::set_palette(app::load_look().unwrap_or_default().1);

        // wake-ups from other threads (sync events, image decodes, tray, toasts) go through the proxy
        let p = Mutex::new(proxy);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || { let _ = p.lock().unwrap().send_event(()); });
        let gfx = new_gfx(hwnd, &window, &wake, false)?;
        let (egui, state) = new_egui(&window, &wake);
        let w3 = wake.clone();
        *notify::WAKE.lock().unwrap() = Some(Box::new(move || w3()));
        notify::install(hwnd);
        galaxy_signout::watch(hwnd);
        sys::register_runtime();
        unsafe { let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&windows::core::HSTRING::from(sys::AUMID)); }
        sys::clear_temp();
        let w4 = wake.clone();
        sys::on_network_change(move || { NET_CHANGED.store(true, Ordering::Relaxed); w4(); });
        let w5 = wake.clone();
        power::start(move || w5());

        let perf = if perf::Perf::enabled() { perf::Perf::new(started) } else { None };
        let mut app = App::new(hwnd, wake.clone(), perf)?;
        app.translucent_ok = gfx.0.translucent_ok;
        app.visible = !background;
        // a Start-menu entry with our AppUserModelID makes toasts reliable (created once, per user)
        if (app.s.notify && !app.s.accounts.is_empty()) || sys::old_start_menu_shortcut().exists() { sys::ensure_start_menu_shortcut(); }
        ui::compose::restore(&mut app);
        app.handle_args(args);
        app.pump();
        // the mailbox that was open last time (unless the arguments asked for something)
        let (view, last) = galaxy_window_state::view::Store::<View>::load("Mail");
        if args.iter().all(|a| a.starts_with("--")) {
            let s = match last.scope.as_str() {
                "flagged" => Some(Scope::Flagged),
                f => f.strip_prefix("folder:").and_then(|id| id.parse().ok()).filter(|id| app.folders.iter().any(|r| r.id == *id)).map(Scope::Folder),
            };
            if let Some(s) = s { app.set_scope(s); }
        }
        let view_scope = app.scope;
        app.update_tray();
        Ok(Runtime { view, view_scope, ws, window, hwnd, applied: None, gfx: Some(gfx), wake, egui, state, app, next_repaint: None, last_look_check: Instant::now() })
    }

    /// Windows 11 backdrop + true-black title bar from the suite look.
    fn apply_backdrop(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let b = self.app.backdrop;
        let Some((_, painter)) = &mut self.gfx else { return };
        let translucent = self.app.translucent_ok && b != app::Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b {
            app::Backdrop::Solid => BackdropType::None,
            app::Backdrop::Mica => BackdropType::MainWindow,
            app::Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        let base = ui::bg(1);
        painter.clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] };
        unsafe {
            let cap = ui::bg(0);
            let colorref: u32 = cap.r() as u32 | (cap.g() as u32) << 8 | (cap.b() as u32) << 16;
            let caption = if translucent { 0xFFFF_FFFEu32 } else { colorref };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
        self.applied = Some((b, self.app.palette));
    }

    /// Another Cosmos Studio app may have changed suite.json: follow it when we get focus.
    fn refresh_look(&mut self) {
        let Some((b, p)) = app::load_look() else { return };
        if (b, p) != (self.app.backdrop, self.app.palette) {
            self.app.backdrop = b;
            self.app.palette = p;
            ui::set_palette(p);
            ui::apply_visuals(&self.egui);
            self.window.request_redraw();
        }
    }

    fn show(&mut self) {
        self.app.visible = true;
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.focus_window();
        self.window.request_redraw();
        self.app.update_tray();
    }

    fn hide(&mut self) {
        self.app.visible = false;
        self.window.set_visible(false);
        self.app.update_tray();
        // the window will be rebuilt from the cache when shown again; drop decoded images now
        self.app.open = None;
    }

    /// Tray, forwarded command lines, sync events. Runs even while the window is hidden.
    fn background_work(&mut self, el: &ActiveEventLoop) {
        let incoming: Vec<notify::Incoming> = std::mem::take(&mut *notify::INCOMING.lock().unwrap());
        for i in incoming {
            match i {
                notify::Incoming::Args(a) => { self.app.handle_args(&a); self.show(); }
                notify::Incoming::Show => self.show(),
                notify::Incoming::TrayMenu => { self.show(); self.app.tray_menu = true; }
            }
        }
        if notify::tray_needs_readd() { self.app.update_tray(); }
        self.app.pump();
        // A hidden or minimized window draws no frames, so the end of the undo time is kept here too.
        if let Some((at, _)) = &self.app.kick_at { self.next_repaint = Some(self.next_repaint.map_or(*at, |n| n.min(*at))); }
        if self.app.quit { self.quit(el); }
    }

    /// The graphics device is gone (driver update, reset, GPU switched): everything on it has to be made again.
    /// False = there is no working one yet, try again shortly.
    fn restore_gfx(&mut self) -> bool {
        // the old one must be gone first: a window can only have one composition target
        self.gfx = None;
        match new_gfx(self.hwnd, &self.window, &self.wake, true) {
            Ok(g) => {
                log::write("graphics device restored");
                self.app.translucent_ok = g.0.translucent_ok;
                self.gfx = Some(g);
                // a new context sends its font image again; decoded pictures are requested again by the reader
                (self.egui, self.state) = new_egui(&self.window, &self.wake);
                if let Some(o) = &mut self.app.open { o.images.clear(); }
                if let Some(c) = &mut self.app.compose { c.picker = None; }
                self.applied = None;
                true
            }
            Err(_) => { self.next_repaint = Some(Instant::now() + Duration::from_secs(1)); false }
        }
    }

    fn quit(&mut self, el: &ActiveEventLoop) {
        if let Some(c) = &mut self.app.compose { c.save_local(&self.app.db); }
        notify::tray(self.hwnd, false, "");
        // otherwise winit first waits for the next message or timer, however long that takes
        el.set_control_flow(ControlFlow::Poll);
        el.exit();
    }

    fn frame(&mut self) {
        if self.app.hide_request { self.app.hide_request = false; self.hide(); }
        // first call = this version started fine (also when Mail starts hidden in the tray)
        self.app.upd.frame(&self.egui);
        if !self.app.visible { return; }
        if self.gfx.is_none() && !self.restore_gfx() { return; }
        if self.applied != Some((self.app.backdrop, self.app.palette)) { self.apply_backdrop(); }
        let t0 = Instant::now();
        self.app.pump();
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        if let Some((gfx, painter)) = &mut self.gfx {
            let rtv = gfx.backbuffer();
            painter.paint(&gfx.ctx, rtv.as_ref(), gfx.size, ppp, &prims, &mut out.textures_delta);
            if rtv.is_some() { gfx.present(); }
            if gfx.lost() { log::write("graphics device lost"); self.gfx = None; }
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        // open-message timing: click → first frame that shows the body
        if let Some((t, id, fetched)) = self.app.open_started {
            if self.app.open.as_ref().is_some_and(|o| o.msgs.iter().any(|m| m.msg.id == id && m.body.is_some())) {
                if let Some(p) = &mut self.app.perf { p.open_msg(t.elapsed().as_secs_f32() * 1000.0, fetched); }
                self.app.open_started = None;
            } else if self.app.open.is_none() { self.app.open_started = None; }
        }
        if let Some(p) = &mut self.app.perf { p.frame(ms); p.tick(); }
        if self.app.perf_hud { self.app.hud.0 = ms; self.app.hud.2 = sys::working_set_mb(); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let mut next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        if let Some((at, _)) = &self.app.kick_at { next = Some(next.map_or(*at, |n| n.min(*at))); }
        // perf mode logs once per second even while idle
        if self.app.perf.is_some() { let s = Instant::now() + Duration::from_secs(1); next = Some(next.map_or(s, |n| n.min(s))); }
        if self.gfx.is_none() { next = Some(Instant::now()); }
        self.next_repaint = next;
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.proxy.clone(), self.started, self.background, &self.args) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        let Some(rt) = &mut self.rt else { return };
        rt.background_work(el);
        if rt.app.visible { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Not through egui-winit: it answers "repaint" to a redraw too, so every frame would ask for the next.
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // Ctrl+C, X and V go to a text box only while there is one with focus, otherwise they're normal keys
        rt.state.set_clipboard_shortcuts(rt.egui.egui_wants_keyboard_input());
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            // Windows signs out or shuts down: what was typed in the last seconds isn't saved yet
            WindowEvent::CloseRequested if galaxy_signout::asked().is_some() => {
                rt.save_placement();
                if let Some(c) = &mut rt.app.compose { c.save_local(&rt.app.db); }
            }
            WindowEvent::CloseRequested => { rt.save_placement();
                if rt.app.s.tray && !rt.app.s.accounts.is_empty() { rt.hide(); } else { rt.quit(el); }
            }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); if let Some((g, _)) = &mut rt.gfx { g.resize(s.width.max(1), s.height.max(1)); } rt.window.request_redraw(); }
            WindowEvent::DroppedFile(p) => {
                match &mut rt.app.compose {
                    Some(c) => c.attach_path(p),
                    None => rt.app.handle_args(&["--attach".into(), p.display().to_string()]),
                }
                rt.window.request_redraw();
            }
            WindowEvent::Focused(true) => {
                if rt.last_look_check.elapsed() > Duration::from_millis(500) { rt.refresh_look(); rt.last_look_check = Instant::now(); }
                rt.app.siblings = sys::Siblings::detect();
            }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.scope != rt.view_scope {
            rt.view_scope = rt.app.scope;
            let scope = match rt.view_scope { Scope::Unified => "unified".to_string(), Scope::Flagged => "flagged".into(), Scope::Folder(id) => format!("folder:{id}") };
            rt.view.update(&View { scope });
        }
        // Mail may start hidden in the tray: reaching the event loop counts as started fine
        UPD_MARK.call_once(|| galaxy_update::mark_started_ok("Mail"));
        if rt.app.quit { rt.quit(el); return; }
        if el.exiting() { return; }
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.next_repaint = None; rt.background_work(el); rt.window.request_redraw(); el.set_control_flow(rt.next_repaint.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    let started = Instant::now();
    galaxy_update::app_start("Mail", env!("CARGO_PKG_VERSION"));
    log::install_panic_hook();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| {
        // the running instance has another current folder: files go to it with their full path
        let p = std::path::Path::new(&a);
        let full = if p.is_relative() && p.exists() { std::path::absolute(p).ok() } else { None };
        full.map_or(a, Into::into).to_string_lossy().into_owned()
    }).collect();
    match single_instance(&args) {
        Instance::First => {}
        Instance::Forwarded => return,
        Instance::NoAnswer => {
            log::write("already running, but it doesn't answer");
            if !args.iter().any(|a| a == "--background") { log::message_box("Cosmos Mail is already running but doesn't answer.\n\nWait a moment and try again, or end it in Task Manager."); }
            return;
        }
    }
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    // first start (no accounts yet) always shows the window with the add-account screen
    let has_accounts = app::Settings::load().is_ok_and(|s| !s.accounts.is_empty());
    let background = has_accounts && args.iter().any(|a| a == "--background");
    log::write(&format!("start {} (background: {background})", env!("CARGO_PKG_VERSION")));
    let el = match EventLoop::<()>::with_user_event().build() { Ok(e) => e, Err(e) => { fatal(&e.to_string()); return; } };
    let mut h = Handler { rt: None, error: None, proxy: el.create_proxy(), started, background, args };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); } // install a downloaded update (restart if asked)
    if let Some(e) = h.error { fatal(&e); }
}

enum Instance { First, Forwarded, NoAnswer }

/// Only one Cosmos Mail runs (two would send the outbox twice): hand the command line to the one that does.
/// It may still be starting or just be closing, so try for a while.
fn single_instance(args: &[String]) -> Instance {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let (mutex, exists) = unsafe {
            let m = windows::Win32::System::Threading::CreateMutexW(None, false, windows::core::w!("GalaxyStudio.Mail.Instance"));
            (m, GetLastError() == ERROR_ALREADY_EXISTS)
        };
        // (kept open until the process ends)
        if !exists { return Instance::First; }
        if let Ok(m) = mutex { unsafe { let _ = CloseHandle(m); } }
        // started with Windows while it already runs: nothing to do or show
        if args.iter().all(|a| a == "--background") && !args.is_empty() { return Instance::Forwarded; }
        let fwd = if args.is_empty() { vec!["--show".to_string()] } else { args.to_vec() };
        if notify::forward_to_running(&fwd) { return Instance::Forwarded; }
        if Instant::now() >= until { return Instance::NoAnswer; }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn fatal(e: &str) {
    log::write(&format!("start-up failed: {e}"));
    log::message_box(&format!("Cosmos Mail couldn't start:\n\n{e}\n\nDetails: {}", log::path().display()));
}
