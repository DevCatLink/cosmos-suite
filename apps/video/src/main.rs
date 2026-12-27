//! Splice — a native Windows video editor for Snapdragon laptops and x64 desktops (tune.rs sorts them).
//!
//! Frame pipeline (all on one GPU device, no CPU copies of video):
//!   Media Foundation hardware decode -> D3D11 textures -> compositor (effects, keying, titles)
//!   -> program texture -> egui viewer.  Redraws only when something changes (battery).

#![windows_subsystem = "windows"]

mod hang;
mod anim;
mod app;
mod keymap;
mod perf;
mod instance;
mod live;
mod packs;
mod power;
mod prepare;
mod audio;
mod autosave;
mod edit;
mod export;
#[cfg(feature = "selftest")]
mod bench;
#[cfg(feature = "selftest")]
mod selftest;
mod media;
mod model;
mod render;
mod tune;
mod ui;
mod view;

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};

use windows::Win32::Foundation::HWND;

use app::{App, Quality};
use galaxy_gfx::{Gfx, RenderTarget, painter::Painter};

const PROGRAM_TEX: u64 = 1;
/// Cosmos Suite app id (update channel entry, %LOCALAPPDATA%\GalaxyStudio\Updates\Video).
pub const APP_ID: &str = "Video";

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied_backdrop: Option<app::Backdrop>,
    applied_palette: usize,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    comp: render::Compositor,
    dec: media::decoder::DecoderPool,
    audio: Option<audio::AudioOut>,
    /// The sound device while it opens.
    sound: Option<prepare::Sound>,
    app: App,
    program: RenderTarget,
    export: Option<export::Export>,
    last_gc: Instant,
    next_repaint: Option<Instant>,
    audio_epoch: (f64, Instant),
    /// When to look for a sound device again after it was lost.
    audio_retry: Option<Instant>,
    last_viewer: (u32, u32),
    retried_sw: bool,
    last_frame: Instant,
    fps_avg: f32,
    /// Playback is holding the clock until the decoder has reached the playhead (pre-roll).
    waiting: bool,
    /// Pictures that came too late since playback started.
    behind: u32,
    power: power::Monitor,
    awake: power::Awake,
    /// `--perf` logging (perf.jsonl); inert otherwise.
    perf: perf::Perf,
    /// Export progress in Cosmos Taskbar's Now Bar.
    live: live::Live,
    /// Panel layout, timeline zoom/scroll and last project (view.json).
    view: view::ViewKeeper,
    /// Hover skimming renders here (half size), so the program target keeps the playhead's frame.
    skim_rt: RenderTarget,
    /// Skimmer time last heard (audio scrub plays a short blip when it changes).
    last_skim: Option<f64>,
    /// The graphics driver was reset: start again once this process ends.
    restart: bool,
}

/// Wakes the event loop from the message hook (forwarded arguments).
static PROXY: std::sync::OnceLock<winit::event_loop::EventLoopProxy<()>> = std::sync::OnceLock::new();

/// Ask the window for one more frame, from any thread.
pub fn wake() { if let Some(p) = PROXY.get() { let _ = p.send_event(()); } }

