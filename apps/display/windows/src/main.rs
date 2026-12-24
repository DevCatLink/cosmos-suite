//! Cosmos Display — use the Galaxy Tab S6 Lite as a second monitor for the Galaxy Book S.
//! Part of Cosmos Suite. GPL-3.0; the bundled virtual display driver is MIT (see driver.rs).
//!
//! Threads: UI (winit + egui on Direct3D 11, tray, hotkey; redraws only when something changed,
//! EcoQoS), one blocking accept thread + one reader thread per tablet (input is injected right
//! there), a discovery responder, and the streaming thread while a stream runs. Idle = no timers.
//!
//! Command line: `--toggle` (start/stop streaming), `--show`, `--background` (tray only),
//! `--pair`, `--perf`, `--live-action <id> <action>` (Now Bar), `--set key=value` (Galaxy
//! Taskbar's Control Center), `--status`, `--connect <tablet id|any> [extend|mirror]`,
//! `--disconnect`, `--install-driver` (its "Second screen" popup, see tile.rs; none of them opens
//! the window), `--latency-test` (clock overlay on both screens + latency readout on the
//! tablet). `--admin …` is the elevated helper (see sys/admin.rs).

#![windows_subsystem = "windows"]

mod display;
mod driver;
mod input;
mod net;
mod settings;
mod state;
mod stream;
mod sys;
mod tile;
mod ui;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowId, WindowLevel};

use windows::Win32::Foundation::HWND;

use galaxy_gfx::{Gfx, Options, painter::Painter};
use settings::Backdrop;
use sys::{perf, tray};

/// Command line (ours or forwarded from a second instance).
pub fn handle_args(args: &[String], forwarded: bool) {
    let mut show = forwarded && args.is_empty();
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--live-action" => {
                if let (Some(id), Some(act)) = (it.next(), it.next()) { sys::live::action(id, act); }
            }
            "--toggle" => tray::toggle_async(),
            "--show" => show = true,
            "--pair" => { tray::WANT_PAIR.store(true, Ordering::Relaxed); show = true; }
            "--perf" => perf::start(state::t0()),
            "--latency-test" => { state::with(|s| s.latency_test = true); stream::restart(); }
            "--status" => { std::thread::spawn(ui::main_view::refresh_driver); }
            "--connect" => {
                let mut id = "any".to_string();
                let mut mode = None;
                while let Some(x) = it.next_if(|x| !x.starts_with("--")) {
                    match x.as_str() { "extend" => mode = Some(settings::ModePref::Extend), "mirror" => mode = Some(settings::ModePref::Mirror), _ => id = x.clone() }
                }
                tile::connect(&id, mode);
            }
            "--disconnect" => tile::disconnect(),
            "--install-driver" => ui::main_view::install_driver(),
            // Cosmos Taskbar's Control Center ("Second screen" popup) changes settings this way
            "--set" => { if let Some(kv) = it.next() { set_setting(kv); } }
            _ => {}
        }
    }
    if show { state::with(|s| s.show_window = true); }
}

/// `--set key=value` (from Cosmos Taskbar's Control Center): mode=extend|mirror,
/// arrange=left|right|above, preset_ac / preset_battery=battery|balanced|smooth, input=on|off.
/// Saved like a change in the window; a running stream restarts with it.
fn set_setting(kv: &str) {
    use settings::{Arrange, ModePref, Preset};
    let Some((k, v)) = kv.split_once('=') else { return };
    let preset = |v: &str| match v { "battery" => Some(Preset::Battery), "balanced" => Some(Preset::Balanced), "smooth" => Some(Preset::Smooth), _ => None };
    let changed = state::with(|s| {
        let st = &mut s.settings;
        match (k, v) {
            ("mode", "extend") => st.mode = ModePref::Extend,
            ("mode", "mirror") => st.mode = ModePref::Mirror,
            ("arrange", "left") => st.arrange = Arrange::Left,
            ("arrange", "right") => st.arrange = Arrange::Right,
            ("arrange", "above") => st.arrange = Arrange::Above,
            ("preset_ac", p) => match preset(p) { Some(p) => st.preset_ac = p, None => return false },
            ("preset_battery", p) => match preset(p) { Some(p) => st.preset_battery = p, None => return false },
            ("input", "on") => st.input = true,
            ("input", "off") => st.input = false,
            _ => return false,
        }
        st.save();
        true
    });
    if changed && k != "input" && stream::is_running() { std::thread::spawn(stream::restart); }
}

