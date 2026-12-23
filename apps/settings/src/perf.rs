//! Performance test mode (`--perf` or GALAXY_PERF=1): one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Settings\perf.jsonl with start-up time to first frame, frame times,
//! working set, our CPU %, and the key operation timings (page open = reading live state,
//! dashboard sample, diet plan build). Off by default: then nothing here runs.

use std::io::Write;
use std::time::Instant;

pub struct Perf {
    file: Option<std::fs::File>,
    start: Instant,
    first_frame_ms: Option<f32>,
    frames: Vec<f32>,
    last: Instant,
    cpu: (u64, Instant),
    ops: Vec<(&'static str, f32)>,
}

fn cpu_time() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::*;
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |x: FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
    f(k) + f(u)
}

pub fn working_set_mb() -> f32 {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut m = PROCESS_MEMORY_COUNTERS::default();
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32); }
    m.WorkingSetSize as f32 / 1048576.0
}

impl Perf {
    pub fn new(start: Instant) -> Self {
        let on = std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1");
        let file = on.then(|| {
            let d = crate::sys::shell::data_dir();
            let _ = std::fs::create_dir_all(&d);
            std::fs::OpenOptions::new().create(true).append(true).open(d.join("perf.jsonl")).ok()
        }).flatten();
        Perf { file, start, first_frame_ms: None, frames: vec![], last: Instant::now(), cpu: (cpu_time(), Instant::now()), ops: vec![] }
    }

    pub fn on(&self) -> bool { self.file.is_some() }

    pub fn frame(&mut self, ms: f32) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(self.start.elapsed().as_secs_f32() * 1000.0); }
        if self.on() { self.frames.push(ms); }
    }

    pub fn op(&mut self, name: &'static str, ms: f32) { if self.on() { self.ops.push((name, ms)); } }

    /// Write a line when a second has passed. Returns true while perf mode wants 1 s wake-ups.
    pub fn tick(&mut self, page: &str) -> bool {
        let Some(f) = &mut self.file else { return false };
        if self.last.elapsed().as_secs_f32() < 1.0 { return true; }
        self.last = Instant::now();
        let mut ft = std::mem::take(&mut self.frames);
        ft.sort_by(|a, b| a.total_cmp(b));
        let avg = if ft.is_empty() { 0.0 } else { ft.iter().sum::<f32>() / ft.len() as f32 };
        let p95 = ft.get(((ft.len() as f32 * 0.95) as usize).min(ft.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let now = cpu_time();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32;
        let cpu = (now - self.cpu.0) as f32 / 1e7 / self.cpu.1.elapsed().as_secs_f32().max(0.001) / cores * 100.0;
        self.cpu = (now, Instant::now());
        let ops: serde_json::Map<String, serde_json::Value> = std::mem::take(&mut self.ops).into_iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
        let line = serde_json::json!({
            "app": "Settings", "t": self.start.elapsed().as_secs_f32(), "start_ms": self.first_frame_ms,
            "frames": ft.len(), "frame_avg_ms": avg, "frame_p95_ms": p95, "ws_mb": working_set_mb(), "cpu_pct": cpu,
            "page": page, "ops": ops,
        });
        let _ = writeln!(f, "{line}");
        true
    }

    /// Extra line from the Process diet measurements (before/after).
    pub fn log_measure(&mut self, which: &str, m: &crate::sys::diet::Measure) {
        if let Some(f) = &mut self.file {
            let _ = writeln!(f, "{}", serde_json::json!({"app": "Settings", "diet_measure": which, "m": m}));
        } else {
            // measurements are always kept in perf.jsonl too, even outside perf mode
            let d = crate::sys::shell::data_dir();
            let _ = std::fs::create_dir_all(&d);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("perf.jsonl")) {
                let _ = writeln!(f, "{}", serde_json::json!({"app": "Settings", "diet_measure": which, "m": m}));
            }
        }
    }
}
