//! Performance mode (`--perf` or GALAXY_PERF=1): once a second, one JSON line in
//! %LOCALAPPDATA%\GalaxyStudio\Chat\perf.jsonl with start-up time, tab-strip frame times, memory and CPU
//! of the app and of its WebView2 processes, tab-switch timing and RAM per tab.
use std::io::Write;
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GetSystemTimeAsFileTime, SYSTEM_INFO};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::util::data_dir;

#[derive(Clone, Debug)]
pub struct ProcRow { pub pid: u32, pub kind: i32, pub frames: Vec<u32> }

pub fn enabled_by_args(args: &[String]) -> bool {
    args.iter().any(|a| a == "--perf") || std::env::var("GALAXY_PERF").map(|v| v == "1").unwrap_or(false)
}

fn ft(f: FILETIME) -> u64 { ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64 }

/// (working set MB, private MB, kernel+user time in 100 ns) of a process.
pub fn proc_stats(h: HANDLE) -> Option<(f64, f64, u64)> {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        GetProcessMemoryInfo(h, &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb).ok()?;
        let (mut c, mut e, mut k, mut u) = Default::default();
        GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u).ok()?;
        Some((pmc.WorkingSetSize as f64 / 1048576.0, pmc.PrivateUsage as f64 / 1048576.0, ft(k) + ft(u)))
    }
}

pub fn pid_stats(pid: u32) -> Option<(f64, f64, u64)> {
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
        let now = GetSystemTimeAsFileTime();
        (ft(now).saturating_sub(ft(c))) as f64 / 10_000.0
    }
}

pub fn kind_name(k: i32) -> &'static str {
    match k { 0 => "browser", 1 => "renderer", 2 => "utility", 3 => "sandbox_helper", 4 => "gpu", 5 => "ppapi_plugin", 6 => "ppapi_broker", _ => "other" }
}

#[derive(Default)]
pub struct Perf {
    pub first_frame_ms: Option<f64>,
    pub first_page_ms: Option<f64>,
    pub frames: Vec<f64>,
    pub switches: Vec<f64>,
    pub last_switch_ms: Option<f64>,
    pub last_open_ms: Option<f64>,
    pub open_started: Vec<(u64, Instant)>,
    pub procs: Vec<ProcRow>,
    last_cpu: Option<(Instant, u64, u64)>,
    started: Option<Instant>,
}

pub struct TabMem { pub index: usize, pub account: String, pub live: bool, pub sleeping: bool, pub discarded: bool, pub frame: Option<u32> }

impl Perf {
    pub fn new() -> Perf { Perf { started: Some(Instant::now()), ..Default::default() } }

    pub fn frame(&mut self, ms: f64) {
        if self.first_frame_ms.is_none() { self.first_frame_ms = Some(ms_since_process_start()); }
        self.frames.push(ms);
    }

    pub fn switched(&mut self, ms: f64) {
        self.last_switch_ms = Some(ms);
        self.switches.push(ms);
        if self.switches.len() > 200 { self.switches.remove(0); }
    }

