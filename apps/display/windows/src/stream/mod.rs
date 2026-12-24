//! The streaming thread: capture -> NV12 -> H.264 -> tablet, driven by screen changes.
//!
//! - Idle screen = no frames: the thread sleeps inside Desktop Duplication / WGC.
//! - Frame pacing: at most `fps` frames a second; changes in between are merged (the newest
//!   picture wins), so a burst of updates never queues up.
//! - Flow control: at most [`MAX_IN_FLIGHT`] frames may be unacknowledged by the tablet, which
//!   keeps glass-to-glass latency bounded on a weak link instead of filling buffers.
//! - The cursor travels separately (position + shape) and is drawn by the tablet.
//! - A key frame is sent on start and whenever the tablet asks (lost UDP data).

pub mod capture;
pub mod encode;
pub mod nv12;
mod udp;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use galaxy_display_proto::{now_us, Link, Mode, Msg, Transport};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIAdapter1;
use windows::Win32::Media::MediaFoundation::*;

use crate::display;
use crate::input::{self, Target};
use crate::net::session::Session;
use crate::settings::{ModePref, TransportPref};
use crate::state::{self, Streaming};
use capture::{CapErr, Captured, Dupl, WinCap};

/// Unacknowledged frames allowed on the way to the tablet.
const MAX_IN_FLIGHT: u32 = 3;
/// Idle wake-up (checks stop flag / pending encoder output); no work is done when nothing changed.
const IDLE_MS: u32 = 100;

struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
/// Held for a whole start or stop: they come from several threads (tablet, tray, window,
/// taskbar), and two starts at once would leave one stream running that nobody can stop.
static CONTROL: Mutex<()> = Mutex::new(());
static SID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn is_running() -> bool { RUNNING.lock().unwrap().as_ref().is_some_and(|r| !r.thread.is_finished()) }

/// Start streaming to this tablet (stops a previous stream first).
pub fn start(sess: Arc<Session>) {
    let _one = CONTROL.lock().unwrap();
    stop_running();
    if !sess.alive() { return; } // it left while we waited
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let thread = std::thread::Builder::new().name("stream".into()).spawn(move || run(sess, st)).expect("stream thread");
    *RUNNING.lock().unwrap() = Some(Running { stop, thread });
}

/// Stop streaming and wait for the thread to clean up (switches the virtual monitor off).
pub fn stop() {
    let _one = CONTROL.lock().unwrap();
    stop_running();
}

fn stop_running() {
    let r = RUNNING.lock().unwrap().take();
    if let Some(r) = r {
        r.stop.store(true, Ordering::Relaxed);
        let _ = r.thread.join();
    }
}

/// Restart with fresh settings (preset, mode, orientation).
pub fn restart() {
    if let Some(s) = crate::net::session::current() && is_running() { start(s); }
}

/// The stream: what is captured and how it goes out.
struct Plan {
    mode: Mode,
    /// GDI name of the captured output (Extend / Mirror).
    output: Option<String>,
    hwnd: Option<isize>,
    /// Upper bound for the stream size (tablet-side pixels).
    max: (u32, u32),
    fps: u32,
    kbps: u32,
    transport: Transport,
    title: String,
    preset: crate::settings::Preset,
    /// Virtual monitor to switch off at the end.
    detach: Option<String>,
}

