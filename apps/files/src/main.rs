//! Cosmos Files — a fast file explorer for Windows 11 (ARM64 laptops, x64 desktop PC),
//! part of Cosmos Suite. Native ARM64, GPU-drawn (egui on Direct3D 11 + DirectComposition for
//! Mica/Acrylic), every disk/network access off the UI thread, 0% CPU when idle (frames are drawn
//! only on input or when a worker delivers something).

#![windows_subsystem = "windows"]

mod app;
mod fs;
mod icons;
mod index;
mod keymap;
mod live;
mod perf;
mod preview;
mod settings;
mod shell;
mod thumbs;
mod ui;
mod wic;

use galaxy_power as power;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;

use app::{App, Loc};
use galaxy_gfx::{Gfx, Options, painter::Painter};

// ---------------------------------------------------------------- waking the UI from workers

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);
static CLOSE: AtomicBool = AtomicBool::new(false);

/// Ask for a frame from any thread (coalesced: many results → one frame).
pub fn wake() {
    if !WAKE_PENDING.swap(true, Ordering::AcqRel) {
        if let Some(p) = PROXY.get() { let _ = p.send_event(()); }
    }
}

/// `wake`, a little later.
fn wake_in(t: Duration) { let _ = std::thread::Builder::new().name("wake".into()).stack_size(32 * 1024).spawn(move || { std::thread::sleep(t); wake(); }); }

/// Close the window (Ctrl+W on the last tab).
pub fn request_close() { CLOSE.store(true, Ordering::Relaxed); wake(); }

