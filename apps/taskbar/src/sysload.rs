//! How busy the PC is, for the Now Bar's "Performance" item: processor, memory, graphics, AI chip,
//! battery power and temperature, all without administrator rights.
//!
//! A worker measures only what is on screen right now (`want`), every 2 s for the bar and every
//! second for the open card, under EcoQoS; with nothing to show it sleeps until it is asked again.
//! Graphics, AI chip and temperature come from performance counters, which cost far more than the
//! rest, so they run only while one of them is shown.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::Performance::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{GUID, HSTRING, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Cpu, Memory, Graphics, Npu, Power, Temperature }

pub const KINDS: usize = 6;

impl Kind {
    pub const ALL: [Kind; KINDS] = [Kind::Cpu, Kind::Memory, Kind::Graphics, Kind::Npu, Kind::Power, Kind::Temperature];
    /// Name in the settings file.
    pub fn id(self) -> &'static str { match self { Kind::Cpu => "cpu", Kind::Memory => "memory", Kind::Graphics => "graphics", Kind::Npu => "npu", Kind::Power => "power", Kind::Temperature => "temperature" } }
    pub fn of(id: &str) -> Option<Kind> { Kind::ALL.into_iter().find(|k| k.id() == id) }
    pub fn name(self) -> &'static str { match self { Kind::Cpu => "Processor", Kind::Memory => "Memory", Kind::Graphics => "Graphics", Kind::Npu => "AI chip", Kind::Power => "Battery", Kind::Temperature => "Temperature" } }
    /// On the bar.
    pub fn short(self) -> &'static str { match self { Kind::Cpu => "CPU", Kind::Memory => "RAM", Kind::Graphics => "GPU", Kind::Npu => "NPU", Kind::Power => "Power", Kind::Temperature => "Temp" } }
    fn bit(self) -> u8 { 1 << self as u8 }
    pub fn text(self, v: Option<f32>) -> String {
        let Some(v) = v else { return "–".into() };
        match self {
            Kind::Power => if v > 0.05 { format!("+{v:.1} W") } else { format!("{:.1} W", v.abs()) },
            Kind::Temperature => format!("{v:.0} °C"),
            _ => format!("{v:.0} %"),
        }
    }
    /// The longest `text`, so that the pill keeps its width while the numbers change.
    pub fn widest(self) -> &'static str { match self { Kind::Power => "+88.8 W", Kind::Temperature => "88 °C", _ => "100 %" } }
    /// Value → 0–1 for the ring and the graph; `top` = the highest value of the graph's minute.
    pub fn part(self, v: f32, top: f32) -> f32 {
        match self {
            Kind::Power => v.abs() / top.abs().max(10.0),
            Kind::Temperature => (v - 20.0) / 80.0,
            _ => v / 100.0,
        }.clamp(0.0, 1.0)
    }
    pub fn high(self, v: f32) -> bool { match self { Kind::Power => false, Kind::Temperature => v >= 90.0, _ => v >= 90.0 } }
}

/// The set of values someone wants to see.
pub fn mask(kinds: &[Kind]) -> u8 { kinds.iter().fold(0, |m, k| m | k.bit()) }
pub const EVERYTHING: u8 = (1 << KINDS) - 1;

/// The graph's length.
pub const SPAN: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Default)]
pub struct Load {
    /// (measured at, value), oldest first; one list per `Kind`.
    pub history: [VecDeque<(Instant, f32)>; KINDS],
    pub memory_gb: (f32, f32),
    /// This PC has it at all (else its tile isn't shown).
    pub has: [bool; KINDS],
}

impl Load {
    /// The newest value; None when the measurements after it no longer had one. (After a pause the
    /// last numbers stay until the new ones are here, so nothing flickers.)
    pub fn now(&self, k: Kind) -> Option<f32> {
        let last = self.history.iter().filter_map(|h| h.back()).map(|v| v.0).max()?;
        self.history[k as usize].back().filter(|v| last.duration_since(v.0) < Duration::from_secs(6)).map(|v| v.1)
    }
    fn push(&mut self, k: Kind, v: f32) {
        let h = &mut self.history[k as usize];
        while h.front().is_some_and(|x| x.0.elapsed() > SPAN + Duration::from_secs(4)) { h.pop_front(); }
        h.push_back((Instant::now(), v));
    }
}

