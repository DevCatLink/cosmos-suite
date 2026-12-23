//! CPU: per-core load (one NtQuerySystemInformation call), fast and slow cores (from Windows'
//! efficiency classes; with one kind of core, like Snapdragon X or Ryzen, all count as fast),
//! current vs maximum frequency, and thermal-throttling detection.
//!
//! Throttling is reported when either
//!  - the power manager's per-core frequency limit (CallNtPowerInformation ProcessorInformation,
//!    `MhzLimit`) is below the core's maximum, or
//!  - the performance cores are busy (> 60 %) but run below 70 % of their maximum speed for 3 s in
//!    a row (PDH "% Processor Performance"), which is what the SoC does when it gets hot.

use galaxy_device_info::device;

use super::nt;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PowerInfo { number: u32, max_mhz: u32, current_mhz: u32, limit_mhz: u32, max_idle: u32, current_idle: u32 }

#[link(name = "powrprof")]
unsafe extern "system" {
    fn CallNtPowerInformation(level: i32, input: *const core::ffi::c_void, in_len: u32, output: *mut core::ffi::c_void, out_len: u32) -> i32;
}
const PROCESSOR_INFORMATION: i32 = 11;

#[derive(Clone, Debug, Default)]
pub struct Core {
    /// Busy %.
    pub load: f32,
    /// Effective speed now (MHz), 0 when unknown.
    pub mhz: f32,
    pub max_mhz: f32,
    /// Power-manager limit (MHz), 0 when unknown.
    pub limit_mhz: f32,
    /// True for the fastest kind of core this processor has.
    pub big: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Cpu {
    pub cores: Vec<Core>,
    pub total: f32,
    pub big_load: f32,
    pub little_load: f32,
    pub big_mhz: f32,
    pub little_mhz: f32,
    pub big_max: f32,
    pub little_max: f32,
    pub throttling: bool,
    /// Plain-words reason when `throttling`.
    pub why: String,
}

pub struct Sampler {
    prev: Vec<(u64, u64)>,
    now: Vec<(u64, u64)>,
    big: Vec<bool>,
    slow_secs: u32,
}

/// Speed of a core now: its rated speed × "% Processor Performance", else what the power manager says.
/// Not the counter "Processor Frequency" × that: on Snapdragon X it follows the current speed already.
fn speed(max: f32, current: f32, perf: Option<f32>) -> f32 {
    match perf { Some(p) if max > 0.0 => max * p / 100.0, _ => current }
}

impl Sampler {
    pub fn new() -> Self {
        let mut prev = vec![];
        nt::core_times(&mut prev);
        let big = (0..prev.len()).map(|i| device().fast_core(i)).collect();
        Sampler { prev, now: vec![], big, slow_secs: 0 }
    }

    /// `perf` = PDH "% Processor Performance" per core (100 = `max_mhz`), when available.
    pub fn sample(&mut self, perf: &[f32]) -> Cpu {
        nt::core_times(&mut self.now);
        let n = self.now.len();
        let mut pi = vec![PowerInfo::default(); n.max(1)];
        let ok = unsafe { CallNtPowerInformation(PROCESSOR_INFORMATION, std::ptr::null(), 0, pi.as_mut_ptr() as _, (pi.len() * std::mem::size_of::<PowerInfo>()) as u32) } == 0;
        let mut c = Cpu::default();
        for (i, (&(i1, b1), info)) in self.now.iter().zip(&pi).enumerate() {
            let (i0, b0) = self.prev.get(i).copied().unwrap_or((i1, b1));
            let (di, db) = (i1.saturating_sub(i0), b1.saturating_sub(b0));
            let load = if di + db == 0 { 0.0 } else { db as f32 / (di + db) as f32 * 100.0 };
            let p = if ok { *info } else { PowerInfo::default() };
            let max = p.max_mhz as f32;
            let mhz = speed(max, p.current_mhz as f32, perf.get(i).copied());
            c.cores.push(Core { load, mhz, max_mhz: max, limit_mhz: p.limit_mhz as f32, big: self.big.get(i).copied().unwrap_or(true) });
        }
        std::mem::swap(&mut self.prev, &mut self.now);
        self.sum_up(&mut c);
        c
    }

