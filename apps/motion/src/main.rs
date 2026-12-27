//! Cosmos Motion — motion graphics and compositing for Cosmos Suite
//! (After Effects-style, made for Windows on ARM laptops with touch and for x64 PCs).
//!
//! Frame pipeline (one GPU device, no CPU copies of pixels):
//!   project model → GPU compositor (quads, Direct2D vectors, effect shaders, hardware-decoded video)
//!   → RAM-preview frame cache → egui viewer. Redraws only when something changes (battery, fanless SoC).

#![windows_subsystem = "windows"]

mod app;
mod assoc;
mod autosave;
mod export;
mod keymap;
mod media;
mod model;
mod perf;
mod prepare;
mod sound;
mod render;
mod ui;

use galaxy_power as power;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use windows::Win32::Foundation::HWND;

use app::{App, Ram, Res, RqStatus};
use galaxy_gfx::{Gfx, painter::Painter};
use render::cache::{CacheKey, FrameCache};

const VIEWER_TEX: u64 = 1;

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied_look: Option<(app::Backdrop, usize)>,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    comp: render::Compositor,
    dec: media::decoder::DecoderPool,
    app: App,
    cache: FrameCache,
    /// Project as rendered last (any difference invalidates the RAM preview).
    last_proj: model::Project,
    rev: u64,
    /// (cache key, frame) currently shown in the viewer.
    shown: Option<(CacheKey, i64)>,
    /// Running render and the project as it was when it started (editing goes on meanwhile).
    job: Option<(export::Job, model::Project)>,
    next_repaint: Option<Instant>,
    last_frame: Instant,
    fps_avg: f32,
    perf: Option<perf::Perf>,
    /// Next frame to render during the RAM-preview caching pass.
    ram_cursor: i64,
    /// Frame in the cache that was rendered before its video frames were decoded.
    partial: Option<i64>,
    last_power: (bool, bool),
    last_gc: Instant,
    /// Window title as last set: (project name, unsaved changes).
    title: (String, bool),
    title_stamp: (u64, u64),
    autosave: autosave::Autosave,
    sound: sound::Player,
    /// What `sound` was put together from: project state, composition, sounds that are read.
    sound_of: (u64, u64, usize),
    /// `play_origin` the sound was started for.
    heard: Option<(f64, Instant)>,
    /// The graphics device is gone (driver updated or restarted); counts the new ones.
    lost: bool,
    devices: u32,
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, pre: Option<prepare::Prepared>, error: Option<String> }

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, mut pre: prepare::Prepared) -> Result<Self, String> {
        // The exe's own icon (resource 1, apps/icons) for the title bar and the taskbar button.
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Motion");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Motion")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1360.0, 820.0))
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_class_name("GalaxyStudio.Motion")
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        perf::mark("window");
        if ws.place(hwnd, true) { window.set_maximized(true); }
        galaxy_signout::watch(hwnd);
        window.set_visible(true);
        let size = window.inner_size();
        perf::mark("window shown");
        let prepare::Graphics { device, painter, comp } = pre.graphics()?;
        let mut gfx = Gfx::with(device, hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch({ let w = window.clone(); move || w.request_redraw() });
        perf::mark("window surface");
        pre.media();
        let dec = media::decoder::DecoderPool::new(&gfx.device, &gfx.ctx);
        perf::mark("video decoding");
        let egui = egui::Context::default();
        // background threads (updates, thumbnails) ask for a frame when they have something to show:
        // wake the window. The UI thread's own requests are scheduled at the end of `frame`.
        let (w3, ui_thread) = (window.clone(), std::thread::current().id());
        egui.set_request_repaint_callback(move |_| if std::thread::current().id() != ui_thread { w3.request_redraw(); });
        let media = media::Media::new(egui.clone());
        let mut app = App::new(media, gfx.adapter_name.clone(), dec.hardware);
        app.translucent_ok = gfx.translucent_ok;
        if let Some((b, p)) = app::suite_theme() { app.backdrop = b; app.palette = p; }
        ui::set_palette(app.palette);
        egui.set_fonts(pre.fonts());
        ui::apply_visuals(&egui);
        perf::mark("settings and look");
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        // files passed on the command line (Explorer "Open with", sibling apps)
        let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("--")).map(Into::into).collect();
        if let Some(p) = files.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(assoc::EXT_NAME))) {
            app.open(p.clone());
        } else if !files.is_empty() {
            app.import(files, true);
        }
        let w2 = window.clone();
        power::start(move || w2.request_redraw());
        // the last session crashed with unsaved work
        let left = autosave::left_over();
        if !left.is_empty() { app.dialog = Some(app::Dialog::Copies { crash: true, items: left, pick: 0 }); }
        perf::mark("project");
        let last_proj = app.proj.clone();
        let cache = FrameCache::new(app.cache_mb);
        Ok(Runtime {
            ws,
            window, hwnd, applied_look: None, gfx, painter, egui, state, comp, dec, app, cache, last_proj, rev: 0, shown: None, job: None,
            next_repaint: None, last_frame: Instant::now(), fps_avg: 0.0, perf: if perf::enabled() { perf::Perf::new() } else { None },
            ram_cursor: 0, partial: None, last_power: (false, false), last_gc: Instant::now(), title: (String::new(), false), title_stamp: (u64::MAX, 0), autosave: Default::default(), sound: Default::default(), sound_of: (u64::MAX, 0, 0), heard: None, lost: false, devices: 1,
        })
    }

    /// Window material (Mica/Acrylic/solid), dark title bar matching the palette.
    fn apply_look(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let (b, pal) = (self.app.backdrop, self.app.palette);
        let translucent = self.gfx.translucent_ok && b != app::Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            // true-black caption for the Windows 11 × One UI look (COLORREF 0x00BBGGRR)
            let bg0 = ui::PALETTES[pal.min(ui::PALETTES.len() - 1)].bg[0];
            let cap: u32 = if translucent { 0xFFFF_FFFF } else { (bg0.b() as u32) << 16 | (bg0.g() as u32) << 8 | bg0.r() as u32 };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b {
            app::Backdrop::Solid => BackdropType::None,
            app::Backdrop::Mica => BackdropType::MainWindow,
            app::Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        let bg0 = ui::PALETTES[pal.min(ui::PALETTES.len() - 1)].bg[0];
        self.painter.clear = if translucent { [0.0; 4] } else { [bg0.r() as f32 / 255.0, bg0.g() as f32 / 255.0, bg0.b() as f32 / 255.0, 1.0] };
        ui::set_palette(pal);
        ui::apply_visuals(&self.egui);
        self.applied_look = Some((b, pal));
        self.app.frame_dirty = true;
    }

    /// Viewer render scale (fraction of the composition size).
    fn view_scale(&self) -> f32 {
        let app = &self.app;
        let c = app.comp();
        let q = match app.view.res {
            Res::Full => 1.0,
            Res::Half => 0.5,
            Res::Quarter => 0.25,
            Res::Auto => {
                let ppp = self.egui.pixels_per_point();
                let r = app.viewer_rect;
                let fit = if r.width() > 10.0 { ((r.width() - 24.0) / c.w as f32).min((r.height() - 24.0) / c.h as f32) } else { 0.5 };
                let need = (app.view.zoom.unwrap_or(fit) * ppp).min(1.0);
                // discrete steps keep the RAM-preview cache valid while the window size wobbles
                [0.25f32, 1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0].into_iter().find(|q| *q >= need - 0.02).unwrap_or(1.0)
            }
        };
        if app.power_save { q.min(0.5) } else { q }
    }

    fn cache_key(&self) -> CacheKey {
        let c = self.app.comp();
        let s = self.view_scale();
        let (w, h) = ((((c.w as f32 * s).round() as u32).max(2)) & !1, (((c.h as f32 * s).round() as u32).max(2)) & !1);
        let roi = self.app.view.roi.map(|r| r.iter().fold(0u64, |a, v| a.rotate_left(13) ^ v.to_bits() as u64)).unwrap_or(0);
        CacheKey { comp: c.id, rev: self.rev, w, h, look: (self.app.view.checker as u64) | (roi << 1) }
    }

    /// Render frame `f` of the current composition into the cache. Returns false when a video
    /// decoder hadn't reached the frame yet (the frame is not kept).
    fn render_frame(&mut self, f: i64, exact: bool, budget_ms: u64) -> bool {
        let app = &self.app;
        let comp = app.comp();
        let t = f as f64 / comp.fps;
        self.dec.begin((!exact).then(|| Instant::now() + Duration::from_millis(budget_ms)));
        let shown = self.shown.map(|s| s.1).unwrap_or(-1);
        let out = self.cache.slot(&self.gfx.device, f, shown);
        let frame = render::Frame { proj: &app.proj, media: &app.media, export: false, scrub: app.scrubbing, transparent: false, checker: app.view.checker, roi: app.view.roi };
        // the cache owns `out`; render through a raw clone of its views
        let target = galaxy_gfx::RenderTarget { tex: out.tex.clone(), rtv: out.rtv.clone(), srv: out.srv.clone(), w: out.w, h: out.h };
        self.comp.render(&frame, &mut self.dec, comp, t, &target);
        !self.dec.incomplete
    }

    fn show(&mut self, key: CacheKey, f: i64) {
        if let Some(rt) = self.cache.get(f) {
            if let Some(srv) = &rt.srv {
                self.app.viewer_tex = Some(self.painter.set_user_texture(VIEWER_TEX, srv));
                self.shown = Some((key, f));
            }
        }
    }

    /// Make everything that lived on a lost graphics device again. The project isn't affected.
    fn recover(&mut self) -> Result<(), String> {
        if let Some((job, _)) = self.job.take() {
            discard(job);
            for it in self.app.rq.iter_mut().filter(|it| it.status == RqStatus::Rendering) { it.status = RqStatus::Failed("The graphics driver was restarted. Render it again.".into()); }
            self.app.rq_progress = None;
        }
        self.dec.clear();
        self.gfx.release();
        let prepare::Graphics { device, painter, comp } = prepare::renew_graphics()?;
        let mut gfx = Gfx::with(device, self.hwnd, self.gfx.size.0, self.gfx.size.1).map_err(|e| e.to_string())?;
        gfx.watch({ let w = self.window.clone(); move || w.request_redraw() });
        self.dec = media::decoder::DecoderPool::new(&gfx.device, &gfx.ctx);
        (self.gfx, self.painter, self.comp) = (gfx, painter, comp);
        self.app.hw_decode = self.dec.hardware;
        self.app.translucent_ok = self.gfx.translucent_ok;
        self.app.gpu_name = self.gfx.adapter_name.clone();
        self.cache = FrameCache::new(self.app.cache_mb);
        self.partial = None;
        self.shown = None;
        self.app.viewer_tex = None;
        self.applied_look = None; // also draws the viewer's frame again
        // egui sends the font texture and thumbnails only once
        self.devices += 1;
        self.egui.set_fonts(ui::fonts(self.devices));
        self.app.media.reload();
        if let Some(p) = &mut self.app.picker { p.forget_textures(); }
        media::log("graphics device lost, made a new one");
        self.lost = false;
        Ok(())
    }

    fn frame(&mut self) {
        let t_frame = Instant::now();
        if self.lost && self.recover().is_err() {
            // the driver isn't back yet
            self.next_repaint = Some(Instant::now() + Duration::from_millis(500));
            return;
        }
        if self.applied_look != Some((self.app.backdrop, self.app.palette)) { self.apply_look(); }
        for id in self.app.media.poll(&self.egui, &self.gfx.device) { self.app.on_footage_ready(id); self.rev += 1; }
        if self.app.status.starts_with("Importing ") && !self.app.media.busy() { self.app.status.clear(); }
        // battery saver / low battery: half resolution, smaller RAM preview
        let saver = power::throttle();
        let ps = (saver, self.app.power_save);
        if ps != self.last_power { self.app.power_save = saver; self.last_power = (saver, saver); self.app.frame_dirty = true; }
        let budget = if self.app.power_save { self.app.cache_mb.min(256) } else { self.app.cache_mb };
        self.cache.budget = budget as u64 * 1024 * 1024;
        if self.app.fonts.len() < 2 && self.app.sel.iter().any(|id| matches!(self.app.layer(*id).map(|l| &l.kind), Some(model::LayerKind::Text(_)))) {
            self.app.fonts = self.comp.fonts();
        }
        if self.app.proj != self.last_proj {
            self.last_proj = self.app.proj.clone();
            self.rev += 1;
            self.app.frame_dirty = true;
        }
        self.render_queue();

        // ---- playback clock and RAM preview
        let key = self.cache_key();
        self.cache.validate(key);
        let (fps, w0, w1, dur) = { let c = self.app.comp(); (c.fps, c.work[0], c.work[1], c.duration) };
        let (f0, f1) = ((w0 * fps).round() as i64, ((w1.min(dur)) * fps).round() as i64 - 1);
        let of = (self.rev, key.comp, self.app.media.sounds());
        if self.sound_of != of { self.sound_of = of; self.sound.set(sound::pieces(&self.app.proj, &self.app.media, self.app.comp())); }
        let mut render_ms = None;
        let mut preview_frame = false;
        match self.app.ram {
            Ram::Caching => {
                // render the work area as fast as possible (exact frames), then play it
                if self.ram_cursor < f0 || self.ram_cursor > f1 { self.ram_cursor = f0; }
                let t0 = Instant::now();
                let cap = self.cache.capacity() as i64;
                let last = f1.min(f0 + cap - 1);
                while self.ram_cursor <= last && t0.elapsed() < Duration::from_millis(40) {
                    let f = self.ram_cursor;
                    if !self.cache.contains(f) { let r0 = Instant::now(); self.render_frame(f, true, 0); render_ms = Some(r0.elapsed().as_secs_f32() * 1000.0); }
                    self.show(key, f);
                    self.app.time = f as f64 / fps;
                    self.ram_cursor += 1;
                }
                let done = (self.ram_cursor - f0) as f32 / (last - f0 + 1).max(1) as f32;
                self.app.status = format!("RAM preview: rendering {:.0} %", done * 100.0);
                if self.ram_cursor > last {
                    self.app.ram = Ram::Playing;
                    self.app.play_origin = (w0, Instant::now());
                    self.app.status = if last < f1 { "RAM preview: playing (the cache holds only part of the work area — raise the memory in Settings or use half resolution)".into() } else { "RAM preview: playing in real time".into() };
                    self.ram_cursor = f0;
                }
                self.app.frame_dirty = true;
            }
            Ram::Playing | Ram::Off if self.app.playing || self.app.ram == Ram::Playing => {
                let span = ((f1 - f0 + 1).max(1)) as f64 / fps;
                let mut t = self.app.play_origin.0 + self.app.play_origin.1.elapsed().as_secs_f64();
                // the picture follows what is heard, should the two drift apart
                if self.heard == Some(self.app.play_origin) && let Some(c) = self.sound.clock() && (c - t).abs() > 0.03 {
                    t = c;
                    self.app.play_origin = (t, Instant::now());
                    self.heard = Some(self.app.play_origin);
                }
                if t >= w0 + span || t < w0 - 1e-6 {
                    // loop the work area
                    let off = (t - w0).rem_euclid(span);
                    t = w0 + off;
                    self.app.play_origin = (t, Instant::now());
                }
                // begun, jumped or looped
                if !self.sound.any() { if self.heard.take().is_some() { self.sound.stop(); } }
                else if self.heard != Some(self.app.play_origin) { self.heard = Some(self.app.play_origin); self.sound.start(t); }
                let f = ((t * fps).floor() as i64).clamp(f0, f1.max(f0));
                self.app.time = f as f64 / fps;
                preview_frame = self.cache.contains(f);
                self.app.frame_dirty = true;
            }
            _ => {}
        }
        if !self.app.playing && self.app.ram != Ram::Playing && self.heard.take().is_some() { self.sound.stop(); }

        // ---- viewer frame
        if self.app.frame_dirty && !self.app.ram_caching() {
            let f = (self.app.time * fps + 1e-6).floor() as i64;
            let mut complete = true;
            // a frame shown while video was still decoding is refined now
            if let Some(p) = self.partial.take() { self.cache.remove(p); }
            if !self.cache.contains(f) {
                let r0 = Instant::now();
                let playing = self.app.playing || self.app.ram == Ram::Playing;
                complete = self.render_frame(f, false, if playing { 14 } else { 40 });
                if self.app.perf_hud || self.perf.is_some() {
                    unsafe { self.gfx.ctx.Flush(); }
                    render_ms = Some(r0.elapsed().as_secs_f32() * 1000.0);
                    self.app.perf.1 = render_ms.unwrap_or(0.0);
                }
                if !complete { self.partial = Some(f); }
            }
            if self.cache.contains(f) { self.show(key, f); }
            let playing = self.app.playing || self.app.ram == Ram::Playing;
            self.app.frame_dirty = !complete || playing;
        }
        if self.app.ram != Ram::Off || self.cache.len() != self.app.cached.len() {
            self.app.cached = self.cache.frames().copied().collect();
        }
        self.app.cache_used_mb = self.cache.bytes() as f32 / (1024.0 * 1024.0);
        if !self.comp.text_bounds.is_empty() { self.app.text_bounds.extend(self.comp.text_bounds.drain()); }

        if self.last_gc.elapsed() > Duration::from_secs(2) {
            self.dec.gc(if self.app.playing { 4.0 } else { 8.0 });
            self.last_gc = Instant::now();
        }

        // ---- UI
        let dt = self.last_frame.elapsed().as_secs_f32();
        self.fps_avg = if self.fps_avg == 0.0 { 1.0 / dt.max(1e-3) } else { self.fps_avg * 0.9 + 0.1 / dt.max(1e-3) };
        self.last_frame = Instant::now();
        if self.app.perf_hud { self.app.perf.0 = self.fps_avg; self.app.perf.2 = working_set_mb(); }
        self.app.scrubbing = false;
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        self.lost = self.gfx.lost();
        self.app.upd.frame(&self.egui); // the first call marks this version as started fine
        // automatic undo: commit once no gesture or text entry is in progress
        let busy_input = self.egui.input(|i| i.pointer.any_down()) || self.egui.egui_wants_keyboard_input();
        if !busy_input { self.app.hist.commit(&self.app.proj); }
        // title only when the name or the unsaved state changes (no Win32 call per frame)
        // (the deep project comparison runs only after an edit or a save, not every frame)
        let stamp = (self.rev, self.app.saves);
        if stamp != self.title_stamp {
            self.title_stamp = stamp;
            let dirty = self.app.is_dirty();
            self.autosave.changed(dirty && self.app.autosave);
            if self.title.0 != self.app.proj.name || self.title.1 != dirty {
                self.title = (self.app.proj.name.clone(), dirty);
                self.window.set_title(&format!("Cosmos Motion — {}{}", self.app.proj.name, if dirty { " •" } else { "" }));
            }
        }

        // a safety copy of unsaved work, never in the middle of a gesture
        if !busy_input {
            let now = std::mem::take(&mut self.app.copy_now);
            self.autosave.tick(&self.app.proj, self.app.project_path.as_deref(), now);
        }
        if let Some(e) = self.autosave.problem() { self.app.status = format!("Couldn't keep a safety copy: {e}"); }

        if let Some(p) = &mut self.perf { p.frame(t_frame.elapsed().as_secs_f32() * 1000.0, render_ms, preview_frame, working_set_mb()); }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let busy = self.app.playing || self.app.ram != Ram::Off || self.job.is_some() || self.app.rq_active || self.app.frame_dirty || self.lost;
        let lib = if self.app.media.busy() { Some(Instant::now() + Duration::from_millis(100)) } else { None };
        // one more frame later, so `gc` can close videos that are no longer used
        let gc = (!self.dec.is_empty()).then(|| Instant::now() + Duration::from_secs(9));
        let perf_tick = self.perf.as_ref().map(|_| Instant::now() + Duration::from_millis(1000));
        self.next_repaint = if delay.is_zero() || busy { Some(Instant::now()) }
            else { [lib, gc, perf_tick, self.autosave.due().map(|d| d.max(Instant::now() + Duration::from_millis(200))), (delay < Duration::from_secs(3600)).then(|| Instant::now() + delay)].into_iter().flatten().min() };
    }

    /// Windows is about to end the session. The copy written here is offered at the next start.
    fn session_ends(&mut self, a: galaxy_signout::Ask) {
        self.save_placement();
        if self.app.is_dirty() { self.autosave.tick(&self.app.proj, self.app.project_path.as_deref(), true); }
        self.autosave.wait();
        match a {
            galaxy_signout::Ask::MayEnd => if self.app.rq_active { galaxy_signout::hold("The render queue isn't finished."); }
            galaxy_signout::Ask::Ends => if let Some((job, _)) = self.job.take() { discard(job); }
        }
    }

    /// Render queue: one item at a time, inside the frame loop with a time budget.
    fn render_queue(&mut self) {
        let app = &mut self.app;
        if app.rq_cancel {
            app.rq_cancel = false;
            app.rq_active = false;
            if let Some((job, _)) = self.job.take() {
                discard(job);
                self.dec.clear();
            }
            for it in app.rq.iter_mut().filter(|it| it.status == RqStatus::Rendering) { it.status = RqStatus::Failed("Stopped".into()); }
            app.rq_progress = None;
            return;
        }
        if !app.rq_active { galaxy_signout::done(); return; }
        if self.job.is_none() {
            if app.media.busy() { return; } // files still being read would be missing in the render
            let Some(i) = app.rq.iter().position(|it| it.status == RqStatus::Queued) else { app.rq_active = false; app.rq_progress = None; return };
            let it = app.rq[i].clone();
            let Some(c) = app.proj.comp(it.comp) else { app.rq[i].status = RqStatus::Failed("composition was deleted".into()); return };
            let missing = app.missing_in(it.comp);
            if !missing.is_empty() {
                let one = missing.len() == 1;
                app.rq[i].status = RqStatus::Failed(format!("Can't open {}. Click {} in the Project panel to say where {} now, or switch the layer off (picture and sound).",
                    missing.join(", "), if one { "it" } else { "them" }, if one { "it is" } else { "they are" }));
                return;
            }
            let name: String = it.name.chars().filter(|ch| !"\\/:*?\"<>|".contains(*ch)).collect();
            let name = if name.trim().is_empty() { "Render".to_string() } else { name };
            let _ = std::fs::create_dir_all(&it.folder);
            let path = app::free_path(&it.folder, &name, if it.format.is_video() { ".mp4" } else { "" });
            let (t0, t1) = if it.work_area { (c.work[0], c.work[1].min(c.duration)) } else { (0.0, c.duration) };
            let s = export::Settings {
                path: path.clone(), prefix: name, format: it.format, w: (c.w as f32 * it.scale).round() as u32, h: (c.h as f32 * it.scale).round() as u32,
                fps: c.fps, bitrate_kbps: (it.mbps * 1000.0) as u32, hardware: true, t0, t1, sound: sound::pieces(&app.proj, &app.media, c),
            };
            match export::Job::begin(&self.gfx.device, self.dec.manager(), s) {
                Ok(j) => { app.rq[i].status = RqStatus::Rendering; self.job = Some((j, app.proj.clone())); app.stop(); }
                Err(e) => {
                    if it.format.is_video() { let _ = std::fs::remove_file(&path); }
                    app.rq[i].status = RqStatus::Failed(e);
                    return;
                }
            }
        }
        let Some((job, proj)) = &mut self.job else { return };
        // found by status: removing or clearing other items moves the indices
        let Some(i) = app.rq.iter().position(|it| it.status == RqStatus::Rendering) else { self.job = None; return };
        let started = Instant::now();
        // the user is waiting on this, so it renders at full speed; the window stays responsive
        let budget = Duration::from_millis(if self.window.has_focus() { 35 } else { 120 });
        let mut result: Option<Result<(), String>> = None;
        while started.elapsed() < budget {
            match job.next_time() {
                Some(t) => {
                    let Some(c) = proj.comp(app.rq[i].comp) else { result = Some(Err("composition was deleted".into())); break };
                    let frame = render::Frame { proj: &*proj, media: &app.media, export: true, scrub: false, transparent: job.settings.format == export::Format::PngAlpha, checker: false, roi: None };
                    self.dec.begin(None);
                    self.comp.render(&frame, &mut self.dec, c, t, &job.rt);
                    if let Err(e) = job.submit(&self.gfx.ctx) { result = Some(Err(e)); break; }
                }
                None => { result = Some(job.finish(&self.gfx.ctx)); break; }
            }
        }
        app.rq_progress = Some((job.progress(), job.eta_secs(), job.fps()));
        if let Some(r) = result {
            let (path, silent) = (job.settings.path.clone(), job.silent);
            if let Some((job, _)) = self.job.take() { if r.is_err() { discard(job); } }
            self.dec.clear();
            app.rq_progress = None;
            match r {
                Ok(()) => {
                    app.status = format!("Rendered {}{}", path.display(), if silent { " without its sound: this PC has no AAC encoder" } else { "" });
                    if app.rq[i].send_to_video && path.is_file() {
                        if let Err(e) = assoc::open_video(&path) { app.status = e; }
                    }
                    app.rq[i].status = RqStatus::Done(path);
                }
                Err(e) => app.rq[i].status = RqStatus::Failed(e),
            }
        }
    }
}

