//! Power awareness for laptops (trimmed copy of the suite's power.rs).
//!
//! - `power::background_thread()` — call first thing in every background thread. Turns on EcoQoS
//!   (Windows runs the thread at low clocks, on efficiency cores where there are any) and lowers its
//!   priority, so the UI stays quick and the laptop cool.
//! - `power::status()` — battery state, read on demand (sent to the phone in Cosmos Link's `hello`).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Status {
    /// Plugged in (or a desktop without battery).
    pub ac: bool,
    /// Battery charge 0–100, None when unknown / no battery.
    pub percent: Option<u8>,
}

pub fn status() -> Status {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return Status { ac: true, percent: None }; }
    // ACLineStatus: 0 = battery, 1 = AC, 255 = unknown (treat as AC). BatteryFlag 128 = no battery.
    Status { ac: s.ACLineStatus != 0, percent: (s.BatteryFlag != 128 && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent) }
}

/// Mark the calling thread as background work: EcoQoS + below-normal priority.
pub fn background_thread() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let s = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &s as *const _ as _,
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