    pub fn page_done(&mut self, tab: u64) {
        if self.first_page_ms.is_none() { self.first_page_ms = Some(ms_since_process_start()); }
        if let Some(i) = self.open_started.iter().position(|(t, _)| *t == tab) {
            let (_, t0) = self.open_started.swap_remove(i);
            self.last_open_ms = Some(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Writes one line. `tabs` describes every tab; RAM per tab comes from the renderer processes that host
    /// each tab's main frame (a renderer shared by several tabs is split evenly between them).
    pub fn write_line(&mut self, tabs: &[TabMem], memory_mode: &str, engine_args: &str) {
        let mut sorted = std::mem::take(&mut self.frames);
        sorted.sort_by(f64::total_cmp);
        let avg = if sorted.is_empty() { 0.0 } else { sorted.iter().sum::<f64>() / sorted.len() as f64 };
        let p95 = sorted.get(((sorted.len() as f64 * 0.95) as usize).min(sorted.len().saturating_sub(1))).copied().unwrap_or(0.0);

        let cores = unsafe { let mut si = SYSTEM_INFO::default(); GetSystemInfo(&mut si); si.dwNumberOfProcessors.max(1) as f64 };
        let own = unsafe { proc_stats(GetCurrentProcess()) };
        let mut wv_ws = 0.0;
        let mut wv_priv = 0.0;
        let mut wv_cpu = 0u64;
        let mut procs_json = Vec::new();
        let mut pid_mb = std::collections::HashMap::new();
        for p in &self.procs {
            if let Some((ws, pr, cpu)) = pid_stats(p.pid) {
                wv_ws += ws; wv_priv += pr; wv_cpu += cpu;
                pid_mb.insert(p.pid, pr);
                procs_json.push(serde_json::json!({"pid": p.pid, "kind": kind_name(p.kind), "ws_mb": r1(ws), "private_mb": r1(pr)}));
            }
        }
        let now = Instant::now();
        let own_cpu = own.map(|o| o.2).unwrap_or(0);
        let (cpu_pct, wv_cpu_pct) = match self.last_cpu {
            Some((t, o, w)) => {
                let wall = now.duration_since(t).as_secs_f64() * 1e7 * cores;
                (own_cpu.saturating_sub(o) as f64 / wall * 100.0, wv_cpu.saturating_sub(w) as f64 / wall * 100.0)
            }
            None => (0.0, 0.0),
        };
        self.last_cpu = Some((now, own_cpu, wv_cpu));

        // RAM per tab: private bytes of the renderer(s) hosting the tab's main frame.
        let mut per_tab = Vec::new();
        for t in tabs {
            let mut mb = 0.0;
            if let Some(fid) = t.frame {
                for p in self.procs.iter().filter(|p| p.kind == 1 && p.frames.contains(&fid)) {
                    let sharers = tabs.iter().filter(|o| o.frame.map(|f| p.frames.contains(&f)).unwrap_or(false)).count().max(1);
                    mb += pid_mb.get(&p.pid).copied().unwrap_or(0.0) / sharers as f64;
                }
            }
            per_tab.push(serde_json::json!({"tab": t.index + 1, "account": t.account, "live": t.live, "sleeping": t.sleeping, "discarded": t.discarded, "renderer_private_mb": r1(mb)}));
        }
        let sw_avg = if self.switches.is_empty() { None } else { Some(r2(self.switches.iter().sum::<f64>() / self.switches.len() as f64)) };
        let line = serde_json::json!({
            "memory_mode": memory_mode,
            "engine_args": engine_args,
            "t_s": r1(self.started.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0)),
            "start_to_first_frame_ms": self.first_frame_ms.map(r1),
            "start_to_first_page_ms": self.first_page_ms.map(r1),
            "frames": sorted.len(),
            "frame_avg_ms": r2(avg),
            "frame_p95_ms": r2(p95),
            "app_ws_mb": own.map(|o| r1(o.0)),
            "app_private_mb": own.map(|o| r1(o.1)),
            "app_cpu_pct": r2(cpu_pct),
            "webview_ws_mb": r1(wv_ws),
            "webview_private_mb": r1(wv_priv),
            "webview_cpu_pct": r2(wv_cpu_pct),
            "tabs": tabs.len(),
            "live_tabs": tabs.iter().filter(|t| t.live).count(),
            "sleeping_tabs": tabs.iter().filter(|t| t.sleeping).count(),
            "discarded_tabs": tabs.iter().filter(|t| t.discarded).count(),
            "tab_switch_ms_last": self.last_switch_ms.map(r2),
            "tab_switch_ms_avg": sw_avg,
            "tab_open_to_loaded_ms_last": self.last_open_ms.map(r1),
            "per_tab": per_tab,
            "processes": procs_json,
        });
        let _ = std::fs::create_dir_all(data_dir());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("perf.jsonl")) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn r1(v: f64) -> f64 { (v * 10.0).round() / 10.0 }
fn r2(v: f64) -> f64 { (v * 100.0).round() / 100.0 }