// ---------------------------------------------------------------- runtime

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: std::sync::Arc<Window>,
    hwnd: HWND,
    applied: Option<(settings::Backdrop, usize)>,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    next_repaint: Option<Instant>,
    /// egui's texture size limit, see `new_device`.
    font_side: usize,
    shown: bool,
    /// Closed by the user, only finishing copies and archives with the window hidden.
    closing: bool,
    /// Closed, but shown again because Windows waits for the copying to end.
    back: bool,
    t0: Instant,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, start: Option<(Option<Loc>, Option<PathBuf>)>, t0: Option<Instant> }

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, start: Option<Loc>, select: Option<PathBuf>, t0: Instant) -> Result<Self, String> {
        // Start listing the folder before the window and GPU exist: the first frame already has rows.
        let mut app = App::new(start, select);
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Files");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Files")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1040.0, 640.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(560.0, 420.0))
            .with_visible(false) // shown after the first frame: no white flash
            .with_drag_and_drop(false) // our own IDropTarget (shell::dnd) handles drops
            .with_no_redirection_bitmap(true);
        let window = std::sync::Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); } // shown after the first frame
        let size = window.inner_size();
        let mut gfx = Gfx::new(Options::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        ui::set_palette(app.settings.palette);
        ui::apply_theme(&egui);
        // a repaint asked for by another thread (Cosmos Update's worker) has to wake the window;
        // delayed ones are scheduled from the frame's own output (next_repaint)
        egui.set_request_repaint_callback(|i| if i.delay.is_zero() { wake(); });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        app.hwnd = hwnd;
        app.translucent_ok = gfx.translucent_ok;
        app.perf.adapter = gfx.adapter_name.clone();
        shell::dnd::register(hwnd);
        shell::menu::install(hwnd);
        galaxy_signout::watch(hwnd);
        Ok(Runtime { ws, window, hwnd, applied: None, gfx, painter, egui, state, app, next_repaint: None, font_side: 8192, shown: false, closing: false, back: false, t0 })
    }

    /// Windows 11 backdrop (Mica/Acrylic) behind see-through panels, true-black caption otherwise.
    fn apply_backdrop(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let b = self.app.settings.backdrop;
        ui::set_palette(self.app.settings.palette);
        ui::apply_visuals(&self.egui);
        let translucent = self.gfx.translucent_ok && b != settings::Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            // Windows 11 rounded corners
            let round: i32 = 2;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b {
            settings::Backdrop::Solid => BackdropType::None,
            settings::Backdrop::Mica => BackdropType::MainWindow,
            settings::Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        let base = ui::bg(1);
        self.painter.clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] };
        unsafe {
            let cap = ui::bg(0);
            let colorref: u32 = cap.r() as u32 | (cap.g() as u32) << 8 | (cap.b() as u32) << 16;
            let caption = if translucent { 0xFFFF_FFFEu32 } else { colorref };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
        self.applied = Some((b, self.app.settings.palette));
    }

    /// The graphics driver was updated or restarted (this can also happen after standby): everything
    /// on the old device is gone. Without this the window would stay as it is, or black, for good.
    fn new_device(&mut self) {
        let clear = self.painter.clear;
        let Ok(painter) = self.gfx.renew(self.hwnd).map_err(|e| e.to_string()).and_then(|_| Painter::new(&self.gfx.device)) else {
            // the driver may need a moment
            self.gfx.release();
            wake_in(Duration::from_millis(500));
            return;
        };
        self.painter = painter;
        self.painter.clear = clear;
        // our pictures are asked for again; a new size limit makes egui send its fonts again
        self.app.forget_textures();
        self.font_side = if self.font_side == 8192 { 8191 } else { 8192 };
        self.state.set_max_texture_side(self.font_side);
        self.window.request_redraw();
        wake();
    }

    /// The window was closed. Files being copied or packed aren't cut off: the window goes, the work
    /// is finished, then the program ends (`about_to_wait`).
    fn close(&mut self) {
        if self.closing { return; }
        self.closing = true;
        self.save_placement();
        self.app.on_close();
        self.window.set_visible(false);
    }

    /// Windows is about to end the session, and with it whatever is still being copied or packed.
    fn session_ends(&mut self, a: galaxy_signout::Ask) {
        self.save_placement();
        self.app.on_close();
        if a == galaxy_signout::Ask::MayEnd && self.app.working() {
            galaxy_signout::hold("Files are still being copied, moved or packed.");
            // closed while it was working: Windows waits only for apps with a window
            if self.closing && !self.back { self.back = true; self.window.set_visible(true); self.window.request_redraw(); }
        }
    }

    fn frame(&mut self) {
        if self.closing && !self.back { return; }
        if !self.app.working() { galaxy_signout::done(); }
        let t_frame = Instant::now();
        WAKE_PENDING.store(false, Ordering::Release);
        if self.applied != Some((self.app.settings.backdrop, self.app.settings.palette)) { self.apply_backdrop(); }
        self.app.poll(&self.egui);
        let raw = self.state.take_egui_input(&self.window);
        // poll() picks up what a click or key did (tab switched, folder opened…) one frame later
        let acted = raw.events.iter().any(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_)));
        // before drawing, so a finished update check shows in this frame
        if self.shown { self.app.upd.frame(&self.egui); }
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        // now, not at the next frame: there may be none until these thumbnails are ready
        self.app.thumbs.submit();
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        self.app.ppp = ppp;
        shell::dnd::PPP.store(ppp.to_bits(), Ordering::Relaxed);
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        if self.gfx.lost() { self.new_device(); }
        if !self.shown {
            self.app.upd.frame(&self.egui); // first call = this version started fine
            self.shown = true;
            self.window.set_visible(true);
            self.app.perf.start_ms = perf::since_process_start_ms().unwrap_or(self.t0.elapsed().as_secs_f32() * 1000.0);
        }
        if self.app.fullscreen != self.window.fullscreen().is_some() { self.window.set_fullscreen(self.app.fullscreen.then_some(winit::window::Fullscreen::Borderless(None))); }
        if self.app.window_title_dirty() { self.window.set_title(&self.app.window_title); }
        self.app.perf.frames.push(t_frame.elapsed().as_secs_f32() * 1000.0);
        if self.app.perf.frames.len() > 240 { self.app.perf.frames.drain(..120); }
        perf::publish(&self.app);

        // an internal drag left the window: hand it to Windows as a real shell drag
        let right = self.app.drag.as_ref().is_some_and(|d| d.right);
        if let Some((paths, copy_only)) = self.app.drag_out_now() {
            shell::dnd::drag_out(self.hwnd, &paths, copy_only);
            // OLE ate the button release; tell egui the button is up again
            let release = WindowEvent::MouseInput { device_id: winit::event::DeviceId::dummy(), state: winit::event::ElementState::Released, button: if right { winit::event::MouseButton::Right } else { winit::event::MouseButton::Left } };
            let _ = self.state.on_window_event(&self.window, &release);
            self.next_repaint = Some(Instant::now());
            return;
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        // spinners and progress need a few frames a second, nothing more
        let busy = self.app.busy().then(|| Instant::now() + Duration::from_millis(if self.app.drag.is_some() { 16 } else { 90 }));
        let egui_next = (delay < Duration::from_secs(3600)).then(|| Instant::now() + delay);
        let follow_up = acted.then(Instant::now);
        self.next_repaint = [busy, egui_next, follow_up].into_iter().flatten().min();
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        let (start, select) = self.start.take().unwrap_or((None, None));
        match Runtime::new(el, start, select, self.t0.unwrap_or_else(Instant::now)) {
            // draw the first frame right away (the window is still hidden, so it may get no
            // WM_PAINT); frame() shows the window after presenting it
            Ok(mut rt) => { rt.frame(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        if let Some(rt) = &self.rt { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Before egui-winit sees it: it answers "repaint" to RedrawRequested too, so every frame
        // would ask for the next one and the window would never be idle.
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // Ctrl+C, X, V and Shift+Delete mean text only while a text field has the keyboard. Otherwise
        // egui-winit has to pass them on as keys, or our own shortcuts for files never see them.
        let typing = rt.egui.egui_wants_keyboard_input();
        rt.state.set_clipboard_shortcuts(typing);
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => match galaxy_signout::asked() { Some(a) => rt.session_ends(a), None => rt.close() },
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            // another Cosmos Suite app may have changed the shared theme
            WindowEvent::Focused(true) => { rt.app.focused_at = Some(Instant::now()); if rt.app.settings.read_suite() { rt.window.request_redraw(); } }
            WindowEvent::Focused(false) => rt.app.focused_at = None,
            // Windows activates the window just before it delivers the click that activated it
            WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, .. } => rt.app.activation_click = activation(&rt.app),
            WindowEvent::Touch(t) if t.phase == winit::event::TouchPhase::Started => rt.app.activation_click = activation(&rt.app),
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if CLOSE.load(Ordering::Relaxed) || rt.app.quit { rt.close(); }
        if rt.closing {
            if rt.app.finishing() { el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100))); return; }
            rt.app.on_exit();
            // otherwise winit waits for one more message before it ends
            el.set_control_flow(ControlFlow::Poll);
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

/// Is a press right now the one that brought the window to the front?
fn activation(app: &App) -> bool { app.focused_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) }

/// Command line: `"<folder>"`, `"<file>"` (opens its folder and selects it), `--select "<file>"`,
/// Explorer's `/select,"<file>"`, `--perf`.
fn parse_args() -> (Option<Loc>, Option<PathBuf>) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut select: Option<PathBuf> = None;
    let mut target: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].trim_matches('"');
        if a.eq_ignore_ascii_case("--perf") { perf::enable(); }
        else if a.eq_ignore_ascii_case("--select") { if let Some(n) = args.get(i + 1) { select = Some(PathBuf::from(n.trim_matches('"'))); i += 1; } }
        else if let Some(rest) = a.strip_prefix("/select,").or_else(|| a.strip_prefix("/SELECT,")) { select = Some(PathBuf::from(rest.trim_matches('"'))); }
        else if !a.is_empty() && !a.starts_with("::") && !a.starts_with('-') { target = Some(PathBuf::from(a)); }
        i += 1;
    }
    if let Some(s) = select {
        let dir = s.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        return (Some(Loc::Folder(dir)), Some(s));
    }
    match target {
        // a bare drive letter "D:" means the drive root
        Some(t) if t.as_os_str().len() == 2 && t.to_string_lossy().ends_with(':') => (Some(Loc::Folder(PathBuf::from(format!("{}\\", t.display())))), None),
        // a .zip or .rar opens like a folder
        Some(t) if fs::archive::is_archive(&t) => (Some(Loc::Folder(t)), None),
        Some(t) if !t.to_string_lossy().starts_with(r"\\") && t.is_file() => (Some(Loc::Folder(t.parent().map(|p| p.to_path_buf()).unwrap_or_default())), Some(t)),
        Some(t) => (Some(Loc::Folder(t)), None),
        // no folder given: the Startup setting decides (App::new)
        None => (None, None),
    }
}

