//! `--perf` / GALAXY_PERF=1: one JSON line per second to
//! %LOCALAPPDATA%\GalaxyStudio\Select\perf.jsonl (start time, frame times, memory, CPU, and the
//! key timings: hotkey → overlay, capture, OCR, QR, and the Right Ctrl keyboard hook's cost). Without it
//! nothing here runs, so the idle app has no timer at all.

use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

#[derive(Default, Clone)]
pub struct Timings {
    pub hotkey_to_overlay_ms: Option<f64>,
    pub trigger: Option<&'static str>,
    pub capture_ms: Option<f64>,
    pub capture_method: Option<&'static str>,
    pub ocr_ms: Option<f64>,
    pub ocr_full_ms: Option<f64>,
    pub qr_ms: Option<f64>,
}

pub struct Perf {
    file: Option<std::fs::File>,
    start: Instant,
    pub cold_start_ms: Option<f64>,
    frames: Vec<f32>,
    last_cpu: (u64, Instant),
    cores: f64,
    pub t: Timings,
}

fn cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

fn working_set_mb() -> f64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb); }
    pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)
}

impl Perf {
    pub fn new(start: Instant) -> Perf {
        let dir = crate::config::dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("perf.jsonl")).ok();
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si); }
        Perf {
            file, start, cold_start_ms: None, frames: Vec::new(), last_cpu: (cpu_100ns(), Instant::now()),
            cores: si.dwNumberOfProcessors.max(1) as f64, t: Timings::default(),
        }
    }

    pub fn frame(&mut self, ms: f32) { if self.frames.len() < 10_000 { self.frames.push(ms); } }

    /// Called once a second (WM_TIMER).
    pub fn tick(&mut self, overlay_open: bool) {
        let cpu = cpu_100ns();
        let now = Instant::now();
        let wall = now.duration_since(self.last_cpu.1).as_secs_f64();
        let pct = cpu.saturating_sub(self.last_cpu.0) as f64 / 1e7 / wall.max(1e-3) / self.cores * 100.0;
        self.last_cpu = (cpu, now);
        let (avg, p95) = if self.frames.is_empty() { (None, None) } else {
            let mut f = self.frames.clone();
            f.sort_by(|a, b| a.total_cmp(b));
            (Some(f.iter().sum::<f32>() / f.len() as f32), Some(f[((f.len() as f32 * 0.95) as usize).min(f.len() - 1)]))
        };
        self.frames.clear();
        let o = |v: Option<f64>| v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "null".into());
        let of = |v: Option<f32>| v.map(|x| format!("{x:.2}")).unwrap_or_else(|| "null".into());
        let s = |v: Option<&str>| v.map(|m| format!("\"{m}\"")).unwrap_or_else(|| "null".into());
        let hook = crate::hook::stats();
        let line = format!(
            "{{\"app\":\"Select\",\"t\":{:.0},\"cold_start_ms\":{},\"frame_avg_ms\":{},\"frame_p95_ms\":{},\"working_set_mb\":{:.1},\"cpu_pct\":{:.2},\"overlay_open\":{},\"trigger\":{},\"hotkey_to_overlay_ms\":{},\"capture_ms\":{},\"capture_method\":{},\"ocr_ms\":{},\"ocr_full_screen_ms\":{},\"qr_ms\":{},\"rctrl_hook_events\":{},\"rctrl_hook_avg_us\":{:.2},\"rctrl_hook_p99_us\":{:.2},\"rctrl_hook_max_us\":{:.2}}}\n",
            self.start.elapsed().as_secs_f64(), o(self.cold_start_ms), of(avg), of(p95), working_set_mb(), pct, overlay_open,
            s(self.t.trigger), o(self.t.hotkey_to_overlay_ms), o(self.t.capture_ms), s(self.t.capture_method),
            o(self.t.ocr_ms), o(self.t.ocr_full_ms), o(self.t.qr_ms),
            hook.events, hook.avg_us, hook.p99_us, hook.max_us,
        );
        if let Some(f) = self.file.as_mut() { let _ = f.write_all(line.as_bytes()); }
    }
}