/// Process start, for the perf log's start-up time.
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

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
        let ws = galaxy_window_state::WindowState::load("Video");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Studio")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_class_name(instance::CLASS) // a second start finds us by it (instance.rs)
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        perf::mark("window");
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, true) { window.set_maximized(true); }
        galaxy_signout::watch(hwnd);
        window.set_visible(true);
        ui::shortcuts::OWNER.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let size = window.inner_size();
        perf::mark("window shown");
        let prepare::Graphics { device, painter, comp } = pre.graphics()?;
        let mut gfx = Gfx::with(device, hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch({ let w = window.clone(); move || w.request_redraw() });
        perf::mark("window surface");
        pre.media();
        let dec = media::decoder::DecoderPool::new(&gfx.device, &gfx.ctx);
        let egui = egui::Context::default();
        // Worker threads (update checks) ask for a repaint from outside a frame: wake the event loop.
        // Delayed requests are made inside the frame and handled by next_repaint.
        egui.set_request_repaint_callback(|i| if i.delay.is_zero() { wake(); });
        perf::mark("video decoding");
        app::UserSettings::migrate();
        let mut app = App::new(gfx.adapter_name.clone(), dec.hardware);
        ui::set_palette(app.palette);
        media::AUTO_OPTIMIZE.store(app.auto_optimize, std::sync::atomic::Ordering::Relaxed);
        perf::mark("settings");
        ui::apply_theme(&egui, pre.fonts());
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        app.translucent_ok = gfx.translucent_ok;
        // layout, timeline zoom/scroll and the "Reopen last project" offer from last time
        let view = view::ViewKeeper::load(&mut app);
        // Command line: a project (also how "Restart to update" reopens it), and media files to add,
        // plain or after `--import` (Gallery, Record, Motion and Files send "--import <file>").
        let is_project = |p: &std::path::Path| p.extension().is_some_and(|e| e == "galaxyvideo" || e == "splice");
        let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("--")).map(std::path::PathBuf::from).collect();
        if let Some(p) = args.iter().find(|p| is_project(p)) {
            app.open(p.clone());
            // the project that was open last time (e.g. "Restart to update"): same place on the timeline
            if view.restored.last_project == p.display().to_string() {
                app.fit_request = false;
                (app.px_per_sec, app.scroll, app.vscroll) = app.reopen_view;
            }
        }
        let media: Vec<std::path::PathBuf> = args.into_iter().filter(|p| !is_project(p) && p.is_file()).collect();
        if !media.is_empty() { app.import_paths(media); app.reopen_offer = None; }
        let perf = perf::Perf::new(*START.get_or_init(Instant::now));
        if perf.anim { perf::animate_for_test(&mut app.proj); }
        // after a graphics driver reset: the changes and the place on the timeline, without asking
        if let Some(from) = std::env::args().find_map(|a| a.strip_prefix("--recover=").map(std::path::PathBuf::from)) {
            if let Some((note, n)) = app.autosave.take_over(&from) {
                let zoom = (app.px_per_sec, app.scroll, app.vscroll);
                app.restore(&note, &n);
                app.fit_request = false;
                (app.px_per_sec, app.scroll, app.vscroll) = zoom;
            }
            app.status = "The graphics driver was reset, so Cosmos Studio started again. Your changes are still here.".into();
        }
        let needed = app.autosave.found.iter().map(|(_, n)| n.copy.clone()).collect();
        let _ = std::thread::Builder::new().name("old copies".into()).spawn(move || { power::background_thread(); autosave::clean_up(needed); });
        perf::mark("project and layout");
        Ok(Runtime {
            ws,
            window, hwnd, applied_backdrop: None, applied_palette: usize::MAX, gfx, painter, egui, state, comp, dec, audio: None, sound: None, audio_retry: None, app,
            program: RenderTarget::default(), export: None, last_gc: Instant::now(), next_repaint: None,
            audio_epoch: (f64::NAN, Instant::now()), last_viewer: (0, 0), retried_sw: false, last_frame: Instant::now(), fps_avg: 0.0, waiting: false, behind: 0, power: power::Monitor::new(), awake: power::Awake::No, perf, live: live::Live::default(),
            view, skim_rt: RenderTarget::default(), last_skim: None, restart: false,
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
        }
        // No DwmExtendFrameIntoClientArea: extending the frame made Windows treat the top strip
        // of the window as title bar (tabs and the Export button stopped taking clicks).
        // The backdrop shows through because the window has no redirection bitmap and the
        // DirectComposition swap chain carries per-pixel alpha.
        self.window.set_system_backdrop(match b {
            app::Backdrop::Solid => BackdropType::None,
            app::Backdrop::Mica => BackdropType::MainWindow,
            app::Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        let base = ui::bg(1);
        self.painter.clear = if translucent { [0.0; 4] } else { [base.r() as f32 / 255.0, base.g() as f32 / 255.0, base.b() as f32 / 255.0, 1.0] };
        // title bar + border in the palette's window colour (true black for Windows 11 × One UI)
        unsafe {
            let cap = ui::bg(0);
            let colorref: u32 = cap.r() as u32 | (cap.g() as u32) << 8 | (cap.b() as u32) << 16;
            let caption = if translucent { 0xFFFF_FFFEu32 } else { colorref }; // DWMWA_COLOR_NONE lets the backdrop show
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &colorref as *const _ as _, 4);
        }
        self.applied_backdrop = Some(b);
        self.app.frame_dirty = true;
    }


    /// The graphics driver was reset and took the window's picture with it. Keep the changes and
    /// start again, unless this happened right after the start (that would go on for ever).
    fn driver_reset(&mut self) {
        self.next_repaint = None;
        if self.restart { return; }
        self.app.autosave(true);
        if START.get().is_none_or(|t| t.elapsed() < Duration::from_secs(15)) { return; }
        media::log("the graphics driver was reset: starting again");
        self.restart = true;
        self.app.quit = true;
    }

    /// Closing cancels a running export: don't leave its unfinished file behind.
    fn drop_export(&mut self) {
        if let Some(e) = self.export.take() { let path = e.settings.path.clone(); drop(e); let _ = std::fs::remove_file(path); }
    }

    /// Windows is about to end the session. The copy written here is offered at the next start.
    fn session_ends(&mut self, a: galaxy_signout::Ask) {
        self.save_placement();
        self.view.tick(&self.app, true);
        self.app.autosave(true);
        match a {
            galaxy_signout::Ask::MayEnd => if self.export.is_some() || self.app.export_request.is_some() { galaxy_signout::hold("A video is still being exported."); }
            galaxy_signout::Ask::Ends => { self.drop_export(); self.live.finish(); }
        }
    }

    fn frame(&mut self) {
        let frame_t0 = Instant::now();
        if self.export.is_none() { galaxy_signout::done(); }
        let first = self.applied_backdrop.is_none();
        // --perf-play: loop playback once every clip's media is ready
        if self.perf.play && !self.app.playing && !self.app.proj.clips.is_empty() && self.app.lib.items.iter().all(|m| m.ready) { self.app.play(1.0); }
        // --perf-export: export the project once, note the time, close
        if self.perf.export.is_some() && self.export.is_none() && self.app.export_request.is_none() && !self.app.proj.clips.is_empty() && !self.app.lib.items.iter().any(|m| m.importing()) {
            let p = &self.app.proj;
            match self.perf.export_step() {
                Some(path) => self.app.export_request = Some(export::Settings { path, codec: export::Codec::H264, width: 1920, height: 1080, fps: p.fps, bitrate_kbps: 16000, audio_kbps: 192, hardware: true }),
                None => self.app.quit = true,
            }
        }
        if self.applied_backdrop != Some(self.app.backdrop) || self.applied_palette != self.app.palette {
            self.applied_palette = self.app.palette;
            self.apply_backdrop(self.app.backdrop);
        }
        self.power.tick();
        self.app.power = self.power.now;
        let app = &mut self.app;
        for i in app.lib.poll(&self.egui, &self.gfx.device) { app.on_media_ready(i); }

        // ---- sound device: opens after the first picture; playback waits for it
        if let Some(a) = self.sound.as_mut().and_then(|s| s.take(app.playing)) { self.audio = a; self.sound = None; }

        // ---- playback clock: audio hardware clock at 1x, wall clock for J/L shuttle
        if app.playing && self.waiting {
            // pre-roll: hold the clock (and audio) until the picture has caught up, so a jump
            // into a long-GOP file never turns into a decode/seek spiral
            if let Some(a) = &mut self.audio && a.playing() { a.stop(); }
            self.audio_epoch = (f64::NAN, Instant::now());
            app.play_origin = (app.playhead, Instant::now());
            app.frame_dirty = true;
        } else if app.playing {
            let end = app.proj.end();
            if let Some(a) = &mut self.audio {
                if app.speed == 1.0 {
                    if !a.playing() || self.audio_epoch != app.play_origin_key() {
                        a.start(app.playhead);
                        self.audio_epoch = app.play_origin_key();
                    }
                } else if a.playing() { a.stop(); }
            }
            let t = match &self.audio {
                Some(a) if app.speed == 1.0 && a.playing() => a.clock(),
                _ => app.play_origin.0 + app.play_origin.1.elapsed().as_secs_f64() * app.speed,
            };
            if t >= end || t < 0.0 {
                app.playhead = t.clamp(0.0, end);
                app.stop();
            } else {
                app.playhead = t;
            }
            app.frame_dirty = true;
        } else if let Some(a) = &mut self.audio {
            self.waiting = false;
            if a.playing() { a.stop(); }
            self.audio_epoch = (f64::NAN, Instant::now());
        }
        hang::at(hang::At::Sound);
        if let Some(a) = &mut self.audio { a.pump(|t, n, out| audio::mix(&app.proj, &app.lib, t, n, out)); }
        // sound device lost (standby, unplugged): go on by the wall clock and try a new one every 2 s
        if self.audio.as_ref().is_some_and(|a| a.lost) {
            media::log("the sound device was lost");
            self.audio = None;
            self.audio_retry = Some(Instant::now() + Duration::from_secs(2));
            app.play_origin = (app.playhead, Instant::now());
        }
        if app.playing && self.audio_retry.is_some_and(|t| Instant::now() >= t) {
            self.audio = audio::AudioOut::new();
            self.audio_retry = if self.audio.is_none() { Some(Instant::now() + Duration::from_secs(2)) } else { None };
            self.audio_epoch = (f64::NAN, Instant::now());
        }
        // audio scrub while skimming (optional): a short blip of the sound under the mouse
        let skim = app.skim.filter(|_| !app.playing);
        if app.skim_audio && skim.is_some() && skim != self.last_skim
            && let (Some(a), Some(t)) = (&mut self.audio, skim) { a.blip(|t, n, out| audio::mix(&app.proj, &app.lib, t, n, out), t); }
        self.last_skim = skim;

        // ---- export (runs inside the frame loop with a time budget so the UI stays responsive)
        hang::at(hang::At::Export);
        if let Some(req) = app.export_request.take() {
            self.retried_sw = false;
            match export::Export::begin(&self.gfx.device, self.dec.manager(), &app.proj, req) {
                Ok(e) => { self.export = Some(e); app.deliver.message.clear(); }
                Err(e) => app.deliver.message = format!("Couldn't start the export: {e}"),
            }
        }
        if app.cancel_export {
            app.cancel_export = false;
            if let Some(e) = self.export.take() {
                let path = e.settings.path.clone();
                drop(e); // the writer keeps the file open: close it first, or it can't be deleted
                let _ = std::fs::remove_file(path);
            }
            app.export_progress = None;
            app.deliver.message = "Export cancelled.".into();
        }
        if let Some(ex) = &mut self.export {
            self.dec.cache_on = false; // export reads every frame once: no copies to keep
            match ex.step(&self.gfx.ctx, &mut self.comp, &mut self.dec, &app.lib, 35.0) {
                Ok(true) => app.export_progress = Some((ex.progress(), ex.eta_secs(), ex.speed())),
                Ok(false) => {
                    let secs = ex.total as f64 / ex.settings.fps.max(1.0);
                    app.deliver.message = format!("Done: {} ({:.0} s of video).", ex.settings.path.display(), secs);
                    if app.deliver.kept_older { app.deliver.message += " The older video with the same name is still there."; }
                    let out = ex.left_out();
                    if out > 0 {
                        media::log(&format!("export: {out} of {} pictures missing in {}", ex.total, ex.settings.path.display()));
                        // a few in a long video can't be seen
                        if out * 500 > ex.total { app.deliver.message += &format!(" The graphics chip left out {out} of {} pictures. If the video jerks, turn off the hardware encoder and export again.", ex.total); }
                    }
                    app.deliver.last_output = Some(ex.settings.path.clone());
                    app.export_progress = None;
                    self.export = None;
                }
                Err(e) => {
                    let mut s = ex.settings.clone();
                    self.export = None;
                    app.export_progress = None;
                    // AV1 has no software encoder to fall back to
                    if s.hardware && s.codec != export::Codec::Av1 && !self.retried_sw {
                        // some drivers refuse a format: fall back to the software encoder once
                        s.hardware = false;
                        self.retried_sw = true;
                        app.deliver.message = format!("Hardware encoder refused ({e}); retrying with the software encoder…");
                        app.export_request = Some(s);
                    } else {
                        let _ = std::fs::remove_file(&s.path); // unfinished, not playable
                        app.deliver.message = format!("Export failed: {e}");
                    }
                }
            }
            app.frame_dirty = true;
        }
        // Now Bar: progress while rendering, gone when it ends / fails / is cancelled
        match (&self.export, app.export_progress) {
            (Some(ex), Some((p, eta, _))) => self.live.update(p, eta, &ex.settings.path),
            _ if app.export_request.is_none() => self.live.finish(),
            _ => {} // the software-encoder retry starts next frame: keep the activity
        }

        // ---- program monitor (only when something changed)
        hang::at(hang::At::Picture);
        if app.dec_reset { app.dec_reset = false; self.dec.clear(); app.frame_dirty = true; }
        if app.viewer_px != self.last_viewer { self.last_viewer = app.viewer_px; app.frame_dirty = true; }
        if app.frame_dirty && self.export.is_none() {
            // Hover skimming shows the frame under the mouse instead of the playhead's: at most
            // half size, from optimized media when there is some, on its own decoders and target.
            // Only the latest mouse position is ever rendered (one per UI frame, nothing queued).
            let skim = app.skim.filter(|_| !app.playing);
            let q: f32 = match app.quality { Quality::Full => 1.0, Quality::Half => 0.5, Quality::Quarter => 0.25, Quality::Auto => if app.playing && (self.behind >= 12 || tune::tier() == tune::Tier::Small) { 0.5 } else { 1.0 } };
            let q = if skim.is_some() { q.min(0.5) } else { q };
            let (vw, vh) = app.viewer_px;
            let cap = (app.proj.width as f32 / vw.max(1) as f32).min(1.0);
            let s = q * cap.max(0.1);
            let (w, h) = (((vw as f32 * s) as u32).max(16) & !1, ((vh as f32 * s) as u32).max(16) & !1);
            let target = if skim.is_some() { &mut self.skim_rt } else { &mut self.program };
            target.ensure(&self.gfx.device, w, h);
            self.comp.use_proxy = skim.is_some() || app.quality != Quality::Full;
            self.comp.slot_base = if skim.is_some() { render::SKIM_SLOTS } else { 0 };
            // scrubbing / a moving skimmer: nearest keyframes, quick. Otherwise the exact frame,
            // and the old picture stays until it's decoded (no jumping through the GOP on the way).
            let fast = app.scrubbing || (skim.is_some() && app.skim_moving);
            self.comp.draft = skim.is_some() || (app.playing && (self.behind >= 12 || tune::tier() == tune::Tier::Small));
            self.dec.hold = !app.playing && !fast;
            self.dec.cache_on = !app.playing;
            // time budgets keep the UI fluid: ~14 ms while playing, more while pre-rolling or paused
            let ms = if app.playing && !self.waiting { 14 } else if app.playing { 40 } else if fast && skim.is_some() { 12 } else { 25 };
            self.dec.deadline = Some(Instant::now() + std::time::Duration::from_millis(ms));
            self.dec.incomplete = false;
            let t0 = Instant::now();
            self.comp.render(&app.proj, &app.lib, &mut self.dec, skim.unwrap_or(app.playhead), target, false, fast);
            self.dec.hold = false;
            self.perf.render(t0.elapsed().as_secs_f32() * 1000.0);
            if app.perf_hud {
                // wait for the GPU so the number is real (only while the overlay is on)
                unsafe { self.gfx.ctx.Flush(); }
                app.perf.1 = t0.elapsed().as_secs_f32() * 1000.0;
            }
            if let Some(srv) = &target.srv {
                app.program_tex = Some(self.painter.set_user_texture(PROGRAM_TEX, srv));
            }
            app.frame_dirty = self.dec.incomplete || self.comp.smooth_pending; // keep refining next frame
            // pictures that weren't ready in time since playback started: too many make Auto go easy
            if !app.playing { self.behind = 0; } else if self.dec.incomplete && !self.waiting { self.behind += 1; }
            self.waiting = app.playing && self.dec.incomplete;
        }

        if app.perf_hud {
            let dt = self.last_frame.elapsed().as_secs_f32();
            self.fps_avg = if self.fps_avg == 0.0 { 1.0 / dt.max(1e-3) } else { self.fps_avg * 0.9 + 0.1 / dt.max(1e-3) };
            app.perf.0 = self.fps_avg;
            app.perf.2 = self.dec.count();
            app.perf.3 = working_set_mb();
        }
        self.last_frame = Instant::now();
        // ---- UI
        hang::at(hang::At::Window);
        let was_scrubbing = app.scrubbing;
        app.scrubbing = false; // the timeline sets it again while a scrub gesture is active
        let raw = self.state.take_egui_input(&self.window);
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        if first { perf::mark("first layout"); }
        let prims = self.egui.tessellate(out.shapes, ppp);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() {
            hang::at(hang::At::Present);
            // an export doesn't wait for the screen's next picture: that time belongs to the encoder
            let wait = self.export.is_none();
            #[cfg(feature = "selftest")]
            let wait = wait || std::env::var("GX_VSYNC").is_ok_and(|v| v == "1");
            self.gfx.present_when(wait);
            hang::at(hang::At::End);
        }
        if self.gfx.lost() || simulated_reset() { self.driver_reset(); return; }
        let app = &mut self.app;
        // on battery Windows ends a request without the screen after a few minutes, and the export would stop
        let screen = app.playing || self.export.is_some() && !self.power.now.on_ac;
        power::keep_awake(&mut self.awake, if screen { power::Awake::Screen } else if self.export.is_some() { power::Awake::System } else { power::Awake::No });
        app.upd.frame(&self.egui); // the first call marks this version as started fine
        if was_scrubbing && !app.scrubbing { app.frame_dirty = true; } // sharpen to the exact frame
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let busy = self.app.playing || self.export.is_some();
        if first { perf::mark("first picture"); self.sound = Some(prepare::Sound::begin()); }
        self.perf.frame(frame_t0.elapsed().as_secs_f32() * 1000.0);
        let perf_wake = self.perf.tick(&self.app.proj, self.app.playing, self.app.playhead).then(|| Instant::now() + Duration::from_secs(1));
        let app = &mut self.app;
        // background imports/optimizing only need ~10 polls a second, not 60 frames
        let lib = if app.lib.busy() { Some(Instant::now() + Duration::from_millis(100)) } else { None };
        // changed while drawing, but handled at the top of the next frame: don't sleep on it
        let pending = app.viewer_px != self.last_viewer || app.dec_reset || app.export_request.is_some() || app.cancel_export || app.leaving_new
            || self.applied_backdrop != Some(app.backdrop) || self.applied_palette != app.palette;
        self.next_repaint = if delay.is_zero() || app.frame_dirty || busy || pending { Some(Instant::now()) }
            else if delay < Duration::from_secs(3600) { lib.into_iter().chain(Some(Instant::now() + delay)).chain(perf_wake).min() } else { lib.into_iter().chain(perf_wake).min() };

        // idle decoders are freed below, so keep waking until they're gone, then sleep
        if self.dec.count() > 0 {
            let t = Instant::now() + Duration::from_millis(2100);
            self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t)));
        }

        self.view.tick(&self.app, false);

        // ---- a copy of unsaved changes, a minute after the first one
        if self.app.autosave.is_due() {
            // clips are half moved during a drag
            if self.egui.input(|i| i.pointer.any_down()) { self.app.autosave.later(); } else { self.app.autosave(false); }
        }
        if let Some(t) = self.app.autosave.due() { self.next_repaint = Some(self.next_repaint.map_or(t, |n| n.min(t))); }

        // ---- free idle decoders (RAM + hardware surfaces)
        if self.last_gc.elapsed() > Duration::from_secs(2) {
            self.dec.gc(if self.app.playing { 4.0 } else { 8.0 });
            self.last_gc = Instant::now();
        }
    }
}

