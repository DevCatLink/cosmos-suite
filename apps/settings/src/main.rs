//! Cosmos Settings — settings and tuning for Galaxy Book laptops (Windows 11 ARM64),
//! and an x64 desktop PC, part of Cosmos Suite. Every change is recorded in undo.json before it is
//! applied; admin changes run in a short-lived elevated copy of this exe (`--apply`, see elevate.rs).

#![windows_subsystem = "windows"]

mod actions;
mod app;
mod elevate;
mod gfx;
mod perf;
// Cosmos Gallery's shared media picker, copied verbatim (apps/gallery/src/picker): keep it identical
// to the original, including the helpers only Gallery uses.
#[allow(dead_code, clippy::all)]
mod picker;
mod power;
mod pure;
mod reg;
mod sys;
mod ui;
mod undo;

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

use app::App;
use gfx::{Gfx, painter::Painter};

/// Wakes the event loop when another thread (the live sampler, jobs) asks egui for a frame.
static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// The view to reopen next time (apps/common/window_state view store, `view.json`).
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
struct View { page: String }

const MAX_TEX: usize = 8192;

struct Runtime {
    view: galaxy_window_state::view::Store<View>,
    view_page: app::Page,
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied: Option<(usize, usize)>,
    /// None only while a lost graphics device can't be replaced yet.
    out: Option<(Gfx, Painter)>,
    /// Largest texture egui may use; see `renew_gfx`.
    max_tex: usize,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    next_repaint: Option<Instant>,
    /// Minimised: no frames, so the live readings stop (their "wanted" window runs out).
    hidden: bool,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, start: Option<Instant> }

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, start: Instant) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Settings");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Settings")
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1120.0, 760.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(560.0, 480.0))
            .with_class_name("GalaxyStudio.Settings")
            .with_drag_and_drop(false) // nothing here takes dropped files
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        window.set_visible(true);
        let size = window.inner_size();
        let gfx = Gfx::new(hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(|info| {
            // coalesced: one wake-up per burst of requests from other threads
            if info.delay.is_zero() && !WAKE_PENDING.swap(true, Ordering::AcqRel) {
                if let Some(p) = PROXY.get() { let _ = p.send_event(()); }
            }
        });
        // other Cosmos apps announce settings changes with "GalaxyStudio.SettingsChanged" (sys/appcfg.rs)
        sys::appcfg::listen(hwnd, egui.clone());
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(MAX_TEX));
        let args: Vec<String> = std::env::args().collect();
        // `--page` wins; otherwise the page that was open last time
        let (view, last) = galaxy_window_state::view::Store::<View>::load("Settings");
        let page = pure::search::arg(&args, "--page").and_then(app::Page::parse)
            .or_else(|| app::Page::parse(&last.page)).unwrap_or(app::Page::Performance);
        let mut app = App::new(hwnd.0 as isize, egui.clone(), start, page);
        app.point_at_args(&args);
        app.translucent_ok = gfx.translucent_ok;
        app.gpu_name = gfx.adapter_name.clone();
        ui::set_palette(app.palette);
        ui::apply_theme(&egui);
        Ok(Runtime { view, view_page: page, ws, window, hwnd, applied: None, out: Some((gfx, painter)), max_tex: MAX_TEX, egui, state, app, next_repaint: None, hidden: false })
    }

    /// Windows 11 backdrop (Mica/Acrylic) and the palette's title bar colour (true black by default).
    fn apply_look(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let (b, p) = (self.app.backdrop, self.app.palette);
        ui::set_palette(p);
        ui::apply_visuals(&self.egui);
        let translucent = self.app.translucent_ok && b != 0;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { 0 => BackdropType::None, 1 => BackdropType::MainWindow, _ => BackdropType::TransientWindow });
        let base = ui::bg(1);
        if let Some((_, painter)) = &mut self.out { painter.clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] }; }
        unsafe {
            let cap = ui::bg(0);
            let colorref: u32 = cap.r() as u32 | (cap.g() as u32) << 8 | (cap.b() as u32) << 16;
            let caption = if translucent { 0xFFFF_FFFEu32 } else { colorref };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
        self.applied = Some((b, p));
    }

    /// Make a new graphics device after Windows took the old one away. False: not possible yet (the
    /// driver is still being replaced).
    fn renew_gfx(&mut self) -> bool {
        self.out = None; // first, as a window takes only one composition target
        let size = self.window.inner_size();
        let Ok(gfx) = Gfx::new(self.hwnd, size.width, size.height) else { return false };
        let Ok(painter) = Painter::new(&gfx.device) else { return false };
        self.app.translucent_ok = gfx.translucent_ok;
        self.app.gpu_name = gfx.adapter_name.clone();
        self.out = Some((gfx, painter));
        self.applied = None;
        if let Some(p) = &mut self.app.picker { p.drop_textures(); }
        // egui sends its letters only once; with another size limit it draws and sends them again
        self.max_tex = if self.max_tex == MAX_TEX { MAX_TEX - 1 } else { MAX_TEX };
        self.state.egui_input_mut().max_texture_side = Some(self.max_tex);
        true
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        self.app.poll();
        if self.out.as_ref().is_none_or(|(g, _)| g.lost()) && !self.renew_gfx() {
            self.next_repaint = Some(Instant::now() + Duration::from_secs(1));
            return;
        }
        if self.applied != Some((self.app.backdrop, self.app.palette)) { self.apply_look(); }
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        if let Some((gfx, painter)) = &mut self.out {
            let rtv = gfx.backbuffer();
            painter.paint(&gfx.ctx, rtv, gfx.size, out.pixels_per_point, &prims, &out.textures_delta);
            if rtv.is_some() { gfx.present(); }
        }
        out.textures_delta.clear();
        self.app.upd.frame(&self.egui); // first call = this version started fine
        self.app.perf_mon.frame(t0.elapsed().as_secs_f32() * 1000.0);
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let mut next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        // perf mode writes one line per second; otherwise an idle window never wakes up
        if self.app.perf_mon.tick(self.app.page.name()) {
            let t = Instant::now() + Duration::from_secs(1);
            next = Some(next.map_or(t, |n| n.min(t)));
        }
        self.next_repaint = next;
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
        // minimised: no frames, but finished work is still taken in (e.g. index after a download)
        if let Some(rt) = &mut self.rt { if rt.hidden { rt.app.poll(); } else { rt.window.request_redraw(); } }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Drawn here and not passed on: egui-winit answers RedrawRequested with "repaint", which would
        // ask for the next frame straight away and keep an idle window drawing nonstop.
        if matches!(event, WindowEvent::RedrawRequested) { if !rt.hidden { rt.frame(); } return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => { rt.save_placement(); el.exit(); }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement();
                // minimising sends a 0×0 size (winit has no occlusion events on Windows)
                let min = s.width == 0 || s.height == 0 || rt.window.is_minimized() == Some(true);
                rt.hidden = min;
                if min { rt.next_repaint = None; } else { if let Some((gfx, _)) = &mut rt.out { gfx.resize(s.width, s.height); } rt.window.request_redraw(); }
            }
            // the suite's look may have been changed in another Cosmos app
            WindowEvent::Focused(true) => { (rt.app.backdrop, rt.app.palette) = ui::load_look(); rt.app.on_focus(); rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint && !rt.hidden { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.page != rt.view_page {
            rt.view_page = rt.app.page;
            rt.view.update(&View { page: rt.view_page.id().into() });
        }
        // Poll: winit waits once more after exit() here, for as long as the control flow says
        if rt.app.quit { el.set_control_flow(ControlFlow::Poll); el.exit(); return; }
        // the "Keep changes?" countdown also runs out while the window is minimised
        if let (true, Some(t)) = (rt.hidden, rt.app.pending_mode.as_ref().and_then(|p| p.until)) {
            if t <= Instant::now() { rt.app.poll(); } else { el.set_control_flow(ControlFlow::WaitUntil(t)); return; }
        }
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    // Elevated helper mode: perform exactly the listed allow-listed actions and exit (no window).
    if args.get(1).map(String::as_str) == Some("--apply") {
        std::process::exit(elevate::run_cli(&args[2..]));
    }
    if sys::handover::hand_over(&args) { return; }
    galaxy_update::app_start("Settings", env!("CARGO_PKG_VERSION"));
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Settings"));
    }
    let el = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => { h_error(&e.to_string()); return; }
    };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { start: Some(start), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &mut h.rt { rt.window.set_visible(false); rt.app.settle(); }
    // a display mode still on trial ("Keep changes?") goes back before we leave
    if let Some(p) = h.rt.as_mut().and_then(|rt| rt.app.pending_mode.take()) { let _ = sys::displaymode::apply(&p.device, &p.old, true); }
    // install a downloaded update after we're gone (restart on the same page if asked)
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&["--page".to_string(), rt.app.page.id().to_string()]); }
    if let Some(e) = h.error { h_error(&e); }
}

fn h_error(e: &str) {
    let msg = windows::core::HSTRING::from(format!("Cosmos Settings couldn't start:\n\n{e}"));
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Settings"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR); }
}
