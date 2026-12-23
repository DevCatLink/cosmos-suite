//! One connected tablet: its TLS channel, what it told us in `hello`, and the per-stream
//! bookkeeping the streaming thread reads (acks, key-frame requests, latency samples).
//! Incoming messages are handled on the reader thread: input goes straight to the injector.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use galaxy_display_proto::chan::Chan;
use galaxy_display_proto::{now_us, Msg};

use crate::state::{self, Tablet};
use crate::{input, stream};

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

pub fn current() -> Option<Arc<Session>> { CURRENT.lock().unwrap().clone() }

#[derive(Default)]
struct Samples {
    lat: Vec<f32>,
    dec: Vec<f32>,
    rtt_ms: f32,
    /// Last `stats` from the tablet: dec_ms, dropped, fps, lost, repaired.
    tablet: (f32, u32, f32, u32, u32),
}

pub struct Session {
    chan: Arc<Chan>,
    pub tablet: Tablet,
    /// Tablet screen size in its current orientation (changes when it rotates).
    screen: Mutex<(u32, u32)>,
    alive: AtomicBool,
    sid: AtomicU32,
    acked: AtomicU32,
    want_key: AtomicBool,
    samples: Mutex<Samples>,
}

impl Session {
    pub fn alive(&self) -> bool { self.alive.load(Ordering::Relaxed) }

    pub fn screen(&self) -> (u32, u32) { *self.screen.lock().unwrap() }

    pub fn send(&self, m: &Msg) -> std::io::Result<()> { self.send_with(m, &[]) }

    pub fn send_with(&self, m: &Msg, payload: &[u8]) -> std::io::Result<()> {
        let r = self.chan.send(m, payload);
        // half a record may have gone out: the connection can't go on, so let the reader end now
        if r.is_err() { self.close(); }
        r
    }

    pub fn udp_key(&self) -> Option<[u8; 16]> { self.chan.udp_key() }

    /// A new stream (sid) starts: acknowledgements count from zero again.
    pub fn begin_stream(&self, sid: u32) {
        self.sid.store(sid, Ordering::Relaxed);
        self.acked.store(0, Ordering::Relaxed);
    }

    /// Highest frame id the tablet showed for stream `sid`.
    pub fn acked(&self, sid: u32) -> u32 { if self.sid.load(Ordering::Relaxed) == sid { self.acked.load(Ordering::Relaxed) } else { 0 } }

    pub fn reset_acks(&self, sid: u32, id: u32) { if self.sid.load(Ordering::Relaxed) == sid { self.acked.store(id, Ordering::Relaxed); } }

    pub fn request_key(&self) { self.want_key.store(true, Ordering::Relaxed); }
    pub fn take_key_request(&self) -> bool { self.want_key.swap(false, Ordering::Relaxed) }

    /// (lat avg, lat p95, dec avg, rtt, tablet stats) since the last call.
    pub fn take_stats(&self) -> (f32, f32, f32, f32, (f32, u32, f32, u32, u32)) {
        let mut s = self.samples.lock().unwrap();
        let mut lat = std::mem::take(&mut s.lat);
        let dec = std::mem::take(&mut s.dec);
        lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let avg = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
        let p95 = lat.get((lat.len() as f32 * 0.95) as usize).or(lat.last()).copied().unwrap_or(0.0);
        (avg(&lat), p95, avg(&dec), s.rtt_ms, s.tablet)
    }

    /// Never blocks (see Chan::close); the tablet sees the connection end.
    pub fn close(&self) {
        self.alive.store(false, Ordering::Relaxed);
        self.chan.close();
    }
}

