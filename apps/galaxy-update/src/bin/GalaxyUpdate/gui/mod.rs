//! The window and the background checker (feature "gui"): winit + egui on Direct3D 11 like the other
//! Cosmos apps, window and view state restored per SUITE.md.

pub mod app;
pub mod console;
pub mod ops;
mod perf;
pub mod startmenu;
mod theme;
pub mod tray;
mod ui;
pub mod work;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;

use app::{App, View};
use galaxy_gfx::{Gfx, Options, painter::Painter};

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);
const APP_ID: &str = "Update";

/// Asks the event loop for a frame from any thread; many requests at once become one wake-up.
fn wake() {
    if !WAKE_PENDING.swap(true, Ordering::AcqRel) && let Some(p) = PROXY.get() { let _ = p.send_event(()); }
}

struct Runtime {
    view: galaxy_window_state::view::Store<View>,
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    perf: perf::Perf,
    backdrop: Option<usize>,
    next_repaint: Option<Instant>,
    hidden: bool,
    started: Instant,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, start: Option<Instant> }

impl Runtime {
    fn new(el: &ActiveEventLoop, start: Instant) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load(APP_ID);
        let attrs = Window::default_attributes()
            .with_title("Cosmos Update")
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(860.0, 780.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(520.0, 460.0))
            .with_class_name(ops::CLASS)
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        window.set_visible(true);
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(galaxy_update::status::dir(&galaxy_update::Paths::system()).join("shaders"));
        let mut gfx = Gfx::new(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(|info| if info.delay.is_zero() { wake(); });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(4096));
        theme::apply(&egui);
        let (view, last) = galaxy_window_state::view::Store::<View>::load(APP_ID);
        let app = App::new(&egui, last);
        let perf = perf::Perf::new(start, &galaxy_update::status::dir(&galaxy_update::Paths::system()));
        Ok(Runtime { view, ws, window, hwnd, gfx, painter, egui, state, app, perf, backdrop: None, next_repaint: None, hidden: false, started: start })
    }

    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    /// Dark title bar in the window colour, and the suite's backdrop (suite.json).
    fn apply_look(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let b = theme::load_backdrop();
        let translucent = self.gfx.translucent_ok && b != 0;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let caption: u32 = if translucent { 0xFFFF_FFFE } else { 0 }; // default (backdrop) or black
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let border: u32 = 0;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { 0 => BackdropType::None, 1 => BackdropType::MainWindow, _ => BackdropType::TransientWindow });
        self.painter.clear = if translucent { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        self.backdrop = Some(b);
    }

    fn set_hidden(&mut self, hidden: bool) {
        if hidden == self.hidden { return; }
        self.hidden = hidden;
        if !hidden { self.window.request_redraw(); } else { self.next_repaint = None; }
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        if self.backdrop.is_none() { self.apply_look(); }
        self.app.poll();
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, out.pixels_per_point, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        // graphics device gone: the window comes back at once in a new process (not in a loop, if it's lost right away)
        if self.gfx.lost() && self.started.elapsed() > Duration::from_secs(10) { self.app.restart_self = true; self.app.quit = true; }
        // first frame shown: this version of Cosmos Update starts fine (automatic rollback otherwise)
        if self.perf.frame(t0.elapsed().as_secs_f32() * 1000.0) { galaxy_update::mark_started_ok(APP_ID); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let mut next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        let app = &self.app;
        if self.perf.tick(app.rows_ms, app.check_ms, || app.ways_summary(), !self.hidden) {
            let t = Instant::now() + Duration::from_secs(1);
            next = Some(next.map_or(t, |n| n.min(t)));
        }
        self.next_repaint = if self.hidden { None } else { next };
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.start.unwrap_or_else(Instant::now)) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        WAKE_PENDING.store(false, Ordering::Release);
        if let Some(rt) = &self.rt && !rt.hidden { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // egui-winit answers RedrawRequested with `repaint: true`: passing it on would ask for the next frame
        // after every frame, forever. Later frames come from `next_repaint` (about_to_wait).
        if matches!(event, WindowEvent::RedrawRequested) { if !rt.hidden { rt.frame(); } return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => { rt.save_placement(); el.exit(); }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => {
                rt.note_placement();
                // minimising sends a 0×0 size
                let min = s.width == 0 || s.height == 0 || rt.window.is_minimized() == Some(true);
                rt.set_hidden(min);
                if !min { rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            }
            WindowEvent::Focused(f) => {
                rt.app.focused = f;
                if f { rt.backdrop = None; rt.app.refresh_rows(); rt.window.request_redraw(); } // other apps may have changed the theme or been closed
            }
            _ => {}
        }
        if resp.repaint && !rt.hidden { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        rt.view.update(&rt.app.view);
        if rt.app.quit { rt.save_placement(); el.set_control_flow(ControlFlow::Poll); el.exit(); return; } // with Wait the loop would only end at the next message
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn message(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::HSTRING;
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from("Cosmos Update"), MB_OK | MB_ICONERROR); }
}

pub fn run_window() -> i32 {
    let start = Instant::now();
    if ops::activate_existing() { return 0; }
    galaxy_update::app_start(APP_ID, env!("CARGO_PKG_VERSION"));
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    ops::set_app_id();
    let el = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => { message(&format!("Cosmos Update couldn't start:\n\n{e}")); return 1; }
    };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { start: Some(start), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(e) = h.error { message(&format!("Cosmos Update couldn't start:\n\n{e}")); return 1; }
    let Some(rt) = h.rt else { return 0 };
    // the window goes first, so a new one can open while an install is still being finished
    let app = { let rt = rt; rt.app };
    work::finish(&app.sh);
    if app.restart_self {
        // the new exe is in place (the background checker was restarted from it already)
        ops::spawn(&ops::exe_path(), &[]);
    }
    0
}