/// Test build: GX_RESET=<seconds> behaves as if the driver was reset then (not in the restarted app).
fn simulated_reset() -> bool {
    #[cfg(feature = "selftest")]
    return !std::env::args().any(|a| a.starts_with("--recover")) && std::env::var("GX_RESET").ok().and_then(|v| v.parse().ok())
        .is_some_and(|s| START.get().is_some_and(|t| t.elapsed() > Duration::from_secs(s)));
    #[cfg(not(feature = "selftest"))]
    false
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
        match Runtime::new(el, self.pre.take().unwrap_or_else(prepare::begin)) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    /// A second GalaxyVideo.exe forwarded its arguments (instance.rs).
    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        let Some(rt) = &mut self.rt else { return };
        let mut media = Vec::new();
        for args in instance::take() {
            if args.first().is_some_and(|a| a == "--live-action") {
                // `--live-action <id> cancel` from the Now Bar: only for the export on show
                let (id, action) = (args.get(1).map(String::as_str).unwrap_or(""), args.get(2).map(String::as_str).unwrap_or(""));
                if action == "cancel" && rt.app.export_progress.is_some() && rt.live.id.as_deref().is_none_or(|l| l == id) { rt.app.cancel_export = true; }
                continue;
            }
            media.extend(args.into_iter().filter(|a| !a.starts_with("--")).map(std::path::PathBuf::from).filter(|p| p.is_file()));
        }
        if !media.is_empty() {
            rt.app.import_paths(media);
            if rt.window.is_minimized() == Some(true) { rt.window.set_minimized(false); }
            rt.window.focus_window();
        }
        rt.window.request_redraw();
    }

    fn window_event(&mut self, _el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // Not through egui-winit: it answers `repaint: true` to RedrawRequested itself, so every frame
        // asked for another one and the app never went idle. frame() schedules the next one it needs.
        if matches!(event, WindowEvent::RedrawRequested) { hang::frame_begins(); rt.frame(); hang::frame_ends(); return; }
        // outside text boxes, Ctrl+C / X / V and Shift+Delete are ordinary keys that shortcuts can use
        rt.state.set_clipboard_shortcuts(rt.egui.egui_wants_keyboard_input());
        let resp = rt.state.on_window_event(&rt.window, &event);
        if matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::Touch(_) | WindowEvent::DroppedFile(_) | WindowEvent::Ime(_)) { rt.app.autosave.touched(); }
        match event {
            WindowEvent::CloseRequested if let Some(a) = galaxy_signout::asked() => rt.session_ends(a),
            // asks first if there are unsaved changes; about_to_wait closes when `quit` is set
            WindowEvent::CloseRequested => {
                rt.app.leave(app::Leave::Close);
                if rt.app.leaving.is_some() {
                    if rt.window.is_minimized() == Some(true) { rt.window.set_minimized(false); }
                    rt.window.focus_window();
                    rt.window.request_redraw();
                }
            }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            WindowEvent::DroppedFile(p) => { rt.app.import_paths(vec![p]); rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if rt.app.quit {
            rt.drop_export();
            rt.save_placement();
            rt.view.tick(&rt.app, true);
            // winit looks at exit() only after its next wait: without Poll the window stays open until
            // the mouse moves or something else wakes the app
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
    START.get_or_init(Instant::now);
    #[cfg(feature = "selftest")]
    {
        let a: Vec<String> = std::env::args().collect();
        if let Some(i) = a.iter().position(|x| x == "--selftest") {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
                use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFStartup};
                let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
            }
            if let Some(w) = a.get(i + 3).filter(|x| ["bench", "exports", "drops", "av1", "numbers", "speed", "speed2", "draw"].contains(&x.as_str())) { return bench::run(a[i + 1].clone().into(), a[i + 2].clone().into(), w); }
            return selftest::run(a[i + 1].clone().into(), a[i + 2].clone().into());
        }
    }
    // one window: media / --import / --live-action go to the open one (not a real start)
    let args: Vec<String> = std::env::args().skip(1).collect();
    if instance::forwardable(&args) {
        if instance::forward(&args) { return; }
        if args.first().is_some_and(|a| a == "--live-action") { return; } // nothing running to act on
    }
    galaxy_gfx::shader_cache::init(media::cache_dir().with_file_name("shaders"));
    let pre = prepare::begin();
    galaxy_update::app_start(APP_ID, env!("CARGO_PKG_VERSION"));
    perf::mark("updater");
    instance::clear_stale();
    live::Live::clear_stale();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let el = {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let inbox = instance::msg_id();
        let mut b = EventLoop::builder();
        b.with_msg_hook(move |msg| {
            // the posted "look in the inbox" message: wake the app through its user event
            let m = unsafe { &*(msg as *const windows::Win32::UI::WindowsAndMessaging::MSG) };
            if m.message == inbox { if let Some(p) = PROXY.get() { let _ = p.send_event(()); } return true; }
            false
        });
        b.build().expect("event loop")
    };
    let _ = PROXY.set(el.create_proxy());
    perf::mark("event loop");
    let mut h = Handler { pre: Some(pre), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &mut h.rt { rt.live.finish(); }
    if let Some(rt) = h.rt.as_mut().filter(|rt| rt.restart) {
        // the project's own file when nothing was changed in it
        let note = rt.app.autosave.hand_over();
        let arg = note.as_ref().map_or("--recover=".into(), |n| format!("--recover={}", n.display()));
        let mut c = std::process::Command::new(std::env::current_exe().unwrap_or_default());
        c.arg(arg);
        if let Some(p) = rt.app.project_path.as_ref().filter(|_| note.is_none()) { c.arg(p); }
        if let Err(e) = c.spawn() { media::log(&format!("couldn't start again: {e}")); }
        return;
    }
    // install a downloaded update now that we're closing (restarts if the user asked for it)
    if let Some(rt) = &h.rt {
        let args: Vec<String> = rt.app.project_path.iter().map(|p| p.display().to_string()).collect();
        rt.app.upd.on_exit(&args);
    }
    if let Some(e) = h.error {
        let msg = windows::core::HSTRING::from(format!("Cosmos Studio couldn't start:\n\n{e}"));
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Studio"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR);
        }
    }
}
