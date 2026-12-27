//! Cosmos Photo — a native Windows-on-ARM photo editor for the Galaxy Book S, tuned for
//! Samsung NX300M raw (SRW) and JPEG photos. Part of Cosmos Studio.
//!
//! Frame loop: UI (egui) -> render only the visible part of the photo at screen resolution on the
//! GPU (D3D11) when something changed -> paint. Idle = no frames, no CPU.

#![windows_subsystem = "windows"]

mod app;
mod color;
mod decode;
mod exif;
mod doc;
mod geom;
mod keymap;
mod metadata;
mod perf;
#[allow(dead_code, clippy::all)] // shared Cosmos Studio module, kept identical to Cosmos Gallery's copy
mod render;
mod serve;
mod system;
mod text;
mod ui;

use galaxy_power as power;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

use app::{App, ExportRequest};
use doc::Doc;
use galaxy_gfx::{Device, Gfx, Options, painter::Painter};
use render::export::Job;
use render::{Engine, Targets};

/// Wakes the event loop from other threads.
#[derive(Debug, Clone, Copy)]
enum Wake {
    /// egui wants a frame now (e.g. the picker's thumbnails arrived).
    Repaint,
    /// The power state changed (preview quality, battery indicator).
    Power,
}

/// Batch export: photos are decoded one after another on a background thread and exported
/// with the same settings while the photo on screen stays untouched.
struct Batch {
    queue: Vec<PathBuf>,
    total: usize,
    settings: render::export::Settings,
    /// Develop settings to apply to every photo (None = each photo's own sidecar).
    template: Option<(doc::Develop, bool)>,
    loading: Option<(PathBuf, Receiver<app::Opened>)>,
    done: usize,
    errors: Vec<String>,
    /// Exported fine, but without the date, camera and lens.
    no_camera_data: usize,
    /// Exported without a placed image whose file couldn't be opened.
    missing: Vec<String>,
}

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied_backdrop: Option<app::Backdrop>,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    engine: Engine,
    app: App,
    view_tg: Targets,
    hist_tg: Targets,
    hist_staging: Option<(ID3D11Texture2D, u32, u32)>,
    /// Document generation of the histogram being read back / last shown.
    hist_pending: Option<u64>,
    hist_gen: u64,
    last_hist: Instant,
    view_key: Option<ViewKey>,
    job: Option<(Job, String)>,
    batch: Option<Batch>,
    dropped: Vec<PathBuf>,
    next_repaint: Option<Instant>,
    last_frame: Instant,
    fps_avg: f32,
    title: String,
    query: Option<ID3D11Query>,
    first_frame: bool,
    started: Instant,
    /// Start again after closing (the graphics driver was reset).
    restart: bool,
}

/// Everything the preview depends on; re-render only when it changes.
#[derive(Clone, PartialEq)]
struct ViewKey { rev: u64, pass: (u32, u32, [f64; 6]), split: Option<f32>, clip: bool, solo: Option<u32>, src: u64 }

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, proxy: Option<EventLoopProxy<Wake>>, prep: Option<Prep> }

/// The parts of a start that don't need the window, on threads of their own while it opens.
struct Prep {
    gpu: JoinHandle<Result<(Device, Painter), String>>,
    fonts: JoinHandle<egui::FontDefinitions>,
}

