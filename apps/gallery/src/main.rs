//! Cosmos Gallery — fast photo and video gallery for Windows on ARM and x64.
//! Part of Cosmos Suite.
//!
//! Runtime: winit window + egui UI drawn with Direct3D 11 through a DirectComposition swap chain
//! (Mica/Acrylic). Nothing runs while idle: frames are drawn only on input, worker results or
//! while a video plays. Disk and decoding never happen on the UI thread.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod app;
mod cache;
mod collections;
mod copies;
mod exif;
#[cfg(test)]
mod formats;
mod index_client;
mod junk;
mod keymap;
mod log;
mod develop;
mod media;
mod nowbar;
mod perf;
mod scan;
mod scanall;
mod shortcuts;
mod sys;
mod ui;
mod work;

use galaxy_power as power;
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows, WindowExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Fullscreen, Window, WindowId};

use windows::Win32::Foundation::HWND;
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MF_VERSION, MFSTARTUP_FULL, MFCreateDXGIDeviceManager, MFStartup};

use app::{App, Backdrop, ImgTex};
use galaxy_gfx::{Gfx, Options, painter::Painter};
use galaxy_picker::index::Kind;
use work::{ImgDone, ImgJob, Level, Pool, ThumbDone, ThumbJob};

// texture id namespaces (egui user textures)
const TEX_THUMB: u64 = 1 << 40;
const TEX_IMG: u64 = 2 << 40;
const TEX_FULL: u64 = 3 << 40;
const TEX_VIDEO: u64 = 4 << 40;
const TEX_HOVER: u64 = 5 << 40;
const TEX_DEVELOP: u64 = 6 << 40;

struct Runtime {
    /// Saved size/position/maximized (shared helper, apps/common/window_state).
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    /// When the cards were last looked at because the window came to the front.
    cards_at: Instant,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    nowbar: nowbar::NowBar,
    proxy: EventLoopProxy<()>,
    applied_backdrop: Option<(Backdrop, usize)>,
    applied_fullscreen: bool,
    thumbs: Pool<ThumbJob, ThumbDone>,
    img_now: Pool<ImgJob, ImgDone>,
    img_ahead: Pool<ImgJob, ImgDone>,
    hover: Pool<work::HoverJob, work::HoverDone>,
    sent_want: Vec<u32>,
    sent_img: Vec<(u32, Level)>,
    sent_hover: Option<(std::path::PathBuf, u32)>,
    manager: Option<IMFDXGIDeviceManager>,
    next_repaint: Option<Instant>,
    last_frame: Instant,
    fps: f32,
    tex_serial: u64,
    video_serial: u32,
    video_poll_until: Instant,
    perf: Option<perf::Perf>,
    /// Minimized / fully covered: no drawing and no thumbnail or photo decoding until it's back.
    hidden: bool,
    /// Files dropped on the window (one event each), opened together.
    dropped: Vec<std::path::PathBuf>,
}

struct Handler { mark: scanall::WindowMark, rt: Option<Runtime>, error: Option<String>, proxy: Option<EventLoopProxy<()>>, start: Instant }

impl Runtime {
    /// Moved, resized, maximized or minimized: remember the placement (saved 1 s later). Not while
    /// full screen: then the window's rectangle is the whole monitor, not the one to come back to.
    fn note_placement(&self) { if self.window.fullscreen().is_none() { self.ws.changed(); } }

    /// Closing: save the placement now, so the next start opens exactly like this.
    fn save_placement(&self) { if self.window.fullscreen().is_none() { self.ws.save_now(); } }

