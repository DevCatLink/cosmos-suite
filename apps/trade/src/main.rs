//! Cosmos Trade: buying and selling shares with play money, part of the Cosmos Suite. Prices come from
//! Alpaca's free market data, from xaus.com (gold) or from a made-up practice market; nothing in here can place a real order.
//! egui on Direct3D 11, drawn only on change.

#![windows_subsystem = "windows"]

mod alerts;
mod app;
mod charts;
mod feed;
mod fonts;
mod http;
mod key;
mod log;
mod notify;
mod perf;
mod race;
mod remote;
mod sys;
mod ui;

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
use galaxy_gfx::{Gfx, Options, painter::Painter};

/// Set by the network-change callback (another thread); the UI thread reacts in `App::pump`.
pub static NET_CHANGED: AtomicBool = AtomicBool::new(false);


/// The view to reopen next time (apps/common/window_state view store, `view.json`).
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
struct View { page: String, symbol: String }

fn view_of(p: &app::Page) -> View {
    let (page, symbol) = match p { app::Page::Portfolio => ("portfolio", ""), app::Page::Markets => ("markets", ""), app::Page::Orders => ("orders", ""), app::Page::Race => ("race", ""), app::Page::Settings => ("settings", ""), app::Page::Symbol(s, _) => ("symbol", s.as_str()) };
    View { page: page.into(), symbol: symbol.into() }
}
fn page_of(v: &View) -> app::Page {
    use cosmos_trade_core::{Class, practice};
    let practice = practice::COMPANIES.iter().any(|c| c.0 == v.symbol);
    // a share of the other book isn't shown there
    match v.page.as_str() { "markets" => app::Page::Markets, "orders" => app::Page::Orders, "race" => app::Page::Race, "symbol" if v.symbol == cosmos_trade_core::gold::SYMBOL => app::Page::Symbol(v.symbol.clone(), Class::Metal), "symbol" if v.symbol.contains('/') => app::Page::Symbol(v.symbol.clone(), Class::Crypto), "symbol" if practice => app::Page::Symbol(v.symbol.clone(), Class::Practice), "symbol" if !v.symbol.is_empty() => app::Page::Symbol(v.symbol.clone(), Class::Stock), _ => app::Page::Portfolio }
}

struct Runtime {
    view: galaxy_window_state::view::Store<View>,
    view_page: app::Page,
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied: Option<(app::Backdrop, usize)>,
    /// None only while a lost graphics device can't be replaced yet.
    out: Option<(Gfx, Painter)>,
    /// Largest texture egui may use; see `renew_gfx`.
    max_tex: usize,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    next_repaint: Option<Instant>,
    last_look_check: Instant,
    minimized: bool,
    /// Started by Cosmos AI for the race: no window until somebody opens the app.
    hidden: bool,
}

const MAX_TEX: usize = 8192;
static UPD_MARK: std::sync::Once = std::sync::Once::new();

