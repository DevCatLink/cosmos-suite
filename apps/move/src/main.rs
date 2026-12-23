//! GalaxyMove.exe: moves files, the Cosmos apps, their settings and other programs from one Windows
//! laptop to another. The same exe runs on both: the new laptop shows a code, the old one takes it.
//! They talk over a direct wireless link the new laptop opens (net.rs), encrypted with a key made
//! from the code (proto.rs). The old laptop is only read.
#![cfg_attr(not(feature = "selftest"), windows_subsystem = "windows")]

mod bookmarks;
mod code;
mod gfx;
mod model;
mod net;
mod new;
mod old;
mod programs;
mod proto;
mod scan;
mod suite;
mod swap;
mod sys;
mod theme;
mod ui;

use std::sync::Arc;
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

use gfx::{Gfx, painter::Painter};

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// Something the window shows has changed. The window itself draws at most ten times a second for it.
pub fn wake() { if !WAKE_PENDING.swap(true, Ordering::AcqRel) && let Some(p) = PROXY.get() { let _ = p.send_event(()); } }

struct Runtime {
    window: Arc<Window>,
    hwnd: HWND,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    ui: ui::Ui,
    look_applied: bool,
    next_repaint: Option<Instant>,
    drawn: Instant,
}

struct Handler { rt: Option<Runtime>, error: Option<String> }

