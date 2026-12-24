//! Performance log for testing on the device: start with `--perf` (or env GALAXY_PERF=1) and one JSON
//! line per second is appended to %LOCALAPPDATA%\GalaxyStudio\Mail\perf.jsonl:
//! `{"t","start_ms","frame_avg_ms","frame_p95_ms","frames","ws_mb","cpu_pct","open_msg_ms","list_ms","rows"}`.
//! Frame time = CPU time to build and submit a frame. CPU % is of the whole machine.
//! open_msg_ms = click on a message → its body parsed and laid out (cached bodies; network excluded,
//! reported separately as fetch_ms when the body had to be downloaded).

use std::io::Write;
use std::time::Instant;

pub struct Perf {
    file: std::fs::File,
    start: Instant,
    start_ms: Option<f64>,
    frames: Vec<f32>,
    open_ms: Vec<f32>,
    fetch_ms: Vec<f32>,
    list_ms: Vec<f32>,
    rows: usize,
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

fn avg(v: &[f32]) -> f32 { if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 } }
fn r2(v: f32) -> f64 { (v as f64 * 100.0).round() / 100.0 }

impl Perf {
    pub fn enabled() -> bool {
        std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")
    }

    pub fn new(start: Instant) -> Option<Perf> {
        let dir = crate::mail::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("perf.jsonl")).ok()?;
        Some(Perf { file, start, start_ms: None, frames: Vec::new(), open_ms: Vec::new(), fetch_ms: Vec::new(), list_ms: Vec::new(), rows: 0, last: Instant::now(), last_cpu: cpu_100ns() })
    }

    pub fn frame(&mut self, ms: f32) {
        if self.start_ms.is_none() { self.start_ms = Some(self.start.elapsed().as_secs_f64() * 1000.0); }
        self.frames.push(ms);
    }

    pub fn open_msg(&mut self, ms: f32, fetched: bool) { if fetched { self.fetch_ms.push(ms) } else { self.open_ms.push(ms) } }
    pub fn list(&mut self, ms: f32, rows: usize) { self.list_ms.push(ms); self.rows = rows; }

    /// Write a line when a second has passed (called from frames and from a 1 s timer while idle).
    pub fn tick(&mut self) {
        let dt = self.last.elapsed().as_secs_f64();
        if dt < 1.0 { return; }
        let cpu = cpu_100ns();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f64;
        let cpu_pct = (cpu - self.last_cpu) as f64 / 1e7 / dt / cores * 100.0;
        let mut f = self.frames.clone();
        f.sort_by(|a, b| a.total_cmp(b));
        let p95 = f.get(((f.len() as f32 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let line = serde_json::json!({
            "t": (self.start.elapsed().as_secs_f64() * 10.0).round() / 10.0,
            "start_ms": self.start_ms.map(|v| v.round()),
            "frame_avg_ms": r2(avg(&f)),
            "frame_p95_ms": r2(p95),
            "frames": f.len(),
            "ws_mb": crate::sys::working_set_mb().round(),
            "cpu_pct": (cpu_pct * 10.0).round() / 10.0,
            "open_msg_ms": (!self.open_ms.is_empty()).then(|| r2(avg(&self.open_ms))),
            "fetch_ms": (!self.fetch_ms.is_empty()).then(|| r2(avg(&self.fetch_ms))),
            "list_ms": (!self.list_ms.is_empty()).then(|| r2(avg(&self.list_ms))),
            "rows": self.rows,
        });
        let _ = writeln!(self.file, "{line}");
        self.frames.clear();
        self.open_ms.clear();
        self.fetch_ms.clear();
        self.list_ms.clear();
        self.last = Instant::now();
        self.last_cpu = cpu;
    }
}