/// Drop an unfinished render. The writer is closed first: Windows can't delete an open file.
fn discard(job: export::Job) {
    let partial = job.settings.format.is_video().then(|| job.settings.path.clone());
    drop(job);
    if let Some(p) = partial { let _ = std::fs::remove_file(p); }
}

fn working_set_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() {
            return pmc.WorkingSetSize as f32 / (1024.0 * 1024.0);
        }
    }
    0.0
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        let Some(pre) = self.pre.take() else { return };
        match Runtime::new(el, pre) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // not through egui-winit: it answers every redraw with "repaint", which would redraw forever
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // egui turns Ctrl+C/X/V and Shift+Delete into text clipboard events, which a text field needs
        // and Motion's own shortcuts never see
        rt.state.set_clipboard_shortcuts(rt.egui.egui_wants_keyboard_input());
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested if let Some(a) = galaxy_signout::asked() => rt.session_ends(a),
            // ask to save unsaved changes first (the dialog sets app.quit)
            WindowEvent::CloseRequested => { rt.save_placement(); rt.app.request(app::AfterSave::Quit); rt.window.request_redraw(); }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            WindowEvent::DroppedFile(p) => { rt.app.import(vec![p], true); rt.window.request_redraw(); }
            WindowEvent::Focused(true) => {
                // another Cosmos app may have changed the shared theme
                if let Some((b, p)) = app::suite_theme() { rt.app.backdrop = b; rt.app.palette = p; }
                assoc::refresh();
                rt.window.request_redraw();
            }
            WindowEvent::Focused(false) => {
                // in the background: give pooled GPU memory back unless something is running
                if !rt.app.playing && rt.app.ram == Ram::Off && rt.job.is_none() { rt.comp.free_memory(); }
            }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.quit {
            if rt.app.rq_cancel { rt.render_queue(); } // stop the render and remove its unfinished file
            el.set_control_flow(ControlFlow::Poll); // winit waits once more, even after exit()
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
    perf::start();
    galaxy_gfx::shader_cache::init(app::data_dir().join("shaders"));
    let pre = prepare::begin();
    galaxy_update::app_start("Motion", env!("CARGO_PKG_VERSION"));
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Motion"));
    }
    let el = EventLoop::new().expect("event loop");
    perf::mark("event loop");
    let mut h = Handler { pre: Some(pre), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &mut h.rt {
        rt.autosave = Default::default(); // ended properly: nothing to offer next time
        // install a downloaded update after we've exited; "Restart to update" reopens the saved project
        let args: Vec<String> = rt.app.project_path.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        rt.app.upd.on_exit(&args);
    }
    if let Some(e) = h.error {
        let msg = windows::core::HSTRING::from(format!("Cosmos Motion couldn't start:\n\n{e}"));
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Motion"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR);
        }
    }
}
