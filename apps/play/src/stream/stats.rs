//! Live stream statistics: counted on the decoder / render threads, summarised once per second
//! for the overlay and perf.jsonl.

use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use super::ffi::*;

#[derive(Default)]
pub struct Counters {
    pub received: AtomicU32,
    pub decoded: AtomicU32,
    pub rendered: AtomicU32,
    /// Frames the network lost (gaps in frame numbers).
    pub net_dropped: AtomicU32,
    /// Decoded frames replaced by a newer one before they could be shown.
    pub pacing_dropped: AtomicU32,
    pub decode_errors: AtomicU32,
    pub bytes: AtomicU64,
    pub last_frame: AtomicI32,
    /// Host encode + processing latency, sum (0.1 ms units) and count.
    pub host_lat: AtomicU64,
    pub host_lat_n: AtomicU32,
    pub decode_us: Mutex<Vec<u32>>,
    pub render_us: Mutex<Vec<u32>>,
    /// Receive (first packet) → on screen.
    pub e2e_us: Mutex<Vec<u32>>,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub fps_in: f32,
    pub fps_out: f32,
    pub mbps: f32,
    pub decode_p50: f32,
    pub decode_p95: f32,
    pub render_ms: f32,
    pub e2e_ms: f32,
    pub rtt_ms: u32,
    pub rtt_var_ms: u32,
    pub host_ms: f32,
    pub net_loss_pct: f32,
    pub net_dropped: u32,
    pub pacing_dropped: u32,
    pub dropped_total: u64,
    pub fec_recovered: u32,
    pub queue: i32,
    pub audio_ms: i32,
    pub audio_dropped_ms: u64,
    pub audio_underruns: u64,
}

pub struct Stats { pub c: Counters, tick: Mutex<(Instant, u32, u64)> }

fn pct(v: &mut [u32], p: f32) -> f32 {
    if v.is_empty() { return 0.0; }
    v.sort_unstable();
    v[((v.len() as f32 * p) as usize).min(v.len() - 1)] as f32 / 1000.0
}

impl Stats {
    pub fn new() -> Stats { Stats { c: Counters { last_frame: AtomicI32::new(-1), ..Default::default() }, tick: Mutex::new((Instant::now(), 0, 0)) } }

    pub fn frame_number(&self, n: i32) {
        let last = self.c.last_frame.swap(n, Ordering::AcqRel);
        if last >= 0 && n > last + 1 { self.c.net_dropped.fetch_add((n - last - 1) as u32, Ordering::Relaxed); }
    }

    pub fn push(v: &Mutex<Vec<u32>>, us: u32) {
        let mut g = v.lock().unwrap();
        if g.len() < 4096 { g.push(us); }
    }

    /// Summarise and reset the per-second counters.
    pub fn tick(&self) -> Snapshot {
        let mut ts = self.tick.lock().unwrap();
        let dt = ts.0.elapsed().as_secs_f32().max(0.05);
        ts.0 = Instant::now();
        let take = |a: &AtomicU32| a.swap(0, Ordering::AcqRel);
        let received = take(&self.c.received);
        let rendered = take(&self.c.rendered);
        let net = take(&self.c.net_dropped);
        let pacing = take(&self.c.pacing_dropped);
        let _ = take(&self.c.decoded);
        ts.2 += (net + pacing) as u64;
        let bytes = self.c.bytes.swap(0, Ordering::AcqRel);
        let mut dec = std::mem::take(&mut *self.c.decode_us.lock().unwrap());
        let mut ren = std::mem::take(&mut *self.c.render_us.lock().unwrap());
        let mut e2e = std::mem::take(&mut *self.c.e2e_us.lock().unwrap());
        let hl = self.c.host_lat.swap(0, Ordering::AcqRel);
        let hn = self.c.host_lat_n.swap(0, Ordering::AcqRel);
        let (mut rtt, mut var) = (0u32, 0u32);
        let mut rtp = RTP_VIDEO_STATS::default();
        unsafe {
            LiGetEstimatedRttInfo(&mut rtt, &mut var);
            LiGetRTPVideoStats(&mut rtp);
        }
        let fec = rtp.packetCountFecRecovered.wrapping_sub(ts.1);
        ts.1 = rtp.packetCountFecRecovered;
        Snapshot {
            fps_in: received as f32 / dt,
            fps_out: rendered as f32 / dt,
            mbps: bytes as f32 * 8.0 / 1e6 / dt,
            decode_p50: pct(&mut dec, 0.5),
            decode_p95: pct(&mut dec, 0.95),
            render_ms: pct(&mut ren, 0.5),
            e2e_ms: pct(&mut e2e, 0.5),
            rtt_ms: rtt,
            rtt_var_ms: var,
            host_ms: if hn > 0 { hl as f32 / hn as f32 / 10.0 } else { 0.0 },
            net_loss_pct: if received + net > 0 { net as f32 * 100.0 / (received + net) as f32 } else { 0.0 },
            net_dropped: net,
            pacing_dropped: pacing,
            dropped_total: ts.2,
            fec_recovered: fec,
            queue: unsafe { LiGetPendingVideoFrames() },
            audio_ms: unsafe { LiGetPendingAudioDuration() },
            ..Default::default()
        }
    }
}