    /// Averages per kind of core and the heat check, from `c.cores`.
    fn sum_up(&mut self, c: &mut Cpu) {
        let avg = |v: Vec<f32>| if v.is_empty() { 0.0 } else { v.iter().sum::<f32>() / v.len() as f32 };
        let maxf = |v: Vec<f32>| v.into_iter().fold(0.0f32, f32::max);
        c.total = avg(c.cores.iter().map(|k| k.load).collect());
        c.big_load = avg(c.cores.iter().filter(|k| k.big).map(|k| k.load).collect());
        c.little_load = avg(c.cores.iter().filter(|k| !k.big).map(|k| k.load).collect());
        c.big_mhz = maxf(c.cores.iter().filter(|k| k.big).map(|k| k.mhz).collect());
        c.little_mhz = maxf(c.cores.iter().filter(|k| !k.big).map(|k| k.mhz).collect());
        c.big_max = maxf(c.cores.iter().filter(|k| k.big).map(|k| k.max_mhz).collect());
        c.little_max = maxf(c.cores.iter().filter(|k| !k.big).map(|k| k.max_mhz).collect());

        let limited = c.cores.iter().find(|k| k.limit_mhz > 0.0 && k.max_mhz > 0.0 && k.limit_mhz < k.max_mhz * 0.97);
        let slow_now = c.big_load > 60.0 && c.big_max > 0.0 && c.big_mhz > 0.0 && c.big_mhz < c.big_max * 0.7;
        self.slow_secs = if slow_now { self.slow_secs + 1 } else { 0 };
        if let Some(k) = limited {
            c.throttling = true;
            c.why = format!("Windows limits the cores to {:.2} GHz (max {:.2} GHz): heat or power limit", k.limit_mhz / 1000.0, k.max_mhz / 1000.0);
        } else if self.slow_secs >= 3 {
            c.throttling = true;
            c.why = format!("{} busy but run at {:.2} of {:.2} GHz: heat or a power limit is holding them back", if device().mixed_cores() { "Performance cores are" } else { "The cores are" }, c.big_mhz / 1000.0, c.big_max / 1000.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(cores: &[Core], n: usize) -> Cpu {
        let mut s = Sampler { prev: vec![], now: vec![], big: vec![], slow_secs: 0 };
        let mut c = Cpu::default();
        for _ in 0..n { c = Cpu { cores: cores.to_vec(), ..Default::default() }; s.sum_up(&mut c); }
        c
    }

    fn core(load: f32, mhz: f32, max_mhz: f32, big: bool) -> Core { Core { load, mhz, max_mhz, limit_mhz: max_mhz, big } }

    #[test]
    fn heat_with_one_kind_of_core() {
        let hot = vec![core(90.0, 1800.0, 3400.0, true); 12];
        assert!(!secs(&hot, 2).throttling);
        let c = secs(&hot, 3);
        assert!(c.throttling && c.big_max == 3400.0 && c.little_max == 0.0);
        assert!(!secs(&vec![core(90.0, 3400.0, 3400.0, true); 12], 5).throttling);
        assert!(!secs(&vec![core(5.0, 800.0, 3400.0, true); 12], 5).throttling); // idle cores clock down
    }

    /// Values read on a Galaxy Book4 Edge: an idle core said 710 MHz and 20.8 %.
    #[test]
    fn speed_now() {
        assert_eq!(speed(3417.0, 710.0, Some(20.8)).round(), 711.0);
        assert_eq!(speed(3417.0, 710.0, None), 710.0);
        assert_eq!(speed(3400.0, 3400.0, Some(130.0)), 4420.0); // turbo goes above the rated speed
        // busy at 80 % of full speed is no heat warning, at 60 % it is
        let busy = |p| vec![core(95.0, speed(3417.0, 0.0, Some(p)), 3417.0, true); 12];
        assert!(!secs(&busy(80.0), 5).throttling && secs(&busy(60.0), 3).throttling);
    }

    #[test]
    fn heat_with_fast_and_slow_cores() {
        let cores = |mhz| [vec![core(100.0, 1700.0, 1800.0, false); 4], vec![core(90.0, mhz, 2840.0, true); 4]].concat();
        assert!(secs(&cores(1500.0), 3).throttling);
        assert!(!secs(&cores(2700.0), 5).throttling);
    }
}
