//! Cosmos Play — game streaming from Sunshine / NVIDIA GameStream hosts to a Windows 11
//! laptop (ARM64) or desktop PC (x64). Part of Cosmos Suite. A Moonlight-compatible client built on
//! moonlight-common-c; GPL-3.0 (see About and LICENSE.txt).
//!
//! Command line:
//!   GalaxyPlay.exe          open (or bring the open window to the front)
//!   GalaxyPlay.exe --perf   performance-test mode (perf.jsonl)
//!   GalaxyPlay.exe --live-action galaxyplay-stream disconnect|quit   (from the Cosmos Taskbar Now Bar)
//!
//! The UI thread runs winit + egui. While streaming it is also the render thread: the decoder
//! thread wakes it for every decoded frame, which is drawn (NV12 → RGB shader) and presented right
//! away on a waitable flip-model swap chain; egui only runs when the overlay or a message is up.

#![windows_subsystem = "windows"]

mod app;
mod config;
mod gfx;
mod nv;
mod perf;
mod stream;
mod sys;
mod ui;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use windows::Win32::Foundation::HWND;

use app::{App, WinCmd};
use config::MouseMode;
use galaxy_gfx::painter::Painter;
use gfx::{Gfx, video::VideoRenderer};
use stream::{Frame, input};
use sys::{gaming, shell};

const CLASS: &str = "GalaxyStudio.Play";

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);
static ACTIONS: Mutex<Vec<input::Action>> = Mutex::new(Vec::new());