/// What the item on the Now Bar shows.
#[derive(Clone, Debug)]
pub struct Item { pub load: Arc<Load>, pub pins: Vec<Kind> }
impl PartialEq for Item { fn eq(&self, o: &Self) -> bool { Arc::ptr_eq(&self.load, &o.load) && self.pins == o.pins } }

struct Shared { bar: u8, card: bool, started: bool, target: (isize, u32), load: Arc<Load> }
static S: Mutex<Option<Shared>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
fn shared() -> MutexGuard<'static, Option<Shared>> { S.lock().unwrap_or_else(|e| e.into_inner()) }

/// Call once: `msg` is posted to `hwnd` when there are new numbers to draw.
pub fn init(hwnd: HWND, msg: u32) {
    let has = [true, true, true, false, false, false];
    *shared() = Some(Shared { bar: 0, card: false, started: false, target: (hwnd.0 as isize, msg), load: Arc::new(Load { has, ..Default::default() }) });
}

pub fn load() -> Arc<Load> { shared().as_ref().map(|s| s.load.clone()).unwrap_or_default() }

/// The values (see `mask`) the bar shows right now; 0 = none.
pub fn bar(m: u8) { change(|s| std::mem::replace(&mut s.bar, m) != m) }
/// The card is open and shows everything.
pub fn card(open: bool) { change(|s| std::mem::replace(&mut s.card, open) != open) }

fn change(f: impl FnOnce(&mut Shared) -> bool) {
    let mut g = shared();
    let Some(s) = g.as_mut() else { return };
    if !f(s) { return; }
    if !s.started && (s.bar != 0 || s.card) {
        s.started = true;
        std::thread::Builder::new().name("sysload".into()).spawn(work).ok();
    }
    WAKE.notify_all();
}

