//! `--perf` / GALAXY_PERF=1 / Settings → "Performance log": one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Share\perf.jsonl (suite-wide format, see SUITE.md).
//! Key operation for Cosmos Share: transfer throughput (MB/s).

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

use crate::hub::{self, Status};

pub static ON: AtomicBool = AtomicBool::new(false);
/// Process start → first frame presented, in ms (0 until then).
pub static FIRST_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static FRAMES: Mutex<Vec<f32>> = Mutex::new(Vec::new());

/// Record one UI frame's CPU time (only while perf logging is on).
pub fn frame(ms: f32) {
    if ON.load(Ordering::Relaxed) { FRAMES.lock().unwrap().push(ms); }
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

pub fn start(t0: Instant) {
    if ON.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("perf".into()).spawn(move || {
        crate::power::background_thread();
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
            let (mbps, active, connected) = {
                let s = hub::lock();
                let act: Vec<_> = s.transfers.iter().filter(|t| t.status == Status::Transferring).collect();
                (act.iter().map(|t| t.rate).sum::<f64>() / 1048576.0, act.len(), s.phone.connected)
            };
            let line = serde_json::json!({
                "app": "Share", "t_s": t0.elapsed().as_secs(),
                "start_ms": FIRST_FRAME_MS.load(Ordering::Relaxed),
                "frames": fr.len(), "frame_avg_ms": avg, "frame_p95_ms": p95,
                "ws_mb": (working_set_mb() * 10.0).round() / 10.0, "cpu_pct": (pct * 100.0).round() / 100.0,
                "transfer_mb_s": (mbps * 100.0).round() / 100.0, "active_transfers": active, "phone_connected": connected,
            });
            let _ = writeln!(f, "{line}");
        }
    });
}
