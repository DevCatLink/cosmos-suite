//! Live readings for the dashboard (per-core load and speed with their efficiency class, RAM, GPU
//! engines, battery drain) and the process list. One EcoQoS thread samples once per second, and only
//! while a page that shows the readings is on screen; otherwise it is parked (0 % CPU).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::System::Performance::*;
use windows::core::{HSTRING, PCWSTR};

use super::battery::{self, Battery};
use super::procs::{Proc, Sampler};

#[derive(Clone, Debug, Default)]
pub struct Core {
    pub load: f32,
    pub mhz: f32,
    /// Windows efficiency class: higher = faster cores; all the same on PCs with one kind of core.
    pub class: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub cores: Vec<Core>,
    pub total: f32,
    pub ram_used: u64,
    pub ram_total: u64,
    /// (engine type, % busy), busiest first.
    pub gpu: Vec<(String, f32)>,
    pub battery: Option<battery::Now>,
    pub procs: Vec<Proc>,
    pub sampled: bool,
}

struct Shared {
    live: Mutex<Live>,
    start: Instant,
    /// Readings are wanted until these times (ms since start): dashboard (PDH cores/GPU + battery),
    /// battery only (no PDH), processes.
    dash_until: AtomicU64,
    bat_until: AtomicU64,
    procs_until: AtomicU64,
    thread: Mutex<Option<std::thread::Thread>>,
}

#[derive(Clone)]
pub struct Monitor(Arc<Shared>);

impl Monitor {
    pub fn new(ctx: egui::Context) -> Self {
        let s = Arc::new(Shared { live: Mutex::new(Live::default()), start: Instant::now(), dash_until: AtomicU64::new(0), bat_until: AtomicU64::new(0), procs_until: AtomicU64::new(0), thread: Mutex::new(None) });
        let s2 = s.clone();
        if let Ok(h) = std::thread::Builder::new().name("monitor".into()).spawn(move || { crate::power::background_thread(); run(s2, ctx) }) {
            *s.thread.lock().unwrap() = Some(h.thread().clone());
        }
        Monitor(s)
    }

    fn now_ms(&self) -> u64 { self.0.start.elapsed().as_millis() as u64 }

    /// Call every frame a page with live readings is visible.
    pub fn want_dashboard(&self) { self.0.dash_until.store(self.now_ms() + 1500, Ordering::Relaxed); self.wake(); }
    pub fn want_processes(&self) { self.0.procs_until.store(self.now_ms() + 2500, Ordering::Relaxed); self.wake(); }
    /// Battery and RAM only: no PDH query (the Battery page needs nothing else).
    pub fn want_battery(&self) { self.0.bat_until.store(self.now_ms() + 1500, Ordering::Relaxed); self.wake(); }

    fn wake(&self) { if let Some(t) = &*self.0.thread.lock().unwrap() { t.unpark(); } }

    pub fn live(&self) -> Live { self.0.live.lock().unwrap().clone() }

    /// The readings without the process list (cheap to copy every frame).
    pub fn live_light(&self) -> Live {
        let l = self.0.live.lock().unwrap();
        Live { cores: l.cores.clone(), total: l.total, ram_used: l.ram_used, ram_total: l.ram_total, gpu: l.gpu.clone(), battery: l.battery, procs: vec![], sampled: l.sampled }
    }
}

/// PDH_FMT_DOUBLE | PDH_FMT_NOCAP100 (0x8000: utility counters may exceed 100 % under boost).
const NOCAP: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);

struct Pdh { q: PDH_HQUERY, util: Option<PDH_HCOUNTER>, perf: Option<PDH_HCOUNTER>, gpu: Option<PDH_HCOUNTER> }

