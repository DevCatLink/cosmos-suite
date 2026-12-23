//! `--perf` or GALAXY_PERF=1: one JSON line per second in perf.jsonl (numbers only, never text).

use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

pub struct Perf { file: std::fs::File, part: &'static str, start: Instant, last: Instant, cpu: u64 }

fn cpu_time() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |x: FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
    f(k) + f(u)
}

impl Perf {
    pub fn new(part: &'static str) -> Option<Perf> {
        if !(std::env::args().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").is_ok_and(|v| v == "1")) { return None; }
        let _ = std::fs::create_dir_all(super::config::dir());
        let file = std::fs::OpenOptions::new().create(true).append(true).open(super::config::dir().join("perf.jsonl")).ok()?;
        Some(Perf { file, part, start: Instant::now(), last: Instant::now(), cpu: cpu_time() })
    }

    /// Writes a line when a second has passed; `ops` are this part's own numbers.
    pub fn tick(&mut self, ops: serde_json::Value) {
        let dt = self.last.elapsed().as_secs_f32();
        if dt < 1.0 { return; }
        let now = cpu_time();
        let cores = std::thread::available_parallelism().map_or(8, |n| n.get()) as f32;
        let mut m = PROCESS_MEMORY_COUNTERS::default();
        unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32); }
        let line = serde_json::json!({ "app": "Write", "part": self.part, "t": self.start.elapsed().as_secs_f32(),
            "ws_mb": m.WorkingSetSize as f32 / 1048576.0, "cpu_pct": (now - self.cpu) as f32 / 1e7 / dt / cores * 100.0, "ops": ops });
        let _ = writeln!(self.file, "{line}");
        (self.last, self.cpu) = (Instant::now(), now);
    }
}