fn plan(sess: &Session) -> Result<Plan, String> {
    let (s, win) = { let g = state::lock(); (g.settings.clone(), g.window_target.clone()) };
    let preset = s.preset();
    let t = &sess.tablet;
    let (pw, ph) = preset.size();
    let (sw, sh) = sess.screen();
    let max = if sh > sw { (ph, pw) } else { (pw, ph) };
    let transport = match s.transport {
        TransportPref::Tcp => Transport::Tcp,
        TransportPref::Udp if t.udp => Transport::Udp,
        TransportPref::Udp => Transport::Tcp,
        // USB (adb reverse is TCP-only, and the cable doesn't lose packets): TCP; wireless: UDP
        TransportPref::Auto => if t.udp && t.link != Link::Usb { Transport::Udp } else { Transport::Tcp },
    };
    let base = Plan { mode: Mode::Mirror, output: None, hwnd: None, max, fps: preset.fps(), kbps: preset.kbps(), transport, title: String::new(), preset, detach: None };
    if s.mode == ModePref::Window
        && let Some((h, title)) = win.filter(|(h, _)| display::window_rect(*h).is_some()) {
            return Ok(Plan { mode: Mode::Window, hwnd: Some(h), title, ..base });
        }
    if s.mode == ModePref::Extend {
        if let Some(mut vm) = display::find_virtual() {
            match crate::driver::ensure_modes() {
                // the driver re-creates its monitor after a reload, maybe under another name
                Ok(true) => if let Some(m) = wait_for_virtual() { vm = m; },
                Ok(false) => {}
                Err(e) => state::log(&format!("modes: {e}")),
            }
            if let Err(e) = display::attach(&vm.name, max.0, max.1, 60, s.arrange) {
                // e.g. a driver installed by hand whose settings file we may not change
                state::banner(format!("{e}, so the tablet mirrors the main screen for now."), true);
                return mirror(base);
            }
            // Windows applies the mode asynchronously; give it a moment before duplicating
            for _ in 0..20 {
                if display::find_virtual().is_some_and(|m| m.attached) { break; }
                std::thread::sleep(Duration::from_millis(50));
            }
            return Ok(Plan { mode: Mode::Extend, output: Some(vm.name.clone()), title: "Second screen".into(), detach: Some(vm.name), ..base });
        }
        state::banner(format!("{} The tablet mirrors the main screen for now.", crate::driver::MISSING), false);
    }
    mirror(base)
}

fn mirror(base: Plan) -> Result<Plan, String> {
    let p = display::primary().ok_or("No display found")?;
    Ok(Plan { output: Some(p.name), title: "Main screen".into(), ..base })
}

/// After `RELOAD_DRIVER`: wait (up to 5 s) until the virtual monitor is back.
fn wait_for_virtual() -> Option<display::Mon> {
    std::thread::sleep(Duration::from_millis(500)); // let the old one go first
    for _ in 0..45 {
        if let Some(m) = display::find_virtual() { return Some(m); }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// Largest even size with the source's aspect ratio that fits `max` (never upscaled).
fn fit(src: (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let s = (max.0 as f64 / src.0 as f64).min(max.1 as f64 / src.1 as f64).min(1.0);
    (((src.0 as f64 * s) as u32 & !1).max(64), ((src.1 as f64 * s) as u32 & !1).max(64))
}

fn device_on(adapter: Option<&IDXGIAdapter1>) -> Result<(ID3D11Device, ID3D11DeviceContext, IMFDXGIDeviceManager), String> {
    let e = |r: windows::core::Error| format!("Direct3D: {}", r.message());
    unsafe {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let (mut dev, mut ctx) = (None, None);
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
        match adapter {
            Some(a) => D3D11CreateDevice(a, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)),
            None => D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)),
        }.map_err(e)?;
        let dev: ID3D11Device = dev.unwrap();
        // the encoder uses the device from its own threads
        if let Ok(mt) = dev.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); }
        let mut token = 0u32;
        let mut mgr = None;
        MFCreateDXGIDeviceManager(&mut token, &mut mgr).map_err(e)?;
        let mgr = mgr.unwrap();
        mgr.ResetDevice(&dev, token).map_err(e)?;
        Ok((dev, ctx.unwrap(), mgr))
    }
}

enum Source { Dupl(Dupl), Win(WinCap) }

impl Source {
    fn next(&mut self, ctx: &ID3D11DeviceContext, timeout: u32) -> Result<Captured, CapErr> {
        match self { Source::Dupl(d) => d.next(ctx, timeout), Source::Win(w) => w.next(ctx, timeout) }
    }
    fn latest(&self) -> &capture::Latest { match self { Source::Dupl(d) => &d.latest, Source::Win(w) => &w.latest } }
}

/// Notices frames the tablet never confirmed.
struct AckWatch { acked: u32, since: Instant }

impl AckWatch {
    /// True when `limit` or more frames have been waiting for over a second without any answer.
    fn overdue(&mut self, acked: u32, in_flight: u32, limit: u32, now: Instant) -> bool {
        if in_flight == 0 || acked != self.acked { *self = AckWatch { acked, since: now }; }
        in_flight >= limit && now.duration_since(self.since) > Duration::from_secs(1)
    }
}

/// Per-second numbers.
#[derive(Default)]
struct Window1s {
    frames: u32,
    bytes: u64,
    enc: Vec<f32>,
    dirty_px: u64,
    held_back: u32,
}