impl Pdh {
    fn new() -> Option<Self> {
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 { return None; }
            let add = |path: &str| {
                let mut c = PDH_HCOUNTER::default();
                (PdhAddEnglishCounterW(q, &HSTRING::from(path), 0, &mut c) == 0).then_some(c)
            };
            let util = add(r"\Processor Information(*)\% Processor Utility").or_else(|| add(r"\Processor Information(*)\% Processor Time"));
            let perf = add(r"\Processor Information(*)\% Processor Performance");
            let gpu = add(r"\GPU Engine(*)\Utilization Percentage");
            let _ = PdhCollectQueryData(q);
            Some(Pdh { q, util, perf, gpu })
        }
    }

    /// (instance name, value) pairs of a wildcard counter.
    fn array(c: PDH_HCOUNTER) -> Vec<(String, f64)> {
        unsafe {
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetFormattedCounterArrayW(c, NOCAP, &mut size, &mut count, None);
            if size == 0 { return vec![]; }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c, NOCAP, &mut size, &mut count, Some(items)) != 0 { return vec![]; }
            std::slice::from_raw_parts(items, count as usize).iter()
                .map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue)).collect()
        }
    }
}

impl Drop for Pdh { fn drop(&mut self) { unsafe { let _ = PdhCloseQuery(self.q); } } }

/// Logical processor index → efficiency class.
fn classes() -> Vec<u8> {
    use windows::Win32::System::SystemInformation::*;
    let mut out = vec![];
    unsafe {
        let mut need = 0u32;
        let _ = GetSystemCpuSetInformation(None, 0, &mut need, None, None);
        let mut buf = vec![0u64; need as usize / 8 + 1];
        let p = buf.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION;
        if !GetSystemCpuSetInformation(Some(p), need, &mut need, None, None).as_bool() { return out; }
        let mut off = 0usize;
        while off < need as usize {
            let e = &*((buf.as_ptr() as *const u8).add(off) as *const SYSTEM_CPU_SET_INFORMATION);
            if e.Size == 0 { break; }
            if e.Type == CpuSetInformation {
                let c = e.Anonymous.CpuSet;
                let i = c.LogicalProcessorIndex as usize;
                if out.len() <= i { out.resize(i + 1, 0); }
                out[i] = c.EfficiencyClass;
            }
            off += e.Size as usize;
        }
    }
    out
}

/// (rated, current) MHz per logical processor from the power manager; zeros when it doesn't answer.
fn rated_speeds(n: usize) -> Vec<(f32, f32)> {
    use windows::Win32::System::Power::{CallNtPowerInformation, ProcessorInformation};
    /// PROCESSOR_POWER_INFORMATION (documented, but missing in the headers)
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Info { number: u32, max_mhz: u32, current_mhz: u32, limit_mhz: u32, max_idle: u32, idle: u32 }
    let mut v = vec![Info::default(); n.max(1)];
    let ok = unsafe { CallNtPowerInformation(ProcessorInformation, None, 0, Some(v.as_mut_ptr() as _), std::mem::size_of_val(&v[..]) as u32) }.is_ok();
    v.iter().map(|i| if ok { (i.max_mhz as f32, i.current_mhz as f32) } else { (0.0, 0.0) }).collect()
}

fn core_index(name: &str) -> Option<usize> {
    // "0,5" → 5 (group 0); "_Total" and "0,_Total" are skipped
    let (_, n) = name.split_once(',')?;
    n.parse().ok()
}

