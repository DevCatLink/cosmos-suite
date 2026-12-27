//! Cosmos Notes: a word processor and a handwritten notebook in one native Windows app. Part of Cosmos Suite.
//!
//! Frame loop: UI (egui) -> the pages with Direct2D, only when something on them changed -> paint.
//! Idle = no frames, no CPU.

#![windows_subsystem = "windows"]

mod app;
mod draw;
mod editor;
mod html;
mod layout;
mod library;
mod pdf;
mod pen;
mod perf;
mod print;
mod rescue;
mod saver;
mod shaper;
mod spell;
mod system;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

use app::{App, Backdrop, Settings};
use galaxy_gfx::{Device, Gfx, Options, painter::Painter};

/// Wakes the event loop from other threads.
#[derive(Debug, Clone)]
enum Wake { Repaint, /** A second start hands its files over. */ Open(Vec<PathBuf>) }

struct Runtime {
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied: Option<Backdrop>,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    dropped: Vec<PathBuf>,
    next: Option<Instant>,
    title: String,
    first: bool,
    started: Instant,
    /// Start again after closing (the graphics driver was reset).
    restart: bool,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, proxy: Option<EventLoopProxy<Wake>>, prep: Option<Prep> }

/// The parts of a start that don't need the window, on threads of their own while it opens.
struct Prep { gpu: JoinHandle<Result<(Device, Painter), String>>, fonts: JoinHandle<egui::FontDefinitions> }
impl Prep {
    fn start() -> Prep {
        Prep {
            gpu: std::thread::spawn(|| {
                let d = Device::new(Options { low_latency: true, ..Default::default() }).map_err(|e| format!("Direct3D: {e}"))?;
                let p = Painter::new(&d.device)?;
                perf::mark("start_gpu_ms");
                Ok((d, p))
            }),
            fonts: std::thread::spawn(ui::load_fonts),
        }
    }
}

impl Runtime {
    fn new(el: &ActiveEventLoop, proxy: EventLoopProxy<Wake>, prep: Prep) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Notes");
        let attrs = Window::default_attributes().with_title("Cosmos Notes").with_window_icon(icon.clone()).with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 820.0)).with_min_inner_size(winit::dpi::LogicalSize::new(760.0, 480.0))
            .with_visible(false) // placed where it was left, then shown
            .with_class_name("GalaxyStudio.Notes")
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() { RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _), _ => return Err("not a Win32 window".into()) };
        if ws.place(hwnd, true) { window.set_maximized(true); }
        system::set_window(hwnd);
        pen::hook(hwnd);
        galaxy_signout::watch(hwnd);
        window.set_visible(true);
        perf::mark("start_window_ms");
        let size = window.inner_size();
        let (device, painter) = prep.gpu.join().map_err(|_| "Direct3D: stopped unexpectedly".to_string())??;
        let mut gfx = Gfx::with(device, hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch({ let w = window.clone(); move || w.request_redraw() });
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(move |i| if i.delay.is_zero() { let _ = proxy.send_event(Wake::Repaint); });
        // Ctrl+plus and Ctrl+0 change the page, not the size of the buttons
        egui.options_mut(|o| o.zoom_with_keyboard = false);
        let set = Settings::load();
        ui::set_palette(set.palette);
        ui::apply_theme(&egui, prep.fonts.join().unwrap_or_default());
        let draw = draw::Draw::new(&gfx.device, &gfx.ctx).map_err(|e| format!("Direct2D: {e}"))?;
        let sh = shaper::Shaper::new().map_err(|e| format!("DirectWrite: {e}"))?;
        let mut app = App::new(&egui, set, sh, draw, gfx.adapter_name.clone());
        app.translucent_ok = gfx.translucent_ok;
        let mut state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        state.set_clipboard_shortcuts(false);
        app.recover();
        for p in files() { app.open(&p); }
        perf::mark("start_ready_ms");
        Ok(Runtime { ws, window, hwnd, applied: None, gfx, painter, egui, state, app, dropped: Vec::new(), next: None, title: String::new(), first: true, started: Instant::now(), restart: false })
    }

    /// Windows 11 backdrop (Mica/Acrylic) behind the see-through panels.
    fn backdrop(&mut self, b: Backdrop) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        unsafe {
            let (dark, black) = (1i32, 0u32);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &black as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { Backdrop::Solid => BackdropType::None, Backdrop::Mica => BackdropType::MainWindow, Backdrop::Acrylic => BackdropType::TransientWindow });
        self.painter.clear = if self.gfx.translucent_ok && b != Backdrop::Solid { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        self.applied = Some(b);
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        if self.applied != Some(self.app.set.backdrop) { self.backdrop(self.app.set.backdrop); }
        if !self.dropped.is_empty() { let d = std::mem::take(&mut self.dropped); self.app.dropped(d); }
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        for (id, srv) in self.app.textures.drain(..) { self.painter.set_user_texture(id, &srv); }

        let title = match self.app.tab.and_then(|i| self.app.tabs.get(i)) { Some(e) => format!("{} — Cosmos Notes", e.name()), None => "Cosmos Notes".into() };
        if title != self.title { self.window.set_title(&title); self.title = title; }

        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        // everything on the graphics chip is gone: save, then start again with the same documents (not
        // right after starting, or a broken driver would make that go on forever)
        if self.gfx.lost() && self.started.elapsed() > Duration::from_secs(30) && !self.app.quit && self.app.may_quit() { self.restart = true; self.app.quit = true; }
        self.app.upd.frame(&self.egui); // the first call marks this version as started fine
        if std::mem::take(&mut self.first) { perf::first_frame(); }
        perf::frame(t0.elapsed().as_secs_f32() * 1000.0);

        // when to draw again: never while idle
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let due = self.app.due().map_or(delay, |d| d.min(delay));
        self.next = if due < Duration::from_secs(3600) { Some(Instant::now() + due) } else { None };
    }
}

