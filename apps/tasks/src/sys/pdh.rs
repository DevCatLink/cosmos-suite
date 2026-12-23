//! Performance counters (PDH). Two queries so the expensive one only runs when needed:
//!  - `Light`: core speed (% Processor Performance), the disk, and the memory
//!    lists (standby, modified). Single-instance counters, cheap.
//!  - `Gpu`: "\GPU Engine(*)\Utilization Percentage" for every engine of every process. The instance
//!    name carries the pid and engine type ("pid_1234_luid_…_eng_0_engtype_3D"), which gives both the
//!    per-process GPU % (busiest engine, like Task Manager) and the GPU's 3D / video decode / video
//!    encode totals. PDH re-enumerates the instances on each collect, so this is sampled every 2 s.

use std::collections::HashMap;

use super::npu::{self, Chip};

use windows::Win32::System::Performance::*;
use windows::core::{HSTRING, PCWSTR};

/// Doubles, not capped at 100 (utility counters may exceed 100 % under boost; PDH_FMT_NOCAP100 = 0x8000).
const FMT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);

struct Query { q: PDH_HQUERY }

impl Drop for Query { fn drop(&mut self) { unsafe { let _ = PdhCloseQuery(self.q); } } }

impl Query {
    fn open() -> Option<Self> {
        let mut q = PDH_HQUERY::default();
        (unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) } == 0).then_some(Query { q })
    }
    fn add(&self, path: &str) -> Option<PDH_HCOUNTER> {
        let mut c = PDH_HCOUNTER::default();
        (unsafe { PdhAddEnglishCounterW(self.q, &HSTRING::from(path), 0, &mut c) } == 0).then_some(c)
    }
    fn collect(&self) { unsafe { let _ = PdhCollectQueryData(self.q); } }
}

fn value(c: Option<PDH_HCOUNTER>) -> f64 {
    let Some(c) = c else { return 0.0 };
    let mut v = PDH_FMT_COUNTERVALUE::default();
    if unsafe { PdhGetFormattedCounterValue(c, FMT, None, &mut v) } != 0 { return 0.0; }
    unsafe { v.Anonymous.doubleValue }
}

/// (instance name, value) pairs of a wildcard counter; `buf` is reused between calls.
fn array(c: PDH_HCOUNTER, buf: &mut Vec<u64>, mut f: impl FnMut(&str, f64)) {
    unsafe {
        let (mut size, mut count) = (0u32, 0u32);
        let _ = PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, None);
        if size == 0 { return; }
        if buf.len() * 8 < size as usize { buf.resize(size as usize / 8 + 1, 0); }
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        if PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, Some(items)) != 0 { return; }
        for i in std::slice::from_raw_parts(items, count as usize) {
            if i.FmtValue.CStatus > 1 { continue; } // 0 = valid, 1 = valid and new
            if let Ok(n) = i.szName.to_string() { f(&n, i.FmtValue.Anonymous.doubleValue); }
        }
    }
}

/// "0,5" → core 5 (group 0); "_Total" and "0,_Total" are skipped.
fn core_index(name: &str) -> Option<usize> { name.split_once(',')?.1.parse().ok() }

#[derive(Clone, Debug, Default)]
pub struct LightValues {
    /// Per core: % Processor Performance.
    pub perf: Vec<f32>,
    pub disk_read: f32,
    pub disk_write: f32,
    /// % of time the disk was busy.
    pub disk_busy: f32,
    pub disk_queue: f32,
    pub standby: u64,
    pub modified: u64,
}

pub struct Light {
    q: Query,
    perf: Option<PDH_HCOUNTER>,
    read: Option<PDH_HCOUNTER>,
    write: Option<PDH_HCOUNTER>,
    idle: Option<PDH_HCOUNTER>,
    queue: Option<PDH_HCOUNTER>,
    standby: [Option<PDH_HCOUNTER>; 3],
    modified: Option<PDH_HCOUNTER>,
    buf: Vec<u64>,
}