    fn new(el: &ActiveEventLoop, proxy: EventLoopProxy<()>, start: Instant) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load("Gallery");
        let attrs = Window::default_attributes()
            .with_title("Cosmos Gallery")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 420.0))
            .with_visible(false) // placed where it was left (window_state), then shown
            .with_class_name("GalaxyStudio.Gallery")
            .with_window_icon(icon.clone())
            .with_taskbar_icon(icon)
            .with_no_redirection_bitmap(true); // content comes from DirectComposition (per-pixel alpha)
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, true) { window.set_maximized(true); }
        galaxy_signout::watch(hwnd);
        window.set_visible(true);
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(galaxy_picker::index::app_dir().join("shaders"));
        let mut gfx = Gfx::new(Options { video: true, fast: true, ..Default::default() }, hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        { let p = proxy.clone(); gfx.watch(move || { let _ = p.send_event(()); }); }
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        // wake the event loop when another thread asks egui for a repaint (picker loader)
        let p = proxy.clone();
        egui.set_request_repaint_callback(move |info| { if info.delay.is_zero() { let _ = p.send_event(()); } });
        let settings = app::Settings::load();
        let wake: work::Wake = { let p = proxy.clone(); Arc::new(move || { let _ = p.send_event(()); }) };
        let scanner = { let w = wake.clone(); scan::Scanner::start(app::App::rules_from(&settings), move || w()) };
        let nowbar = nowbar::NowBar::new(hwnd, wake.clone());
        let mut app = App::new(hwnd, scanner, settings, wake.clone());
        // a card or stick was put in or taken out
        sys::on_cards(hwnd, { let tx = app.scanner.tx.clone(); move || { let _ = tx.send(scan::Cmd::Cards); } });
        app.translucent_ok = gfx.translucent_ok;
        ui::apply_theme(&egui);
        if let Some(m) = window.current_monitor() { let s = m.size(); app.screen_px = (s.width, s.height); }
        { let w = wake.clone(); power::start(move || w()); }
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(8192));
        // keep the thumbnail cache within the user's budget (later, in the background)
        let budget = (app.settings.cache_mb as u64) << 20;
        let _ = std::thread::Builder::new().name("cache-trim".into()).spawn(move || {
            power::background_thread();
            sys::refresh_registration();
            std::thread::sleep(Duration::from_secs(20));
            cache::trim(budget);
        });
        let perf = if perf::Perf::enabled() { perf::Perf::new(start) } else { None };
        let rt = Runtime {
            ws,
            thumbs: work::thumb_pool(wake.clone()),
            img_now: work::image_pool("photo", false, wake.clone()),
            img_ahead: work::image_pool("photo-ahead", true, wake.clone()),
            hover: work::hover_pool(wake.clone()),
            window, hwnd, gfx, painter, egui, state, app, nowbar, proxy, applied_backdrop: None, applied_fullscreen: false,
            sent_want: Vec::new(), sent_img: Vec::new(), sent_hover: None, manager: None,
            next_repaint: None, last_frame: Instant::now(), fps: 0.0, tex_serial: 0, video_serial: 0,
            video_poll_until: Instant::now(), perf, hidden: false, dropped: Vec::new(), cards_at: Instant::now(),
        };
        Ok(rt)
    }

    /// Windows 11 system backdrop (Mica/Acrylic) or solid true black, plus the title bar colour.
    fn apply_backdrop(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::BackdropType;
        let b = self.app.backdrop;
        let translucent = self.gfx.translucent_ok && b != Backdrop::Solid;
        unsafe {
            let dark: i32 = 1;
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            // Solid: title bar in the window colour (#000 for Windows 11 × One UI); Mica/Acrylic: system default
            let c = ui::bg(0);
            let colorref: u32 = if translucent { 0xFFFF_FFFF } else { c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16 };
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &colorref as *const _ as _, 4);
        }
        self.window.set_system_backdrop(match b {
            Backdrop::Solid => BackdropType::None,
            Backdrop::Mica => BackdropType::MainWindow,
            Backdrop::Acrylic => BackdropType::TransientWindow,
        });
        let c = ui::bg(1);
        self.painter.clear = if translucent { [0.0; 4] } else { [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0] };
        self.applied_backdrop = Some((b, self.app.palette));
    }

    fn next_tex(&mut self, base: u64) -> u64 { self.tex_serial += 1; base | (self.tex_serial & 0xFF_FFFF_FFFF) }

    /// Collect results from the background threads.
    fn poll_workers(&mut self) {
        let app = &mut self.app;
        // scanner
        let mut n = 0;
        while let Ok(m) = app.scanner.rx.try_recv() {
            match m {
                scan::Msg::Upsert(v) => app.upsert(v),
                scan::Msg::Removed(v) => app.remove(&v),
                scan::Msg::WholeDevice => { app.settings.whole_device = true; app.save_settings(); }
                scan::Msg::Progress(p) => { let done = !p.active; app.progress = p; if done { app.scanned = true; app.view_dirty = true; app.check_source(); } }
            }
            n += 1;
            if n > 64 { let _ = self.proxy.send_event(()); break; }
        }
        // grid thumbnails (a few per frame keep frames short while flinging)
        for k in 0..48 {
            let Ok(d) = self.thumbs.rx.try_recv() else { break };
            // more may be waiting, and their wake-ups are already spent: ask for one more frame
            if k == 47 { let _ = self.proxy.send_event(()); }
            if let Some(p) = &mut self.perf { p.thumb(d.ms); }
            let Some(it) = app.items.get_mut(d.id as usize) else { continue };
            // the file changed since (rotated, edited): this shows the old one, so ask again
            if d.rev != it.rev { self.sent_want.clear(); continue; }
            if let Some(dur) = d.duration {
                if (it.e.duration - dur).abs() > 0.5 && dur > 0.0 {
                    it.e.duration = dur;
                    let _ = app.scanner.tx.send(scan::Cmd::Update(it.e.clone()));
                }
            }
            match d.bmp {
                // a second answer for the same tile (asked again while the first was on its way): keep the first
                Some(_) if app.thumbs.contains_key(&d.id) => {}
                Some(b) => {
                    // every upload gets its own texture id, so freeing an old one can never hit a new one
                    self.tex_serial += 1;
                    let tid = TEX_THUMB | (self.tex_serial & 0xFF_FFFF_FFFF);
                    if let Some(tex) = self.painter.upload_bgra(tid, b.w, b.h, &b.px) {
                        let bytes = (b.w * b.h * 4) as usize;
                        app.thumbs.insert(d.id, app::Thumb { tex, size: [b.w as f32, b.h as f32], bytes, used: app.frame });
                        app.thumb_bytes += bytes;
                    } else if !self.gfx.lost() { app.thumb_failed.insert(d.id); }
                }
                None => { app.thumb_failed.insert(d.id); }
            }
        }
        // photos
        let mut done: Vec<ImgDone> = Vec::new();
        while let Ok(d) = self.img_now.rx.try_recv() { done.push(d); }
        while let Ok(d) = self.img_ahead.rx.try_recv() { done.push(d); }
        for d in done {
            if self.app.items.get(d.id as usize).is_none_or(|it| it.rev != d.rev) { self.sent_img.clear(); continue; }
            let Some(b) = d.bmp else { self.app.img_failed.insert((d.id, d.level)); continue };
            let base = if d.level == Level::Full { TEX_FULL } else { TEX_IMG };
            let tid = self.next_tex(base);
            let Some(tex) = self.painter.upload_bgra(tid, b.w, b.h, &b.px) else {
                if !self.gfx.lost() { self.app.img_failed.insert((d.id, d.level)); }
                continue
            };
            let t = ImgTex { tex, w: b.w, h: b.h };
            let app = &mut self.app;
            // only keep images still relevant to the viewer
            let relevant = app.viewer.as_ref().is_some_and(|v| v.list.iter().position(|x| *x == d.id).is_some_and(|p| p.abs_diff(v.pos) <= 1));
            let current = app.viewer.as_ref().is_some_and(|v| v.current() == d.id);
            if d.level == Level::Full && current {
                if let Some((_, old)) = app.full.replace((d.id, t)) { app.to_free.extend(app::user_tex(old.tex)); }
            } else if d.level == Level::Screen && relevant {
                if let Some(old) = app.images.insert(d.id, t) { app.to_free.extend(app::user_tex(old.tex)); }
            } else {
                self.painter.free_user_texture(tid);
            }
        }
        // seek-bar previews
        while let Ok(d) = self.hover.rx.try_recv() {
            let Some(b) = d.bmp else { continue };
            let tid = self.next_tex(TEX_HOVER);
            let Some(tex) = self.painter.upload_bgra(tid, b.w, b.h, &b.px) else { continue };
            let app = &mut self.app;
            let same = app.viewer.as_ref().is_some_and(|v| app.items[v.current() as usize].e.path == d.path);
            match app.viewer.as_mut() {
                Some(v) if same => { if let Some(old) = v.hover.insert(d.bucket, ImgTex { tex, w: b.w, h: b.h }) { app.to_free.extend(app::user_tex(old.tex)); } }
                _ => self.painter.free_user_texture(tid),
            }
        }
    }

    /// Previews and results from the raw developer.
    fn poll_develop(&mut self) {
        let events = self.app.develop.poll();
        if self.app.develop.saving.is_none() { galaxy_signout::done(); }
        for e in events {
            match e {
                develop::Event::Preview(w, h, px) => {
                    let tid = self.next_tex(TEX_DEVELOP);
                    let Some(tex) = self.painter.upload_bgra(tid, w, h, &px) else { continue };
                    let app = &mut self.app;
                    match &mut app.develop.dialog {
                        Some(d) => if let Some(old) = d.tex.replace(ImgTex { tex, w, h }) { app.to_free.extend(app::user_tex(old.tex)); },
                        None => self.painter.free_user_texture(tid),
                    }
                }
                develop::Event::Finished(f) => self.app.on_developed(f),
                develop::Event::Problem(e) => self.app.toast(e),
                develop::Event::Failed(e) => {
                    self.app.close_develop();
                    self.app.ask = Some(app::Ask::Note { title: "Developing didn't work".into(), text: e });
                }
            }
        }
    }

    /// Send the UI's wishes to the worker pools (only when they changed).
    fn dispatch(&mut self) {
        let app = &mut self.app;
        let want: Vec<u32> = app.want.iter().copied().filter(|id| !self.thumbs.busy(*id as u64)).collect();
        work::THUMBS_WANTED.store(if app.viewer.is_some() { 0 } else { want.len() }, std::sync::atomic::Ordering::Relaxed);
        if want != self.sent_want {
            let jobs = want.iter().map(|&id| {
                let app::Item { e, rev, .. } = &app.items[id as usize];
                ThumbJob { id, rev: *rev, path: e.path.clone(), kind: e.kind, thumb: e.thumb.clone(), cloud: e.cloud, need_duration: e.duration <= 0.0 }
            }).collect();
            self.thumbs.want(jobs);
            self.sent_want = want;
        }
        let want: Vec<(u32, Level)> = app.img_want.iter().copied()
            .filter(|&(id, l)| !self.img_now.busy(work::img_key(id, l)) && !self.img_ahead.busy(work::img_key(id, l))).collect();
        if want != self.sent_img {
            let cur = app.viewer.as_ref().map(|v| v.current());
            let long = ui::viewer::screen_long(app);
            let mk = |&(id, level): &(u32, Level)| {
                let app::Item { e, rev, .. } = &app.items[id as usize];
                ImgJob { id, rev: *rev, path: e.path.clone(), kind: e.kind, level, max_long: if level == Level::Full { ui::viewer::FULL_LONG } else { long } }
            };
            self.img_now.want(want.iter().filter(|k| Some(k.0) == cur).map(mk).collect());
            self.img_ahead.want(want.iter().filter(|k| Some(k.0) != cur).map(mk).collect());
            self.sent_img = want;
        }
        if let Some(v) = &app.viewer {
            if let Some((bucket, t)) = v.hover_want {
                let path = app.items[v.current() as usize].e.path.clone();
                let key = Some((path.clone(), bucket));
                if !v.hover.contains_key(&bucket) && key != self.sent_hover {
                    self.hover.want(vec![work::HoverJob { path, bucket, t }]);
                    self.sent_hover = key;
                }
            }
        }
    }

    fn video(&mut self) {
        let app = &mut self.app;
        let is_video = app.viewer.as_ref().is_some_and(|v| app.items[v.current() as usize].e.kind == Kind::Video);
        if is_video && app.player.is_none() && !app.player_failed {
            // created on first use: Media Engine on our device (hardware decode, A/V sync by Windows)
            if self.manager.is_none() {
                unsafe {
                    let mut token = 0u32;
                    let mut m = None;
                    if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok() {
                        if let Some(m) = m { if m.ResetDevice(&self.gfx.device, token).is_ok() { self.manager = Some(m); } }
                    }
                }
            }
            if let Some(m) = &self.manager {
                let p = self.proxy.clone();
                match media::Player::new(m, move || { let _ = p.send_event(()); }) {
                    Ok(pl) => {
                        app.player = Some(pl);
                        app.on_item_changed();
                        if let (Some((t, playing)), Some(p)) = (app.resume_at.take(), &mut app.player) { p.resume(t, playing); }
                    }
                    Err(e) => { app.player_failed = true; app.toast(format!("Video playback isn't available: {e}")); }
                }
            } else {
                app.player_failed = true;
                app.toast("Video playback isn't available on this PC.");
            }
        }
        let Some(p) = &mut app.player else { return };
        let serial = p.shared.serial.load(std::sync::atomic::Ordering::Relaxed);
        if serial != self.video_serial {
            // an engine event (loaded, seeked, frame stepped…): look for new frames for a moment
            self.video_serial = serial;
            self.video_poll_until = Instant::now() + Duration::from_millis(400);
        }
        if let Some(srv) = p.update(&self.gfx.device) {
            let (w, h) = p.size;
            let tex = self.painter.set_user_texture(TEX_VIDEO, &srv);
            app.video_tex = Some(ImgTex { tex, w, h });
        }
    }

    /// The window was minimized or covered: drop every pending decode (the jobs already running
    /// finish; their results are kept). Nothing new is asked for until the window shows again.
    fn set_hidden(&mut self, hidden: bool) {
        if hidden == self.hidden { return; }
        self.hidden = hidden;
        if hidden {
            self.app.save_view();
            self.thumbs.want(Vec::new());
            self.img_now.want(Vec::new());
            self.img_ahead.want(Vec::new());
            self.hover.want(Vec::new());
            self.sent_want.clear();
            self.sent_img.clear();
            self.sent_hover = None;
            work::THUMBS_WANTED.store(0, std::sync::atomic::Ordering::Relaxed);
            // `frame` keeps a slideshow going without a window to draw
            self.next_repaint = Some(Instant::now());
        }
        self.window.request_redraw();
    }

    /// New device, swap chain and textures after the graphics driver was reset or updated. False = not yet.
    fn renew_gpu(&mut self) -> bool {
        self.app.gpu_reset();
        self.manager = None;
        let r = self.gfx.renew(self.hwnd).map_err(|e| e.to_string()).and_then(|_| Painter::new(&self.gfx.device));
        match r {
            Ok(p) => self.painter = p,
            Err(e) => { self.gfx.release(); log::line(&format!("graphics device lost, not back yet: {e}")); return false; }
        }
        log::line("graphics device lost and made again");
        // the clear colour belongs to the painter; egui sends its font texture only once, so hand it over again
        self.app.translucent_ok = self.gfx.translucent_ok;
        self.applied_backdrop = None;
        let font = egui::epaint::ImageDelta::full(self.egui.fonts(|f| f.image()), egui::TextureOptions::LINEAR);
        self.painter.set_texture(&self.gfx.ctx, egui::TextureId::default(), &font);
        self.sent_want.clear();
        self.sent_img.clear();
        self.sent_hover = None;
        true
    }

    fn frame(&mut self) {
        let t0 = Instant::now();
        if self.hidden {
            // keep collecting results (scanner, finished decodes) without drawing; no timer
            self.poll_workers();
            self.poll_develop();
            // a video or slideshow goes on, and the Now Bar controls it
            for c in self.nowbar.commands() { self.app.now_command(c); }
            self.next_repaint = self.app.slide_tick().map(|left| Instant::now() + left);
            self.nowbar.show(self.app.now_playing());
            return;
        }
        if self.gfx.lost() && !self.renew_gpu() {
            self.next_repaint = Some(Instant::now() + Duration::from_secs(1));
            return;
        }
        if self.applied_backdrop != Some((self.app.backdrop, self.app.palette)) { self.apply_backdrop(); }
        if self.applied_fullscreen != self.app.fullscreen {
            self.applied_fullscreen = self.app.fullscreen;
            self.window.set_fullscreen(if self.app.fullscreen { Some(Fullscreen::Borderless(None)) } else { None });
        }
        self.app.frame += 1;
        self.poll_workers();
        self.poll_develop();
        for c in self.nowbar.commands() { self.app.now_command(c); }
        self.video();

        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| ui::draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let ppp = out.pixels_per_point;
        let prims = self.egui.tessellate(out.shapes, ppp);
        // free textures the UI let go of (after this frame's draw lists were built)
        for id in std::mem::take(&mut self.app.to_free) { self.painter.free_user_texture(id); }
        if self.app.player.as_ref().is_some_and(|p| p.path.is_none()) && self.app.video_tex.is_none() { self.painter.free_user_texture(TEX_VIDEO); }
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, ppp, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        self.app.upd.frame(&self.egui); // first call = this version started fine
        self.dispatch();
        self.app.trim_thumbs();
        self.nowbar.show(self.app.now_playing());

        // ---- perf overlay / log
        let dt = self.last_frame.elapsed().as_secs_f32();
        self.last_frame = Instant::now();
        self.fps = if self.fps == 0.0 { 1.0 / dt.max(1e-3) } else { self.fps * 0.9 + 0.1 / dt.max(1e-3) };
        if self.app.perf_hud { self.app.perf = (self.fps, sys::working_set_mb()); }
        if let Some(p) = &mut self.perf { p.frame(t0.elapsed().as_secs_f32() * 1000.0); p.tick(self.app.progress.files); }

        // ---- schedule the next frame: never spin while idle
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        let playing = self.app.player.as_ref().is_some_and(|p| p.playing()) || Instant::now() < self.video_poll_until;
        let mut next = if delay.is_zero() || playing { Some(Instant::now()) }
            else if delay < Duration::from_secs(3600) { Some(Instant::now() + delay) } else { None };
        // the grid rebuilds itself when it's drawn, not behind an open photo
        if self.app.view_dirty && self.app.viewer.is_none() { next = next.min(Some(Instant::now() + Duration::from_millis(450))).or(Some(Instant::now() + Duration::from_millis(450))); }
        if self.perf.is_some() { next = Some(next.map_or(Instant::now() + Duration::from_secs(1), |n| n.min(Instant::now() + Duration::from_secs(1)))); }
        self.next_repaint = next;
    }
}

