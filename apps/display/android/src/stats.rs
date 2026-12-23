//! Numbers for the status line, the laptop's perf log (`stats` once a second, sent when a frame
//! is shown: no timer) and the debug "Battery & memory" screen.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use galaxy_display_proto::Msg;

static UDP_REPAIRED: AtomicU32 = AtomicU32::new(0);
static UDP_LOST: AtomicU32 = AtomicU32::new(0);
pub static WAKEUPS: AtomicU32 = AtomicU32::new(0);

pub fn udp(repaired: u32, lost: u32) {
    UDP_REPAIRED.store(repaired, Ordering::Relaxed);
    UDP_LOST.store(lost, Ordering::Relaxed);
}

#[derive(Default, Clone)]
pub struct Second {
    pub fps: f32,
    pub dec_ms: f32,
    pub lat_ms: f32,
    pub dropped: u32,
}

struct Acc { start: Instant, shown: u32, dec: f32, lat: f32, n_lat: u32, decoded_at_start: u32, last: Second }

static ACC: Mutex<Option<Acc>> = Mutex::new(None);

/// A frame reached the screen. `decoded` = the decoder's running count (for dropped frames).
pub fn shown(dec_ms: f32, lat_ms: Option<f32>, decoded: u32) {
    let mut g = ACC.lock().unwrap();
    let a = g.get_or_insert_with(|| Acc { start: Instant::now(), shown: 0, dec: 0.0, lat: 0.0, n_lat: 0, decoded_at_start: decoded, last: Second::default() });
    a.shown += 1;
    a.dec += dec_ms;
    if let Some(l) = lat_ms { a.lat += l; a.n_lat += 1; }
    let dt = a.start.elapsed().as_secs_f32();
    if dt >= 1.0 {
        let decoded_n = decoded.saturating_sub(a.decoded_at_start);
        let s = Second { fps: a.shown as f32 / dt, dec_ms: a.dec / a.shown.max(1) as f32, lat_ms: if a.n_lat > 0 { a.lat / a.n_lat as f32 } else { 0.0 }, dropped: decoded_n.saturating_sub(a.shown) };
        crate::net::send(&Msg::Stats { fps: s.fps, dec_ms: s.dec_ms, dropped: s.dropped, lat_ms: s.lat_ms,
            repaired: UDP_REPAIRED.load(Ordering::Relaxed), lost: UDP_LOST.load(Ordering::Relaxed) });
        *a = Acc { start: Instant::now(), shown: 0, dec: 0.0, lat: 0.0, n_lat: 0, decoded_at_start: decoded, last: s };
    }
}

pub fn last() -> Second { ACC.lock().unwrap().as_ref().map(|a| a.last.clone()).unwrap_or_default() }
pub fn udp_counts() -> (u32, u32) { (UDP_REPAIRED.load(Ordering::Relaxed), UDP_LOST.load(Ordering::Relaxed)) }
pub fn reset() { *ACC.lock().unwrap() = None; }