fn work() {
    crate::power::eco_thread();
    let mut cpu: Option<(u64, u64)> = None;
    let mut counters: Option<Counters> = None;
    let mut gpus: Option<Adapters> = None;
    let (mut gpus_again, mut heat_again) = (Retry::new(), Retry::new());
    let mut heat: Option<f32> = None;
    let mut told: Vec<String> = Vec::new();
    loop {
        // sleep until something is to be shown
        let (want, open, target) = {
            let mut g = shared();
            loop {
                let s = g.as_ref().unwrap();
                if s.card || s.bar != 0 { break (if s.card { EVERYTHING } else { s.bar }, s.card, s.target); }
                (cpu, counters, heat) = (None, None, None); // an old total would average over the whole pause
                told.clear();
                g = WAKE.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        let on = |k: Kind| want & k.bit() != 0;
        let mut new: Vec<(Kind, f32)> = Vec::new();
        let now = cpu_times();
        let first = cpu.is_none();
        if let (Some(a), Some(b)) = (cpu, now) && let Some(p) = busy(a, b) { new.push((Kind::Cpu, p)); }
        cpu = now;
        let mem = memory();
        if let Some((used, total)) = mem { new.push((Kind::Memory, used / total * 100.0)); }
        let battery = battery_power();
        if let Some(Some(w)) = battery { new.push((Kind::Power, w)); }
        // the dear ones only while they are looked at
        if on(Kind::Graphics) || on(Kind::Npu) || on(Kind::Temperature) {
            if gpus.as_ref().is_none_or(|g| g.npu.is_empty() && gpus_again.due()) { gpus = Some(adapters()); }
            let gpus = gpus.get_or_insert_default();
            match &mut counters {
                Some(c) => {
                    let (g, n, t) = c.sample(gpus);
                    new.extend(g.map(|v| (Kind::Graphics, v)));
                    if !gpus.npu.is_empty() { new.push((Kind::Npu, n.unwrap_or(0.0))); }
                    // the sensors jump by 10 degrees within seconds: eased
                    heat = t.map(|v| heat.map_or(v, |h: f32| h + (v - h) * 0.4));
                    new.extend(heat.map(|v| (Kind::Temperature, v)));
                    if t.is_none() && heat_again.due() { counters = Counters::new(); }
                }
                None => counters = Counters::new(),
            }
        } else { counters = None; }
        {
            let mut g = shared();
            let s = g.as_mut().unwrap();
            let mut l = (*s.load).clone();
            for (k, v) in &new { l.push(*k, *v); l.has[*k as usize] = true; }
            if let Some(m) = mem { l.memory_gb = m; }
            if battery.is_some() { l.has[Kind::Power as usize] = true; }
            s.load = Arc::new(l);
        }
        // the bar is drawn again only when one of its numbers reads differently
        let reads: Vec<String> = new.iter().filter(|(k, _)| on(*k)).map(|(k, v)| k.text(Some(*v))).collect();
        if open || reads != told {
            told = reads;
            unsafe { let _ = PostMessageW(Some(HWND(target.0 as _)), target.1, WPARAM(0), LPARAM(0)); }
        }
        // (a rate needs two readings: the second comes soon after the first)
        let wait = Duration::from_millis(if first { 350 } else if open { 1000 } else { 2000 });
        let end = Instant::now() + wait;
        let mut g = shared();
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let s = g.as_ref().unwrap();
            // opened, closed or other values: at once, except that a pause ends the wait above
            if left.is_zero() || s.card != open || (!s.card && s.bar != want) { break; }
            g = WAKE.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

/// (idle, total) of all processors in 100 ns.
fn cpu_times() -> Option<(u64, u64)> {
    let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { windows::Win32::System::Threading::GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).ok()?; }
    let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Some((f(i), f(k) + f(u))) // kernel time contains the idle time
}

/// % busy between two readings; None when no time has passed.
fn busy(a: (u64, u64), b: (u64, u64)) -> Option<f32> {
    let (idle, all) = (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1));
    (all > 0).then(|| (100.0 - idle as f32 / all as f32 * 100.0).clamp(0.0, 100.0))
}

/// (used, total) in GB.
fn memory() -> Option<(f32, f32)> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m).ok()?; }
    let gb = |b: u64| b as f32 / 1_073_741_824.0;
    (m.ullTotalPhys > 0).then(|| (gb(m.ullTotalPhys - m.ullAvailPhys), gb(m.ullTotalPhys)))
}

/// Watts into (+) or out of (-) the battery; Some(None) = a battery that doesn't tell, None = no battery.
fn battery_power() -> Option<Option<f32>> {
    use windows::Win32::System::Power::{CallNtPowerInformation, SYSTEM_BATTERY_STATE, SystemBatteryState};
    let mut b = SYSTEM_BATTERY_STATE::default();
    let r = unsafe { CallNtPowerInformation(SystemBatteryState, None, 0, Some(&mut b as *mut _ as _), std::mem::size_of::<SYSTEM_BATTERY_STATE>() as u32) };
    if r.is_err() || b.BatteryPresent == 0 { return None; }
    Some(watts(b.Rate, b.Discharging != 0))
}

/// Windows' rate in mW: signed, 0x80000000 = unknown. Some drivers leave the sign out.
fn watts(rate: u32, discharging: bool) -> Option<f32> {
    if rate == 0x8000_0000 { return None; }
    let w = rate as i32 as f32 / 1000.0;
    (w.abs() < 500.0).then(|| if discharging { -w.abs() } else { w })
}

/// Adapter ids as the counters write them ("0x00000000_0x0000d1b1"); they change with every start.
#[derive(Default)]
struct Adapters { npu: Vec<String>, software: Vec<String> }

