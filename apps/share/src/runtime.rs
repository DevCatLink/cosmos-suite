//! The UI thread: winit event loop (allowed off the main thread, so a host like Cosmos Taskbar can
//! run it next to its own UI), the hidden helper window (tray, single-instance hand-off,
//! clipboard), the main window and the toast window. Windows are created on demand and freed
//! when closed; an idle loop sits in GetMessage (no CPU).

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{EventLoopBuilderExtWindows, IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowId, WindowLevel};

use windows::Win32::Foundation::{HWND, POINT};

use galaxy_gfx::{Gfx, Options, painter::Painter};
use crate::settings::{self, Backdrop};
use crate::{hub, link, log, net, sys, ui};

// ------------------------------------------------------------------ windows

#[derive(Debug)]
pub(crate) enum UserEvent { Wake }

struct Win {
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    next: Option<Instant>,
    /// The graphics device is gone: replace the window.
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
        let mut gfx = Gfx::new(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(hub::wake);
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
            let caption: u32 = if translucent { 0xFFFF_FFFE } else { 0 }; // true black caption
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { Backdrop::Solid => BackdropType::None, Backdrop::Mica => BackdropType::MainWindow, Backdrop::Acrylic => BackdropType::TransientWindow });
        self.painter.clear = if translucent { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        translucent
    }

    /// Run egui and present. Returns the closure's result.
    fn frame<R>(&mut self, f: impl FnMut(&mut egui::Ui) -> R) -> R {
        let t = Instant::now();
        let raw = self.state.take_egui_input(&self.window);
        let mut f = f;
        let mut result = None;
        let mut out = self.egui.run_ui(raw, |ui| result = Some(f(ui)));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        self.lost |= self.gfx.lost();
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        sys::perf::frame(t.elapsed().as_secs_f32() * 1000.0);
        result.unwrap()
    }
}

pub(crate) struct App {
    t0: Instant,
    background: bool,
    main: Option<Win>,
    /// Where the main window was left (apps/common/window_state); tracked while it is open.
    main_state: Option<galaxy_window_state::WindowState>,
    /// Remembers the open page across restarts.
    saved_view: galaxy_window_state::view::Store<ui::main_view::SavedView>,
    toast: Option<Win>,
    view: ui::main_view::View,
    toast_view: ui::toast::ToastView,
    toast_h: f32,
    drops: Vec<PathBuf>,
    tray_tip: String,
    beacon_for: usize,
    /// The beacon was started for the host's panel: stop it when that closes.
    beacon_on: bool,
    error: Option<String>,
    started: bool,
}

fn system_scale() -> f32 { unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0 } }

/// Bottom-right corner for pop-ups: the host's anchor (e.g. above Cosmos Taskbar) or the work area.
fn corner() -> (i32, i32) {
    if let Some(f) = crate::HOOKS.get().and_then(|h| h.popup_anchor.as_ref()) && let Some(p) = f() { return p; }
    let (_, _, r, b) = work_area();
    (r, b)
}

/// Work area (screen minus taskbar) in physical pixels.
fn work_area() -> (i32, i32, i32, i32) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut r = RECT::default();
    unsafe { let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    (r.left, r.top, r.right, r.bottom)
}

impl App {
    /// Go to the page (and text to send) that was asked for, then show the window.
    fn show_requested(&mut self, el: &ActiveEventLoop) {
        if crate::HOOKS.get().and_then(|h| h.on_open.as_ref()).is_some_and(|f| f()) {
            // shown in the host's panel, which also takes the page and the text
            hub::lock().show_window = false;
            return;
        }
        let (page, text) = { let mut s = hub::lock(); s.show_window = false; (s.open_page.take(), s.pending_text.take()) };
        if let Some(p) = page {
            self.view.page = crate::embed::to_page(p);
        }
        if let Some(t) = text { self.view.text = t; }
        self.open_main(el);
    }