impl Runtime {
    fn new(el: &ActiveEventLoop) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let attrs = Window::default_attributes()
            .with_title("Cosmos Move")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(820.0, 720.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(560.0, 520.0))
            .with_class_name("GalaxyStudio.Move")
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
        Ok(Runtime { window, hwnd, gfx, painter, egui, state, ui: ui::Ui::new(), look_applied: false, next_repaint: None, drawn: Instant::now() })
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
        self.drawn = Instant::now();
        if !self.look_applied { self.apply_look(); }
        let raw = self.state.take_egui_input(&self.window);
        let u = &mut self.ui;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, u));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        if let Some(rtv) = self.gfx.backbuffer().cloned() {
            self.painter.paint(&self.gfx.ctx, &rtv, self.gfx.size, out.pixels_per_point, &prims, &out.textures_delta);
            self.gfx.present();
            out.textures_delta.clear(); // handed to the painter above
        }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.next_repaint = if delay.is_zero() { Some(Instant::now()) } else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
    }

    
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        WAKE_PENDING.store(false, Ordering::Release);
        // progress comes hundreds of times a second; drawing it that often would take power from the copy
        if let Some(rt) = &mut self.rt { let t = rt.drawn + Duration::from_millis(100); rt.next_repaint = Some(rt.next_repaint.map_or(t, |n| n.min(t))); }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // not through egui-winit: it answers every redraw with "repaint", which would redraw forever while idle
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            // in the middle of a copy the first click only asks; what was copied stays either way
            WindowEvent::CloseRequested => if rt.ui.may_close() { rt.ui.quit = true; } else { rt.window.request_redraw(); },
            WindowEvent::Resized(s) => { if s.width > 0 && s.height > 0 { rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); } }
            WindowEvent::Focused(true) => { rt.look_applied = false; rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.ui.quit {
            rt.ui.shared.with(|s| s.quit = true);
            el.set_control_flow(ControlFlow::Poll); // or winit waits for one more message before it ends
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

/// Test builds only: one side without a window.  --old <code> [ip]  |  --new <code> [Cat,Cat off]
#[cfg(feature = "selftest")]
fn selftest(args: &[String]) -> bool {
    let sz = |k: &str, n: &str, t: &str| model::RegValue { key: k.into(), name: n.into(), kind: 1, data: sys::text_bytes(t) };
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    if args.first().is_some_and(|a| a == "--seed") {
        let d = sys::data_root();
        std::fs::write(d.join("access.dat"), sys::seal(b"TEST-CODE").unwrap()).unwrap();
        assert!(sys::save_sign_in(&model::SignIn { target: "GalaxyStudio.Mail/a/password".into(), user: "me".into(), secret: b"mailpw".to_vec() }));
        let root = scan::suite_root().unwrap();
        for v in [sz(run, "Cosmos Taskbar", &format!("\"{}\\GalaxyTaskbar\\GalaxyTaskbar.exe\" --bg", root.display())), sz(run, "Other", r"C:\x.exe"),
            sz(r"Software\Classes\GalaxyStudio.Files.txt\shell\open\command", "", &format!("\"{}\\GalaxyFiles\\GalaxyFiles.exe\" \"%1\"", root.display())),
            sz(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell", "evil.exe")] { assert!(sys::user_set(&v)); }
        println!("seeded, suite at {}", root.display());
        return true;
    }
    // stands in for a Cosmos app without a window that keeps writing its settings
    if args.first().is_some_and(|a| a == "--stub") {
        let f = sys::data_root().join(r"Taskbar\settings.json");
        loop { let _ = std::fs::create_dir_all(f.parent().unwrap()); if !std::fs::read_to_string(&f).is_ok_and(|t| t.contains("C:")) { let _ = std::fs::write(&f, r#"{"pins":["FRESH"]}"#); } std::thread::sleep(Duration::from_millis(50)); }
    }
    if args.first().is_some_and(|a| a == "--quit") { return true; }
    // on a real laptop: can it open the direct link, and what does it look like?
    if args.first().is_some_and(|a| a == "--probe-link") {
        println!("model {}", sys::model());
        println!("suite {:?}", scan::suite_root());
        for r in [model::Root::Desktop, model::Root::Documents, model::Root::Pictures, model::Root::Downloads] { println!("{r:?} inside OneDrive: {}", sys::folder(r).to_string_lossy().contains("OneDrive")); }
        println!("addresses before {}", net::addresses().len());
        let t = Instant::now();
        match net::Host::open(&code::Code::new().link(), args.get(1).is_some()) {
            Ok(h) => { println!("link open after {:?}", t.elapsed()); for _ in 0..4 { std::thread::sleep(Duration::from_secs(1)); println!("up {} own address there {}", h.up(), net::addresses().iter().any(|a| a.octets()[..3] == [192, 168, 137])); } }
            Err(e) => println!("link failed: {e}"),
        }
        return true;
    }
    if args.first().is_some_and(|a| a == "--find") {
        for i in if_addrs::get_if_addrs().unwrap_or_default() { println!("{} {:?}", i.name, i.addr); }
        net::answer("abc".into(), Default::default());
        std::thread::sleep(Duration::from_millis(300));
        let _l = std::net::TcpListener::bind(("0.0.0.0", proto::PORT)).unwrap();
        let t = Instant::now();
        println!("{:?} {:?}", net::find("abc", None, false), t.elapsed());
        return true;
    }
    if args.first().is_some_and(|a| a == "--show") {
        println!("code {:?}", std::fs::read(sys::data_root().join("access.dat")).ok().and_then(|b| sys::unseal(&b)).map(|b| String::from_utf8_lossy(&b).to_string()));
        for c in sys::sign_ins() { println!("sign-in {} {} {}", c.target, c.user, String::from_utf8_lossy(&c.secret)); }
        for k in [run, r"Software\Classes\GalaxyStudio.Files.txt\shell\open\command", r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon"] { for v in sys::user_values(k) { println!("reg {} = {}", v.name, sys::reg_text(&v)); } }
        return true;
    }
    let sh = model::Shared::default();
    let Some(code) = args.get(1).and_then(|c| code::Code::parse(c)) else { return false };
    let watch = sh.clone();
    let new = args[0] == "--new";
    let off: Vec<String> = args.get(2).map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    let t = match args[0].as_str() {
        "--old" => { let ip = args.get(2).and_then(|i| i.parse().ok()); std::thread::spawn(move || old::run(sh, code, false, ip)) }
        "--new" => std::thread::spawn(move || new::run(sh, code, false)),
        _ => return false,
    };
    let mut said = String::new();
    while !t.is_finished() {
        std::thread::sleep(Duration::from_millis(100));
        let line = watch.with(|s| {
            if new && s.stage == model::Stage::Choose && !s.go { for c in &mut s.cats { if off.contains(&format!("{:?}", c.0)) { c.3 = false; } } s.programs_on.fill(false); s.go = true; }
            format!("{:?} {}", s.stage, s.status)
        });
        if line != said { println!("{line}"); said = line; }
    }
    watch.with(|s| { println!("RESULT {:?} files {}/{} bytes {}/{} keys {} status {}", s.stage, s.done_files, s.total_files, s.done_bytes, s.total_bytes, s.keys_checked, s.status);
        for c in &s.cats { println!("CAT {:?} {} {}", c.0, c.1, c.2); } for l in &s.log { println!("LOG {l}"); } for l in &s.problems { println!("PROBLEM {l}"); } for l in &s.summary.notes { println!("NOTE {l}"); } });
    true
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--allow-incoming") { if let Some(p) = args.get(1).and_then(|p| p.parse().ok()) { sys::firewall_helper(p); } return; }
    sys::expose_placeholders();
    #[cfg(feature = "selftest")]
    if selftest(&args) { return; }
    if !sys::single_instance() { return sys::message("Cosmos Move is already open."); }
    let el = match EventLoop::<()>::with_user_event().build() { Ok(e) => e, Err(e) => return sys::message(&format!("Cosmos Move can't start: {e}")) };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { rt: None, error: None };
    let r = el.run_app(&mut h);
    if let Some(e) = h.error.or_else(|| r.err().map(|e| e.to_string())) { sys::message(&format!("Cosmos Move can't start: {e}")); }
}
