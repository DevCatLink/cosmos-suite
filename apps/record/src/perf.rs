//! `--perf` / GALAXY_PERF=1: one JSON line per second to
//! %LOCALAPPDATA%\GalaxyStudio\Record\perf.jsonl — start time, UI frame times, memory and CPU of the
//! controls' process (Cosmos Taskbar when hosted) and of the engine process, and while recording: the preset, frames encoded per second, frames Windows
//! delivered that were never encoded, capture → encoder latency, encoder back-pressure, GPU
//! convert time and (instant replay) the RAM held by the packet ring. Without it nothing here
//! runs, so the idle app has no timer at all.

use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

use crate::rec::Stats;

/// CPU % (of all cores) and memory of this process since the last sample.
pub struct Usage { last: (u64, Instant), cores: f64 }

impl Usage {
    pub fn new() -> Self {
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si); }
        Usage { last: (cpu_100ns(), Instant::now()), cores: si.dwNumberOfProcessors.max(1) as f64 }
    }
    /// (cpu %, working set MB, private MB)
    pub fn sample(&mut self) -> (f64, f64, f64) {
        let cpu = cpu_100ns();
        let now = Instant::now();
        let wall = now.duration_since(self.last.1).as_secs_f64();
        let pct = cpu.saturating_sub(self.last.0) as f64 / 1e7 / wall.max(1e-3) / self.cores * 100.0;
        self.last = (cpu, now);
        let (ws, private) = memory_mb();
        (pct, ws, private)
    }
}

pub struct Perf {
    file: Option<std::fs::File>,
    start: Instant,
    pub cold_start_ms: Option<f64>,
    frames: Vec<f32>,
    usage: Usage,
    pub shot_ms: Option<f64>,
    pub picker_ms: Option<f64>,
}

fn cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u); }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    f(k) + f(u)
}

/// (working set MB, private bytes MB)
fn memory_mb() -> (f64, f64) {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
    unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc as *mut _ as _, pmc.cb); }
    (pmc.WorkingSetSize as f64 / 1048576.0, pmc.PrivateUsage as f64 / 1048576.0)
}

fn stats_of(v: &[f32]) -> (Option<f32>, Option<f32>, Option<f32>) {
    if v.is_empty() { return (None, None, None); }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    (Some(s.iter().sum::<f32>() / s.len() as f32), Some(s[((s.len() as f32 * 0.95) as usize).min(s.len() - 1)]), s.last().copied())
}

impl Perf {
    pub fn new(start: Instant) -> Perf {
        let dir = crate::config::dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("perf.jsonl")).ok();
        Perf { file, start, cold_start_ms: None, frames: Vec::new(), usage: Usage::new(), shot_ms: None, picker_ms: None }
    }

    pub fn frame(&mut self, ms: f32) { if self.frames.len() < 10_000 { self.frames.push(ms); } }

    /// Called once a second. `rec`: (mode, preset, fps cap, stats) of the running recording or replay buffer.
    pub fn tick(&mut self, rec: Option<(&str, &str, u32, Stats)>) {
        let (pct, ws, private) = self.usage.sample();
        let (favg, fp95, _) = stats_of(&self.frames);
        self.frames.clear();
        let o = |v: Option<f64>| v.map(|x| format!("{x:.1}")).unwrap_or_else(|| "null".into());
        let of = |v: Option<f32>| v.map(|x| format!("{x:.2}")).unwrap_or_else(|| "null".into());
        let mut line = format!(
            "{{\"app\":\"Record\",\"t\":{:.0},\"cold_start_ms\":{},\"ui_frame_avg_ms\":{},\"ui_frame_p95_ms\":{},\"working_set_mb\":{:.1},\"private_mb\":{:.1},\"controls_cpu_pct\":{:.2},\"cpu_clock_limit_pct\":{},\"screenshot_ms\":{},\"picker_open_ms\":{}",
            self.start.elapsed().as_secs_f64(), o(self.cold_start_ms), of(favg), of(fp95), ws, private, pct,
            crate::sys::cpu_clock_limit_pct().map(|v| format!("{v:.0}")).unwrap_or_else(|| "null".into()), o(self.shot_ms), o(self.picker_ms),
        );
        if let Some((mode, preset, fps, s)) = rec {
            let (lat, lat95, latmax) = stats_of(&s.latency_ms);
            let (w, w95, wmax) = stats_of(&s.write_ms);
            let (g, g95, _) = stats_of(&s.gpu_ms);
            let pw = crate::sys::power();
            line.push_str(&format!(
                ",\"mode\":\"{mode}\",\"preset\":\"{preset}\",\"fps_cap\":{fps},\"out\":\"{}x{}\",\"encoder\":{:?},\"frames_encoded\":{},\"frames_skipped\":{},\"repeats\":{},\"capture_to_encode_ms_avg\":{},\"capture_to_encode_ms_p95\":{},\"capture_to_encode_ms_max\":{},\"encoder_wait_ms_avg\":{},\"encoder_wait_ms_p95\":{},\"encoder_wait_ms_max\":{},\"gpu_convert_ms_avg\":{},\"gpu_convert_ms_p95\":{},\"replay_ram_mb\":{:.1},\"replay_secs\":{:.1},\"border_hidden\":{},\"on_ac\":{},\"battery_pct\":{},\"engine_cpu_pct\":{:.2},\"engine_working_set_mb\":{:.1},\"engine_private_mb\":{:.1}",
                s.out.0, s.out.1, s.encoder, s.frames, s.skipped, s.heartbeats, of(lat), of(lat95), of(latmax), of(w), of(w95), of(wmax), of(g), of(g95),
                s.replay_bytes as f64 / 1048576.0, s.replay_secs, s.border_hidden, pw.on_ac, pw.percent.map(|p| p.to_string()).unwrap_or_else(|| "null".into()),
                s.engine_cpu_pct, s.engine_working_set_mb, s.engine_private_mb,
            ));
        }
        line.push_str("}\n");
        if let Some(f) = self.file.as_mut() { let _ = f.write_all(line.as_bytes()); }
    }
}
