//! Power awareness for laptops, shared by the Cosmos apps (as `power`).
//!
//! - `power::background_thread()` — call first thing in every background thread (scan, thumbnails,
//!   decode-ahead). Turns on EcoQoS (Windows runs the thread at low clocks, on efficiency cores where
//!   there are any) and lowers its priority below normal, so the UI stays quick and the laptop cool.
//!   `power::spawn` starts such a thread.
//! - `power::start(on_change)` — starts a tiny monitor thread that reads the power state every 30 s
//!   (it sleeps in between: no CPU cost) and calls `on_change` when it changed (wake your UI there).
//! - `power::status()` — the last reading; `power::now()` reads it, for apps without the monitor.
//!   `power::throttle()` — true while optional background work (device scans, thumbnail
//!   pre-generation) should pause: battery saver is on, or the laptop runs on battery below 20 %.
//!   On-demand work (what the user is looking at) always continues.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

/// Battery percentage below which optional background work pauses (when not plugged in).
pub const LOW_BATTERY: u8 = 20;

static AC: AtomicBool = AtomicBool::new(true);
static SAVER: AtomicBool = AtomicBool::new(false);
static PERCENT: AtomicU8 = AtomicU8::new(255); // 255 = no battery / unknown
static STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Status {
    /// Plugged in (or a desktop without battery).
    pub ac: bool,
    /// Battery charge 0–100, None when unknown / no battery.
    pub percent: Option<u8>,
    /// Windows battery saver is on.
    pub saver: bool,
}

/// The last reading (`start` keeps it fresh).
pub fn status() -> Status {
    let p = PERCENT.load(Ordering::Relaxed);
    Status { ac: AC.load(Ordering::Relaxed), percent: (p <= 100).then_some(p), saver: SAVER.load(Ordering::Relaxed) }
}

/// Pause optional background work now?
pub fn throttle() -> bool {
    let s = status();
    s.saver || (!s.ac && s.percent.is_some_and(|p| p < LOW_BATTERY))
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

/// Start a named background thread.
pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || { background_thread(); f() });
}

/// The state at this moment.
pub fn now() -> Status { read(); status() }

/// Read it; true when it changed.
fn read() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return false; }
    let before = status();
    // ACLineStatus: 0 = battery, 1 = AC, 255 = unknown (treat as AC). BatteryFlag 128 = no battery.
    AC.store(s.ACLineStatus != 0, Ordering::Relaxed);
    PERCENT.store(if s.BatteryFlag == 128 { 255 } else { s.BatteryLifePercent }, Ordering::Relaxed);
    SAVER.store(s.SystemStatusFlag & 1 != 0, Ordering::Relaxed);
    before != status()
}

/// Read the power state now and keep it fresh every 30 s on a sleeping monitor thread.
pub fn start(on_change: impl Fn() + Send + 'static) {
    read();
    if STARTED.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("power".into()).stack_size(64 * 1024).spawn(move || {
        background_thread();
        loop {
            std::thread::sleep(Duration::from_secs(30));
            if read() { on_change(); }
        }
    });
}
