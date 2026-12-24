//! Performance log for testing on the device: start with `--perf` (or env GALAXY_PERF=1) and one JSON
//! line per second is appended to %LOCALAPPDATA%\GalaxyStudio\Gallery\perf.jsonl:
//! `{"t":s,"start_ms":first frame,"frame_avg_ms","frame_p95_ms","frames","ws_mb","cpu_pct",
//!   "scan_files_per_s","thumbs","thumb_ms_avg"}`. Frame time = CPU time spent building and
//! submitting a frame (UI + painting), not the vsync interval. CPU % is of the whole machine.

use std::io::Write;
use std::time::Instant;

use galaxy_picker::index;

pub struct Perf {
    file: std::fs::File,
    start: Instant,
    start_ms: Option<f64>,
    frames: Vec<f32>,
    thumbs: Vec<f32>,
    last: Instant,
    last_cpu: u64,
    last_files: usize,
}

fn cpu_100ns() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

impl Perf {
    pub fn enabled() -> bool {
        std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")
    }

    pub fn new(start: Instant) -> Option<Perf> {
        let _ = std::fs::create_dir_all(index::app_dir());
        let file = std::fs::OpenOptions::new().create(true).append(true).open(index::app_dir().join("perf.jsonl")).ok()?;
        Some(Perf { file, start, start_ms: None, frames: Vec::new(), thumbs: Vec::new(), last: Instant::now(), last_cpu: cpu_100ns(), last_files: 0 })
    }

    pub fn frame(&mut self, ms: f32) {
        if self.start_ms.is_none() { self.start_ms = Some(self.start.elapsed().as_secs_f64() * 1000.0); }
        self.frames.push(ms);
    }

    pub fn thumb(&mut self, ms: f32) { if ms > 0.0 { self.thumbs.push(ms); } }

    /// Write a line when a second has passed. `files` = files seen by the scanner so far.
    pub fn tick(&mut self, files: usize) {
        let dt = self.last.elapsed().as_secs_f64();
        if dt < 1.0 { return; }
        let cpu = cpu_100ns();
        let cpu_pct = (cpu - self.last_cpu) as f64 / 1e7 / dt / crate::hw::cores() as f64 * 100.0;
        let mut f = self.frames.clone();
        f.sort_by(|a, b| a.total_cmp(b));
        let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
        let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let th = if self.thumbs.is_empty() { 0.0 } else { self.thumbs.iter().sum::<f32>() / self.thumbs.len() as f32 };
        let line = serde_json::json!({
            "t": (self.start.elapsed().as_secs_f64() * 10.0).round() / 10.0,
            "start_ms": self.start_ms.map(|v| v.round()),
            "frame_avg_ms": (avg * 100.0).round() / 100.0,
            "frame_p95_ms": (p95 * 100.0).round() / 100.0,
            "frames": f.len(),
            "ws_mb": crate::sys::working_set_mb().round(),
            "cpu_pct": (cpu_pct * 10.0).round() / 10.0,
            "scan_files_per_s": ((files.saturating_sub(self.last_files)) as f64 / dt).round(),
            "thumbs": self.thumbs.len(),
            "thumb_ms_avg": (th * 10.0).round() / 10.0,
        });
        let _ = writeln!(self.file, "{line}");
        self.frames.clear();
        self.thumbs.clear();
        self.last = Instant::now();
        self.last_cpu = cpu;
        self.last_files = files;
    }
}
