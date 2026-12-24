//! Cosmos Tasks — a light task manager for Windows 11 on ARM64 laptops and x64 PCs,
//! part of Cosmos Suite. Processes grouped by app, live performance graphs with throttling and
//! battery power, startup apps, services, "What's slowing me down?", and an opt-in replacement for
//! Windows Task Manager (sys/ifeo.rs).
//!
//! Command line:
//!   GalaxyTasks.exe                       open (or bring the open window to the front)
//!   GalaxyTasks.exe <path>\taskmgr.exe …  started by Windows in place of Task Manager (replacement on)
//!   GalaxyTasks.exe --restore-taskmgr     give Task Manager back to Windows (one UAC prompt)
//!   GalaxyTasks.exe --admin <id> <value>  elevated helper, allow-listed actions only (sys/elevate.rs)
//!   GalaxyTasks.exe --perf                performance-test mode (perf.jsonl)
//!   GalaxyTasks.exe --elevated            (internal) the window reopened as administrator

#![windows_subsystem = "windows"]

mod app;
mod monitor;
mod perf;
mod ring;
mod settings;
mod sys;
mod ui;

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
use galaxy_gfx::{Gfx, Options, painter::Painter};
use sys::{elevate, ifeo, shell};

/// Side of the largest texture, in pixels.
const MAX_TEX: usize = 4096;

const CLASS: &str = "GalaxyStudio.Tasks";

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Asks the event loop for a frame from any thread; many requests at once become one wake-up.
fn wake() {
    if !WAKE_PENDING.swap(true, Ordering::AcqRel) && let Some(p) = PROXY.get() { let _ = p.send_event(()); }
}

/// The view to reopen next time (apps/common/window_state view store, `view.json`).
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
struct View { tab: String, sort: String, ascending: bool }

impl View {
    fn of(app: &App) -> Self { View { tab: format!("{:?}", app.tab), sort: format!("{:?}", app.sort.0), ascending: !app.sort.1 } }
}

/// Every sortable column, for turning the saved name back into one.
const COLS: [app::Col; 8] = [app::Col::Name, app::Col::Cpu, app::Col::Ram, app::Col::Disk, app::Col::Net, app::Col::Gpu, app::Col::Npu, app::Col::Power];

/// Every tab, for turning the saved name back into a tab.
const TABS: [app::Tab; 8] = [app::Tab::Processes, app::Tab::Performance, app::Tab::Details, app::Tab::Slow,
    app::Tab::Startup, app::Tab::Services, app::Tab::Galaxy, app::Tab::Options];