impl Light {
    pub fn new() -> Option<Self> {
        let q = Query::open()?;
        let l = Light {
            perf: q.add(r"\Processor Information(*)\% Processor Performance"),
            read: q.add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
            write: q.add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            idle: q.add(r"\PhysicalDisk(_Total)\% Idle Time"),
            queue: q.add(r"\PhysicalDisk(_Total)\Avg. Disk Queue Length"),
            standby: [q.add(r"\Memory\Standby Cache Core Bytes"), q.add(r"\Memory\Standby Cache Normal Priority Bytes"), q.add(r"\Memory\Standby Cache Reserve Bytes")],
            modified: q.add(r"\Memory\Modified Page List Bytes"),
            q,
            buf: vec![],
        };
        l.q.collect(); // rate counters need two samples
        Some(l)
    }

    pub fn sample(&mut self) -> LightValues {
        self.q.collect();
        let mut v = LightValues::default();
        if let Some(c) = self.perf {
            array(c, &mut self.buf, |n, x| if let Some(i) = core_index(n) {
                if v.perf.len() <= i { v.perf.resize(i + 1, 0.0); }
                v.perf[i] = x as f32;
            });
        }
        v.disk_read = value(self.read) as f32;
        v.disk_write = value(self.write) as f32;
        v.disk_busy = if self.idle.is_some() { (100.0 - value(self.idle) as f32).clamp(0.0, 100.0) } else { 0.0 };
        v.disk_queue = value(self.queue) as f32;
        v.standby = self.standby.iter().map(|&c| value(c) as u64).sum();
        v.modified = value(self.modified) as u64;
        v
    }
}

#[derive(Clone, Debug, Default)]
pub struct GpuValues {
    /// pid → GPU % (busiest engine of that process).
    pub by_pid: HashMap<u32, f32>,
    /// pid → AI chip %.
    pub npu_by_pid: HashMap<u32, f32>,
    /// Engine type ("3D", "VideoDecode", "VideoEncode", "Compute", "Copy", …) → % busy.
    pub engines: Vec<(String, f32)>,
    pub shared_mem: u64,
    pub dedicated_mem: u64,
    /// None on a PC without an AI chip.
    pub npu: Option<Npu>,
}

#[derive(Clone, Debug, Default)]
pub struct Npu {
    pub name: String,
    /// Busiest engine, %.
    pub load: f32,
    /// Memory in use by it, shared with Windows and its own.
    pub mem: u64,
}

pub struct Gpu {
    q: Query,
    engine: Option<PDH_HCOUNTER>,
    shared: Option<PDH_HCOUNTER>,
    dedicated: Option<PDH_HCOUNTER>,
    buf: Vec<u64>,
    chips: Vec<Chip>,
    tick: u32,
}

impl Gpu {
    pub fn new() -> Option<Self> {
        let q = Query::open()?;
        let g = Gpu {
            engine: q.add(r"\GPU Engine(*)\Utilization Percentage"),
            shared: q.add(r"\GPU Adapter Memory(*)\Shared Usage"),
            dedicated: q.add(r"\GPU Adapter Memory(*)\Dedicated Usage"),
            q,
            buf: vec![],
            chips: vec![],
            tick: 0,
        };
        g.engine?;
        g.q.collect();
        Some(g)
    }

    pub fn sample(&mut self) -> GpuValues {
        // the first time, then once a minute: a restarted driver gives the chip a new id
        if self.tick.is_multiple_of(30) { self.chips = npu::chips(); }
        self.tick = self.tick.wrapping_add(1);
        self.q.collect();
        let mut v = GpuValues { npu: self.chips.first().map(|c| Npu { name: c.name.clone(), ..Default::default() }), ..Default::default() };
        let mut list = vec![];
        if let Some(c) = self.engine { array(c, &mut self.buf, |n, x| list.push((n.to_string(), x as f32))); }
        tally(&list, &self.chips, &mut v);
        for (c, own) in [(self.shared, false), (self.dedicated, true)] {
            let Some(c) = c else { continue };
            array(c, &mut self.buf, |n, x| match (&mut v.npu, is_npu(n, &self.chips)) {
                (Some(npu), true) => npu.mem += x as u64,
                _ => if own { v.dedicated_mem += x as u64 } else { v.shared_mem += x as u64 },
            });
        }
        v
    }
}

