//! `--perf` / GALAXY_PERF=1: one JSON line per second in %LOCALAPPDATA%\GalaxyStudio\Desktop\perf.jsonl
//! (start-to-first-frame, frame times, working set, process CPU %, and the desktop's key operations:
//! icon-grid load time, weather fetch time, data updates). Off by default: the 1 s timer only exists
//! in this mode, so normal runs stay fully idle.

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
    /// Named one-off timings (icon grid, weather…) since the last line.
    ops: Vec<(&'static str, f32)>,
    updates: u32,
    last: (u64, Instant),
    cores: f64,
}

fn cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

pub fn working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32); }
    pmc.WorkingSetSize as f64 / 1048576.0
}

impl Perf {
    pub fn enabled() -> bool {
        std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")
    }

    pub fn new(started: Instant) -> Option<Self> {
        let dir = crate::util::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("perf.jsonl")).ok()?;
        Some(Perf { file, started, first_frame_ms: None, frames: Vec::new(), ops: Vec::new(), updates: 0, last: (cpu_100ns(), Instant::now()),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()) as f64 })
    }

    pub fn frame(&mut self, ms: f32) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0); }
        self.frames.push(ms);
    }
    pub fn op(&mut self, name: &'static str, ms: f32) { self.ops.push((name, ms)); }
    pub fn update(&mut self) { self.updates += 1; }

    /// Called once a second.
    pub fn write(&mut self, covered: bool, widgets: usize, icons: usize, textures: usize) {
        let now = (cpu_100ns(), Instant::now());
        let wall = now.1.duration_since(self.last.1).as_secs_f64().max(1e-3);
        let cpu = (now.0 - self.last.0) as f64 / 1e7 / wall / self.cores * 100.0;
        self.last = now;
        let mut f = std::mem::take(&mut self.frames);
        f.sort_by(|a, b| a.total_cmp(b));
        let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
        let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let ops: Vec<String> = std::mem::take(&mut self.ops).iter().map(|(n, ms)| format!("\"{n}_ms\":{ms:.1}")).collect();
        let line = format!(
            "{{\"app\":\"Desktop\",\"t\":{:.1},\"start_to_first_frame_ms\":{:.1},\"frames\":{},\"frame_avg_ms\":{:.2},\"frame_p95_ms\":{:.2},\"working_set_mb\":{:.1},\"cpu_pct\":{:.3},\"idle\":{},\"covered\":{},\"widgets\":{},\"icons\":{},\"textures\":{},\"data_updates\":{}{}{}}}\n",
            self.started.elapsed().as_secs_f64(), self.first_frame_ms.unwrap_or(-1.0), f.len(), avg, p95, working_set_mb(), cpu,
            f.is_empty(), covered, widgets, icons, textures, self.updates, if ops.is_empty() { "" } else { "," }, ops.join(","),
        );
        self.updates = 0;
        let _ = self.file.write_all(line.as_bytes());
    }
}