struct Handler {
    rt: Option<Runtime>,
    error: Option<String>,
    proxy: EventLoopProxy<()>,
    started: Instant,
}

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, proxy: EventLoopProxy<()>, started: Instant) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Trade");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Trade")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_class_name(sys::AUMID)
            .with_inner_size(winit::dpi::LogicalSize::new(1240.0, 820.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(420.0, 520.0))
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        let hidden = std::env::args().any(|a| a == "--race");
        // maximizing would show it
        if !hidden { if ws.place(hwnd, false) { window.set_maximized(true); } window.set_visible(true); }
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(crate::sys::data_dir().join("shaders"));
        let mut gfx = Gfx::new(Options::default(), hwnd, size.width.max(1), size.height.max(1)).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(notify::wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        let (_, palette) = app::load_look();
        ui::set_palette(palette);
        fonts::install(&egui);
        ui::apply_theme(&egui);
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(MAX_TEX));

        // wake-ups from other threads (sync events, image decodes, tray, toasts) go through the proxy
        let p = Mutex::new(proxy);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || { let _ = p.lock().unwrap().send_event(()); });
        let w2 = wake.clone();
        // Only "now" wakes the loop. A delayed repaint (cursor blink, toast) is asked for during a frame, and
        // `frame` turns it into a timer; waking for it here would redraw nonstop while it's pending.
        egui.set_request_repaint_callback(move |i| if i.delay.is_zero() { w2(); });
        let w3 = wake.clone();
        *notify::WAKE.lock().unwrap() = Some(Box::new(move || w3()));
        notify::install(hwnd);
        sys::register_runtime();
        let w4 = wake.clone();
        sys::on_network_change(move || { NET_CHANGED.store(true, Ordering::Relaxed); w4(); });

        remote::listen();
        let perf = if perf::Perf::enabled() { perf::Perf::new(started) } else { None };
        let mut app = App::new(wake, perf);
        app.translucent_ok = gfx.translucent_ok;
        if hidden { (app.visible, app.active, app.race.alone) = (false, false, Some(Instant::now())); }
        // the page that was open last time
        let (view, last) = galaxy_window_state::view::Store::<View>::load("Trade");
        app.page = page_of(&last);
        // it belongs to the book that is open now, or the overview is shown
        if matches!(&app.page, app::Page::Symbol(_, c) if (*c == cosmos_trade_core::Class::Practice) != (app.s.mode == app::Mode::Practice)) { app.page = app::Page::Portfolio; }
        if matches!(&app.page, app::Page::Symbol(_, cosmos_trade_core::Class::Stock)) && !app.has_key { app.page = app::Page::Portfolio; }
        let view_page = app.page.clone();
        Ok(Runtime { view, view_page, ws, window, hwnd, applied: None, out: Some((gfx, painter)), max_tex: MAX_TEX, egui, state, app, next_repaint: None, last_look_check: Instant::now(), minimized: hidden, hidden })
    }

    /// Windows 11 backdrop + true-black title bar from the suite look.
    fn apply_backdrop(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let b = self.app.backdrop;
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
        let clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] };
        if let Some((_, p)) = &mut self.out { p.clear = clear; }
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
        let (b, p) = app::load_look();
        if (b, p) != (self.app.backdrop, self.app.palette) {
            self.app.backdrop = b;
            self.app.palette = p;
            ui::set_palette(p);
            ui::apply_visuals(&self.egui);
            self.window.request_redraw();
        }
    }

    fn show(&mut self) {
        if std::mem::take(&mut self.hidden) {
            if self.ws.place(self.hwnd, false) { self.window.set_maximized(true); }
            self.window.set_visible(true);
            (self.minimized, self.app.visible, self.app.active, self.app.race.alone) = (false, true, true, None);
        }
        if self.window.is_minimized() == Some(true) { self.window.set_minimized(false); }
        self.window.focus_window();
        self.window.request_redraw();
    }

    /// Answers from the internet and everything on a timer. Runs even while the window is minimized.
    fn background_work(&mut self, el: &ActiveEventLoop) {
        let calls = std::mem::take(&mut *notify::INCOMING.lock().unwrap());
        if !calls.is_empty() { self.show(); }
        // a click on a notification opens what it is about
        for sym in calls.into_iter().filter(|c| c.len() == 2 && c[0] == notify::OPEN).map(|mut c| c.remove(1)) {
            let page = page_of(&View { page: "symbol".into(), symbol: sym });
            let app::Page::Symbol(_, class) = &page else { continue };
            self.app.set_mode(if *class == cosmos_trade_core::Class::Practice { app::Mode::Practice } else { app::Mode::Real });
            self.app.go(page);
        }
        if NET_CHANGED.swap(false, Ordering::Relaxed) { self.app.network_changed(); }
        self.app.pump();
        // a minimized window draws no frames, so the timers are kept here too
        if let Some(t) = self.app.next_timer() { self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t))); }
        if self.app.quit { self.quit(el); }
    }

    fn quit(&mut self, el: &ActiveEventLoop) {
        self.app.close();
        if !self.hidden { self.save_placement(); }
        // from about_to_wait, winit would otherwise wait for one more message before it leaves
        el.set_control_flow(ControlFlow::Poll);
        el.exit();
    }

    /// Make a new graphics device after Windows took the old one away. False: not possible yet (the
    /// driver is still being replaced).
    fn renew_gfx(&mut self) -> bool {
        if self.out.take().is_some() { log::write("graphics device lost, making a new one"); } // gone first: a window takes only one composition target
        let size = self.window.inner_size();
        let Ok(mut gfx) = Gfx::again(Options::default(), self.hwnd, size.width.max(1), size.height.max(1)) else { return false };
        gfx.watch(notify::wake);
        let Ok(painter) = Painter::new(&gfx.device) else { return false };
        self.app.translucent_ok = gfx.translucent_ok;
        self.out = Some((gfx, painter));
        self.applied = None;
        // egui sends its letters only once; with another size limit it draws and sends them again
        self.max_tex = if self.max_tex == MAX_TEX { MAX_TEX - 1 } else { MAX_TEX };
        self.state.egui_input_mut().max_texture_side = Some(self.max_tex);
        true
    }

    fn frame(&mut self) {
        // first call = this version started fine
        self.app.upd.frame(&self.egui);
        if self.minimized { return; }
        if self.out.as_ref().is_none_or(|(g, _)| g.lost()) && !self.renew_gfx() {
            self.next_repaint = Some(Instant::now() + Duration::from_secs(1));
            return;
        }
        if self.applied != Some((self.app.backdrop, self.app.palette)) { self.apply_backdrop(); }
        let t0 = Instant::now();
        self.app.pump();
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let mut lost = false;
        if let Some((gfx, painter)) = &mut self.out {
            let rtv = gfx.backbuffer();
            painter.paint(&gfx.ctx, rtv.as_ref(), gfx.size, ppp, &prims, &mut out.textures_delta);
            if rtv.is_some() { gfx.present(); }
            lost = gfx.lost();
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if let Some(p) = &mut self.app.perf { p.frame(ms); p.tick(); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let mut next = if delay.is_zero() || lost { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        if let Some(at) = self.app.next_timer() { next = Some(next.map_or(at, |n| n.min(at))); }
        // perf mode logs once per second even while idle
        if self.app.perf.is_some() { let s = Instant::now() + Duration::from_secs(1); next = Some(next.map_or(s, |n| n.min(s))); }
        self.next_repaint = next;
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.proxy.clone(), self.started) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        let Some(rt) = &mut self.rt else { return };
        rt.background_work(el);
        if !rt.minimized { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Not through egui-winit: it answers "repaint" to a redraw too, so every frame would ask for the next.
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => rt.quit(el),
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => {
                if rt.hidden { if let Some((g, _)) = &mut rt.out && s.width > 0 && s.height > 0 { g.resize(s.width, s.height); } return; }
                rt.minimized = s.width == 0 || s.height == 0;
                if rt.minimized { rt.app.visible = false; return; }
                rt.app.visible = true;
                rt.note_placement(); if let Some((g, _)) = &mut rt.out { g.resize(s.width, s.height); } rt.window.request_redraw();
            }
            WindowEvent::Focused(true) if !rt.hidden => {
                if rt.last_look_check.elapsed() > Duration::from_millis(500) { rt.refresh_look(); rt.last_look_check = Instant::now(); }
                rt.minimized = false;
                rt.app.visible = true;
                rt.app.active = true;
            }
            WindowEvent::Focused(false) => rt.app.active = false,
            WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, button: winit::event::MouseButton::Back, .. } => { rt.app.go_back(); rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.page != rt.view_page {
            rt.view_page = rt.app.page.clone();
            rt.view.update(&view_of(&rt.view_page));
        }
        UPD_MARK.call_once(|| galaxy_update::mark_started_ok("Trade"));
        if rt.app.quit { rt.quit(el); return; }
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.next_repaint = None; rt.background_work(el); rt.window.request_redraw(); el.set_control_flow(rt.next_repaint.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    let started = Instant::now();
    galaxy_update::app_start("Trade", env!("CARGO_PKG_VERSION"));
    log::install_panic_hook();
    // before any window: the taskbar takes name and icon from this
    unsafe { let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&windows::core::HSTRING::from(sys::AUMID)); }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // single instance: hand the command line to the running Cosmos Trade
    unsafe {
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        let _ = windows::Win32::System::Threading::CreateMutexW(None, false, windows::core::w!("GalaxyStudio.Trade.Instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let fwd = if args.is_empty() { vec!["--show".to_string()] } else { args.clone() };
            // Cosmos AI only wants it to run
            if fwd == ["--race"] || notify::forward_to_running(&fwd) { return; }
        }
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    log::write(concat!("start ", env!("CARGO_PKG_VERSION")));
    let el = match EventLoop::<()>::with_user_event().build() { Ok(e) => e, Err(e) => { fatal(&e.to_string()); return; } };
    let mut h = Handler { rt: None, error: None, proxy: el.create_proxy(), started };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); } // install a downloaded update (restart if asked)
    if let Some(e) = h.error { fatal(&e); }
}

fn fatal(e: &str) {
    log::write(&format!("start-up failed: {e}"));
    log::message_box(&format!("Cosmos Trade couldn't start:\n\n{e}\n\nDetails: {}", log::path().display()));
}
