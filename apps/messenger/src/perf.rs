//! Performance mode (`--perf` or GALAXY_PERF=1, SUITE.md "Performance testing"): once a second, one JSON
//! line in %LOCALAPPDATA%\GalaxyStudio\Messenger\perf.jsonl with the cold-start time to our first frame,
//! the time until WhatsApp Web finished loading, title-bar frame times, and memory + CPU of the app and
//! of its WebView2 processes (the number that matters while it sits in the tray).
use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GetSystemTimeAsFileTime, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::util::data_dir;

pub fn enabled_by_args(args: &[String]) -> bool {
    args.iter().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").map(|v| v == "1").unwrap_or(false)
}

fn ft(f: FILETIME) -> u64 { ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64 }

/// (working set MB, kernel+user time in 100 ns) of a process.
fn proc_stats(h: HANDLE) -> Option<(f64, u64)> {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        GetProcessMemoryInfo(h, &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb).ok()?;
        let (mut c, mut e, mut k, mut u) = Default::default();
        GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).ok()?;
        Some((pmc.WorkingSetSize as f64 / 1048576.0, ft(k) + ft(u)))
    }
}

fn pid_stats(pid: u32) -> Option<(f64, u64)> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let r = proc_stats(h);
        let _ = CloseHandle(h);
        r
    }
}

/// Milliseconds since this process was created (covers loader + runtime start, not just main()).
pub fn ms_since_process_start() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = Default::default();
        if GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u).is_err() { return 0.0; }
        (ft(GetSystemTimeAsFileTime()).saturating_sub(ft(c))) as f64 / 10_000.0
    }
}

#[derive(Default)]
pub struct Perf {
    pub first_frame_ms: Option<f64>,
    pub page_ready_ms: Option<f64>,
    frames: Vec<f64>,
    last: Option<(Instant, u64, u64)>,
}

impl Perf {
    pub fn frame(&mut self, ms: f64) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(ms_since_process_start()); }
        self.frames.push(ms);
    }

    pub fn page_ready(&mut self) {
        if self.page_ready_ms.is_none() { self.page_ready_ms = Some(ms_since_process_start()); }
    }

    /// One line per second. `webview_pids`: the WebView2 browser, renderer, GPU… processes.
    pub fn tick(&mut self, hidden: bool, unread: u32, webview_pids: &[u32]) {
        let own = unsafe { proc_stats(GetCurrentProcess()) };
        let (mut wv_mb, mut wv_cpu) = (0.0, 0u64);
        for &pid in webview_pids {
            if let Some((mb, cpu)) = pid_stats(pid) { wv_mb += mb; wv_cpu += cpu; }
        }
        let (ws, own_cpu) = own.unwrap_or_default();
        let now = Instant::now();
        let mut si = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut si) };
        let cores = si.dwNumberOfProcessors.max(1) as f64;
        let (cpu_pct, wv_pct) = match self.last {
            Some((t, a, b)) => {
                let wall = now.duration_since(t).as_secs_f64() * 1e7 * cores;
                (own_cpu.saturating_sub(a) as f64 / wall * 100.0, wv_cpu.saturating_sub(b) as f64 / wall * 100.0)
            }
            None => (0.0, 0.0),
        };
        self.last = Some((now, own_cpu, wv_cpu));
        let mut f = std::mem::take(&mut self.frames);
        f.sort_by(|a, b| a.total_cmp(b));
        let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f64>() / f.len() as f64 };
        let p95 = f.get(((f.len() as f64 * 0.95) as usize).min(f.len().saturating_sub(1))).copied().unwrap_or(0.0);
        let line = serde_json::json!({
            "t": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
            "first_frame_ms": self.first_frame_ms, "page_ready_ms": self.page_ready_ms,
            "frames": f.len(), "frame_avg_ms": avg, "frame_p95_ms": p95,
            "ws_mb": ws, "cpu_pct": cpu_pct,
            "webview_procs": webview_pids.len(), "webview_ws_mb": wv_mb, "webview_cpu_pct": wv_pct,
            "hidden": hidden, "unread": unread,
        });
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("perf.jsonl")) {
            let _ = writeln!(file, "{line}");
        }
    }
}