/// A paired tablet said hello: make it the current tablet and (optionally) start streaming.
pub fn begin(chan: Arc<Chan>, tablet: Tablet) -> Arc<Session> {
    let s = Arc::new(Session {
        chan, screen: Mutex::new((tablet.w, tablet.h)), tablet: tablet.clone(), alive: AtomicBool::new(true), sid: AtomicU32::new(0), acked: AtomicU32::new(0),
        want_key: AtomicBool::new(false), samples: Mutex::new(Samples::default()),
    });
    let old = CURRENT.lock().unwrap().replace(s.clone());
    if let Some(o) = old { o.close(); stream::stop(); } // close first: its stream may be stuck writing
    let (name, auto) = { let g = state::lock(); (g.settings.device_name.clone(), g.settings.auto_start) };
    let _ = s.send(&Msg::Welcome { name, app_v: env!("CARGO_PKG_VERSION").into() });
    state::with(|st| { st.tablet = Some(tablet.clone()); st.banner = None; });
    crate::sys::live::update();
    state::log(&format!("tablet connected: {} ({}) via {:?} from {:?}", tablet.name, tablet.model, tablet.link, tablet.addr));
    // ping every 2 s: RTT for the readout and a keep-alive (the reader times out after 10 s)
    let p = s.clone();
    let _ = std::thread::Builder::new().name("ping".into()).spawn(move || {
        crate::sys::power::background_thread();
        while p.alive() {
            if p.send(&Msg::Ping { ts: now_us() }).is_err() { break; }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
    let wanted = crate::tile::take_want(&tablet.id);
    if auto || wanted { stream::start(s.clone()); }
    s
}

/// The reader thread ended: tidy up if this is still the current tablet.
pub fn end(s: &Arc<Session>) {
    s.alive.store(false, Ordering::Relaxed);
    s.chan.close(); // unblocks a stream thread stuck writing to a vanished tablet
    let was_current = {
        let mut g = CURRENT.lock().unwrap();
        if g.as_ref().is_some_and(|c| Arc::ptr_eq(c, s)) { *g = None; true } else { false }
    };
    if was_current {
        stream::stop();
        input::release();
        state::with(|st| { st.tablet = None; st.streaming = None; });
        state::log("tablet disconnected");
        crate::sys::live::clear();
    }
}

/// Stop streaming / disconnect the current tablet (UI, tray, hotkey).
pub fn disconnect() { if let Some(s) = current() { stream::stop(); s.close(); } }

/// Start or stop streaming to the connected tablet (hotkey, `--toggle`).
pub fn toggle() {
    match current() {
        Some(_) if stream::is_running() => stream::stop(),
        Some(s) => stream::start(s),
        None => state::banner("Open Cosmos Display on the tablet first: it connects to this PC by itself.", false),
    }
}

/// Handle one message from the tablet (reader thread).
pub fn on_msg(s: &Arc<Session>, m: Msg) {
    let input_on = state::lock().settings.input;
    if !input_on { input::lift(); } // switched off in the middle of a touch or key press
    match m {
        Msg::Pen { x, y, p, tx, ty, rot, contact, range, barrel, eraser } if input_on => input::on_pen(x, y, p, (tx, ty, rot), contact, range, barrel, eraser),
        Msg::Touch { pts } if input_on => input::on_touch(&pts),
        Msg::PadMove { dx, dy } if input_on => input::on_pad_move(dx, dy),
        Msg::PadButton { button, down } if input_on => input::on_pad_button(button, down),
        Msg::Wheel { dx, dy } if input_on => input::on_wheel(dx, dy),
        Msg::Key { code, down, shift, ctrl, alt, meta } if input_on => input::on_key(code, down, shift, ctrl, alt, meta),
        Msg::Text { s: t } if input_on => input::on_text(&t),
        Msg::Ack { sid, id, dec_ms, lat_ms } => {
            if s.sid.load(Ordering::Relaxed) == sid { s.acked.fetch_max(id, Ordering::Relaxed); }
            let mut g = s.samples.lock().unwrap();
            if lat_ms > 0.0 { g.lat.push(lat_ms); }
            if dec_ms > 0.0 { g.dec.push(dec_ms); }
        }
        Msg::KeyReq => s.request_key(),
        Msg::Ping { ts } => { let _ = s.send(&Msg::Pong { ts, peer: now_us() }); }
        Msg::Pong { ts, .. } => s.samples.lock().unwrap().rtt_ms = (now_us() - ts) as f32 / 1000.0,
        Msg::Stats { fps, dec_ms, dropped, lost, repaired, .. } => s.samples.lock().unwrap().tablet = (dec_ms, dropped, fps, lost, repaired),
        Msg::Rotate { portrait, w, h } => {
            state::log(&format!("tablet rotated: portrait={portrait} {w}x{h}"));
            *s.screen.lock().unwrap() = (w, h);
            state::with(|st| if let Some(t) = st.tablet.as_mut() { t.w = w; t.h = h; });
            stream::restart();
        }
        Msg::Bye => s.alive.store(false, Ordering::Relaxed),
        _ => {}
    }
}