impl Prep {
    fn start() -> Prep {
        Prep {
            gpu: std::thread::spawn(|| {
                let d = Device::new(Options { fast: true, ..Default::default() }).map_err(|e| format!("Direct3D: {e}"))?;
                perf::mark("start_device_ms");
                let p = Painter::new(&d.device)?;
                perf::mark("start_painter_ms");
                Ok((d, p))
            }),
            fonts: std::thread::spawn(|| { let f = ui::load_fonts(); perf::mark("start_fonts_ms"); f }),
        }
    }
}

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, proxy: EventLoopProxy<Wake>, prep: Prep) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Photo");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Photo")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_class_name("GalaxyStudio.Photo")
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, true) { window.set_maximized(true); }
        galaxy_signout::watch(hwnd);
        window.set_visible(true);
        perf::mark("start_window_ms");
        let size = window.inner_size();
        let (device, painter) = prep.gpu.join().map_err(|_| "Direct3D: stopped unexpectedly".to_string())??;
        let mut gfx = Gfx::with(device, hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch({ let w = window.clone(); move || w.request_redraw() });
        perf::mark("start_swapchain_ms");
        let engine = Engine::new(&gfx.device, &gfx.ctx).map_err(|e| format!("Photo engine: {e}"))?;
        let egui = egui::Context::default();
        {
            // the picker loads thumbnails on worker threads and asks for a repaint
            let p = proxy.clone();
            egui.set_request_repaint_callback(move |info| {
                // delayed repaints are scheduled by the frame loop itself
                if info.delay.is_zero() { let _ = p.send_event(Wake::Repaint); }
            });
        }
        let mut app = App::new(gfx.adapter_name.clone());
        app.translucent_ok = gfx.translucent_ok;
        ui::set_palette(app.palette);
        perf::mark("start_app_ms");
        ui::apply_theme(&egui, prep.fonts.join().unwrap_or_default());
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        app::Handoff::refresh();
        power::start(move || { let _ = proxy.send_event(Wake::Power); });
        let _ = std::thread::Builder::new().name("default-app".into()).spawn(|| { power::background_thread(); system::refresh_registration(); });
        perf::mark("start_ready_ms");
        // photos from the command line (Explorer "Open with", other Cosmos Studio apps)
        let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).filter(|p| !p.to_string_lossy().starts_with("--") && p.exists()).collect();
        if files.is_empty() {
            // parse rawloader's camera database now (idle background work) so the first raw opens faster
            let _ = std::thread::Builder::new().name("warmup".into()).spawn(|| { power::background_thread(); rawloader::force_initialization(); });
        } else {
            app.open_paths(files);
        }
        let query = unsafe {
            let mut q = None;
            let _ = gfx.device.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut q));
            q
        };
        Ok(Runtime {
            ws,
            window, hwnd, applied_backdrop: None, gfx, painter, egui, state, engine, app,
            view_tg: Targets::default(), hist_tg: Targets::default(), hist_staging: None, hist_pending: None, hist_gen: 0, last_hist: Instant::now(),
            view_key: None, job: None, batch: None, dropped: Vec::new(), next_repaint: None, last_frame: Instant::now(), fps_avg: 0.0,
            title: String::new(), query, first_frame: true, started: Instant::now(), restart: false,
        })
    }

    /// Windows 11 system backdrop (Mica/Acrylic) behind the see-through panels.
    fn apply_backdrop(&mut self, b: app::Backdrop) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let translucent = self.gfx.translucent_ok && b != app::Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            // true-black title bar to match the window
            let black: u32 = 0x0000_0000;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &black as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b {
            app::Backdrop::Solid => BackdropType::None,
            app::Backdrop::Mica => BackdropType::MainWindow,
            app::Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        self.painter.clear = if translucent { [0.0; 4] } else { [0.0, 0.0, 0.0, 1.0] };
        self.applied_backdrop = Some(b);
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        if self.applied_backdrop != Some(self.app.backdrop) { self.apply_backdrop(self.app.backdrop); }
        if !self.dropped.is_empty() { let d = std::mem::take(&mut self.dropped); self.app.open_paths(d); }
        self.poll_loading();
        self.app.poll_thumbs(&self.egui);
        if let Some(p) = self.app.place_request.take() {
            match self.engine.image_size(&p.to_string_lossy()) {
                Some(sz) => self.app.add_image_layer(p, sz),
                None => self.app.status = format!("Couldn't open {} as an image.", p.display()),
            }
        }
        self.run_exports();
        self.app.close_when_finished();

        // ---- UI
        let raw = self.state.take_egui_input(&self.window);
        let rev_before = self.app.rev;
        let app = &mut self.app;
        let engine = &mut self.engine;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app, engine));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let shown = self.app.status.clone();
        let pointer_down = self.egui.input(|i| i.pointer.any_down() || i.any_touches());
        // a slider drag edits the photo: the preview may drop resolution until release
        if pointer_down && self.app.rev != rev_before { self.app.interacting = true; }
        self.app.end_frame(pointer_down);

        // ---- photo preview (only when something it depends on changed)
        self.render_view();
        self.histogram();

        let title = match &self.app.path { Some(_) => format!("Cosmos Photo — {}", self.app.photo_name()), None => "Cosmos Photo".into() };
        if title != self.title { self.window.set_title(&title); self.title = title; }

        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        // everything on the GPU is gone: save, then start again with the same photo (not right
        // after starting, or a broken driver would make that go on forever)
        if self.gfx.lost() && self.started.elapsed() > Duration::from_secs(30) && !self.app.quit {
            self.app.flush_save();
            self.save_placement();
            self.app.save_settings();
            self.restart = true;
            self.app.quit = true;
        }
        self.app.upd.frame(&self.egui); // the first call marks this version as started fine
        if self.first_frame { self.first_frame = false; perf::first_frame(); }
        perf::frame(t0.elapsed().as_secs_f32() * 1000.0);

        if self.app.perf_hud {
            let dt = self.last_frame.elapsed().as_secs_f32();
            self.fps_avg = if self.fps_avg == 0.0 { 1.0 / dt.max(1e-3) } else { self.fps_avg * 0.9 + 0.1 / dt.max(1e-3) };
            let gpu = (self.engine.source_bytes() + self.view_tg.bytes() + self.hist_tg.bytes()) as f32 / 1048576.0;
            self.app.perf = (self.fps_avg, self.app.perf.1, gpu, perf::working_set_mb());
        }
        self.last_frame = Instant::now();

        // ---- when to draw again: never while idle
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let now = Instant::now();
        let busy = self.job.is_some() || self.batch.is_some();
        if !busy { galaxy_signout::done(); }
        let mut next: Option<Instant> = if delay.is_zero() || busy { Some(now) } else if delay < Duration::from_secs(3600) { Some(now + delay) } else { None };
        let mut soon = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if self.app.loading.is_some() { soon(now + Duration::from_millis(16)); }
        if self.app.thumbs_rx.is_some() && self.app.session.iter().any(|s| s.thumb.is_none() && !s.failed) { soon(now + Duration::from_millis(100)); }
        if self.hist_pending.is_some() || self.hist_gen != self.app.rev { soon(self.last_hist + Duration::from_millis(80)); }
        if let Some(d) = self.app.save_due_in() { soon(now + d); }
        if self.app.status != shown { soon(now); } // a message from saving or rendering, after the UI was drawn
        self.next_repaint = next;
    }

    fn poll_loading(&mut self) {
        // A single export reads the photo on screen band by band: switch photos only once it's done,
        // or the rest of the file would come from the new photo. (Batch photos have their own source.)
        if self.job.is_some() && self.batch.is_none() { return; }
        // in the middle of a brush stroke or drag: the rest of it would land on the new photo
        if self.egui.input(|i| i.pointer.any_down()) { return; }
        if !self.engine.ready() { return; } // looked at again within 16 ms, the window stays usable
        let Some((path, rx, started)) = &self.app.loading else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("The decoder stopped unexpectedly.".into()),
        };
        let (path, started) = (path.clone(), *started);
        self.app.loading = None;
        match r {
            Ok((d, sidecar)) => {
                let (cam, meta, size, note, millis) = (d.cam.clone(), d.meta.clone(), d.oriented_size(), d.note.clone(), d.millis);
                let raw = matches!(d.px, decode::Pixels::Cfa { .. });
                let t = Instant::now();
                self.view_tg.release();
                self.hist_tg.release();
                self.engine.forget_images();
                match self.engine.load_source(d) {
                    Ok(_) => {
                        unsafe { self.gfx.ctx.Flush(); }
                        perf::op(if raw { "srw_decode_ms" } else { "image_decode_ms" }, millis as f32);
                        perf::op("gpu_upload_demosaic_ms", t.elapsed().as_secs_f32() * 1000.0);
                        perf::op("open_total_ms", started.elapsed().as_secs_f32() * 1000.0);
                        self.app.on_loaded(path, sidecar, cam.as_ref(), meta, size, note, started.elapsed().as_millis() as u32);
                    }
                    Err(e) => self.app.status = e,
                }
            }
            Err(e) => self.app.status = format!("Couldn't open {}. {e}", path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
        }
    }

    fn render_view(&mut self) {
        let Some(geo) = ui::view_geo(&self.app, &self.engine) else { return };
        let Some((pass, _region, split)) = ui::view_pass(&self.app, &geo) else { return };
        let solo = if self.app.show_mask || self.app.gradient_needs_preview() { self.app.sel_layer } else { None };
        let s = &pass.s_from_t;
        let key = ViewKey { rev: self.app.rev, pass: (pass.w, pass.h, [s.a, s.b, s.c, s.d, s.e, s.f]), split, clip: self.app.clip_warn, solo,
            src: self.engine.source.as_ref().map(|s| s.w as u64 * 65536 + s.h as u64).unwrap_or(0) };
        if self.view_key.as_ref() == Some(&key) { return; }
        let t = Instant::now();
        let Some(comp) = self.engine.render(&self.app.doc, &pass, &mut self.view_tg, solo) else { self.app.status = "Not enough graphics memory for the preview.".into(); return };
        if split.is_some() { self.engine.render_before(&self.app.doc, &self.app.neutral, &pass, &mut self.view_tg); }
        if !self.engine.output(&mut self.view_tg, comp, DXGI_FORMAT_B8G8R8A8_UNORM, split, self.app.clip_warn, false) { return; }
        if let Some(srv) = &self.view_tg.out.srv {
            self.painter.set_user_texture(ui::VIEW_TEX_ID, srv);
        }
        if self.app.perf_hud || perf::enabled() {
            // wait for the GPU so the number is real (only while measuring)
            if let Some(q) = &self.query {
                unsafe {
                    self.gfx.ctx.End(q);
                    // the event query writes TRUE once the GPU has finished everything before it
                    let mut done = windows::core::BOOL(0);
                    let until = Instant::now() + Duration::from_millis(250);
                    while self.gfx.ctx.GetData(q, Some(&mut done as *mut _ as *mut _), 4, 0).is_ok() && done.0 == 0 && Instant::now() < until { std::hint::spin_loop(); }
                }
            }
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            self.app.perf.1 = ms;
            perf::op("preview_render_ms", ms);
        }
        self.view_key = Some(key);
    }

    /// Histogram of the whole developed photo from a small render, read back a frame later.
    fn histogram(&mut self) {
        if let Some(rev) = self.hist_pending {
            if let Some((st, w, h)) = &self.hist_staging {
                let (w, h) = (*w as usize, *h as usize);
                let mut bins = [[0u32; 256]; 4];
                let (mut lo, mut hi) = (0u32, 0u32);
                let ok = self.engine.read_staging(st, false, &mut |p, pitch| unsafe {
                    for y in 0..h {
                        let row = std::slice::from_raw_parts(p.add(y * pitch) as *const u16, w * 4);
                        for x in 0..w {
                            let c = [render::half(row[x * 4]), render::half(row[x * 4 + 1]), render::half(row[x * 4 + 2])];
                            for k in 0..3 { bins[k][(c[k].clamp(0.0, 1.0) * 255.0) as usize] += 1; }
                            let l = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
                            bins[3][(l.clamp(0.0, 1.0) * 255.0) as usize] += 1;
                            let m = c[0].max(c[1]).max(c[2]);
                            if m >= 0.999 { hi += 1; } else if m <= 0.002 { lo += 1; }
                        }
                    }
                });
                if ok {
                    let n = (w * h).max(1) as f32;
                    self.app.histogram = Some(app::Histogram { rev, bins, clipped: (lo as f32 / n, hi as f32 / n) });
                    self.hist_pending = None;
                    self.hist_gen = rev;
                }
            }
            return;
        }
        if self.hist_gen == self.app.rev || self.last_hist.elapsed() < Duration::from_millis(80) || self.app.loading.is_some() { return; }
        // nothing to measure: mark it done so the idle app doesn't keep waking up
        let Some(src) = &self.engine.source else { self.hist_gen = self.app.rev; return };
        let g = &self.app.doc.develop.geom;
        let (ow, oh) = geom::out_size(g, src.w as f64, src.h as f64);
        let s = 320.0 / ow.max(oh) as f64;
        let (w, h) = (((ow as f64 * s) as u32).max(1), ((oh as f64 * s) as u32).max(1));
        let o_from_t = color::Aff::scale(1.0 / s, 1.0 / s);
        let pass = render::Pass { w, h, s_from_t: geom::source_from_out(g, src.w as f64, src.h as f64).then_after(&o_from_t), o_from_t, out: (ow as f64, oh as f64) };
        let rev = self.app.rev;
        if let Some(comp) = self.engine.render(&self.app.doc, &pass, &mut self.hist_tg, None) {
            if self.engine.staging_copy(&self.hist_tg.comp[comp], &mut self.hist_staging) { self.hist_pending = Some(rev); }
        }
        self.last_hist = Instant::now();
    }

    fn run_exports(&mut self) {
        if self.app.cancel_export {
            self.app.cancel_export = false;
            self.job = None; // dropping the job deletes its partial file
            self.batch = None;
            self.app.export_progress = None;
            self.app.pending_send = None;
            self.app.export.message = "Export cancelled.".into();
            self.app.quit_after_export = false;
        }
        if let Some(req) = self.app.export_request.take() {
            if self.job.is_some() || self.batch.is_some() { self.app.export.message = "An export is already running.".into(); }
            else {
                match req {
                    ExportRequest::Current(settings) => {
                        let Some(path) = self.app.path.clone() else { return };
                        self.app.flush_save();
                        match Job::begin(&self.engine, &self.app.doc, None, &settings, &path) {
                            Ok(j) => { self.job = Some((j, self.app.photo_name())); self.app.export.message.clear(); }
                            Err(e) => { self.app.export.message = e.clone(); self.app.status = e; self.app.pending_send = None; }
                        }
                    }
                    ExportRequest::Batch(paths, settings, same) => {
                        self.app.flush_save();
                        let template = same.then(|| (self.app.doc.develop.clone(), self.app.is_raw));
                        self.batch = Some(Batch { total: paths.len(), queue: paths.into_iter().rev().collect(), settings, template, loading: None, done: 0, errors: Vec::new(), no_camera_data: 0, missing: Vec::new() });
                    }
                }
            }
        }
        // one band per frame keeps the UI responsive
        if let Some((mut job, name)) = self.job.take() {
            let t = Instant::now();
            match job.step(&mut self.engine) {
                Ok(true) => {
                    let base = self.batch.as_ref().map(|b| (b.done as f32, b.total as f32));
                    let p = match base { Some((d, n)) => (d + job.progress()) / n, None => job.progress() };
                    self.app.export_progress = Some((p, name.clone()));
                    self.job = Some((job, name));
                }
                Ok(false) => {
                    let path = job.path.clone();
                    let missing = job.missing_images(&self.engine);
                    self.app.export_failed = !missing.is_empty();
                    perf::op("export_last_band_ms", t.elapsed().as_secs_f32() * 1000.0);
                    match &mut self.batch {
                        Some(b) => { b.done += 1; if !missing.is_empty() { b.missing.push(format!("{name}: {}", missing.join(", "))); } b.no_camera_data += job.no_camera_data as usize; }
                        None => {
                            self.app.export_progress = None;
                            self.app.export.message = format!("Saved {}{}", path.display(), if job.no_camera_data { " (without the date, camera and lens: they couldn't be written)" } else { "" });
                            if !missing.is_empty() { self.app.export.message += &format!(" Without the placed image {}: the file couldn't be opened.", missing.join(", ")); }
                            self.app.status = self.app.export.message.clone();
                            self.app.on_export_done(&path);
                        }
                    }
                }
                Err(e) => match &mut self.batch {
                    Some(b) => { b.errors.push(format!("{name}: {e}")); b.done += 1; }
                    None => { self.app.export_progress = None; self.app.export_failed = true; self.app.export.message = format!("Export failed: {e}"); self.app.status = self.app.export.message.clone(); self.app.pending_send = None; }
                },
            }
            return;
        }
        let Some(b) = &mut self.batch else { return };
        if let Some((path, rx)) = &b.loading {
            let r = match rx.try_recv() { Ok(r) => r, Err(std::sync::mpsc::TryRecvError::Empty) => return, Err(_) => Err("decoder stopped".into()) };
            let path = path.clone();
            b.loading = None;
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match r {
                // exporting it without its edits would look like a finished photo
                Ok((_, Err(e))) => { b.errors.push(format!("{name}: {e}")); b.done += 1; }
                Ok((d, Ok(sidecar))) => {
                    let sidecar = self.app.unsaved_edits(&path).or(sidecar);
                    let raw = d.cam.is_some();
                    let neutral = app::neutral_for(d.cam.as_ref(), &d.meta);
                    let mut doc = sidecar.unwrap_or(Doc { develop: neutral.clone(), ..Default::default() });
                    if let Some((t, t_raw)) = &b.template {
                        doc.develop = t.clone();
                        doc.develop.geom = doc::Geometry::default();
                        // Kelvin only carries over between raw files
                        if raw != *t_raw { doc.develop.tone.temp = neutral.tone.temp; doc.develop.tone.tint = neutral.tone.tint; }
                        doc.develop.lens.focal = neutral.lens.focal;
                    }
                    // decode into a second GPU source; the photo on screen stays loaded
                    let cur = self.engine.source.take();
                    let loaded = self.engine.load_source(d);
                    let src = self.engine.source.take();
                    self.engine.source = cur;
                    self.view_key = None;
                    match (loaded, src) {
                        (Ok(_), Some(src)) => match Job::begin(&self.engine, &doc, Some(src), &b.settings, &path) {
                            Ok(j) => self.job = Some((j, name)),
                            Err(e) => { b.errors.push(format!("{name}: {e}")); b.done += 1; }
                        },
                        (Err(e), _) => { b.errors.push(format!("{name}: {e}")); b.done += 1; }
                        (Ok(_), None) => { b.errors.push(format!("{name}: no graphics memory")); b.done += 1; }
                    }
                }
                Err(e) => { b.errors.push(format!("{name}: {e}")); b.done += 1; }
            }
            return;
        }
        if let Some(path) = b.queue.pop() {
            let (tx, rx) = std::sync::mpsc::channel();
            let p = path.clone();
            let _ = std::thread::Builder::new().name("batch-decode".into()).spawn(move || {
                power::background_thread();
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                let _ = tx.send(decode::decode(&p, 16384).map(|d| (d, doc::load_sidecar(&p))));
            });
            b.loading = Some((path, rx));
            self.app.export_progress = Some((b.done as f32 / b.total.max(1) as f32, format!("Batch {}/{}", b.done + 1, b.total)));
            return;
        }
        // finished
        let msg = if b.errors.is_empty() { format!("Exported {} photos.", b.done) } else { format!("Exported {} of {} photos. Problems: {}", b.done - b.errors.len(), b.total, b.errors.join("; ")) };
        let msg = if b.no_camera_data > 0 { format!("{msg} {} without the date, camera and lens.", b.no_camera_data) } else { msg };
        let msg = if b.missing.is_empty() { msg } else { format!("{msg} Placed images that couldn't be opened: {}.", b.missing.join("; ")) };
        self.app.export_failed = !b.errors.is_empty() || !b.missing.is_empty();
        self.app.export.message = msg.clone();
        self.app.status = msg;
        self.app.export_progress = None;
        self.batch = None;
    }
}