/// Wake the UI thread (coalesced): new video frame, session event, finished job.
fn wake() {
    if !WAKE_PENDING.swap(true, Ordering::AcqRel) {
        if let Some(p) = PROXY.get() { let _ = p.send_event(()); }
    }
}

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    video: VideoRenderer,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    perf: perf::Perf,
    /// The frame on screen (kept for redraws under the overlay; its texture stays reserved).
    current: Option<Frame>,
    next_repaint: Option<Instant>,
    hidden: bool,
    palette: usize,
    mmcss: Option<gaming::Mmcss>,
    exit_after_stream: bool,
    /// Last try to make the graphics device again after it was lost.
    recover_at: Option<Instant>,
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
        let ws = galaxy_window_state::WindowState::load("Play");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Play")
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1180.0, 760.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(600.0, 480.0))
            .with_class_name(CLASS);
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        window.set_visible(true);
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(crate::sys::shell::data_dir().join("shaders"));
        let gfx = Gfx::new(hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        let mut painter = Painter::new(&gfx.device)?;
        painter.clear = [0.0, 0.0, 0.0, 1.0];
        let video = VideoRenderer::new(&gfx.device)?;
        let (egui, state) = Self::new_egui(&window);
        let app = App::new(egui.clone(), gfx.device.clone(), gfx.adapter_name.clone(), Arc::new(wake));
        let (_, palette) = ui::load_look();
        ui::set_palette(palette);
        ui::apply_theme(&egui);
        let mut rt = Runtime { ws, window, hwnd, gfx, painter, video, egui, state, app, perf: perf::Perf::new(start), current: None, next_repaint: None,
            hidden: false, palette, mmcss: None, exit_after_stream: false, recover_at: None };
        rt.title_bar();
        rt.app.focus_changed(true);
        sys::live::listen(hwnd, |a| {
            let act = if a == sys::live::ACT_QUIT { input::Action::QuitAndDisconnect } else { input::Action::Disconnect };
            ACTIONS.lock().unwrap().push(act);
            wake();
        });
        Ok(rt)
    }

    fn new_egui(window: &Window) -> (egui::Context, egui_winit::State) {
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(|info| if info.delay.is_zero() { wake() });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, window, Some(window.scale_factor() as f32), None, Some(4096));
        (egui, state)
    }

    /// After a graphics driver restart or update the device is dead and the window would stay frozen:
    /// make the device and everything on it again. A new egui context sends its fonts anew.
    fn recover(&mut self) -> Result<(), String> {
        self.gfx.release();
        let size = self.window.inner_size();
        let gfx = Gfx::new(self.hwnd, size.width, size.height).map_err(|e| e.to_string())?;
        let mut painter = Painter::new(&gfx.device)?;
        painter.clear = self.painter.clear;
        self.video = VideoRenderer::new(&gfx.device)?;
        (self.gfx, self.painter) = (gfx, painter);
        (self.egui, self.state) = Self::new_egui(&self.window);
        ui::apply_theme(&self.egui);
        self.app.device_replaced(self.egui.clone(), self.gfx.device.clone(), self.gfx.adapter_name.clone());
        Ok(())
    }

    /// True-black title bar in dark mode (no Mica: the stream needs a plain flip swap chain).
    fn title_bar(&self) {
        use windows::Win32::Graphics::Dwm::*;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let c = ui::bg(0);
            let colorref: u32 = c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &colorref as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
    }

    /// Stream input goes to the host right now (not to the overlay).
    fn live(&self) -> bool { self.app.stream.as_ref().is_some_and(|s| s.session.started && !s.session.stopping && !s.overlay) }

    fn apply_win(&mut self) {
        for c in std::mem::take(&mut self.app.win) {
            match c {
                WinCmd::Fullscreen(on) => self.window.set_fullscreen(on.then_some(Fullscreen::Borderless(None))),
                WinCmd::Minimize => self.window.set_minimized(true),
                WinCmd::StreamCursor(live) => {
                    if live {
                        let rel = input::mouse_mode() == Some(MouseMode::Relative);
                        if rel { let _ = self.window.set_cursor_grab(CursorGrabMode::Confined); } else { let _ = self.window.set_cursor_grab(CursorGrabMode::None); }
                        self.window.set_cursor_visible(false); // the host draws its own cursor into the video
                    } else {
                        let _ = self.window.set_cursor_grab(CursorGrabMode::None);
                        self.window.set_cursor_visible(true);
                    }
                }
                WinCmd::InputBegin => {
                    if let Some(s) = &self.app.stream {
                        input::begin(self.hwnd, s.settings.mouse, s.settings.touch, self.app.settings.capture_system_keys, (s.settings.width, s.settings.height));
                    }
                    self.mmcss = gaming::Mmcss::games();
                }
            }
        }
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        let actions: Vec<_> = std::mem::take(&mut *ACTIONS.lock().unwrap());
        for a in actions { self.app.input_action(a); }
        let had_stream = self.app.stream.is_some();
        self.app.poll();
        self.apply_win();
        if had_stream && self.app.stream.is_none() {
            // stream over: free its frame and return to the normal UI
            self.current = None;
            self.video.reset();
            self.mmcss = None;
            if self.exit_after_stream { self.next_repaint = None; return; }
        }
        if self.gfx.lost() {
            if self.app.stream.is_some() {
                self.app.stream_ended("The graphics driver was restarted.".into());
            } else if self.recover_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
                self.recover_at = Some(Instant::now());
                if let Err(e) = self.recover() { shell::log(&format!("graphics: {e}")); }
            }
        }
        if self.app.stream.is_some() { self.stream_frame(t0) } else { self.ui_frame(t0) }
        self.apply_win();
        if self.gfx.lost() && !self.hidden { self.next_repaint = Some(Instant::now() + Duration::from_millis(200)); }
        let snap = self.app.stream.as_ref().map(|s| (s.stats.clone(), s.power));
        let screen = format!("{:?}", self.app.screen);
        self.perf.tick(&screen, snap.as_ref().map(|(a, b)| (a, b)));
        if self.perf.on() || self.app.stream.is_some() {
            // 1 s wake-ups for stats / perf lines (streaming wakes far more often anyway)
            let t = Instant::now() + Duration::from_secs(1);
            self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
        }
    }

    fn run_egui(&mut self) -> egui::FullOutput {
        let mut raw = self.state.take_egui_input(&self.window);
        // controller navigation in menus: D-pad moves focus, A presses (B is "back", in ui::draw)
        for n in std::mem::take(&mut self.app.nav) {
            use stream::gamepad::Nav;
            let dir = match n { Nav::Up => Some(egui::FocusDirection::Up), Nav::Down => Some(egui::FocusDirection::Down),
                Nav::Left => Some(egui::FocusDirection::Left), Nav::Right => Some(egui::FocusDirection::Right), _ => None };
            if let Some(d) = dir { self.egui.memory_mut(|m| m.move_focus(d)); }
            if n == Nav::Accept {
                for pressed in [true, false] {
                    raw.events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
                }
            }
            if n == Nav::Back { self.app.nav.push(n); }
        }
        let app = &mut self.app;
        let out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.app.nav.clear();
        self.state.handle_platform_output(&self.window, out.platform_output.clone());
        out
    }

    fn ui_frame(&mut self, t0: Instant) {
        let mut out = self.run_egui();
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        let rtv = self.gfx.backbuffer().cloned();
        if rtv.is_some() { self.gfx.wait(100); }
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, out.pixels_per_point, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(true); }
        if let Some(m) = self.window.current_monitor() {
            if let Some(hz) = m.refresh_rate_millihertz().filter(|hz| *hz > 0) { self.app.refresh_x100 = (hz / 10) as i32; }
            self.app.screen_px = m.size().into();
        }
        self.app.upd.frame(&self.egui);
        self.perf.frame(t0.elapsed().as_secs_f32() * 1000.0);
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next_repaint = if self.hidden { None }
            else if delay.is_zero() { Some(Instant::now()) }
            else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        if let (false, Some(p)) = (self.hidden, self.app.next_poll) { self.next_repaint = Some(self.next_repaint.map_or(p, |n| n.min(p))); }
    }

    fn stream_frame(&mut self, t0: Instant) {
        let (fresh, vsync, need_ui) = {
            let s = self.app.stream.as_ref().unwrap();
            let f = s.session.take_frame();
            let fresh = f.is_some();
            if let Some(f) = f { self.current = Some(f); }
            let need_ui = s.overlay || !s.session.started || s.session.stopping || s.poor || self.app.toast.is_some() || self.app.dialog.is_some();
            (fresh, s.settings.vsync || s.settings.frame_pacing, need_ui)
        };
        let ticked = self.app.stream_tick();
        if !fresh && !need_ui && !ticked { self.next_repaint = None; return; }
        if self.hidden { self.next_repaint = None; return; }
        // the swap chain's latency-1 wait: never queue frames ahead of the display
        self.gfx.wait(if vsync { 40 } else { 8 });
        let t_draw = Instant::now();
        let mut ppp_out = None;
        if need_ui { ppp_out = Some(self.run_egui()); }
        if let Some(rtv) = self.gfx.backbuffer().cloned() {
            let size = self.gfx.size;
            match &self.current {
                Some(f) => {
                    if let Some(r) = self.video.draw(&self.gfx.device, &self.gfx.ctx, &rtv, size, &f.tex, f.slice, f.width, f.height, f.color) {
                        input::set_video_rect(r);
                    }
                }
                None => unsafe { self.gfx.ctx.ClearRenderTargetView(&rtv, &[0.0, 0.0, 0.0, 1.0]) },
            }
            if let Some(mut out) = ppp_out {
                let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
                self.painter.paint_over(&self.gfx.ctx, Some(&rtv), size, out.pixels_per_point, &prims, &mut out.textures_delta);
                let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
                self.next_repaint = if delay.is_zero() { Some(Instant::now() + crate::sys::frame_interval()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
            } else { self.next_repaint = None; }
            self.gfx.present(vsync);
        } else if let Some(mut out) = ppp_out { self.painter.skip(&self.gfx.ctx, &mut out.textures_delta); }
        if fresh {
            if let (Some(s), Some(f)) = (&self.app.stream, &self.current) {
                let c = s.session.stats();
                c.rendered.fetch_add(1, Ordering::Relaxed);
                stream::stats::Stats::push(&c.render_us, t_draw.elapsed().as_micros() as u32);
                let now = unsafe { stream::ffi::LiGetMicroseconds() };
                if f.receive_us > 0 && now > f.receive_us { stream::stats::Stats::push(&c.e2e_us, (now - f.receive_us) as u32); }
                // frame pacing: more decoded frames waiting → show the next one at the next vsync
                if s.session.pending_frames() > 0 { wake(); }
            }
        }
        self.perf.frame(t0.elapsed().as_secs_f32() * 1000.0);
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
        let Some(rt) = &mut self.rt else { return };
        // streaming: draw right away (no round trip through WM_PAINT) for the lowest latency
        if rt.app.stream.is_some() { rt.frame(); } else if !rt.hidden { rt.window.request_redraw(); }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: winit::event::DeviceId, ev: DeviceEvent) {
        let Some(rt) = &self.rt else { return };
        if let DeviceEvent::MouseMotion { delta } = ev { if rt.live() { input::mouse_relative(delta.0, delta.1); } }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Not through egui-winit: it answers RedrawRequested with "repaint", which would ask for the
        // next redraw from every redraw and never let the window go idle.
        if matches!(event, WindowEvent::RedrawRequested) {
            if !rt.hidden || rt.app.stream.is_some() { rt.frame(); }
            return;
        }
        let live = rt.live();
        if live {
            // the host gets the mouse; keyboard comes through the low-level hook
            match &event {
                WindowEvent::CursorMoved { position, .. } => input::mouse_absolute(position.x as f32, position.y as f32),
                WindowEvent::MouseInput { state, button, .. } => {
                    let b = match button { MouseButton::Left => 1, MouseButton::Middle => 2, MouseButton::Right => 3, MouseButton::Back => 4, MouseButton::Forward => 5, _ => 0 };
                    if b != 0 { input::mouse_button(b, *state == ElementState::Pressed); }
                }
                WindowEvent::MouseWheel { delta, .. } => match delta {
                    MouseScrollDelta::LineDelta(x, y) => input::mouse_wheel(*x, *y),
                    MouseScrollDelta::PixelDelta(p) => input::mouse_wheel(p.x as f32 / 120.0, p.y as f32 / 120.0),
                },
                // not input: egui must know these when the overlay opens
                WindowEvent::Focused(_) | WindowEvent::ScaleFactorChanged { .. } => { let _ = rt.state.on_window_event(&rt.window, &event); }
                _ => {}
            }
        } else {
            let resp = rt.state.on_window_event(&rt.window, &event);
            if resp.repaint { if rt.app.stream.is_some() { wake(); } else if !rt.hidden { rt.window.request_redraw(); } }
        }
        match event {
            WindowEvent::CloseRequested => { rt.save_placement();
                if rt.app.stream.is_some() { rt.app.stop_stream(false); rt.exit_after_stream = true; wake(); } else { el.exit(); }
            }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement();
                let min = s.width == 0 || s.height == 0 || rt.window.is_minimized() == Some(true);
                rt.hidden = min;
                rt.app.visible = !min;
                if !min { rt.gfx.resize(s.width, s.height); if rt.app.stream.is_some() { wake(); } else { rt.window.request_redraw(); } }
            }
            WindowEvent::Occluded(o) => {
                rt.hidden = o || rt.window.is_minimized() == Some(true);
                rt.app.visible = !rt.hidden;
                if !rt.hidden { rt.window.request_redraw(); }
            }
            WindowEvent::Focused(f) => {
                rt.app.focus_changed(f);
                if f {
                    let (_, p) = ui::load_look();
                    if p != rt.palette { rt.palette = p; ui::set_palette(p); ui::apply_visuals(&rt.egui); rt.title_bar(); }
                    // winit drops the cursor clip when focus leaves: put it back for the stream
                    if live { rt.app.win.push(WinCmd::StreamCursor(true)); rt.apply_win(); }
                }
                rt.window.request_redraw();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        // winit waits once more after this, for as long as the control flow says: Poll = not at all
        let exit = || { el.set_control_flow(ControlFlow::Poll); el.exit(); };
        if rt.exit_after_stream && rt.app.stream.is_none() { exit(); return; }
        if rt.app.quit {
            if rt.app.stream.is_none() { exit(); return; }
            rt.app.quit = false; // never restart in the middle of a stream
            rt.app.upd.cancel_exit();
        }
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn activate_existing() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let class = windows::core::HSTRING::from(CLASS);
    let Ok(h) = (unsafe { FindWindowW(&class, None) }) else { return false };
    if h.is_invalid() { return false; }
    unsafe {
        if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
        let _ = SetForegroundWindow(h);
    }
    true
}

fn main() {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--live-action") { sys::live::forward(&args[i + 1..], CLASS); return; }
    if activate_existing() { return; }
    // after the "not a real start" exits, before any window/GPU work (counts failed starts)
    galaxy_update::app_start("Play", env!("CARGO_PKG_VERSION"));
    gaming::clean_stale_flag();
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Play"));
        let _ = windows::Win32::Media::MediaFoundation::MFStartup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_FULL);
        stream::ffi::gp_install_log();
    }
    input::set_notify(|a| { ACTIONS.lock().unwrap().push(a); wake(); });
    let el = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => { shell::message(&format!("Cosmos Play couldn't start:\n\n{e}"), true); return; }
    };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { start: Some(start), ..Default::default() };
    let _ = el.run_app(&mut h);
    gaming::flag_off();
    sys::live::clear();
    // installs a downloaded update now that the window is gone (restarts if asked)
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); }
    if let Some(e) = h.error { shell::message(&format!("Cosmos Play couldn't start:\n\n{e}"), true); }
}
