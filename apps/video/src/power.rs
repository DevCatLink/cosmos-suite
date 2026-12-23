//! Background work that stays out of the way, and a view of the battery so heavy background jobs back
//! off on battery saver or a low battery.

use std::time::{Duration, Instant};

/// For work the user isn't actively waiting on: below-normal priority, and on battery (or on a small
/// laptop always) Windows' EcoQoS, which prefers efficiency cores and lower clocks.
pub fn background_thread() {
    use windows::Win32::System::Threading::*;
    let eco = crate::tune::tier() == crate::tune::Tier::Small || !read().on_ac;
    unsafe {
        let st = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if eco { THREAD_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power { pub on_ac: bool, pub percent: Option<u8>, pub saver: bool, pub charging: bool }

impl Power {
    /// Background jobs should slow down / pause (battery saver, or on battery under 20%).
    pub fn constrained(&self) -> bool { self.saver || (!self.on_ac && self.percent.is_some_and(|p| p < 20)) }
}

pub fn read() -> Power {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return Power { on_ac: true, ..Default::default() }; }
    Power {
        on_ac: s.ACLineStatus == 1,
        percent: (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        saver: s.SystemStatusFlag == 1,
        charging: s.BatteryFlag & 8 != 0,
    }
}

/// Polls the power state at most every 30 s.
pub struct Monitor { last: Option<Instant>, pub now: Power }

impl Monitor {
    pub fn new() -> Self { let p = read(); Monitor { last: Some(Instant::now()), now: p } }
    pub fn tick(&mut self) -> bool {
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) { return false; }
        self.last = Some(Instant::now());
        let p = read();
        let changed = p != self.now;
        self.now = p;
        changed
    }
}

/// Windows must not go to sleep in the middle of an export, nor turn the screen off during playback.
#[derive(Clone, Copy, PartialEq)]
pub enum Awake { No, System, Screen }

/// Call on the main thread (Windows keeps this per thread); does nothing while `want` stays the same.
pub fn keep_awake(now: &mut Awake, want: Awake) {
    use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    if *now == want { return; }
    *now = want;
    unsafe {
        SetThreadExecutionState(match want {
            Awake::No => ES_CONTINUOUS,
            Awake::System => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
            Awake::Screen => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
        });
    }
}