/// Does this counter ("…luid_0x00000000_0x0000D1B1_phys_0…") belong to an AI chip?
fn is_npu(instance: &str, chips: &[Chip]) -> bool {
    !chips.is_empty() && instance.find("luid_").is_some_and(|i| { let l = instance[i + 5..].to_ascii_lowercase(); chips.iter().any(|c| l.starts_with(&c.luid)) })
}

/// Sort the engine counters ("pid_12_luid_0x0_0xD1B1_phys_0_eng_3_engtype_3D" → %) the way Task
/// Manager does: an engine's load is the sum over all processes, a chip's or a process's load is its
/// busiest engine. AI chip and graphics are kept apart.
fn tally(list: &[(String, f32)], chips: &[Chip], v: &mut GpuValues) {
    // engine → (type, AI chip?, %)
    let mut engines: HashMap<&str, (&str, bool, f32)> = HashMap::new();
    for (n, x) in list {
        let Some((pid, rest)) = n.strip_prefix("pid_").and_then(|s| s.split_once('_')) else { continue };
        let ty = rest.rsplit_once("engtype_").map(|t| t.1).unwrap_or("");
        let npu = engines.entry(rest).or_insert_with(|| (ty, is_npu(rest, chips), 0.0));
        npu.2 += x;
        let e = if npu.1 { &mut v.npu_by_pid } else { &mut v.by_pid }.entry(pid.parse().unwrap_or(0)).or_default();
        *e = e.max(x.min(100.0));
    }
    for (ty, npu, x) in engines.into_values() {
        let x = x.min(100.0);
        if npu { if let Some(n) = &mut v.npu { n.load = n.load.max(x); } continue; }
        match v.engines.iter_mut().find(|e| e.0 == ty) { Some(e) => e.1 = e.1.max(x), None => v.engines.push((ty.to_string(), x)) }
    }
    v.engines.sort_by(|a, b| a.0.cmp(&b.0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphics_and_ai_chip_apart() {
        let e = |pid: u32, l: &str, eng: u32, ty: &str, x: f32| (format!("pid_{pid}_luid_0x00000000_{l}_phys_0_eng_{eng}_engtype_{ty}"), x);
        let list = [e(1, "0x0000D1B1", 0, "3D", 20.0), e(2, "0x0000D1B1", 0, "3D", 15.0), e(1, "0x0000D1B1", 5, "VideoDecode", 30.0),
            e(1, "0x0000D1B1", 7, "VideoDecode", 10.0), e(3, "0x0000AAAA", 0, "Compute", 60.0), e(4, "0x0000AAAA", 0, "Compute", 55.0)];
        let chips = [Chip { luid: "0x00000000_0x0000aaaa".into(), name: "NPU".into() }];
        let mut v = GpuValues { npu: Some(Npu::default()), ..Default::default() };
        tally(&list, &chips, &mut v);
        assert_eq!(v.engines, [("3D".to_string(), 35.0), ("VideoDecode".to_string(), 30.0)]);
        assert_eq!((v.by_pid[&1], v.by_pid[&2], v.by_pid.get(&3)), (30.0, 15.0, None));
        assert_eq!((v.npu_by_pid[&3], v.npu.unwrap().load), (60.0, 100.0));
        // without an AI chip everything is graphics
        let mut v = GpuValues::default();
        tally(&list, &[], &mut v);
        assert_eq!((v.by_pid[&3], v.engines.len(), v.npu_by_pid.len()), (60.0, 3, 0));
        assert!(is_npu("luid_0x00000000_0x0000AAAA_phys_0", &chips) && !is_npu("luid_0x00000000_0x0000D1B1_phys_0", &chips));
    }
}
