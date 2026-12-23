//! Performance log for testing on the device: with `--perf` (or GALAXY_PERF=1) one JSON line per
//! second goes to %LOCALAPPDATA%\GalaxyStudio\Photo\perf.jsonl: cold start to first frame,
//! UI frame time (avg / p95), working set, process CPU %, and the photo-specific timings
//! (SRW decode, GPU upload + demosaic, preview render, export).

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(false);

struct State {
    start: Instant,
    first_frame_ms: Option<f64>,
    frames: Vec<f32>,
    ops: BTreeMap<&'static str, f32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub fn enabled() -> bool { ENABLED.load(Ordering::Relaxed) }

/// Turn the log on when asked; `start` is the process start.
pub fn init(start: Instant) {
    let on = std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
    if !on { return; }
    ENABLED.store(true, Ordering::Relaxed);
    *STATE.lock().unwrap() = Some(State { start, first_frame_ms: None, frames: Vec::new(), ops: BTreeMap::new() });
    let _ = std::thread::Builder::new().name("perf".into()).stack_size(128 * 1024).spawn(writer);
}

pub fn first_frame() {
    if !enabled() { return; }
    if let Some(s) = STATE.lock().unwrap().as_mut() { if s.first_frame_ms.is_none() { s.first_frame_ms = Some(s.start.elapsed().as_secs_f64() * 1000.0); } }
}

/// CPU time of one UI frame (ms).
pub fn frame(ms: f32) {
    if !enabled() { return; }
    if let Some(s) = STATE.lock().unwrap().as_mut() { s.frames.push(ms); }
}

/// Latest timing of a key operation (ms), e.g. "srw_decode_ms".
pub fn op(name: &'static str, ms: f32) {
    if !enabled() { return; }
    if let Some(s) = STATE.lock().unwrap().as_mut() { s.ops.insert(name, ms); }
}

/// A step of the start is done: ms since the process started, e.g. "start_window_ms".
pub fn mark(name: &'static str) {
    if !enabled() { return; }
    if let Some(s) = STATE.lock().unwrap().as_mut() { let ms = s.start.elapsed().as_secs_f32() * 1000.0; s.ops.entry(name).or_insert(ms); }
}

fn writer() {
    crate::power::background_thread();
    let path = crate::app::data_dir().join("perf.jsonl");
    let _ = std::fs::create_dir_all(crate::app::data_dir());
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f64;
    let mut last_cpu = cpu_time();
    let mut last_t = Instant::now();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let cpu = cpu_time();
        let dt = last_t.elapsed().as_secs_f64();
        let cpu_pct = (cpu - last_cpu) / dt / cores * 100.0;
        last_cpu = cpu;
        last_t = Instant::now();
        let line = {
            let mut g = STATE.lock().unwrap();
            let Some(s) = g.as_mut() else { return };
            let mut f = std::mem::take(&mut s.frames);
            f.sort_by(|a, b| a.total_cmp(b));
            let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
            let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
            let mut o = serde_json::json!({
                "t_s": (s.start.elapsed().as_secs_f64() * 10.0).round() / 10.0,
                "start_to_first_frame_ms": s.first_frame_ms.map(|v| v.round()),
                "frames": f.len(),
                "frame_avg_ms": (avg * 100.0).round() / 100.0,
                "frame_p95_ms": (p95 * 100.0).round() / 100.0,
                "working_set_mb": (working_set_mb() * 10.0).round() / 10.0,
                "cpu_pct": (cpu_pct * 10.0).round() / 10.0,
            });
            for (k, v) in &s.ops { o[*k] = serde_json::json!((*v * 10.0).round() / 10.0); }
            o.to_string()
        };
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) { let _ = writeln!(file, "{line}"); }
    }
}

/// Process CPU time (kernel + user) in seconds.
fn cpu_time() -> f64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() { return 0.0; } }
    let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 * 1e-7;
    ft(k) + ft(u)
}

pub fn working_set_mb() -> f32 {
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