fn run(sess: Arc<Session>, stop: Arc<AtomicBool>) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
    }
    match plan(&sess) {
        Ok(p) => run_plan(&sess, &stop, &p),
        Err(e) => state::banner(format!("Couldn't start streaming: {e}"), true),
    }
    unsafe {
        let _ = MFShutdown();
        windows::Win32::System::Com::CoUninitialize();
    }
}

fn run_plan(sess: &Arc<Session>, stop: &AtomicBool, plan: &Plan) {
    let mut first = true;
    // failures in a row and the last one's text: a locked PC fails for hours, so log it once and slow down
    let (mut fails, mut last_err) = (0u32, String::new());
    while !stop.load(Ordering::Relaxed) && sess.alive() {
        let t = Instant::now();
        match stream(sess, stop, plan, first) {
            Ok(()) => break,
            Err(CapErr::Retry(e)) => {
                // mode change, secure desktop (UAC / lock screen), device lost: rebuild after a pause
                if t.elapsed() > Duration::from_secs(5) { fails = 0; last_err.clear(); }
                fails += 1;
                if e != last_err { state::log(&format!("stream: {e}; restarting the capture")); last_err = e; }
                let until = Instant::now() + Duration::from_millis(if fails > 20 { 1500 } else { 500 });
                while Instant::now() < until && !stop.load(Ordering::Relaxed) { std::thread::sleep(Duration::from_millis(50)); }
            }
            Err(CapErr::Gone(e)) => { state::banner(format!("Streaming stopped: {e}"), false); break; }
        }
        first = false;
    }
    input::release();
    if let Some(name) = &plan.detach && let Err(e) = display::detach(name) { state::log(&e); }
    let _ = sess.send(&Msg::StreamStop { reason: String::new() });
    state::with(|s| { s.streaming = None; s.stats = Default::default(); });
    crate::sys::live::update();
}

