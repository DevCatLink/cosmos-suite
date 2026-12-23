//! The sampling thread. While the window is visible it takes one sample per second: processes
//! (one kernel call), cores, memory, disk, network, battery, and every 2 s the GPU engines. Each
//! sample is published as an immutable `Arc<Snapshot>` the UI just reads. When the window is
//! minimised or hidden the thread parks (0 % CPU, no timers) until the window shows again.
//!
//! QoS: while Cosmos Tasks is focused the thread runs at normal QoS (fast cores, so a tick costs
//! as little wall time as possible); unfocused it switches to EcoQoS (efficiency cores if there are any, low clocks).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ring::Ring;
use crate::sys::battery::{self, Battery};
use crate::sys::procs::{self, Group2, Proc};
use crate::sys::{cpu, net, pdh};

#[derive(Clone, Debug, Default)]
pub struct Mem {
    pub total: u64,
    pub used: u64,
    pub commit: u64,
    pub commit_limit: u64,
    /// Size of the Memory Compression store (its working set).
    pub compressed: u64,
    pub standby: u64,
    pub modified: u64,
    pub page: u64,
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub cpu: Ring,
    pub big: Ring,
    pub little: Ring,
    pub big_mhz: Ring,
    pub little_mhz: Ring,
    /// 1 when throttling was detected that second.
    pub throttle: Ring,
    pub cores: Vec<Ring>,
    pub mem: Ring,
    pub commit: Ring,
    pub compressed: Ring,
    pub faults: Ring,
    pub gpu_3d: Ring,
    pub gpu_decode: Ring,
    pub gpu_encode: Ring,
    /// AI chip, % (stays 0 without one).
    pub npu: Ring,
    pub disk_read: Ring,
    pub disk_write: Ring,
    pub disk_busy: Ring,
    pub disk_queue: Ring,
    /// adapter name → (receive, send) bytes/s
    pub net: Vec<(String, Ring, Ring)>,
    /// Battery power in W (+ charging, − discharging).
    pub battery_w: Ring,
}

/// Stopwatch for the readings of one sample.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Parts { #[serde(skip)] at: Instant, #[serde(flatten)] ms: std::collections::BTreeMap<&'static str, f32> }
impl Default for Parts { fn default() -> Self { Parts { at: Instant::now(), ms: Default::default() } } }
impl Parts {
    /// Everything since the last call was `name`.
    fn done(&mut self, name: &'static str) {
        let now = Instant::now();
        *self.ms.entry(name).or_default() += now.duration_since(self.at).as_secs_f32() * 1000.0;
        self.at = now;
    }
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub procs: Vec<Proc>,
    pub groups: Vec<Group2>,
    pub cpu: cpu::Cpu,
    pub light: pdh::LightValues,
    pub gpu: pdh::GpuValues,
    pub mem: Mem,
    pub hard_faults: f32,
    pub adapters: Vec<net::Adapter>,
    pub battery: Option<battery::Now>,
    pub battery_info: Option<battery::Info>,
    pub hist: History,
    /// Timed process-list core (kernel call + deltas), whole sample, GPU part (ms).
    pub list_ms: f32,
    pub sample_ms: f32,
    /// Where `sample_ms` went: (reading, ms), for the performance log.
    pub parts: Parts,
    pub gpu_ms: f32,
    pub threads: usize,
    pub handles: u64,
    pub uptime_s: u64,
}

struct Shared {
    snap: Mutex<Arc<Snapshot>>,
    visible: AtomicBool,
    focused: AtomicBool,
    want_conns: AtomicBool,
    thread: Mutex<Option<std::thread::Thread>>,
}

#[derive(Clone)]
pub struct Monitor(Arc<Shared>);

impl Monitor {
    pub fn new(ctx: egui::Context) -> Self {
        let s = Arc::new(Shared {
            snap: Mutex::new(Arc::new(Snapshot::default())), visible: AtomicBool::new(true), focused: AtomicBool::new(true),
            want_conns: AtomicBool::new(true), thread: Mutex::new(None),
        });
        let s2 = s.clone();
        if let Ok(h) = std::thread::Builder::new().name("sampler".into()).spawn(move || run(s2, ctx)) {
            *s.thread.lock().unwrap() = Some(h.thread().clone());
        }
        Monitor(s)
    }

    pub fn snap(&self) -> Arc<Snapshot> { self.0.snap.lock().unwrap().clone() }

    /// Window shown/hidden: hidden parks the thread.
    pub fn set_visible(&self, v: bool) {
        if self.0.visible.swap(v, Ordering::Relaxed) != v && v { self.wake(); }
    }
    pub fn set_focused(&self, f: bool) { self.0.focused.store(f, Ordering::Relaxed); }
    /// Per-process TCP connection counts are only gathered while the process list is on screen.
    pub fn want_conns(&self, w: bool) { self.0.want_conns.store(w, Ordering::Relaxed); }

    fn wake(&self) { if let Some(t) = &*self.0.thread.lock().unwrap() { t.unpark(); } }
}

fn set_eco(on: bool) {
    use windows::Win32::System::Threading::*;
    let s = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    unsafe {
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &s as *const _ as _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
    }
}

/// Make the calling (UI) thread EcoQoS when unfocused, normal when focused.
pub fn ui_thread_eco(on: bool) { set_eco(on); }

fn memory(m: &mut Mem) {
    use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
    use windows::Win32::System::SystemInformation::*;
    let mut s = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut s) }.is_ok() { m.total = s.ullTotalPhys; m.used = s.ullTotalPhys - s.ullAvailPhys; }
    let mut p = PERFORMANCE_INFORMATION::default();
    if unsafe { GetPerformanceInfo(&mut p, std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32) }.is_ok() {
        m.page = p.PageSize as u64;
        m.commit = p.CommitTotal as u64 * m.page;
        m.commit_limit = p.CommitLimit as u64 * m.page;
    }
}