/// Files on the command line (Explorer, "Restart to update").
fn files() -> Vec<PathBuf> { std::env::args_os().skip(1).map(PathBuf::from).filter(|p| !p.to_string_lossy().starts_with("--") && p.exists()).map(|p| std::path::absolute(&p).unwrap_or(p)).collect() }

impl ApplicationHandler<Wake> for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        let Some(proxy) = self.proxy.clone() else { return };
        match Runtime::new(el, proxy, self.prep.take().unwrap_or_else(Prep::start)) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, e: Wake) {
        let Some(rt) = &mut self.rt else { return };
        if let Wake::Open(v) = e { for p in v { rt.app.open(&p); } if rt.window.is_minimized() == Some(true) { rt.window.set_minimized(false); } rt.window.focus_window(); }
        rt.window.request_redraw();
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // before egui sees it: it answers a redraw with "repaint", and the idle window would draw forever
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // Ctrl+C, X and V are text shortcuts only in text fields; the page does its own copying
        let field = rt.egui.memory(|m| m.focused().is_some_and(|f| f != ui::canvas::id()));
        rt.state.set_clipboard_shortcuts(field);
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested if let Some(a) = galaxy_signout::asked() => {
                rt.ws.save_now();
                if !rt.app.session_ends() && a == galaxy_signout::Ask::MayEnd { galaxy_signout::hold("Your notes are still being saved."); }
                rt.window.request_redraw();
            }
            WindowEvent::CloseRequested => { if rt.app.may_quit() { rt.app.quit = true; } rt.window.request_redraw(); }
            WindowEvent::Moved(_) => rt.ws.changed(),
            WindowEvent::Resized(s) => { rt.ws.changed(); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            WindowEvent::DroppedFile(p) => { rt.dropped.push(p); rt.window.request_redraw(); }
            WindowEvent::Focused(on) => {
                if on {
                    // another Cosmos app may have changed the shared look; files may have changed too
                    let s = Settings::load();
                    if s.palette != rt.app.set.palette { rt.app.set.palette = s.palette; ui::set_palette(s.palette); ui::apply_visuals(&rt.egui); }
                    rt.app.set.backdrop = s.backdrop;
                    if rt.app.tab.is_none() { rt.app.lib.scan(); } else { rt.app.look(); }
                    rt.app.spell.look();
                } else { rt.app.set.save(); }
                rt.window.request_redraw();
            }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.quit {
            rt.ws.save_now();
            // Windows' event loop waits once more after this, so it mustn't wait for the next message
            el.set_control_flow(ControlFlow::Poll);
            el.exit();
            return;
        }
        match rt.next {
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

const COPY: usize = 0x4E4F_5445;

/// Already running: hand the files to that window. True when it took them.
fn hand_over() -> bool {
    unsafe {
        let _ = windows::Win32::System::Threading::CreateMutexW(None, false, w!("GalaxyStudio.Notes.One"));
        if windows::Win32::Foundation::GetLastError() != windows::Win32::Foundation::ERROR_ALREADY_EXISTS { return false; }
        // the first one may still be opening its window
        for _ in 0..60 {
            if let Ok(h) = FindWindowW(w!("GalaxyStudio.Notes"), None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let s = files().iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
                let b = s.as_bytes();
                let c = COPYDATASTRUCT { dwData: COPY, cbData: b.len() as u32, lpData: b.as_ptr() as _ };
                let mut r = 0;
                return SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut r)).0 != 0;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

fn main() {
    let start = Instant::now();
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Notes"));
    }
    // `--alone`: a second copy next to a running one (tests)
    if !std::env::args().any(|a| a == "--alone") && hand_over() { return; }
    perf::init(start);
    galaxy_update::app_start("Notes", env!("CARGO_PKG_VERSION"));
    galaxy_gfx::shader_cache::init(app::data_dir().join("shaders"));
    let prep = Prep::start();
    let el = EventLoop::<Wake>::with_user_event().build().expect("event loop");
    pen::on_files(COPY, { let p = el.create_proxy(); move |v| { let _ = p.send_event(Wake::Open(v)); } });
    let mut h = Handler { proxy: Some(el.create_proxy()), prep: Some(prep), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &mut h.rt {
        let failed = rt.app.shut();
        if !failed.is_empty() { message(&format!("These files couldn't be saved:\n\n{}", failed.join("\n"))); }
        let args: Vec<String> = rt.app.tabs.iter().filter_map(|t| t.path.as_ref()).map(|p| p.to_string_lossy().into_owned()).collect();
        if rt.restart { let _ = std::process::Command::new(system::exe_path()).arg("--alone").args(&args).spawn(); }
        rt.app.upd.on_exit(&args);
    }
    if let Some(e) = h.error { message(&format!("Cosmos Notes couldn't start:\n\n{e}")); }
}

fn message(t: &str) { unsafe { MessageBoxW(None, &windows::core::HSTRING::from(t), w!("Cosmos Notes"), MB_ICONERROR); } }