impl App {
    pub fn rules_from(s: &app::Settings) -> scan::Rules {
        scan::Rules { whole_device: s.whole_device, include: s.folders.clone(), exclude: s.exclude.clone() }
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        let Some(proxy) = self.proxy.clone() else { return };
        match Runtime::new(el, proxy, self.start) {
            Ok(mut rt) => {
                let args: Vec<std::path::PathBuf> = std::env::args_os().skip(1).filter(|a| !a.to_string_lossy().starts_with("--")).map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into())).collect();
                if !args.is_empty() { rt.app.open_paths(args); }
                self.mark.listen(rt.app.scanner.tx.clone());
                rt.window.request_redraw();
                self.rt = Some(rt);
            }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _: ()) {
        if let Some(rt) = &mut self.rt { if rt.hidden { rt.frame() } else { rt.window.request_redraw() } }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(rt) = &mut self.rt else { return };
        // egui-winit answers RedrawRequested with "repaint", which would ask for the next frame
        // forever: draw here and don't pass it on, so an idle window really stands still.
        if matches!(event, WindowEvent::RedrawRequested) { rt.frame(); return; }
        // egui-winit turns Ctrl+C, Ctrl+X, Ctrl+V and Shift+Delete into its own copy/cut/paste events, and
        // the shortcuts for those keys would never fire. Only text boxes and selected text need that.
        rt.state.set_clipboard_shortcuts(rt.egui.egui_wants_keyboard_input() || ui::text_selected(&rt.egui));
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested if galaxy_signout::asked().is_some() => {
                rt.save_placement();
                rt.app.save_view();
                if rt.app.develop.saving.is_some() { galaxy_signout::hold("RAW photos are still being saved as JPEGs."); }
            }
            WindowEvent::CloseRequested => { rt.save_placement(); rt.app.save_view(); rt.app.close_viewer(); el.exit(); }
            WindowEvent::Moved(_) => rt.note_placement(),
            WindowEvent::Resized(s) => { rt.note_placement(); rt.set_hidden(s.width == 0 || s.height == 0); rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            WindowEvent::Occluded(o) => rt.set_hidden(o),
            WindowEvent::DroppedFile(p) => { rt.dropped.push(p); }
            WindowEvent::Focused(true) => {
                // cards aren't watched (Windows couldn't eject them), so look for new photos on them now and then
                if rt.cards_at.elapsed() > Duration::from_secs(30) { rt.cards_at = Instant::now(); let _ = rt.app.scanner.tx.send(scan::Cmd::Cards); }
                // favourites or albums changed in a second Gallery window
                if rt.app.marks.refresh() { rt.app.view_dirty = true; }
                // another Cosmos Suite app may have changed the shared theme or been installed
                let (b, p) = app::load_look();
                if (b, p) != (rt.app.backdrop, rt.app.palette) {
                    rt.app.backdrop = b;
                    rt.app.palette = p;
                    ui::set_palette(p);
                    ui::apply_visuals(&rt.egui);
                }
                rt.app.sib = sys::Siblings::detect();
                rt.window.request_redraw();
            }
            _ => {}
        }
        if resp.repaint { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        if !rt.dropped.is_empty() { rt.app.open_paths(std::mem::take(&mut rt.dropped)); rt.window.request_redraw(); }
        // Poll: winit leaves its loop at the next event, which may take a while when it waits for one
        if rt.app.quit { rt.save_placement(); rt.app.save_view(); el.set_control_flow(ControlFlow::Poll); el.exit(); return; }
        match rt.next_repaint {
            Some(t) if rt.hidden && t <= Instant::now() => {
                rt.frame();
                el.set_control_flow(rt.next_repaint.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
            }
            Some(t) if t <= Instant::now() => { rt.window.request_redraw(); el.set_control_flow(ControlFlow::Wait); }
            Some(t) => el.set_control_flow(ControlFlow::WaitUntil(t)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    let start = Instant::now();
    // panic = abort: write what happened to gallery.log before the process ends
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        log::line(&format!("CRASH at {loc}: {msg}"));
        scanall::crashed(&format!("Gallery crashed at {loc}: {msg}"));
    }));
    if std::env::args_os().skip(1).any(|a| a == "--scan-all") { std::process::exit(scanall::run()); }
    let mark = scanall::mark_window();
    galaxy_update::app_start("Gallery", env!("CARGO_PKG_VERSION"));
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Gallery"));
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
    // read the Segoe fonts from disk while the window and GPU are being created
    ui::preload_fonts();
    let el = EventLoop::<()>::with_user_event().build().expect("event loop");
    let mut h = Handler { mark, rt: None, error: None, proxy: Some(el.create_proxy()), start };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); } // install a downloaded update (restart if asked)
    if let Some(e) = h.error {
        let msg = windows::core::HSTRING::from(format!("Cosmos Gallery couldn't start:\n\n{e}"));
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::MessageBoxW(None, &msg, windows::core::w!("Cosmos Gallery"), windows::Win32::UI::WindowsAndMessaging::MB_ICONERROR);
        }
    }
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