fn run(s: Arc<Shared>, ctx: egui::Context) {
    let mut sampler = procs::Sampler::new();
    let mut cpus = cpu::Sampler::new();
    // PDH queries are opened after the first sample is published (the GPU one can take a few
    // hundred ms to enumerate its instances), so the process list shows up at once
    let mut light: Option<pdh::Light> = None;
    let mut gpu: Option<pdh::Gpu> = None;
    let mut rates = net::Rates::new();
    let bat = Battery::open();
    let mut bat_info: Option<battery::Info> = None;
    let mut hist = History::default();
    let mut gpu_vals = pdh::GpuValues::default();
    let mut gpu_ms = 0.0;
    let mut conns: HashMap<u32, u16> = HashMap::new();
    let mut seq = 0u64;
    let mut eco: Option<bool> = None;
    loop {
        if !s.visible.load(Ordering::Relaxed) {
            sampler.rest();
            std::thread::park();
            continue;
        }
        let want_eco = !s.focused.load(Ordering::Relaxed);
        if eco != Some(want_eco) { set_eco(want_eco); eco = Some(want_eco); }
        let t0 = Instant::now();
        seq += 1;
        let mut parts = Parts::default();

        if seq % 2 == 1
            && let Some(g) = &mut gpu { let t = Instant::now(); gpu_vals = g.sample(); gpu_ms = t.elapsed().as_secs_f32() * 1000.0; }
        parts.done("gpu");
        if s.want_conns.load(Ordering::Relaxed) && seq % 5 == 1 { conns = net::connections(); }
        parts.done("connections");
        let (procs, list_ms) = sampler.sample(&gpu_vals, &conns);
        parts.done("processes");
        let lv = light.as_mut().map(|l| l.sample()).unwrap_or_default();
        parts.done("counters");
        let c = cpus.sample(&lv.perf);
        parts.done("cores");
        let mut mem = Mem::default();
        memory(&mut mem);
        mem.compressed = procs.iter().find(|p| p.name.eq_ignore_ascii_case("MemCompression") || p.name.eq_ignore_ascii_case("Memory Compression")).map(|p| p.private_ws).unwrap_or(0);
        mem.standby = lv.standby;
        mem.modified = lv.modified;
        let faults: f32 = procs.iter().map(|p| p.hard_faults).sum();
        parts.done("memory");
        let adapters = rates.sample();
        parts.done("network");
        let battery = bat.as_ref().and_then(|b| b.now());
        if bat_info.is_none() || seq.is_multiple_of(600) { bat_info = bat.as_ref().map(|b| b.info()); }

        parts.done("battery");

        // history
        hist.cpu.push(c.total);
        hist.big.push(c.big_load);
        hist.little.push(c.little_load);
        hist.big_mhz.push(c.big_mhz);
        hist.little_mhz.push(c.little_mhz);
        hist.throttle.push(if c.throttling { 1.0 } else { 0.0 });
        if hist.cores.len() != c.cores.len() { hist.cores = vec![Ring::default(); c.cores.len()]; }
        for (r, k) in hist.cores.iter_mut().zip(&c.cores) { r.push(k.load); }
        hist.mem.push(mem.used as f32);
        hist.commit.push(mem.commit as f32);
        hist.compressed.push(mem.compressed as f32);
        hist.faults.push(faults);
        let eng = |n: &str| gpu_vals.engines.iter().filter(|e| e.0.eq_ignore_ascii_case(n)).map(|e| e.1).fold(0.0, f32::max);
        hist.gpu_3d.push(eng("3D"));
        hist.gpu_decode.push(eng("VideoDecode"));
        hist.gpu_encode.push(eng("VideoEncode"));
        hist.npu.push(gpu_vals.npu.as_ref().map(|n| n.load).unwrap_or(0.0));
        hist.disk_read.push(lv.disk_read);
        hist.disk_write.push(lv.disk_write);
        hist.disk_busy.push(lv.disk_busy);
        hist.disk_queue.push(lv.disk_queue);
        hist.net.retain(|(n, _, _)| adapters.iter().any(|a| &a.name == n));
        for a in &adapters {
            match hist.net.iter_mut().find(|(n, _, _)| n == &a.name) {
                Some((_, rx, tx)) => { rx.push(a.rx); tx.push(a.tx); }
                None => { let (mut rx, mut tx) = (Ring::default(), Ring::default()); rx.push(a.rx); tx.push(a.tx); hist.net.push((a.name.clone(), rx, tx)); }
            }
        }
        hist.battery_w.push(battery.and_then(|b| b.rate_mw).map(|r| r as f32 / 1000.0).unwrap_or(0.0));

        let groups = procs::groups(&procs);
        let snap = Snapshot {
            threads: procs.iter().map(|p| p.threads as usize).sum(),
            handles: procs.iter().map(|p| p.handles as u64).sum(),
            groups,
            procs,
            cpu: c,
            light: lv,
            gpu: gpu_vals.clone(),
            mem,
            hard_faults: faults,
            adapters,
            battery,
            battery_info: bat_info.clone(),
            hist: hist.clone(),
            list_ms,
            parts,
            sample_ms: t0.elapsed().as_secs_f32() * 1000.0,
            gpu_ms,
            uptime_s: unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000,
        };
        *s.snap.lock().unwrap() = Arc::new(snap);
        if s.visible.load(Ordering::Relaxed) { ctx.request_repaint(); }
        if seq == 1 { light = pdh::Light::new(); gpu = pdh::Gpu::new(); }
        let spent = t0.elapsed();
        std::thread::sleep(Duration::from_secs(1).saturating_sub(spent).max(Duration::from_millis(200)));
    }
}