fn run(s: Arc<Shared>, ctx: egui::Context) {
    let mut pdh: Option<Pdh> = None;
    let mut bat: Option<Battery> = None;
    let mut sampler = Sampler::default();
    let cls = classes();
    let mut last_procs = None::<Instant>;
    loop {
        let now = s.start.elapsed().as_millis() as u64;
        let dash = now < s.dash_until.load(Ordering::Relaxed);
        let batt = dash || now < s.bat_until.load(Ordering::Relaxed);
        let procs = now < s.procs_until.load(Ordering::Relaxed);
        if !dash { pdh = None; }
        if !batt && !procs {
            // nothing on screen: release PDH (its query keeps provider handles) and sleep until woken
            pdh = None;
            std::thread::park();
            continue;
        }
        let mut live = s.live.lock().unwrap().clone();
        if dash {
            if pdh.is_none() { pdh = Pdh::new(); std::thread::sleep(Duration::from_millis(250)); }
            if let Some(p) = &pdh {
                unsafe { let _ = PdhCollectQueryData(p.q); }
                let mut cores: Vec<Core> = vec![Core::default(); cls.len().max(1)];
                let mut put = |c: Option<PDH_HCOUNTER>, f: &mut dyn FnMut(&mut Core, f64)| {
                    if let Some(c) = c { for (n, v) in Pdh::array(c) { if let Some(i) = core_index(&n) { if i < cores.len() { f(&mut cores[i], v); } } } }
                };
                put(p.util, &mut |c, v| c.load = v.clamp(0.0, 100.0) as f32);
                let mut perf: Vec<Option<f32>> = vec![None; cores.len()];
                if let Some(c) = p.perf { for (n, v) in Pdh::array(c) { if let Some(e) = core_index(&n).and_then(|i| perf.get_mut(i)) { *e = Some(v as f32); } } }
                for ((c, (max, current)), perf) in cores.iter_mut().zip(rated_speeds(cls.len())).zip(perf) {
                    c.mhz = crate::pure::speed::mhz_now(max, current, perf);
                }
                for (i, c) in cores.iter_mut().enumerate() { c.class = cls.get(i).copied().unwrap_or(0); }
                live.total = cores.iter().map(|c| c.load).sum::<f32>() / cores.len() as f32;
                live.cores = cores;
                if let Some(g) = p.gpu {
                    let mut by: Vec<(String, f32)> = vec![];
                    for (n, v) in Pdh::array(g) {
                        let ty = n.rsplit("engtype_").next().unwrap_or("").to_string();
                        match by.iter_mut().find(|e| e.0 == ty) { Some(e) => e.1 += v as f32, None => by.push((ty, v as f32)) }
                    }
                    for e in &mut by { e.1 = e.1.min(100.0); }
                    by.sort_by(|a, b| b.1.total_cmp(&a.1));
                    live.gpu = by;
                }
            }
        }
        if batt {
            if bat.is_none() { bat = Battery::open(); }
            let mut m = windows::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: std::mem::size_of::<windows::Win32::System::SystemInformation::MEMORYSTATUSEX>() as u32, ..Default::default() };
            if unsafe { windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut m) }.is_ok() {
                live.ram_total = m.ullTotalPhys;
                live.ram_used = m.ullTotalPhys - m.ullAvailPhys;
            }
            live.battery = bat.as_ref().and_then(|b| b.now());
            // the battery's handle can go stale (standby, battery driver restart): open it again next time
            if live.battery.is_none() { bat = None; }
        }
        if procs && last_procs.is_none_or(|t| t.elapsed() >= Duration::from_millis(1900)) {
            live.procs = sampler.snapshot();
            last_procs = Some(Instant::now());
        }
        live.sampled = true;
        *s.live.lock().unwrap() = live;
        ctx.request_repaint();
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Current RAM in use (bytes) and total (for measurements outside the dashboard).
pub fn ram() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys) } else { (0, 0) }
}

/// Whole-system CPU % averaged over `secs` (GetSystemTimes deltas). Blocking.
pub fn idle_cpu(secs: u64) -> f32 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetSystemTimes;
    let t = || {
        let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)); }
        let f = |x: FILETIME| (x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64;
        (f(i), f(k) + f(u))
    };
    let (i0, b0) = t();
    std::thread::sleep(Duration::from_secs(secs));
    let (i1, b1) = t();
    let busy = (b1 - b0).saturating_sub(i1 - i0) as f32;
    (busy / (b1 - b0).max(1) as f32 * 100.0).clamp(0.0, 100.0)
}