fn stream(sess: &Arc<Session>, stop: &AtomicBool, plan: &Plan, first: bool) -> Result<(), CapErr> {
    let retry = CapErr::Retry;
    // ---- source + device
    let (dev, ctx, mgr, mut src, desk_rect) = if let Some(h) = plan.hwnd {
        let (dev, ctx, mgr) = device_on(None).map_err(retry)?;
        let w = WinCap::new(&dev, h).map_err(CapErr::Gone)?;
        (dev, ctx, mgr, Source::Win(w), display::window_rect(h).unwrap_or_default())
    } else {
        let name = plan.output.clone().unwrap_or_default();
        let (adapter, output) = capture::find_output(&name).ok_or_else(|| CapErr::Retry(format!("display {name} not found")))?;
        let (dev, ctx, mgr) = device_on(Some(&adapter)).map_err(retry)?;
        let d = Dupl::new(&dev, &output).map_err(retry)?;
        let rect = display::monitors().into_iter().find(|m| m.name == name).map(|m| m.rect).unwrap_or_default();
        (dev, ctx, mgr, Source::Dupl(d), rect)
    };
    let (sw, sh) = (src.latest().w, src.latest().h);
    let (w, h) = fit((sw, sh), plan.max);
    let mut enc = encode::Encoder::new(&dev, &mgr, w, h, plan.fps, plan.kbps).map_err(CapErr::Gone)?;
    let mut conv = nv12::Nv12::new(&dev, w, h).map_err(CapErr::Gone)?;
    if first { state::log(&format!("stream: {:?} {sw}x{sh} -> {w}x{h} @{} {} kbit/s via {:?}, encoder {}", plan.mode, plan.fps, plan.kbps, plan.transport, enc.name)); }

    // ---- transport
    let mut udp = match plan.transport {
        Transport::Udp => match sess.udp_key().map(udp::UdpOut::bind) {
            Some(Ok(u)) => Some(u),
            _ => None,
        },
        Transport::Tcp => None,
    };
    let transport = if udp.is_some() { Transport::Udp } else { Transport::Tcp };
    let sid = SID.fetch_add(1, Ordering::Relaxed) + 1;
    sess.begin_stream(sid);
    let latency_test = state::lock().latency_test;
    sess.send(&Msg::Stream { sid, w, h, fps: plan.fps, kbps: plan.kbps, mode: plan.mode, transport,
        udp_port: udp.as_ref().map(|u| u.port).unwrap_or(0), title: plan.title.clone(), latency_test })
        .map_err(|e| CapErr::Gone(e.to_string()))?;
    input::set_target(Target { rect: desk_rect, hwnd: plan.hwnd });
    state::with(|s| s.streaming = Some(Streaming { mode: plan.mode, w, h, fps: plan.fps, kbps: plan.kbps, transport, title: plan.title.clone(), encoder: enc.name.clone(), preset: plan.preset }));
    crate::sys::live::update();

    // ---- loop
    let interval = Duration::from_micros(1_000_000 / plan.fps.max(1) as u64);
    // the first captured picture is encoded as a key frame
    let (mut dirty, mut force_key, mut next_id) = (false, true, 0u32);
    let mut last_sent = Instant::now().checked_sub(interval).unwrap_or_else(Instant::now);
    let mut last_capture_us = now_us();
    let mut cursor = (0i32, 0i32, false);
    let mut dd_pointer = matches!(src, Source::Win(_)); // WGC draws the cursor itself
    let started = Instant::now();
    let mut win = Window1s::default();
    let mut win_t = Instant::now();
    let mut acks = AckWatch { acked: 0, since: Instant::now() };
    // over UDP even one unconfirmed frame may be lost, and on a still picture nothing would replace it
    let overdue_at = if udp.is_some() { 1 } else { MAX_IN_FLIGHT };
    while !stop.load(Ordering::Relaxed) && sess.alive() {
        if sess.take_key_request() { force_key = true; dirty = true; }
        let in_flight = next_id.saturating_sub(sess.acked(sid));
        // a tablet that stopped acknowledging (lost data, decoder hiccup) gets a fresh key frame after a second
        if acks.overdue(sess.acked(sid), in_flight, overdue_at, Instant::now()) {
            sess.reset_acks(sid, next_id);
            force_key = true;
            dirty = true;
        }
        let can_send = in_flight < MAX_IN_FLIGHT;
        let wait = if dirty && can_send {
            interval.saturating_sub(last_sent.elapsed()).as_millis() as u32
        } else if dirty {
            8 // a change is waiting for the tablet's answer: send it soon after that comes
        } else if !dd_pointer && started.elapsed() > Duration::from_secs(2) {
            16 // cursor fallback polling (only when duplication never reports the pointer)
        } else { IDLE_MS };
        let cap = src.next(&ctx, wait)?;
        // window resized: the stream size changes, start over with a new sid
        if cap.resized.is_some() { return Err(CapErr::Retry("window resized".into())); }
        if cap.frame { dirty = true; last_capture_us = now_us(); win.dirty_px += cap.dirty_px; }
        // ---- cursor (scaled to stream pixels)
        let scale = |x: i32, y: i32| ((x as i64 * w as i64 / sw.max(1) as i64) as i32, (y as i64 * h as i64 / sh.max(1) as i64) as i32);
        let mut new_cursor = None;
        if let Some((x, y, vis)) = cap.pointer { dd_pointer = true; let (x, y) = scale(x, y); new_cursor = Some((x, y, vis)); }
        else if !dd_pointer && started.elapsed() > Duration::from_secs(2)
            && let Some((x, y)) = cursor_pos() {
                let (rx, ry, rw, rh) = desk_rect;
                let inside = x >= rx && y >= ry && x < rx + rw && y < ry + rh;
                let (x, y) = scale(x - rx, y - ry);
                new_cursor = Some((x, y, inside));
            }
        if let Some(c) = new_cursor.filter(|c| *c != cursor) { cursor = c; let _ = sess.send(&Msg::Cursor { x: c.0, y: c.1, visible: c.2 }); }
        if let Some(s) = cap.shape {
            let _ = sess.send_with(&Msg::CursorShape { w: s.w, h: s.h, hx: s.hx, hy: s.hy, len: s.rgba.len() as u64 }, &s.rgba);
        }
        // ---- held-back output of a pipelining encoder
        if enc.outstanding > 0 {
            for p in enc.poll().map_err(CapErr::Retry)? { send_packet(sess, &mut udp, sid, &mut win, p, &mut next_id)?; }
        }
        // ---- encode
        if !dirty { continue; }
        if !can_send { win.held_back += cap.frame as u32; continue; }
        if last_sent.elapsed() < interval { continue; }
        let surf = conv.convert(&ctx, &src.latest().srv);
        let packets = enc.encode(&ctx, &surf, last_capture_us * 10, force_key).map_err(CapErr::Retry)?;
        dirty = false;
        force_key = false;
        last_sent = Instant::now();
        for p in packets {
            win.enc.push((now_us() - p.time / 10) as f32 / 1000.0); // capture -> encoded
            send_packet(sess, &mut udp, sid, &mut win, p, &mut next_id)?;
        }
        // ---- once a second: numbers for the UI, the tablet and perf.jsonl
        if win_t.elapsed() >= Duration::from_secs(1) {
            publish(sess, &mut win, win_t.elapsed(), &enc, plan, udp.as_ref());
            win_t = Instant::now();
        }
    }
    Ok(())
}

