//! Cosmos Display for Android (Galaxy Tab S6 Lite): the tablet side of the second screen.
//! Part of Cosmos Suite. GPL-3.0.
//!
//! One activity, no services. The render thread sleeps in `poll_events` until something
//! happens (a decoded frame, network data, a touch); nothing polls. While the app is paused
//! (screen off, another app) it is disconnected, the decoder is stopped and the GL surface is
//! gone, so it costs nothing in the background. The screen is kept on only while connected.

mod decoder;
mod gfx;
mod input;
mod jvm;
mod net;
mod stats;
mod store;
mod ui;

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use android_activity::input::{InputEvent, KeyAction, Keycode};
use android_activity::{AndroidApp, AndroidAppWaker, InputStatus, MainEvent, PollEvent, WindowManagerFlags};
use galaxy_display_proto::{wfd, Link, Mode, Msg, Transport};

use decoder::Job;
use input::{Input, VideoRect};
use net::{Event, Found};
use store::Store;

static WAKER: OnceLock<AndroidAppWaker> = OnceLock::new();

/// Wake the render thread (from any thread).
pub fn wake() { if let Some(w) = WAKER.get() { w.wake(); } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen { Home, Pair, Manual, Debug }

#[derive(Clone, Debug)]
pub struct StreamInfo { pub sid: u32, pub w: u32, pub h: u32, pub mode: Mode, pub transport: Transport, pub title: String, pub latency_test: bool }

pub struct App {
    pub android: AndroidApp,
    pub store: Arc<Mutex<Store>>,
    dec: Sender<Job>,
    pub gfx: Option<gfx::Gfx>,
    pub screen: Screen,
    pub found: Vec<Found>,
    pub searching: bool,
    pub connecting: Option<String>,
    /// Connected laptop (name, link).
    pub laptop: Option<(String, Link)>,
    /// Listening as a wireless display for Windows, the PC that asks, and the one that is connected.
    pub wireless: bool,
    pub wireless_ask: Option<String>,
    pub wireless_pc: Option<String>,
    pub stream: Option<StreamInfo>,
    pub stream_stopped: bool,
    pub cursor: (i32, i32, bool),
    pub cursor_shape: Option<(u32, u32, i32, i32, Vec<u8>)>,
    pub cursor_tex: Option<(egui::TextureHandle, i32, i32)>,
    pub info: Option<(f32, u32, f32, String)>,
    pub input: Input,
    pub bar_until: Option<Instant>,
    /// The current gesture belongs to the on-screen UI, not the laptop.
    ui_grab: bool,
    /// Key codes sent as pressed: their release must follow whatever the modifiers do meanwhile.
    keys_down: Vec<u32>,
    pub egui_events: Vec<egui::Event>,
    pub pair_target: Option<Found>,
    pub digits: String,
    pub manual: String,
    pub message: Option<String>,
    pub orient: i32,
    pub keyboard: bool,
    /// "More" opened on the start screen.
    pub more: bool,
    pub started: Instant,
    resumed: bool,
    dirty: bool,
    /// egui asked to be repainted at this time (animations), throttled to the display rate.
    anim_at: Option<Instant>,
    last_size: (u32, u32),
    pub ppp: f32,
}

impl App {
    fn me(&self) -> net::Me {
        let (w, h) = self.gfx.as_ref().map(|g| g.size).unwrap_or((2000, 1200));
        let s = self.store.lock().unwrap();
        net::Me { id: s.prefs.device_id.clone(), name: "Galaxy Tab S6 Lite".into(), model: jvm::model(&self.android), w, h,
            dpi: self.android.config().density().unwrap_or(240) }
    }

    pub fn connect(&mut self, addr: std::net::SocketAddr, fp: Option<String>, code: Option<String>, label: String) {
        self.connecting = Some(label);
        self.message = None;
        net::connect(addr, fp, code, self.me(), self.store.clone(), self.dec.clone());
        self.dirty = true;
    }

    pub fn search(&mut self) {
        self.searching = true;
        self.found.clear();
        net::discover();
        self.dirty = true;
    }

    /// The tablet's name in Windows' list of wireless displays.
    pub fn label(&self) -> String { "Galaxy Tab S6 Lite".into() }

    fn wireless_start(&mut self) {
        let (id, pcs) = { let s = self.store.lock().unwrap(); (s.prefs.display_id.clone(), s.prefs.display_pcs.clone()) };
        self.wireless = net::wireless_start(&self.label(), pcs, self.dec.clone());
        if self.wireless { jvm::announce(&self.android, &format!("{}|{}|{id}", self.label(), wfd::MICE_PORT)); }
    }

    fn wireless_stop(&mut self) {
        if self.wireless { jvm::announce(&self.android, ""); }
        net::wireless_stop();
        self.wireless = false;
        self.wireless_ask = None;
    }

    pub fn wireless_answer(&mut self, yes: bool) {
        let (Some(name), Some(w)) = (self.wireless_ask.take(), net::wireless()) else { return };
        if !yes { w.refuse(); return; }
        { let mut s = self.store.lock().unwrap(); s.prefs.display_pcs.push(name); s.save(); }
        w.accept();
    }

    pub fn wireless_forget(&mut self, pc: &str) {
        { let mut s = self.store.lock().unwrap(); s.prefs.display_pcs.retain(|p| p != pc); s.save(); }
        self.wireless_stop();
        self.wireless_start();
    }

    fn on_wireless(&mut self, e: wfd::Event) {
        if !self.wireless { return; } // stopped meanwhile
        match e {
            wfd::Event::Ask { name } => { self.screen = Screen::Home; self.wireless_ask = Some(name); }
            wfd::Event::Started { name } => {
                // the real second screen replaces our own mirroring
                if self.laptop.is_some() || self.connecting.is_some() { net::disconnect(); self.leave_stream(); self.laptop = None; self.connecting = None; }
                self.message = None;
                self.cursor.2 = false; // Windows draws the pointer into the picture
                self.info = None;
                self.wireless_pc = Some(name);
                self.android.set_window_flags(WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
            }
            wfd::Event::Format { sid, w, h } if self.wireless_pc.is_some() => {
                let first = self.stream.is_none();
                self.stream = Some(StreamInfo { sid, w, h, mode: Mode::Extend, transport: Transport::Udp, title: String::new(), latency_test: false });
                self.stream_stopped = false;
                if first { self.bar_until = Some(Instant::now() + Duration::from_secs(3)); }
            }
            wfd::Event::Ended(why) => {
                self.wireless_ask = None;
                if self.wireless_pc.is_some() { self.disconnect(); }
                if why.is_some() { self.message = why; }
            }
            _ => {}
        }
    }

    pub fn disconnect(&mut self) {
        net::disconnect();
        if self.wireless_pc.take().is_some() { if let Some(w) = net::wireless() { w.end(); } }
        let _ = self.dec.send(Job::Stop);
        self.leave_stream();
        self.laptop = None;
        self.android.set_window_flags(WindowManagerFlags::empty(), WindowManagerFlags::KEEP_SCREEN_ON);
        self.dirty = true;
    }

    fn leave_stream(&mut self) {
        self.stream = None;
        self.keys_down.clear();
        self.cursor_tex = None;
        if let Some(g) = self.gfx.as_mut() { g.clear_video(); }
        if self.keyboard { self.android.hide_soft_input(false); self.keyboard = false; }
        stats::reset();
    }

    /// Paired laptop found: connect without asking. USB candidates come first.
    fn auto_connect(&mut self) {
        if !self.resumed { return; } // left while searching: nothing may connect in the background
        if self.connecting.is_some() || self.laptop.is_some() || self.wireless_pc.is_some() { return; }
        let trusted: Vec<_> = self.store.lock().unwrap().trust.peers.clone();
        if trusted.is_empty() { return; }
        // adb reverse: identity is checked in the handshake (only a paired laptop is accepted)
        if let Some(f) = self.found.iter().find(|f| f.here.is_none()) { let f = f.clone(); self.connect(f.addr, None, None, f.name()); return; }
        if let Some(f) = self.found.iter().find(|f| f.here.as_ref().is_some_and(|h| trusted.iter().any(|t| t.fp.eq_ignore_ascii_case(&h.fp)))) {
            let f = f.clone();
            self.connect(f.addr, f.here.as_ref().map(|h| h.fp.clone()), None, f.name());
            return;
        }
        // discovery found nothing (e.g. a hotspot that drops broadcasts): try where it was last time
        let last = { let s = self.store.lock().unwrap(); trusted.iter().find_map(|t| s.last_addr(&t.id).map(|a| (a, t.fp.clone(), t.name.clone()))) };
        if let Some((a, fp, name)) = last {
            if let Ok(addr) = a.parse() { self.connect(addr, Some(fp), None, name); }
        }
    }

    fn on_event(&mut self, e: Event) {
        self.dirty = true;
        match e {
            Event::Found(f) => { self.searching = false; self.found = f; self.auto_connect(); }
            Event::Connected { name, link } => {
                self.connecting = None;
                self.laptop = Some((name, link));
                self.screen = Screen::Home;
                self.android.set_window_flags(WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
            }
            Event::Stream { sid, w, h, mode, transport, title, latency_test } => {
                self.stream = Some(StreamInfo { sid, w, h, mode, transport, title, latency_test });
                self.stream_stopped = false;
                self.bar_until = Some(Instant::now() + Duration::from_secs(3)); // show the controls once
            }
            Event::Wireless(e) => self.on_wireless(e),
            Event::StreamStop => self.stream_stopped = true,
            Event::Cursor { x, y, visible } => self.cursor = (x, y, visible),
            Event::CursorShape { w, h, hx, hy, rgba } => { self.cursor_shape = Some((w, h, hx, hy, rgba)); self.cursor_tex = None; }
            Event::Info { fps, kbps, enc_ms, preset } => self.info = Some((fps, kbps, enc_ms, preset)),
            Event::Disconnected(reason) => {
                let pair = reason == "PAIR";
                let target = self.connecting.take();
                let _ = self.dec.send(Job::Stop); // frees the decoder and its buffers
                self.leave_stream();
                self.laptop = None;
                self.android.set_window_flags(WindowManagerFlags::empty(), WindowManagerFlags::KEEP_SCREEN_ON);
                if pair {
                    // a laptop we don't know: ask for the code it shows
                    self.pair_target = self.found.iter().find(|f| Some(f.name()) == target).cloned().or(self.pair_target.clone());
                    self.digits.clear();
                    self.screen = Screen::Pair;
                } else if self.resumed {
                    self.message = Some(reason);
                }
            }
        }
    }

    /// The video's rectangle on screen (letterboxed, aspect kept).
    pub fn video_rect(&self) -> VideoRect {
        let (sw, sh) = self.gfx.as_ref().map(|g| (g.size.0 as f32, g.size.1 as f32)).unwrap_or((1.0, 1.0));
        let Some(s) = &self.stream else { return VideoRect { x: 0.0, y: 0.0, w: sw, h: sh } };
        let k = (sw / s.w as f32).min(sh / s.h as f32);
        let (w, h) = (s.w as f32 * k, s.h as f32 * k);
        VideoRect { x: (sw - w) / 2.0, y: (sh - h) / 2.0, w, h }
    }

    pub fn streaming(&self) -> bool { self.stream.is_some() && self.gfx.as_ref().is_some_and(|g| g.has_video()) }

    fn on_input(&mut self, ev: &InputEvent) -> InputStatus {
        self.dirty = true;
        match ev {
            InputEvent::MotionEvent(m) => {
                let p = m.pointer_at_index(0);
                let (x, y) = (p.x(), p.y());
                use android_activity::input::MotionAction as A;
                let action = m.action();
                if matches!(action, A::Down) { self.ui_grab = !self.streaming() || ui::hit(self, x / self.ppp, y / self.ppp); }
                let hover = matches!(action, A::HoverMove | A::HoverEnter | A::HoverExit);
                if self.ui_grab && !hover {
                    let pos = egui::pos2(x / self.ppp, y / self.ppp);
                    self.egui_events.push(egui::Event::PointerMoved(pos));
                    match action {
                        A::Down => self.egui_events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }),
                        A::Up | A::Cancel => {
                            self.egui_events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
                            self.egui_events.push(egui::Event::PointerGone);
                            self.ui_grab = false;
                        }
                        _ => {}
                    }
                } else if self.streaming() && !self.stream_stopped {
                    for msg in self.input.motion(m, self.video_rect()) { net::send(&msg); }
                }
                InputStatus::Handled
            }
            InputEvent::KeyEvent(k) => {
                let code: u32 = k.key_code().into();
                if k.key_code() == Keycode::Back {
                    if !self.streaming() { return InputStatus::Unhandled; } // leave the app
                    if k.action() == KeyAction::Up { self.bar_until = Some(Instant::now() + Duration::from_secs(4)); }
                    return InputStatus::Handled;
                }
                if !self.streaming() { return InputStatus::Unhandled; }
                let meta = k.meta_state();
                let down = k.action() == KeyAction::Down;
                let ch = self.android.device_key_character_map(k.device_id()).ok().and_then(|m| match m.get(k.key_code(), meta) {
                    Ok(android_activity::input::KeyMapChar::Unicode(c)) if !c.is_control() => Some(c),
                    _ => None,
                });
                let held = self.keys_down.contains(&code);
                match ch {
                    // printable: send the character (keyboard layout is the tablet's)
                    Some(c) if !held && !meta.ctrl_on() && !meta.alt_on() && !meta.meta_on() => { if down { net::send(&Msg::Text { s: c.to_string() }); } }
                    _ => {
                        if down && !held { self.keys_down.push(code); } else if !down { self.keys_down.retain(|k| *k != code); }
                        net::send(&Msg::Key { code, down, shift: meta.shift_on(), ctrl: meta.ctrl_on(), alt: meta.alt_on(), meta: meta.meta_on() });
                    }
                }
                InputStatus::Handled
            }
            _ => InputStatus::Unhandled,
        }
    }

    /// The window size changed: tell the laptop when the orientation flipped.
    fn on_resize(&mut self) {
        let Some(w) = self.android.native_window() else { return };
        let (nw, nh) = (w.width().max(1) as u32, w.height().max(1) as u32);
        if let Some(g) = self.gfx.as_mut() { g.resize(nw, nh); }
        let flipped = (self.last_size.0 > self.last_size.1) != (nw > nh);
        if flipped && self.laptop.is_some() && self.last_size != (0, 0) { net::send(&Msg::Rotate { portrait: nh > nw, w: nw, h: nh }); }
        self.last_size = (nw, nh);
        self.dirty = true;
    }

    /// Called when both the window exists and the activity is resumed.
    fn ready(&mut self) {
        if !self.wireless { self.wireless_start(); }
        if let Some(uri) = jvm::take_intent_uri(&self.android) {
            if let Some(p) = galaxy_display_proto::parse_pair_url(&uri) {
                if let Ok(addr) = p.host.parse() {
                    self.connect(addr, Some(p.fp), Some(p.code), "the laptop from the QR code".into());
                    return;
                }
            }
        }
        if self.laptop.is_none() && self.connecting.is_none() { self.search(); }
    }

    fn render(&mut self) {
        let reader = decoder::with(|s| s.reader.clone());
        let Some(g) = self.gfx.as_mut() else { return };
        // a new decoded frame?
        if let Some(id) = g.take_frame(reader) {
            let (meta, decoded) = decoder::with(|s| (s.meta.get(&id).copied(), s.decoded));
            if let (Some(m), Some(l)) = (meta, net::live()) {
                // latency: laptop capture time -> now (on screen after this swap), clock-corrected
                let lat = (l.laptop_now() - m.ts) as f32 / 1000.0;
                let lat = (lat > 0.0 && lat < 5000.0).then_some(lat);
                net::send(&Msg::Ack { sid: m.sid, id, dec_ms: m.dec_ms, lat_ms: lat.unwrap_or(0.0) });
                stats::shown(m.dec_ms, lat, decoded);
            }
        }
        let rect = self.video_rect();
        let ppp = self.ppp;
        let ctx = self.gfx.as_ref().unwrap().egui.clone();
        let (w, h) = self.gfx.as_ref().unwrap().size;
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32 / ppp, h as f32 / ppp))),
            time: Some(self.started.elapsed().as_secs_f64()),
            events: std::mem::take(&mut self.egui_events),
            ..Default::default()
        };
        ctx.set_pixels_per_point(ppp);
        let out = ctx.run_ui(raw, |ui| ui::draw(ui, self));
        let prims = ctx.tessellate(out.shapes, ppp);
        let mut tex = out.textures_delta;
        let dim = if self.stream_stopped { 0.4 } else { 1.0 };
        if let Some(g) = self.gfx.as_mut() {
            g.draw((rect.x, rect.y, rect.w, rect.h), dim, ppp, &prims, &mut tex);
        }
        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay).unwrap_or(Duration::MAX);
        self.dirty = false;
        self.anim_at = (delay < Duration::from_secs(2)).then(|| Instant::now() + delay.max(Duration::from_millis(16)));
    }
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("GalaxyDisplay"));
    let _ = WAKER.set(app.create_waker());
    let data = app.internal_data_path().unwrap_or_else(|| std::path::PathBuf::from("/data/local/tmp"));
    let store = Arc::new(Mutex::new(Store::open(data, "Galaxy Tab S6 Lite")));
    let dec = decoder::start();
    let ppp = app.config().density().map(|d| d as f32 / 160.0).unwrap_or(1.5);
    let mut a = App {
        android: app.clone(), store, dec, gfx: None, screen: Screen::Home, found: vec![], searching: false, connecting: None, laptop: None,
        wireless: false, wireless_ask: None, wireless_pc: None, stream: None, stream_stopped: false, cursor: (0, 0, false), cursor_shape: None, cursor_tex: None, info: None, input: Input::default(),
        bar_until: None, ui_grab: false, keys_down: vec![], egui_events: vec![], pair_target: None, digits: String::new(), manual: String::new(), message: None,
        orient: 0, keyboard: false, more: false, started: Instant::now(), resumed: false, dirty: true, anim_at: None, last_size: (0, 0), ppp,
    };
    let mut quit = false;
    while !quit {
        let now = Instant::now();
        let timeout = if a.dirty { Some(Duration::ZERO) } else {
            [a.bar_until, a.anim_at].into_iter().flatten().min().map(|t| t.saturating_duration_since(now))
        };
        app.poll_events(timeout, |ev| {
            stats::WAKEUPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match ev {
                PollEvent::Main(MainEvent::InitWindow { .. }) => {
                    if let Some(w) = app.native_window() {
                        match gfx::Gfx::new(&w) {
                            Ok(g) => { a.gfx = Some(g); a.on_resize(); if a.resumed { a.ready(); } }
                            Err(e) => log::error!("GL: {e}"),
                        }
                    }
                    a.dirty = true;
                }
                PollEvent::Main(MainEvent::TerminateWindow { .. }) => { a.gfx = None; a.cursor_tex = None; }
                PollEvent::Main(MainEvent::WindowResized { .. } | MainEvent::ContentRectChanged { .. } | MainEvent::ConfigChanged { .. } | MainEvent::RedrawNeeded { .. }) => a.on_resize(),
                PollEvent::Main(MainEvent::Resume { .. }) => { a.resumed = true; if a.gfx.is_some() { a.ready(); } }
                PollEvent::Main(MainEvent::Pause) => {
                    // screen off / app left: disconnect cleanly, nothing runs in the background
                    a.resumed = false;
                    a.disconnect();
                    a.wireless_stop();
                    a.connecting = None;
                }
                PollEvent::Main(MainEvent::Destroy) => quit = true,
                _ => {}
            }
        });
        if let Ok(mut it) = app.input_events_iter() {
            while it.next(|ev| a.on_input(ev)) {}
        }
        for t in jvm::take_text() { if a.streaming() { net::send(&Msg::Text { s: t }); } }
        while let Some(e) = net::next_event() { a.on_event(e); }
        if a.bar_until.is_some_and(|t| Instant::now() >= t) { a.bar_until = None; a.dirty = true; }
        if a.anim_at.is_some_and(|t| Instant::now() >= t) { a.anim_at = None; a.dirty = true; }
        // render on: a new decoded frame (reader listener woke us), UI change, or input
        let frame_ready = decoder::with(|s| s.reader.is_some());
        if a.gfx.is_some() && (a.dirty || frame_ready) { a.render(); }
    }
    a.disconnect();
    a.wireless_stop();
    let _ = a.dec.send(Job::Stop);
}
