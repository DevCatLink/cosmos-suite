//! GalaxyStudioSetup.exe: installs Cosmos Suite on an x64 PC (the desktop PC: Ryzen 7 5700X3D,
//! Radeon RX 7900 GRE, two 1440p screens) for the current user, without admin rights and without
//! telemetry. The apps are inside this exe (xz-packed, see payload.rs).
//!
//! `GalaxyStudioSetup.exe`              install, or modify/repair the existing install
//! (stops with a message on a PC with an ARM processor: these apps are x64)
//! `GalaxyStudioSetup.exe --uninstall`  remove it (Windows Settings → Apps runs this)
//!
//! winit + egui on Direct3D 11 like the other Cosmos apps (same One UI look as Cosmos Update).
#![windows_subsystem = "windows"]

mod catalog;
mod gfx;
mod install;
mod payload;
mod sys;
mod theme;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;

use gfx::{Gfx, painter::Painter};

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

struct Runtime {
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    setup: ui::Setup,
    look_applied: bool,
    next_repaint: Option<Instant>,
}

struct Handler { rt: Option<Runtime>, error: Option<String>, uninstall_root: Option<PathBuf>, start_uninstall: Option<PathBuf> }

impl Runtime {
    fn new(el: &ActiveEventLoop, uninstall_root: Option<PathBuf>) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let title = if uninstall_root.is_some() { "Remove Cosmos Suite" } else { "Cosmos Suite Setup" };
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(820.0, 720.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(560.0, 520.0))
            .with_class_name("GalaxyStudio.Setup")
            .with_no_redirection_bitmap(true); // content comes from DirectComposition
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        // centred on the main screen
        if let Some(m) = window.primary_monitor().or_else(|| window.current_monitor()) {
            let (ms, mp, ws) = (m.size(), m.position(), window.outer_size());
            window.set_outer_position(winit::dpi::PhysicalPosition::new(mp.x + (ms.width as i32 - ws.width as i32) / 2, mp.y + (ms.height as i32 - ws.height as i32) / 2));
        }
        let size = window.inner_size();
        let gfx = Gfx::new(hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(|info| {
            if info.delay.is_zero() && !WAKE_PENDING.swap(true, Ordering::AcqRel) && let Some(p) = PROXY.get() { let _ = p.send_event(()); }
        });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(4096));
        theme::apply(&egui);
        Ok(Runtime { window, hwnd, gfx, painter, egui, state, setup: ui::Setup::new(uninstall_root), look_applied: false, next_repaint: None })
    }

    /// Dark title bar and the suite's backdrop (suite.json), like every Cosmos app.
    fn apply_look(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let b = theme::load_backdrop();
        let translucent = self.gfx.translucent_ok && b != 0;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let caption: u32 = if translucent { 0xFFFF_FFFE } else { 0 };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b { 0 => BackdropType::None, 1 => BackdropType::MainWindow, _ => BackdropType::TransientWindow });
        self.painter.clear = if translucent { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        self.look_applied = true;
    }

    fn frame(&mut self) {
        if !self.look_applied { self.apply_look(); }
        let raw = self.state.take_egui_input(&self.window);
        let setup = &mut self.setup;
        let out = self.egui.run_ui(raw, |ui| ui::draw(ui, setup));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        if let Some(rtv) = self.gfx.backbuffer().cloned() {
            self.painter.paint(&self.gfx.ctx, &rtv, self.gfx.size, out.pixels_per_point, &prims, &out.textures_delta);
            self.gfx.present();
        }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next_repaint = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
    }

    fn busy(&self) -> bool { self.setup.page == ui::Page::Working }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.uninstall_root.clone()) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        WAKE_PENDING.store(false, Ordering::Release);
        if let Some(rt) = &self.rt { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // not through egui-winit: it answers every redraw with "repaint", which would redraw forever while idle
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            // closing in the middle of an install would leave it half done: the button says "Please wait"
            WindowEvent::CloseRequested => if !rt.busy() { el.exit(); },
            WindowEvent::Resized(s) => { if s.width > 0 && s.height > 0 { rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); } }
            WindowEvent::Focused(true) => { rt.look_applied = false; rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.setup.quit {
            // (called once more while the loop winds down: don't overwrite it with None)
            if let Some(r) = rt.setup.start_uninstall.take() { self.start_uninstall = Some(r); }
            el.exit();
            return;
        }
        match rt.next_repaint {
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// Uninstall can't delete the folder its own exe is in: run a copy from %TEMP% instead.
fn relaunch_uninstaller(root: &std::path::Path) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let tmp = std::env::temp_dir().join(format!("GalaxyStudioUninstall-{}.exe", std::process::id()));
    if std::fs::copy(&me, &tmp).is_err() { return false; }
    // (not started in the install folder: Windows can't remove a program's current folder)
    std::process::Command::new(&tmp).arg("--uninstall-from").arg(root).current_dir(std::env::temp_dir()).spawn().is_ok()
}

/// Test builds only (`--features selftest`): install / uninstall without the window.
///   --selftest-install <root> <App,App…> [shortcuts] [shell] [code=<code>]     --selftest-uninstall <root> [wipe]
#[cfg(feature = "selftest")]
fn selftest(args: &[String]) -> bool {
    let p: install::Shared = Default::default();
    match args.first().map(String::as_str) {
        Some("--selftest-install") => install::run_install(install::Plan {
            root: PathBuf::from(&args[1]), apps: args[2].split(',').map(str::to_string).collect(), extras: vec![],
            replace_windows_taskbar: true, taskbar_autostart: true, background_updates: true,
            desktop_shortcuts: args.iter().any(|a| a == "shortcuts"),
            galaxy_shell: args.iter().any(|a| a == "shell"),
            access_code: args.iter().find_map(|a| a.strip_prefix("code=")).unwrap_or_default().to_string(),
        }, p.clone()),
        Some("--selftest-uninstall") => install::run_uninstall(PathBuf::from(&args[1]), args.get(2).is_none(), p.clone()),
        _ => return false,
    }
    let g = p.lock().unwrap();
    let text = format!("{}\nRESULT {:?}\n", g.log.join("\n"), g.done);
    let _ = std::fs::write(std::env::temp_dir().join("selftest.log"), text);
    true
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "selftest")]
    if selftest(&args) { return; }
    let value_after = |k: &str| args.iter().position(|a| a.eq_ignore_ascii_case(k)).and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a.eq_ignore_ascii_case("--uninstall")) {
        let root = install::existing_root().or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from))).filter(|r| install::is_install(r));
        match root {
            Some(r) if relaunch_uninstaller(&r) => {}
            _ => sys::message("Cosmos Suite isn't installed (or its folder is gone).", false),
        }
        return;
    }
    let uninstall_root = value_after("--uninstall-from").map(PathBuf::from);
    // (the uninstaller copy may start while the setup that launched it is still closing)
    if !sys::single_instance(Duration::from_secs(if uninstall_root.is_some() { 10 } else { 0 })) { sys::message("Cosmos Suite Setup is already running.", false); return; }
    // (uninstalling works everywhere)
    if uninstall_root.is_none() && sys::is_arm_pc() {
        sys::message("This setup is for PCs with an Intel or AMD processor, and this PC has an ARM processor (Snapdragon).\n\nThe apps in it would run slowly here. Use the ARM versions of the Cosmos apps instead, the ones made for the laptop.\n\nNothing was installed.", false);
        return;
    }
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let el = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => { sys::message(&format!("Cosmos Suite Setup couldn't start:\n\n{e}"), true); return; }
    };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { rt: None, error: None, uninstall_root: uninstall_root.clone(), start_uninstall: None };
    let _ = el.run_app(&mut h);
    if let Some(e) = h.error { sys::message(&format!("Cosmos Suite Setup couldn't start:\n\n{e}"), true); }
    drop(h.rt);
    // "Uninstall…" on the welcome page: the same as Windows Settings' Uninstall
    if let Some(r) = h.start_uninstall && !relaunch_uninstaller(&r) { sys::message("Couldn't start the uninstaller.", true); }
    if uninstall_root.is_some() { install::delete_self_later(); }
}