    fn open_main(&mut self, el: &ActiveEventLoop) {
        if let Some(w) = &self.main {
            w.window.set_minimized(false);
            w.window.set_visible(true);
            w.window.focus_window();
            w.window.request_redraw(); // the page may have changed while the window was already in front
            unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(w.hwnd); }
            return;
        }
        let icon = Icon::from_resource(1, None).ok();
        let attrs = Window::default_attributes()
            .with_title("Cosmos Share")
            .with_inner_size(winit::dpi::LogicalSize::new(460.0, 760.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(380.0, 480.0))
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_visible(false); // placed where it was left, then shown
        match Win::new(el, attrs) {
            Ok(mut w) => {
                let ws = galaxy_window_state::WindowState::load("Share");
                if ws.place(w.hwnd, false) { w.window.set_maximized(true); }
                w.window.set_visible(true);
                self.main_state = Some(ws);
                self.view.backdrop = settings::suite_backdrop();
                self.view.translucent = w.backdrop(self.view.backdrop);
                self.view.hwnd = Some(w.hwnd);
                self.view.name_edit = hub::lock().settings.device_name.clone();
                w.window.request_redraw();
                self.main = Some(w);
                hub::UI_HIDDEN.store(false, Ordering::Relaxed);
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn close_main(&mut self) {
        // free the window, GPU resources and egui state; keep running in the tray
        if let Some(ws) = self.main_state.take() { ws.save_now(); }
        self.main = None;
        self.view.icons.clear();
        self.view.targets.clear();
        hub::UI_HIDDEN.store(true, Ordering::Relaxed);
        net::mdns::browse_qs(false);
        let _ = net::ble::beacon(false);
        if hub::lock().pairing.is_some() { link::stop_pairing(); }
    }

    /// After a graphics driver reset the windows would stay blank: open them again.
    fn replace_lost(&mut self, el: &ActiveEventLoop) {
        if self.toast.as_ref().is_some_and(|t| t.lost) { self.toast = None; self.toast_view.icons.clear(); }
        if !self.main.as_ref().is_some_and(|w| w.lost) { return; }
        log("graphics device lost, opening the window again");
        if let Some(ws) = self.main_state.take() { ws.save_now(); }
        self.main = None;
        self.view.icons.clear();
        self.view.targets.clear();
        self.open_main(el);
        if let Some(e) = self.error.take() { log(&e); self.close_main(); }
    }

    fn update_toast_window(&mut self, el: &ActiveEventLoop) {
        let want = !hub::lock().toasts.is_empty();
        match (&self.toast, want) {
            (None, true) => {
                let s = system_scale();
                let (right, bottom) = corner();
                let (w, h) = ((ui::toast::WIDTH * s) as i32, (200.0 * s) as i32);
                let attrs = Window::default_attributes()
                    .with_title("Cosmos Share")
                    .with_decorations(false)
                    .with_resizable(false)
                    .with_transparent(true)
                    .with_window_level(WindowLevel::AlwaysOnTop)
                    .with_skip_taskbar(true)
                    .with_active(false)
                    .with_inner_size(winit::dpi::PhysicalSize::new(w as u32, h as u32))
                    .with_position(winit::dpi::PhysicalPosition::new(right - w - (12.0 * s) as i32, bottom - h - (12.0 * s) as i32));
                match Win::new(el, attrs) {
                    Ok(mut t) => { t.painter.clear = [0.0; 4]; t.window.request_redraw(); self.toast = Some(t); self.toast_h = 200.0; }
                    Err(e) => log(&format!("toast window: {e}")),
                }
            }
            (Some(_), false) => { self.toast = None; self.toast_view.icons.clear(); }
            _ => {}
        }
    }

    fn paint_main(&mut self) {
        let Some(w) = &mut self.main else { return };
        let v = &mut self.view;
        w.frame(|ui| ui::main_view::draw(ui, v));
        if sys::perf::FIRST_FRAME_MS.load(Ordering::Relaxed) == 0 {
            sys::perf::FIRST_FRAME_MS.store(self.t0.elapsed().as_millis().max(1) as u64, Ordering::Relaxed);
        }
    }

    fn paint_toast(&mut self) {
        let Some(t) = &mut self.toast else { return };
        let tv = &mut self.toast_view;
        let h = t.frame(|ui| {
            egui::Frame::new().inner_margin(egui::Margin::same(8)).show(ui, |ui| ui::toast::draw(ui, tv)).inner
        }) + 16.0;
        // fit the window to its content, anchored to the bottom-right corner
        if (h - self.toast_h).abs() > 1.0 && h > 20.0 {
            self.toast_h = h;
            let s = t.window.scale_factor() as f32;
            let (right, bottom) = corner();
            let (pw, ph) = ((ui::toast::WIDTH * s) as i32, (h * s) as i32);
            let _ = t.window.request_inner_size(winit::dpi::PhysicalSize::new(pw as u32, ph as u32));
            t.window.set_outer_position(winit::dpi::PhysicalPosition::new(right - pw - (12.0 * s) as i32, bottom - ph - (12.0 * s) as i32));
            t.window.request_redraw();
        }
    }

    /// Bring state that lives outside the UI in line with what's on screen.
    fn sync(&mut self) {
        let (pending, ble_wake, tip) = {
            let s = hub::lock();
            let tip = if s.phone.connected {
                format!("Cosmos Share · {}{}", s.phone.name, s.phone.battery.map(|b| format!(" · {b} %")).unwrap_or_default())
            } else if s.settings.visible { "Cosmos Share · ready to receive".into() } else { "Cosmos Share · hidden".into() };
            (s.pending_send.len(), s.settings.ble_wake, tip)
        };
        if tip != self.tray_tip { sys::tray::set_tip(&tip); self.tray_tip = tip; }
        let share_visible = self.main.is_some() && self.view.page == ui::main_view::Page::Share || crate::embed::sending();
        net::mdns::browse_qs(share_visible);
        if !share_visible && std::mem::take(&mut self.beacon_on) { let _ = net::ble::beacon(false); self.beacon_for = 0; }
        // wake phones over Bluetooth once per new batch of files to send
        if share_visible && ble_wake && pending > 0 && pending != self.beacon_for {
            self.beacon_for = pending;
            self.beacon_on = crate::embed::sending();
            if let Err(e) = net::ble::beacon(true) { log(&e); }
        }
        if pending == 0 { self.beacon_for = 0; }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.started { return; }
        self.started = true;
        sys::tray::create(!crate::hosted());
        if !self.background || hub::lock().show_window { self.show_requested(el); }
        else { hub::UI_HIDDEN.store(true, Ordering::Relaxed); }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _e: UserEvent) {
        if let Some(w) = &self.main { w.window.request_redraw(); }
        if let Some(t) = &self.toast { t.window.request_redraw(); }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let is_main = self.main.as_ref().is_some_and(|w| w.window.id() == id);
        let w = if is_main { self.main.as_mut() } else { self.toast.as_mut().filter(|t| t.window.id() == id) };
        let Some(w) = w else { return };
        // first: egui-winit asks for a repaint after every RedrawRequested, i.e. forever
        if matches!(event, WindowEvent::RedrawRequested) {
            if is_main { self.paint_main(); } else { self.paint_toast(); }
            return;
        }
        let resp = w.state.on_window_event(&w.window, &event);
        match event {
            WindowEvent::CloseRequested if is_main => { self.close_main(); return; }
            WindowEvent::Moved(_) if is_main => { if let Some(ws) = &self.main_state { ws.changed(); } }
            WindowEvent::Resized(s) => {
                if is_main && let Some(ws) = &self.main_state { ws.changed(); }
                w.gfx.resize(s.width, s.height);
                w.window.request_redraw();
            }
            WindowEvent::Focused(true) if is_main => {
                // suite theme may have changed in another Cosmos app
                let b = settings::suite_backdrop();
                if b != self.view.backdrop { self.view.backdrop = b; self.view.translucent = w.backdrop(b); }
                w.window.request_redraw();
            }
            WindowEvent::DroppedFile(p) if is_main => { self.drops.push(p); }
            _ => {}
        }
        if resp.repaint { w.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if sys::tray::QUIT.load(Ordering::Relaxed) || self.error.is_some() {
            el.set_control_flow(ControlFlow::Poll); // winit would first wait for the next message
            el.exit();
            return;
        }
        self.replace_lost(el);
        let show = hub::lock().show_window; // own statement: show_requested locks the hub again
        if show { self.show_requested(el); }
        if !self.drops.is_empty() {
            let files = std::mem::take(&mut self.drops);
            // where the files were dropped: onto a device avatar sends right away
            let at = self.main.as_ref().map(|w| {
                let mut pt = POINT::default();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(w.hwnd, &mut pt);
                }
                let s = w.window.scale_factor() as f32;
                egui::pos2(pt.x as f32 / s, pt.y as f32 / s)
            });
            self.view.drop_files(files, at);
            if let Some(w) = &self.main { w.window.request_redraw(); }
        }
        self.saved_view.update(&ui::main_view::SavedView { page: self.view.page }); // writes only on change
        self.update_toast_window(el);
        self.sync();
        let expiry = ui::toast::expire();
        let now = Instant::now();
        let mut wake: Option<Instant> = expiry;
        for w in [self.main.as_ref(), self.toast.as_ref()].into_iter().flatten() {
            match w.next {
                Some(t) if t <= now => w.window.request_redraw(),
                Some(t) => wake = Some(wake.map_or(t, |x| x.min(t))),
                None => {}
            }
        }
        if expiry.is_some_and(|e| e <= now) && let Some(t) = &self.toast { t.window.request_redraw(); }
        el.set_control_flow(match wake { Some(t) if t > now => ControlFlow::WaitUntil(t), Some(_) => ControlFlow::Poll, None => ControlFlow::Wait });
    }
}


/// Run the UI loop on the current thread until Quit / `ShareHandle::stop`.
pub(crate) fn run(background: bool, ready: std::sync::mpsc::Sender<Result<(), String>>) -> Option<String> {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let el: EventLoop<UserEvent> = match EventLoop::with_user_event().with_any_thread(true).build() {
        Ok(e) => e,
        Err(e) => { let _ = ready.send(Err(e.to_string())); return None; }
    };
    // winit registers the keyboard and mouse for raw input, for device events we don't use. In the
    // taskbar that has a side effect: while a window of a process with raw keyboard input is in
    // front, Windows doesn't call that process's own low-level keyboard hook, so the second press
    // of Win slipped past the taskbar and opened Windows' Start.
    el.listen_device_events(winit::event_loop::DeviceEvents::Never);
    let proxy = el.create_proxy();
    hub::set_waker(move || {
        let _ = proxy.send_event(UserEvent::Wake);
        if let Some(f) = crate::HOOKS.get().and_then(|h| h.on_change.as_ref()) { f(); }
    });
    let _ = ready.send(Ok(()));
    let (saved_view, last) = galaxy_window_state::view::Store::<ui::main_view::SavedView>::load("Share");
    let mut view = ui::main_view::View::new();
    view.page = last.page;
    let mut app = App {
        t0: Instant::now(), background, main: None, main_state: None, saved_view, toast: None, view, toast_view: Default::default(), toast_h: 0.0,
        drops: vec![], tray_tip: String::new(), beacon_for: 0, beacon_on: false, error: None, started: false,
    };
    let _ = el.run_app(&mut app);
    sys::tray::remove();
    app.error
}
