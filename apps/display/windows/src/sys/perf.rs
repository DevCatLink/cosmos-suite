//! `--perf` / GALAXY_PERF=1 / the "Performance log" switch: one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Display\perf.jsonl (suite-wide format, see SUITE.md).
//! Key operation for Cosmos Display: capture -> encode ms, bitrate, fps, latency to the tablet's
//! screen, plus the tablet's own decode ms and dropped frames.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use galaxy_display_proto::{Link, Mode, Transport};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub static ON: AtomicBool = AtomicBool::new(false);
/// Process start -> first frame presented, in ms (0 until then).
pub static FIRST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static FRAMES: Mutex<Vec<f32>> = Mutex::new(Vec::new());
static STREAM: Mutex<Option<(Instant, StreamSample)>> = Mutex::new(None);

#[derive(Clone, Debug)]
pub struct StreamSample {
    pub fps: f32,
    pub kbps: f32,
    pub enc_ms: f32,
    pub enc_p95: f32,
    pub lat_ms: f32,
    pub lat_p95: f32,
    pub rtt_ms: f32,
    pub dirty_mpx: f32,
    /// Changed frames held back by flow control (tablet still busy with earlier ones).
    pub held_back: u32,
    pub tablet_dec_ms: f32,
    pub tablet_dropped: u32,
    pub tablet_fps: f32,
    pub lost: u32,
    pub repaired: u32,
    pub mode: Mode,
    pub transport: Transport,
    pub link: Link,
    pub encoder: String,
}

/// Record one UI frame's CPU time (only while perf logging is on).
pub fn frame(ms: f32) {
    if ON.load(Ordering::Relaxed) { FRAMES.lock().unwrap().push(ms); }
}

/// The streaming thread's per-second numbers.
pub fn stream_sample(s: StreamSample) {
    if ON.load(Ordering::Relaxed) { *STREAM.lock().unwrap() = Some((Instant::now(), s)); }
}

pub fn working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32).is_ok() {
            return pmc.WorkingSetSize as f64 / 1048576.0;
        }
    }
    0.0
}

fn cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    f(k) + f(u)
}

fn r2(x: f32) -> f64 { (x as f64 * 100.0).round() / 100.0 }

pub fn start(t0: Instant) {
    if ON.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("perf".into()).spawn(move || {
        crate::sys::power::background_thread();
        let path = crate::settings::data_dir().join("perf.jsonl");
        let mut f = match std::fs::OpenOptions::new().create(true).append(true).open(&path) { Ok(f) => f, Err(_) => return };
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f64;
        let (mut last_cpu, mut last_t) = (cpu_100ns(), Instant::now());
        while ON.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(1));
            let (cpu, now) = (cpu_100ns(), Instant::now());
            let pct = (cpu - last_cpu) as f64 / 1e7 / now.duration_since(last_t).as_secs_f64() / cores * 100.0;
            (last_cpu, last_t) = (cpu, now);
            let mut fr = std::mem::take(&mut *FRAMES.lock().unwrap());
            fr.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let avg = if fr.is_empty() { 0.0 } else { fr.iter().sum::<f32>() / fr.len() as f32 };
            let p95 = fr.get((fr.len() as f32 * 0.95) as usize).or(fr.last()).copied().unwrap_or(0.0);
            let mut line = serde_json::json!({
                "app": "Display", "t_s": t0.elapsed().as_secs(),
                "start_ms": FIRST_FRAME_MS.load(Ordering::Relaxed),
                "frames": fr.len(), "frame_avg_ms": r2(avg), "frame_p95_ms": r2(p95),
                "ws_mb": (working_set_mb() * 10.0).round() / 10.0, "cpu_pct": (pct * 100.0).round() / 100.0,
                "streaming": false,
            });
            let s = STREAM.lock().unwrap().clone().filter(|(t, _)| t.elapsed() < Duration::from_secs(2));
            if let Some((_, s)) = s {
                let o = line.as_object_mut().unwrap();
                for (k, v) in [
                    ("streaming", serde_json::json!(true)),
                    ("mode", serde_json::json!(s.mode)), ("transport", serde_json::json!(s.transport)), ("link", serde_json::json!(s.link)),
                    ("encoder", serde_json::json!(s.encoder)),
                    ("fps", serde_json::json!(r2(s.fps))), ("kbps", serde_json::json!(s.kbps.round())),
                    ("capture_encode_ms", serde_json::json!(r2(s.enc_ms))), ("capture_encode_p95_ms", serde_json::json!(r2(s.enc_p95))),
                    ("glass_lat_ms", serde_json::json!(r2(s.lat_ms))), ("glass_lat_p95_ms", serde_json::json!(r2(s.lat_p95))),
                    ("rtt_ms", serde_json::json!(r2(s.rtt_ms))), ("dirty_mpx", serde_json::json!(r2(s.dirty_mpx))),
                    ("held_back", serde_json::json!(s.held_back)),
                    ("tablet_decode_ms", serde_json::json!(r2(s.tablet_dec_ms))), ("tablet_dropped", serde_json::json!(s.tablet_dropped)),
                    ("tablet_fps", serde_json::json!(r2(s.tablet_fps))), ("udp_lost", serde_json::json!(s.lost)), ("udp_repaired", serde_json::json!(s.repaired)),
                ] { o.insert(k.into(), v); }
            }
            let _ = writeln!(f, "{line}");
        }
    });
}
