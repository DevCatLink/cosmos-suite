//! Performance mode (`--perf` or GALAXY_PERF=1, see SUITE.md "Performance testing"):
//! one JSON line per second to %LOCALAPPDATA%\GalaxyStudio\Files\perf.jsonl with cold-start time,
//! frame time avg/p95, working set, process CPU %, the last folder listing (ms, items) and the
//! 10,000-item benchmark folder listing time. The writer thread sleeps between lines; when perf
//! mode is off nothing here runs.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default)]
struct Snapshot { start_ms: f32, frame_avg: f32, frame_p95: f32, frames: usize, list_ms: Option<u32>, list_items: usize, folder: String }

static SNAP: Mutex<Option<Snapshot>> = Mutex::new(None);
/// (ms, items) of the 10k benchmark.
static BENCH: Mutex<Option<(u32, usize)>> = Mutex::new(None);

pub fn enable() { ENABLED.store(true, Ordering::Relaxed); }
pub fn enabled() -> bool { ENABLED.load(Ordering::Relaxed) }

/// Milliseconds since the process was created (includes the loader, not just main()).
pub fn since_process_start_ms() -> Option<f32> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    unsafe {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).ok()?;
        let created = (c.dwHighDateTime as u64) << 32 | c.dwLowDateTime as u64;
        let now = crate::shell::ops::now_ft();
        Some(now.saturating_sub(created) as f32 / 10_000.0)
    }
}

/// Called after every frame (cheap: only in perf mode).
pub fn publish(app: &crate::app::App) {
    if !enabled() { return; }
    let mut f = app.perf.frames.clone();
    f.sort_by(|a, b| a.total_cmp(b));
    let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
    let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
    let p = app.pane();
    *SNAP.lock().unwrap() = Some(Snapshot {
        start_ms: app.perf.start_ms, frame_avg: avg, frame_p95: p95, frames: f.len(),
        list_ms: p.list_ms, list_items: p.entries.len(), folder: p.loc.title(),
    });
}

pub fn last_bench() -> Option<(u32, usize)> { *BENCH.lock().unwrap() }

/// Create (once) a folder with 10,000 empty files and time listing it like the UI does.
pub fn run_bench() {
    let _ = std::thread::Builder::new().name("bench".into()).spawn(|| {
        let dir = crate::settings::app_dir().join("perf-10k");
        if std::fs::read_dir(&dir).map(|r| r.count()).unwrap_or(0) < 10_000 {
            let _ = std::fs::create_dir_all(&dir);
            for i in 0..10_000 { let _ = std::fs::File::create(dir.join(format!("file {i:05}.txt"))); }
        }
        let cancel = AtomicBool::new(false);
        let t0 = Instant::now();
        let mut n = 0usize;
        let mut all = Vec::new();
        let _ = crate::fs::enumerate(&dir, 0, 1024, &cancel, |b| { n += b.len(); all.extend(b); true });
        // include the sort the UI does
        all.sort_by(|a, b| crate::fs::natural(&a.key, &b.key));
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        *BENCH.lock().unwrap() = Some((ms.round() as u32, n));
        crate::wake();
    });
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

/// Process CPU time (kernel + user) in 100 ns units.
fn cpu_time() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    unsafe {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() { return 0; }
        let f = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        f(k) + f(u)
    }
}

pub fn memory_mb() -> f32 { working_set_mb() }

/// Start the once-a-second writer (perf mode only) and the 10k benchmark.
pub fn start_writer() {
    if !enabled() { return; }
    run_bench();
    let _ = std::thread::Builder::new().name("perf".into()).stack_size(128 * 1024).spawn(|| {
        crate::power::background_thread();
        let path = crate::settings::app_dir().join("perf.jsonl");
        let _ = std::fs::create_dir_all(crate::settings::app_dir());
        let mut last_cpu = cpu_time();
        let mut last_t = Instant::now();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let cpu = cpu_time();
            let dt = last_t.elapsed().as_secs_f32();
            let pct = (cpu - last_cpu) as f32 / 1e7 / dt / cores * 100.0;
            last_cpu = cpu;
            last_t = Instant::now();
            let s = SNAP.lock().unwrap().clone().unwrap_or_default();
            let bench = last_bench();
            let line = serde_json::json!({
                "t": crate::fs::now_unix(),
                "app": "Files",
                "start_ms": s.start_ms.round(),
                "frame_avg_ms": (s.frame_avg * 100.0).round() / 100.0,
                "frame_p95_ms": (s.frame_p95 * 100.0).round() / 100.0,
                "frames_sampled": s.frames,
                "ws_mb": (working_set_mb() * 10.0).round() / 10.0,
                "cpu_pct": (pct * 100.0).round() / 100.0,
                "folder": s.folder,
                "folder_list_ms": s.list_ms,
                "folder_items": s.list_items,
                "bench_10k_list_ms": bench.map(|b| b.0),
                "bench_10k_items": bench.map(|b| b.1),
            });
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = writeln!(f, "{line}");
            }
        }
    });
}