fn adapters() -> Adapters {
    use windows::Win32::Graphics::DXCore::*;
    const NPU: GUID = GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe8c3b58ed); // DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU
    const GRAPHICS: GUID = GUID::from_u128(0x0c9ece4d_2f6e_4f01_8c96_e89e331b47b1); // DXCORE_ADAPTER_ATTRIBUTE_D3D12_GRAPHICS
    let list = |kind: GUID, software: bool| -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let Ok(f) = DXCoreCreateAdapterFactory::<IDXCoreAdapterFactory>() else { return out };
            let Ok(l) = f.CreateAdapterList::<IDXCoreAdapterList>(&[kind]) else { return out };
            for i in 0..l.GetAdapterCount() {
                let Ok(a) = l.GetAdapter::<IDXCoreAdapter>(i) else { continue };
                let mut hardware = true;
                let _ = a.GetProperty(IsHardware, 1, &mut hardware as *mut _ as _);
                if software == hardware { continue; }
                let mut id = windows::Win32::Foundation::LUID::default();
                if a.GetProperty(InstanceLuid, std::mem::size_of_val(&id), &mut id as *mut _ as _).is_ok() { out.push(format!("0x{:08x}_0x{:08x}", id.HighPart, id.LowPart)); }
            }
        }
        out
    };
    Adapters { npu: list(NPU, false), software: list(GRAPHICS, true) }
}

/// Right after sign-in Windows doesn't have everything ready yet: ask again now and then, but not
/// for ever where a PC simply has no AI chip or sensor.
struct Retry { at: Instant, left: u8 }

impl Retry {
    fn new() -> Self { Retry { at: Instant::now(), left: 8 } }
    fn due(&mut self) -> bool {
        if self.left == 0 || self.at.elapsed() < Duration::from_secs(15) { return false; }
        (self.at, self.left) = (Instant::now(), self.left - 1);
        true
    }
}

struct Counters { q: PDH_HQUERY, engine: Option<PDH_HCOUNTER>, heat: Option<PDH_HCOUNTER>, buf: Vec<u64> }

impl Drop for Counters { fn drop(&mut self) { unsafe { let _ = PdhCloseQuery(self.q); } } }

impl Counters {
    fn new() -> Option<Self> {
        let mut q = PDH_HQUERY::default();
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut q) } != 0 { return None; }
        let add = |path: &str| {
            let mut c = PDH_HCOUNTER::default();
            (unsafe { PdhAddEnglishCounterW(q, &HSTRING::from(path), 0, &mut c) } == 0).then_some(c)
        };
        let c = Counters { q, engine: add(r"\GPU Engine(*)\Utilization Percentage"), heat: add(r"\Thermal Zone Information(*)\High Precision Temperature"), buf: vec![] };
        unsafe { let _ = PdhCollectQueryData(q); } // rates need two samples
        Some(c)
    }

    /// (graphics %, AI chip %, °C)
    fn sample(&mut self, gpus: &Adapters) -> (Option<f32>, Option<f32>, Option<f32>) {
        unsafe { let _ = PdhCollectQueryData(self.q); }
        let mut engines = Vec::new();
        if let Some(c) = self.engine { each(c, &mut self.buf, |n, v| engines.push((n.to_string(), v as f32))); }
        let (g, n) = busiest(&engines, gpus);
        let mut heat = Vec::new();
        if let Some(c) = self.heat { each(c, &mut self.buf, |_, v| heat.push(v as f32)); }
        (g, n, hottest(&heat))
    }
}

/// (instance, value) of a wildcard counter; `buf` is reused.
fn each(c: PDH_HCOUNTER, buf: &mut Vec<u64>, mut f: impl FnMut(&str, f64)) {
    // doubles, not capped at 100 (PDH_FMT_NOCAP100)
    const FMT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);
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