fn send_packet(sess: &Session, udp: &mut Option<udp::UdpOut>, sid: u32, win: &mut Window1s, p: encode::Packet, next_id: &mut u32) -> Result<(), CapErr> {
    *next_id += 1;
    let id = *next_id;
    let ts = p.time / 10;
    win.frames += 1;
    win.bytes += p.data.len() as u64;
    match udp {
        Some(u) => { if !u.send(sid, id, ts, p.key, &p.data) { sess.request_key(); } }
        None => sess.send_with(&Msg::Video { sid, id, ts, key: p.key, len: p.data.len() as u64 }, &p.data).map_err(|e| CapErr::Gone(e.to_string()))?,
    }
    Ok(())
}

fn publish(sess: &Session, win: &mut Window1s, dt: Duration, enc: &encode::Encoder, plan: &Plan, udp: Option<&udp::UdpOut>) {
    let secs = dt.as_secs_f32().max(0.001);
    let (lat, lat_p95, dec, rtt, tablet) = sess.take_stats();
    let mut e = std::mem::take(&mut win.enc);
    e.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let avg = |v: &[f32]| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
    let p95 = |v: &[f32]| v.get((v.len() as f32 * 0.95) as usize).or(v.last()).copied().unwrap_or(0.0);
    let fps = win.frames as f32 / secs;
    let kbps = win.bytes as f32 * 8.0 / 1000.0 / secs;
    let _ = sess.send(&Msg::Info { fps, kbps: kbps as u32, enc_ms: avg(&e), preset: state::lock().settings.preset().label().into() });
    crate::sys::perf::stream_sample(crate::sys::perf::StreamSample {
        fps, kbps, enc_ms: avg(&e), enc_p95: p95(&e), lat_ms: lat, lat_p95, rtt_ms: rtt, dirty_mpx: win.dirty_px as f32 / 1e6,
        held_back: win.held_back, tablet_dec_ms: tablet.0, tablet_dropped: tablet.1, tablet_fps: tablet.2,
        lost: tablet.3, repaired: tablet.4, mode: plan.mode, transport: if udp.is_some() { Transport::Udp } else { Transport::Tcp },
        link: sess.tablet.link, encoder: enc.name.clone(),
    });
    state::with(|s| s.stats = state::Stats {
        fps, kbps, enc_ms: avg(&e), lat_ms: lat, rtt_ms: rtt, tablet_dec_ms: dec, tablet_dropped: tablet.1, repaired: tablet.4, lost: tablet.3,
    });
    crate::sys::live::update();
    *win = Window1s::default();
}

fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = windows::Win32::Foundation::POINT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p).ok()?; }
    Some((p.x, p.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfirmed_frames() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut w = AckWatch { acked: 0, since: t };
        // a long quiet time doesn't count: the wait begins with the first unconfirmed frame
        assert!(!w.overdue(5, 0, 1, at(60_000)));
        assert!(!w.overdue(5, 3, 3, at(60_050)));
        assert!(!w.overdue(6, 2, 1, at(60_900)));
        assert!(!w.overdue(6, 2, 1, at(61_800)));
        assert!(!w.overdue(6, 2, 3, at(62_000)));
        assert!(w.overdue(6, 2, 1, at(62_000)));
    }

    #[test]
    fn stream_size() {
        assert_eq!(fit((1920, 1080), (2000, 1200)), (1920, 1080));
        assert_eq!(fit((3840, 2160), (2000, 1200)), (2000, 1124));
    }
}
