//! Performance log (`--perf` or GALAXY_PERF=1): one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Motion\perf.jsonl with start-up time, UI frame times, RAM, CPU
//! and the key operation of this app — composition render time and RAM-preview playback rate.

use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
/// Steps of the start and when they were done, in ms after `start` (empty without `--perf`).
static STEPS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

/// First thing in `main`.
pub fn start() { let _ = START.set(Instant::now()); }

fn since_start() -> f64 { START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0 }

/// A step of the start is done (any thread).
pub fn mark(step: &'static str) {
    if !enabled() { return; }
    let ms = since_start();
    if let Ok(mut s) = STEPS.lock() { s.push((step, ms)); }
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(asked)
}

fn asked() -> bool {
    std::env::args_os().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")
}

pub struct Perf {
    file: std::fs::File,
    start_ms: Option<f64>,
    frames: Vec<f32>,
    renders: Vec<f32>,
    preview_frames: u32,
    last: Instant,
    last_cpu: u64,
}

fn cpu_100ns() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

fn pct(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() { return 0.0; }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f32 * q).round() as usize]
}

impl Perf {
    pub fn new() -> Option<Self> {
        let path = crate::app::data_dir().join("perf.jsonl");
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path).ok()?;
        Some(Perf { file, start_ms: None, frames: Vec::new(), renders: Vec::new(), preview_frames: 0, last: Instant::now(), last_cpu: cpu_100ns() })
    }

    /// Call after every presented UI frame.
    pub fn frame(&mut self, frame_ms: f32, render_ms: Option<f32>, preview_frame: bool, working_set_mb: f32) {
        if self.start_ms.is_none() { 
            self.start_ms = Some(since_start());
            let steps: serde_json::Map<_, _> = STEPS.lock().map(|s| s.iter().map(|(n, ms)| (n.to_string(), (ms.round() as u64).into())).collect()).unwrap_or_default();
            let _ = writeln!(self.file, "{}", serde_json::json!({ "start_steps_ms": steps, "first_picture_ms": since_start().round() }));
        }
        self.frames.push(frame_ms);
        if let Some(r) = render_ms { self.renders.push(r); }
        if preview_frame { self.preview_frames += 1; }
        let dt = self.last.elapsed().as_secs_f64();
        if dt < 1.0 { return; }
        let cpu = cpu_100ns();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f64;
        let cpu_pct = (cpu - self.last_cpu) as f64 / 1e7 / dt / cores * 100.0;
        let avg = if self.frames.is_empty() { 0.0 } else { self.frames.iter().sum::<f32>() / self.frames.len() as f32 };
        let ravg = if self.renders.is_empty() { 0.0 } else { self.renders.iter().sum::<f32>() / self.renders.len() as f32 };
        let line = format!(
            "{{\"t\":{:.1},\"start_ms\":{:.0},\"frames\":{},\"frame_avg_ms\":{:.2},\"frame_p95_ms\":{:.2},\"working_set_mb\":{:.0},\"cpu_pct\":{:.1},\"comp_render_avg_ms\":{:.2},\"comp_render_p95_ms\":{:.2},\"preview_fps\":{:.1}}}",
            since_start() / 1000.0, self.start_ms.unwrap_or(0.0), self.frames.len(), avg, pct(&mut self.frames, 0.95),
            working_set_mb, cpu_pct, ravg, pct(&mut self.renders, 0.95), self.preview_frames as f64 / dt);
        let _ = writeln!(self.file, "{line}");
        self.frames.clear();
        self.renders.clear();
        self.preview_frames = 0;
        self.last = Instant::now();
        self.last_cpu = cpu;
    }
}