/// The busiest engine of the graphics chips and of the AI chips, as Task Manager counts: each
/// engine's share summed over all programs ("pid_12_luid_0x0_0xD1B1_phys_0_eng_3_engtype_3D").
fn busiest(engines: &[(String, f32)], gpus: &Adapters) -> (Option<f32>, Option<f32>) {
    let mut sums: std::collections::HashMap<String, (bool, f32)> = Default::default();
    for (name, v) in engines {
        let Some(at) = name.find("luid_") else { continue };
        let engine = name[at + 5..].split("_engtype_").next().unwrap_or("").to_ascii_lowercase();
        let of = |l: &[String]| l.iter().any(|l| engine.starts_with(l.as_str()));
        if of(&gpus.software) { continue; } // drawn by the processor, which is counted there
        let is_npu = of(&gpus.npu);
        sums.entry(engine).or_insert((is_npu, 0.0)).1 += v;
    }
    let top = |n: bool| sums.values().filter(|s| s.0 == n).map(|s| s.1.min(100.0)).reduce(f32::max);
    (top(false), top(true))
}

/// The hottest plausible sensor in °C, from tenths of a Kelvin.
fn hottest(tenths: &[f32]) -> Option<f32> { tenths.iter().map(|t| t / 10.0 - 273.15).filter(|c| (5.0..=115.0).contains(c)).reduce(f32::max) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processor() {
        assert_eq!(busy((0, 0), (75, 100)), Some(25.0));
        assert_eq!(busy((5, 5), (5, 5)), None);
        // the real calls work
        assert!(cpu_times().is_some_and(|t| t.1 > 0) && memory().is_some_and(|m| m.0 > 0.0 && m.0 < m.1));
    }

    #[test]
    fn graphics_and_ai_chip() {
        let e = |p: u32, l: &str, eng: u32, ty: &str, v: f32| (format!("pid_{p}_luid_0x00000000_{l}_phys_0_eng_{eng}_engtype_{ty}"), v);
        let list = [e(1, "0x0000D1B1", 0, "3D", 20.0), e(2, "0x0000D1B1", 0, "3D", 15.0), e(1, "0x0000D1B1", 5, "VideoDecode", 30.0), e(3, "0x0000AAAA", 0, "Compute", 60.0)];
        let g = |npu: &[&str], software: &[&str]| { let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect(); Adapters { npu: v(npu), software: v(software) } };
        let npu = "0x00000000_0x0000aaaa";
        assert_eq!(busiest(&list, &g(&[npu], &[])), (Some(35.0), Some(60.0)));
        assert_eq!(busiest(&list, &g(&[], &[])), (Some(60.0), None));
        assert_eq!(busiest(&list, &g(&[npu], &["0x00000000_0x0000d1b1"])), (None, Some(60.0)));
        assert_eq!(busiest(&[], &g(&[npu], &[])), (None, None));
    }

    #[test]
    fn battery_and_heat() {
        assert_eq!(watts((-8400i32) as u32, true), Some(-8.4));
        assert_eq!(watts(8400, true), Some(-8.4)); // a driver without the sign
        assert_eq!(watts(30000, false), Some(30.0));
        assert_eq!(watts(0x8000_0000, true), None);
        assert_eq!(hottest(&[0.0, 3231.5, 3000.0, 6000.0]).map(|c| c.round()), Some(50.0));
        assert_eq!(hottest(&[]), None);
        assert_eq!((Kind::Power.text(Some(-8.4)), Kind::Power.text(Some(30.0)), Kind::Cpu.text(None)), ("8.4 W".into(), "+30.0 W".into(), "–".into()));
        for k in Kind::ALL { assert_eq!(Kind::of(k.id()), Some(k)); }
    }

    #[test]
    fn old_values_are_forgotten() {
        let mut l = Load::default();
        assert_eq!(l.now(Kind::Cpu), None);
        l.push(Kind::Cpu, 12.0);
        assert_eq!(l.now(Kind::Cpu), Some(12.0));
        if let Some(t) = Instant::now().checked_sub(Duration::from_secs(10)) {
            // after a pause of everything the last number stays, until a newer measurement lacks it
            l.history[Kind::Cpu as usize][0].0 = t;
            assert_eq!(l.now(Kind::Cpu), Some(12.0));
            l.push(Kind::Memory, 50.0);
            assert_eq!((l.now(Kind::Cpu), l.now(Kind::Memory)), (None, Some(50.0)));
        }
    }
}