struct Runtime {
    view: galaxy_window_state::view::Store<View>,
    /// Tab and sort order as last stored.
    view_of: (app::Tab, (app::Col, bool)),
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
    /// Minimised: no sampling, no frames.
    hidden: bool,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, start: Option<Instant>, debugger: bool }

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, start: Instant, debugger: bool) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Tasks");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Tasks")
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1100.0, 720.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(520.0, 420.0))
            .with_class_name(CLASS)
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        window.set_visible(true);
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(crate::sys::shell::data_dir().join("shaders"));
        let mut gfx = Gfx::new(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        egui.set_request_repaint_callback(|info| if info.delay.is_zero() { wake(); });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(MAX_TEX));
        let mut app = App::new(hwnd.0 as isize, egui.clone(), start, debugger);
        app.translucent_ok = gfx.translucent_ok;
        app.gpu_name = gfx.adapter_name.clone();
        ui::set_palette(app.palette);
        ui::apply_theme(&egui);
        if app.settings.always_on_top { ui::set_topmost(app.hwnd, true); }
        let (view, last) = galaxy_window_state::view::Store::<View>::load("Tasks");
        if let Some(t) = TABS.into_iter().find(|t| format!("{t:?}") == last.tab) { app.tab = t; }
        if let Some(c) = COLS.into_iter().find(|c| format!("{c:?}") == last.sort) { app.sort = (c, !last.ascending); }
        app.open_tab(app.tab);
        let view_of = (app.tab, app.sort);
        if app.settings.hotkey || sys::hotkey::old_path().exists() { app.apply_hotkey(true); }
        Ok(Runtime { view, view_of, ws, window, hwnd, applied: None, out: Some((gfx, painter)), max_tex: MAX_TEX, egui, state, app, next_repaint: None, hidden: false })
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
        let clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] };
        if let Some((_, p)) = &mut self.out { p.clear = clear; }
        unsafe {
            let cap = ui::bg(0);
            let colorref: u32 = cap.r() as u32 | (cap.g() as u32) << 8 | (cap.b() as u32) << 16;
            let caption = if translucent { 0xFFFF_FFFEu32 } else { colorref };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
        self.applied = Some((b, p));
    }

    fn set_hidden(&mut self, hidden: bool) {
        if hidden == self.hidden { return; }
        self.hidden = hidden;
        self.app.visible = !hidden;
        self.app.monitor.set_visible(!hidden);
        if !hidden { self.window.request_redraw(); } else { self.next_repaint = None; }
    }

    /// Make a new graphics device after Windows took the old one away. False: not possible yet (the
    /// driver is still being replaced).
    fn renew_gfx(&mut self) -> bool {
        self.out = None; // first, as a window takes only one composition target
        let size = self.window.inner_size();
        let Ok(mut gfx) = Gfx::again(Options::default(), self.hwnd, size.width, size.height) else { return false };
        gfx.watch(wake);
        let Ok(painter) = Painter::new(&gfx.device) else { return false };
        self.app.translucent_ok = gfx.translucent_ok;
        self.app.gpu_name = gfx.adapter_name.clone();
        self.out = Some((gfx, painter));
        self.applied = None;
        self.app.drop_textures();
        // egui sends its letters only once; with another size limit it draws and sends them again
        self.max_tex = if self.max_tex == MAX_TEX { MAX_TEX - 1 } else { MAX_TEX };
        self.state.egui_input_mut().max_texture_side = Some(self.max_tex);
        true
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        self.app.poll();
        if self.out.as_ref().is_none_or(|(g, _)| g.lost()) && !self.renew_gfx() {
            self.next_repaint = (!self.hidden).then(|| Instant::now() + Duration::from_secs(1));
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
            painter.paint(&gfx.ctx, rtv.as_ref(), gfx.size, out.pixels_per_point, &prims, &mut out.textures_delta);
            if rtv.is_some() { gfx.present(); }
        }
        self.app.upd.frame(&self.egui); // first call = this version started fine
        if self.app.perf.frame(t0.elapsed().as_secs_f32() * 1000.0) { ifeo::started_ok(); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let mut next = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        let snap = self.app.snap.clone();
        if self.app.perf.tick(self.app.tab.name(), &snap, !self.hidden) {
            let t = Instant::now() + Duration::from_secs(1);
            next = Some(next.map_or(t, |n| n.min(t)));
        }
        self.next_repaint = if self.hidden { None } else { next };
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.start.unwrap_or_else(Instant::now), self.debugger) {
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
        // egui-winit answers RedrawRequested with `repaint: true`: passing it on would ask for the
        // next frame right away and redraw nonstop while idle
        if matches!(event, WindowEvent::RedrawRequested) { if !rt.hidden { rt.frame(); } return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => { rt.save_placement(); el.exit(); }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement();
                // minimising sends a 0×0 size (winit has no occlusion events on Windows)
                let min = s.width == 0 || s.height == 0 || rt.window.is_minimized() == Some(true);
                rt.set_hidden(min);
                if !min { if let Some((g, _)) = &mut rt.out { g.resize(s.width, s.height); } rt.window.request_redraw(); }
            }
            WindowEvent::Focused(f) => {
                rt.app.focused = f;
                rt.app.monitor.set_focused(f);
                // our own UI thread goes EcoQoS while in the background
                monitor::ui_thread_eco(!f);
                if f { (rt.app.backdrop, rt.app.palette) = ui::load_look(); rt.window.request_redraw(); }
            }
            _ => {}
        }
        if resp.repaint && !rt.hidden { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if (rt.app.tab, rt.app.sort) != rt.view_of {
            rt.view_of = (rt.app.tab, rt.app.sort);
            rt.view.update(&View::of(&rt.app));
        }
        if rt.app.quit {
            rt.save_placement();
            el.set_control_flow(ControlFlow::Poll); // with Wait the loop would only end at the next message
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

fn existing() -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    let class = windows::core::HSTRING::from(CLASS);
    unsafe { FindWindowW(&class, None) }.ok().filter(|h| !h.is_invalid())
}

fn window_exists() -> bool { existing().is_some() }

/// Bring an already open Cosmos Tasks to the front. True when there was one.
fn activate_existing() -> bool {
    match existing() { Some(h) => { sys::wins::activate(h.0 as isize); true } None => false }
}

/// `--restore-taskmgr`: turn the replacement off (UAC unless already elevated).
fn restore_taskmgr() -> i32 {
    if !ifeo::active() { shell::message("Windows Task Manager is already in use (Cosmos Tasks doesn't replace it).", false); return 0; }
    let r = if shell::elevated() { ifeo::set(false) } else {
        match elevate::run_elevated(&["--admin", "ifeo", "off"], 0, true) { Ok(0) => Ok(()), Ok(_) => Err("Windows refused the change".to_string()), Err(e) => Err(e) }
    };
    match r {
        Ok(()) => { shell::message("Done: Ctrl+Shift+Esc opens Windows Task Manager again.", false); 0 }
        Err(e) => { shell::message(&format!("Couldn't give Task Manager back: {e}\n\nManual fix (admin terminal):\nreg delete \"HKLM\\{}\" /v Debugger /f", ifeo::KEY), true); 1 }
    }
}

/// Started as the Task Manager replacement but Cosmos Tasks can't run: open the real one.
fn hand_over(args: &[String]) {
    if let Err(e) = ifeo::launch_windows_taskmgr(args)
        && e == "elevation" { let _ = elevate::run_elevated(&["--admin", "taskmgr", "1"], 0, false); }
}

fn main() {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--admin") => std::process::exit(elevate::run_cli(&args[2..])),
        Some("--restore-taskmgr") => std::process::exit(restore_taskmgr()),
        _ => {}
    }
    let debugger = ifeo::launched_as_debugger(&args);
    if args.iter().any(|a| a == "--elevated") {
        // "Restart as admin": let the old window close first
        for _ in 0..40 { if !window_exists() { break; } std::thread::sleep(Duration::from_millis(50)); }
    } else if activate_existing() { return; }
    // lock-out protection: two starts in a row that never showed a frame → Windows Task Manager
    let failed = ifeo::start_attempt();
    if debugger && failed >= 2 { hand_over(&args[2..]); return; }
    galaxy_update::app_start("Tasks", env!("CARGO_PKG_VERSION"));
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Tasks"));
    }
    let el = match EventLoop::<()>::with_user_event().build() {
        Ok(e) => e,
        Err(e) => { if debugger { hand_over(&args[2..]); } else { shell::message(&format!("Cosmos Tasks couldn't start:\n\n{e}"), true); } return; }
    };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { start: Some(start), debugger, ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); } // install a downloaded update (restart if asked)
    if let Some(e) = h.error {
        if debugger { hand_over(&args[2..]); } else { shell::message(&format!("Cosmos Tasks couldn't start:\n\n{e}"), true); }
    }
}

/// What the texts call this computer: "Galaxy Book4 Edge", or "PC" for one we have no name for.
pub fn device_name() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| galaxy_device_info::device().product_name().unwrap_or_else(|| "PC".into()))
}