fn main() {
    let t0 = Instant::now();
    galaxy_update::app_start("Files", env!("CARGO_PKG_VERSION"));
    if std::env::var_os("GALAXY_PERF").is_some_and(|v| v == "1") { perf::enable(); }
    unsafe {
        // OLE (not just COM): drag & drop and the shell clipboard need it on the UI thread
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Files"));
    }
    // read the Segoe fonts from disk while the window and GPU are being created
    ui::preload_fonts();
    galaxy_gfx::shader_cache::init(settings::app_dir().join("shaders"));
    shell::dark_menus();
    let start = parse_args();
    let el = match EventLoop::<()>::with_user_event().build() { Ok(e) => e, Err(e) => { fatal(&e.to_string()); return; } };
    let _ = PROXY.set(el.create_proxy());
    perf::start_writer();
    let mut h = Handler { start: Some(start), t0: Some(t0), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); } // install a downloaded update (restart if asked)
    if let Some(e) = h.error { fatal(&e); }
}

fn fatal(e: &str) {
    let msg = windows::core::HSTRING::from(format!("Cosmos Files couldn't start:\n\n{e}"));
    unsafe { windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Files"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR); }
}

/// Hardware scale for worker counts and in-memory caches: 1 on the laptop (8 cores, 8 GB),
/// more on a bigger PC (the desktop's 16-thread Ryzen 7 5700X3D). Laptop values stay exactly as
/// they were; nothing here is desktop-specific, it follows the cores and RAM it finds.
pub mod hw {
    /// Logical processors.
    pub fn cores() -> usize { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) }
    /// Physical memory in GB, rounded (8 if unknown).
    pub fn ram_gb() -> u64 {
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { ((m.ullTotalPhys + (1 << 29)) >> 30).max(1) } else { 8 }
    }
    /// Decode workers: 2 on 8 cores, one per 4 logical processors above that, at most `cap`.
    pub fn workers(cap: usize) -> usize { (cores() / 4).clamp(2, cap.max(2)) }
    /// Cache multiplier from RAM: 1 up to 8 GB, ×2 at 16 GB, ×4 at 32 GB and more.
    pub fn ram_scale() -> usize { static S: std::sync::OnceLock<usize> = std::sync::OnceLock::new(); *S.get_or_init(|| (ram_gb() / 8).clamp(1, 4) as usize) }
}