#[derive(Debug)]
enum UserEvent { Wake }

struct Win {
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    next: Option<Instant>,
    /// The graphics device is gone; nothing more can be drawn here.
    lost: bool,
}

impl Win {
    fn new(el: &ActiveEventLoop, attrs: winit::window::WindowAttributes) -> Result<Win, String> {
        let window = Arc::new(el.create_window(attrs.with_no_redirection_bitmap(true)).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(crate::settings::data_dir().join("shaders"));
        let mut gfx = Gfx::solid(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(state::wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        ui::apply_theme(&egui);
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(4096));
        Ok(Win { window, hwnd, gfx, painter, egui, state, next: Some(Instant::now()), lost: false })
    }

    /// Dark title bar + backdrop (Solid/Mica/Acrylic from suite.json), true black otherwise.
    fn backdrop(&mut self, b: Backdrop) -> bool {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let translucent = self.gfx.translucent_ok && b != Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let caption: u32 = if translucent { 0xFFFF_FFFE } else { 0 };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { Backdrop::Solid => BackdropType::None, Backdrop::Mica => BackdropType::MainWindow, Backdrop::Acrylic => BackdropType::TransientWindow });
        self.painter.clear = if translucent { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        translucent
    }

    fn frame(&mut self, f: impl FnMut(&mut egui::Ui)) {
        let t = Instant::now();
        let raw = self.state.take_egui_input(&self.window);
        let mut f = f;
        let mut out = self.egui.run_ui(raw, |ui| f(ui));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        self.lost |= self.gfx.lost();
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        perf::frame(t.elapsed().as_secs_f32() * 1000.0);
    }
}

struct App {
    t0: Instant,
    background: bool,
    main: Option<Win>,
    /// --latency-test: a millisecond clock on the laptop screen and one on the tablet's screen.
    clocks: Vec<Win>,
    view: ui::main_view::View,
    tray_tip: String,
    error: Option<String>,
    started: bool,
}

/// End the event loop now. winit waits once more after `about_to_wait`, as long as the control
/// flow says: without a window no message would come, so the app stayed until the next timer.
fn exit_now(el: &ActiveEventLoop) {
    el.set_control_flow(ControlFlow::Poll);
    el.exit();
}

impl App {
    fn open_main(&mut self, el: &ActiveEventLoop) {
        tile::set_quiet(false); // the user wants the app itself: it stays from now on
        if let Some(w) = &self.main {
            w.window.set_minimized(false);
            w.window.set_visible(true);
            w.window.focus_window();
            unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(w.hwnd); }
            return;
        }
        let icon = Icon::from_resource(1, None).ok();
        let attrs = Window::default_attributes()
            .with_title("Cosmos Display")
            // compact: sized to its content after the first frame (see View::want_h)
            .with_inner_size(winit::dpi::LogicalSize::new(ui::main_view::WIDTH as f64, 460.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(380.0, 300.0))
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_class_name("GalaxyStudio.Display");
        match Win::new(el, attrs) {
            Ok(mut w) => {
                self.view.backdrop = settings::suite_backdrop();
                self.view.translucent = w.backdrop(self.view.backdrop);
                self.view.new_window();
                w.window.request_redraw();
                self.main = Some(w);
                std::thread::spawn(ui::main_view::refresh_driver);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// The graphics driver was reset: a window on the old device stays black, so replace it. If that
    /// fails the app goes on in the tray (a stream has its own device and recovers by itself).
    fn replace_lost(&mut self, el: &ActiveEventLoop) {
        self.clocks.retain(|c| !c.lost);
        if !self.main.as_ref().is_some_and(|w| w.lost) { return; }
        state::log("graphics device lost: opening the window again");
        self.main = None;
        self.open_main(el);
        if let Some(e) = self.error.take() { state::log(&e); }
    }

    /// Latency test: big millisecond clocks on the laptop screen and on the streamed screen.
    /// A phone photo of both screens shows the true glass-to-glass delay (difference of the two).
    fn update_clocks(&mut self, el: &ActiveEventLoop) {
        let want = state::lock().latency_test && state::lock().streaming.is_some();
        if !want { self.clocks.clear(); return; }
        if !self.clocks.is_empty() { return; }
        let mut rects = vec![];
        if let Some(p) = display::primary() { rects.push(p.rect); }
        match state::lock().streaming.as_ref().map(|s| s.mode) {
            Some(galaxy_display_proto::Mode::Extend) => if let Some(v) = display::find_virtual().filter(|v| v.attached) { rects.push(v.rect); },
            _ => {} // mirror: the laptop clock is on the tablet too
        }
        for (x, y, _, _) in rects {
            let attrs = Window::default_attributes().with_title("Cosmos Display latency clock").with_decorations(false).with_resizable(false)
                .with_window_level(WindowLevel::AlwaysOnTop).with_skip_taskbar(true).with_active(false)
                .with_inner_size(winit::dpi::PhysicalSize::new(520u32, 140u32))
                .with_position(winit::dpi::PhysicalPosition::new(x + 40, y + 40));
            if let Ok(w) = Win::new(el, attrs) { w.window.request_redraw(); self.clocks.push(w); }
        }
    }

    fn sync_tray(&mut self) {
        let tip = {
            let s = state::lock();
            match (&s.tablet, &s.streaming) {
                (Some(t), Some(_)) => format!("Cosmos Display · streaming to {} · {:.0} ms", t.name, s.stats.lat_ms),
                (Some(t), None) => format!("Cosmos Display · {} connected", t.name),
                _ => "Cosmos Display · no tablet".into(),
            }
        };
        if tip != self.tray_tip { tray::set_tip(&tip); self.tray_tip = tip; }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.started { return; }
        self.started = true;
        tray::create();
        sys::power::background_thread(); // EcoQoS for the UI thread
        if !self.background || state::lock().show_window { state::with(|s| s.show_window = false); self.open_main(el); }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _e: UserEvent) {
        if let Some(w) = &self.main { w.window.request_redraw(); }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(i) = self.clocks.iter().position(|c| c.window.id() == id) {
            if let WindowEvent::RedrawRequested = event {
                let c = &mut self.clocks[i];
                c.frame(|ui| {
                    let ms = state::now_ms() % 100_000;
                    egui::Frame::new().fill(egui::Color32::BLACK).show(ui, |ui| {
                        ui.label(ui::bold(format!("{:02}.{:03}", ms / 1000, ms % 1000), 96.0).color(egui::Color32::WHITE));
                    });
                });
                c.window.request_redraw();
            }
            return;
        }
        let Some(w) = self.main.as_mut().filter(|w| w.window.id() == id) else { return };
        let resp = w.state.on_window_event(&w.window, &event);
        match event {
            WindowEvent::CloseRequested => { self.main = None; return; } // keep running in the tray
            WindowEvent::Resized(s) => { w.gfx.resize(s.width, s.height); w.window.request_redraw(); }
            WindowEvent::Focused(true) => {
                let b = settings::suite_backdrop();
                if b != self.view.backdrop { self.view.backdrop = b; self.view.translucent = w.backdrop(b); }
                w.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let v = &mut self.view;
                if let Some(m) = w.window.current_monitor() {
                    let k = m.scale_factor() as f32;
                    v.max_h = (m.size().height as f32 / k * 0.85).max(360.0);
                }
                w.frame(|ui| ui::main_view::draw(ui, v));
                v.upd.frame(&w.egui);
                if !v.upd_wake {
                    // the updater ties itself to the first window's egui context, which wakes nothing here and
                    // is gone once the window was closed to the tray: use our waker (always the current window)
                    v.upd_wake = true;
                    v.upd.controller().set_waker(state::wake);
                    state::wake();
                }
                if let Some(h) = v.want_h.take() {
                    let cur = w.window.inner_size().to_logical::<f64>(w.window.scale_factor());
                    if !w.window.is_maximized() && (cur.height - h as f64).abs() > 2.0 {
                        let _ = w.window.request_inner_size(winit::dpi::LogicalSize::new(cur.width, h as f64));
                    }
                }
                if perf::FIRST_FRAME_MS.load(Ordering::Relaxed) == 0 {
                    perf::FIRST_FRAME_MS.store(self.t0.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
                }
                return;
            }
            _ => {}
        }
        if resp.repaint { w.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // a tray start (--background) has no frame: count it as started fine once the loop runs
        static UPD_MARK: std::sync::Once = std::sync::Once::new();
        UPD_MARK.call_once(|| galaxy_update::mark_started_ok("Display"));
        if self.view.quit {
            // never restart while the tablet is showing something
            if stream::is_running() { self.view.quit = false; self.view.upd.cancel_exit(); } else { exit_now(el); return; }
        }
        let tile_next = tile::tick();
        if tray::QUIT.load(Ordering::Relaxed) || self.error.is_some() { exit_now(el); return; }
        self.replace_lost(el);
        if std::mem::take(&mut state::lock().show_window) { self.open_main(el); }
        self.update_clocks(el);
        self.sync_tray();
        let now = Instant::now();
        let wake = self.main.as_ref().and_then(|w| match w.next {
            Some(t) if t <= now => { w.window.request_redraw(); None }
            o => o,
        });
        let wake = [wake, tile_next].into_iter().flatten().min();
        el.set_control_flow(match wake { Some(t) => ControlFlow::WaitUntil(t), None => ControlFlow::Wait });
    }
}

fn fatal(msg: &str) {
    let m = windows::core::HSTRING::from(format!("Cosmos Display couldn't start:\n\n{msg}"));
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &m, windows::core::w!("Cosmos Display"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR); }
}

fn main() {
    let t0 = state::t0();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // elevated helper: one admin action, no window, no network
    if args.first().map(String::as_str) == Some("--admin") { std::process::exit(sys::admin::main(&args[1..])); }

    // the popup asks or changes a setting while the app isn't running: do just that and leave
    if tile::is_one_shot(&args) {
        if tray::forward(&args) { return; }
        state::init(settings::Settings::load());
        handle_args(&args, false);
        ui::main_view::refresh_driver();
        // the app may have been started meanwhile: then the file is its business
        if !tray::forward(&["--status".to_string()]) { tile::publish(false); }
        return;
    }

    unsafe {
        use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
        // up to 3 s: the running one may still be starting, or just be quitting (then we take over)
        let mut first = false;
        for _ in 0..20 {
            let mutex = windows::Win32::System::Threading::CreateMutexW(None, false, windows::core::w!("Local\\GalaxyStudio.Display.Instance"));
            first = GetLastError() != ERROR_ALREADY_EXISTS;
            if first { break; } // ours: held for the life of the process
            if let Ok(m) = mutex { let _ = CloseHandle(m); }
            if tray::forward(&args) { return; }
            std::thread::sleep(Duration::from_millis(150));
        }
        if !first { return; }
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = sys::ffi::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Display"));
    }

    // after the forwarding / elevated-helper exits, before any window or GPU work
    galaxy_update::app_start("Display", env!("CARGO_PKG_VERSION"));
    let settings = settings::Settings::load();
    let perf_on = settings.perf || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
    state::init(settings);
    if perf_on { perf::start(t0); }
    let quiet = tile::is_quiet_start(&args);
    tile::set_quiet(quiet);
    let background = quiet || args.iter().any(|a| a == "--background");

    let el: EventLoop<UserEvent> = match EventLoop::with_user_event().build() { Ok(e) => e, Err(e) => { fatal(&e.to_string()); return; } };
    let proxy: EventLoopProxy<UserEvent> = el.create_proxy();
    state::set_waker(move || { let _ = proxy.send_event(UserEvent::Wake); });
    net::netinfo::start();
    display::detach_leftover();
    if let Err(e) = net::server::start() { fatal(&e); return; }
    sys::power::start(|| {
        // plugged in / unplugged: the preset may change (battery defaults to "Battery")
        let changed = { let s = state::lock(); s.streaming.as_ref().is_some_and(|st| st.preset != s.settings.preset()) };
        if changed { stream::restart(); }
        state::wake();
    });
    sys::reg::register_app();
    tile::recall_driver();
    handle_args(&args, false);
    tile::publish(true); // the popup sees the answer before the event loop runs
    if background { std::thread::spawn(ui::main_view::refresh_driver); } // the window does it when it opens

    let mut app = App { t0, background, main: None, clocks: vec![], view: ui::main_view::View::new(), tray_tip: String::new(), error: None, started: false };
    let _ = el.run_app(&mut app);
    stream::stop();
    net::session::disconnect();
    sys::live::clear();
    state::with(|s| { s.tablet = None; s.streaming = None; });
    tile::publish(false);
    tray::remove();
    // installs a downloaded update after we're gone (restarts in the tray if asked)
    app.view.upd.on_exit(&[]);
    if let Some(e) = app.error { fatal(&e); }
}