impl ApplicationHandler<Wake> for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        let Some(proxy) = self.proxy.clone() else { return };
        match Runtime::new(el, proxy, self.prep.take().unwrap_or_else(Prep::start)) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, e: Wake) {
        let Some(rt) = &mut self.rt else { return };
        // power changes may change the preview quality: render again
        if matches!(e, Wake::Power) { rt.view_key = None; }
        rt.window.request_redraw();
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Handled before egui sees it: egui-winit answers RedrawRequested with "repaint", so asking for
        // another redraw below would keep the idle window drawing forever.
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // egui turns Ctrl+C/X/V and Shift+Delete into copy, cut and paste: only while typing, so
        // that they can be used as shortcuts otherwise
        let typing = rt.egui.egui_wants_keyboard_input();
        rt.state.set_clipboard_shortcuts(typing);
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested if let Some(a) = galaxy_signout::asked() => {
                rt.save_placement(); rt.app.flush_save(); rt.app.save_settings();
                if a == galaxy_signout::Ask::Ends { (rt.job, rt.batch) = (None, None); } // dropping the job deletes its partial file
                else if rt.job.is_some() || rt.batch.is_some() { galaxy_signout::hold("Photos are still being exported."); }
                else if rt.app.has_unsaved() { galaxy_signout::hold("The edits of a photo couldn't be saved."); }
            }
            WindowEvent::CloseRequested => {
                rt.save_placement();
                rt.app.close(); // `quit` ends it in about_to_wait; otherwise the window asks
                if !rt.app.quit {
                    if rt.window.is_minimized() == Some(true) { rt.window.set_minimized(false); }
                    rt.window.focus_window();
                    rt.window.request_redraw();
                }
            }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            WindowEvent::DroppedFile(p) => { rt.dropped.push(p); rt.window.request_redraw(); }
            WindowEvent::Focused(true) => {
                // another Cosmos Studio app may have changed the shared theme or been installed
                let s = app::UserSettings::load();
                if s.palette != rt.app.palette { rt.app.palette = s.palette; ui::set_palette(s.palette); ui::apply_visuals(&rt.egui); }
                rt.app.backdrop = s.backdrop;
                app::Handoff::refresh();
                rt.window.request_redraw();
            }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.quit {
            // restart to update / roll back (edits already saved). Windows' event loop waits once
            // more after this, so it mustn't wait for the next message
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

fn main() {
    let start = Instant::now();
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Photo"));
    }
    if std::env::args_os().nth(1).is_some_and(|a| a == serve::FLAG) { serve::run(); return; }
    perf::init(start);
    galaxy_update::app_start("Photo", env!("CARGO_PKG_VERSION"));
    perf::mark("start_updater_ms");
    galaxy_gfx::shader_cache::init(app::data_dir().join("shaders"));
    let prep = Prep::start();
    let el = EventLoop::<Wake>::with_user_event().build().expect("event loop");
    let mut h = Handler { proxy: Some(el.create_proxy()), prep: Some(prep), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt {
        // install a downloaded update after we've exited; "Restart to update" reopens the photo
        let args: Vec<String> = rt.app.path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        if rt.restart { let _ = std::process::Command::new(system::exe_path()).args(&args).spawn(); }
        rt.app.upd.on_exit(&args);
    }
    if let Some(e) = h.error {
        let msg = windows::core::HSTRING::from(format!("Cosmos Photo couldn't start:\n\n{e}"));
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Photo"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR);
        }
    }
}
