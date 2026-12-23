//! `--perf` / GALAXY_PERF=1: one JSON line per second in %LOCALAPPDATA%\GalaxyStudio\Taskbar\perf.jsonl
//! (start-to-first-frame, frame times, working set, process CPU %, window-list rebuild time).
//! Off by default: the 1 s timer only exists in this mode, so normal runs stay fully idle.

use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub struct Perf {
    file: std::fs::File,
    started: Instant,
    first_frame_ms: Option<f64>,
    frames: Vec<f32>,
    rebuilds: Vec<f32>,
    events: u32,
    last: (u64, Instant),
}

fn cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

fn working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32); }
    pmc.WorkingSetSize as f64 / 1048576.0
}

impl Perf {
    pub fn enabled() -> bool {
        std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")
    }

    pub fn new(started: Instant) -> Option<Self> {
        let dir = crate::config::suite_dir().join("Taskbar");
        let _ = std::fs::create_dir_all(&dir);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("perf.jsonl")).ok()?;
        Some(Perf { file, started, first_frame_ms: None, frames: Vec::new(), rebuilds: Vec::new(), events: 0, last: (cpu_100ns(), Instant::now()) })
    }

    pub fn frame(&mut self, ms: f32) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0); }
        self.frames.push(ms);
    }
    pub fn rebuild(&mut self, ms: f32) { self.rebuilds.push(ms); }
    pub fn event(&mut self) { self.events += 1; }

    /// Called once a second.
    pub fn write(&mut self) {
        let now = (cpu_100ns(), Instant::now());
        let wall = now.1.duration_since(self.last.1).as_secs_f64().max(1e-3);
        let cpu = (now.0 - self.last.0) as f64 / 1e7 / wall / cores() * 100.0;
        self.last = now;
        let mut f = std::mem::take(&mut self.frames);
        f.sort_by(|a, b| a.total_cmp(b));
        let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
        let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let r = std::mem::take(&mut self.rebuilds);
        let ravg = if r.is_empty() { 0.0 } else { r.iter().sum::<f32>() / r.len() as f32 };
        let line = format!(
            "{{\"app\":\"Taskbar\",\"t\":{:.1},\"start_to_first_frame_ms\":{:.1},\"frames\":{},\"frame_avg_ms\":{:.2},\"frame_p95_ms\":{:.2},\"working_set_mb\":{:.1},\"cpu_pct\":{:.3},\"idle\":{},\"window_events\":{},\"list_rebuilds\":{},\"list_rebuild_avg_ms\":{:.3}}}\n",
            self.started.elapsed().as_secs_f64(), self.first_frame_ms.unwrap_or(-1.0), f.len(), avg, p95, working_set_mb(), cpu,
            f.is_empty(), self.events, r.len(), ravg,
        );
        self.events = 0;
        let _ = self.file.write_all(line.as_bytes());
    }
}

/// Logical processors of this PC: 100 % CPU means all of them, as in Task Manager.
fn cores() -> f64 {
    static N: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64))
}
