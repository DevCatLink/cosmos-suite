//! Performance test mode (`--perf` or GALAXY_PERF=1): one JSON line per second in
//! %LOCALAPPDATA%\GalaxyStudio\Play\perf.jsonl — start-up time to first frame, frame (CPU) times,
//! working set, our CPU %, and while streaming: decode p50/p95, network RTT, render time,
//! receive→screen latency, dropped frames, fps, bitrate and the battery discharge rate.

use std::io::Write;
use std::time::Instant;

pub struct Perf {
    file: Option<std::fs::File>,
    start: Instant,
    first_frame_ms: Option<f32>,
    frames: Vec<f32>,
    last: Instant,
    cpu: (u64, Instant),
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
        Perf { file, start, first_frame_ms: None, frames: vec![], last: Instant::now(), cpu: (cpu_time(), Instant::now()) }
    }

    pub fn on(&self) -> bool { self.file.is_some() }

    pub fn frame(&mut self, ms: f32) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(self.start.elapsed().as_secs_f32() * 1000.0); }
        if self.file.is_some() && self.frames.len() < 10_000 { self.frames.push(ms); }
    }

    /// Write a line when a second has passed. `stream` = the last per-second stream summary.
    pub fn tick(&mut self, screen: &str, stream: Option<(&crate::stream::stats::Snapshot, &crate::sys::power::PowerNow)>) {
        let Some(f) = &mut self.file else { return };
        if self.last.elapsed().as_secs_f32() < 1.0 { return; }
        self.last = Instant::now();
        let mut ft = std::mem::take(&mut self.frames);
        ft.sort_by(|a, b| a.total_cmp(b));
        let avg = if ft.is_empty() { 0.0 } else { ft.iter().sum::<f32>() / ft.len() as f32 };
        let p95 = ft.get(((ft.len() as f32 * 0.95) as usize).min(ft.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let now = cpu_time();
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8) as f32;
        let cpu = (now - self.cpu.0) as f32 / 1e7 / self.cpu.1.elapsed().as_secs_f32().max(0.001) / cores * 100.0;
        self.cpu = (now, Instant::now());
        let mut line = serde_json::json!({
            "app": "Play", "t": self.start.elapsed().as_secs_f32(), "start_ms": self.first_frame_ms,
            "frames": ft.len(), "frame_avg_ms": avg, "frame_p95_ms": p95, "ws_mb": working_set_mb(), "cpu_pct": cpu, "screen": screen,
        });
        if let Some((s, p)) = stream {
            line["stream"] = serde_json::json!({
                "fps_in": s.fps_in, "fps_shown": s.fps_out, "mbps": s.mbps,
                "decode_p50_ms": s.decode_p50, "decode_p95_ms": s.decode_p95, "render_ms": s.render_ms, "receive_to_screen_ms": s.e2e_ms,
                "rtt_ms": s.rtt_ms, "rtt_var_ms": s.rtt_var_ms, "host_encode_ms": s.host_ms, "net_loss_pct": s.net_loss_pct,
                "dropped_net": s.net_dropped, "dropped_pacing": s.pacing_dropped, "dropped_total": s.dropped_total, "queue": s.queue,
                "audio_queue_ms": s.audio_ms, "audio_gaps": s.audio_underruns,
                "on_battery": p.on_battery, "battery_pct": p.percent, "power_draw_mw": p.draw_mw, "throttled": p.throttled,
            });
        }
        let _ = writeln!(f, "{line}");
    }
}
