//! Power awareness for the fanless Galaxy Book S. Self-contained: other Cosmos Studio apps can copy
//! this file verbatim (needs the `windows` features Win32_System_Threading and Win32_System_Power).
//!
//! API
//! - `power::background_thread()` — call first thing in every background thread (scan, thumbnails,
//!   decode-ahead). Turns on EcoQoS (Windows schedules the thread on the efficiency A55 cores at
//!   low clocks) and lowers its priority below normal, so the UI and the fan-less SoC stay cool.
//! - `power::start(on_change)` — starts a tiny monitor thread that reads the power state every 30 s
//!   (it sleeps in between: no CPU cost) and calls `on_change` when it changed (wake your UI there).
//! - `power::status()` — the last reading. `power::throttle()` — true while optional background
//!   work (device scans, thumbnail pre-generation) should pause: battery saver is on, or the laptop
//!   runs on battery below 20 %. On-demand work (what the user is looking at) always continues.
//! - `power::indicator()` — short status-bar text with a Segoe Fluent battery glyph.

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

/// Status-bar text, e.g. "<glyph> 64 %". Empty on desktops without battery.
pub fn indicator() -> String {
    let s = status();
    let Some(p) = s.percent else { return String::new() };
    // Segoe Fluent Icons: E850..E85A battery 0..10 steps, E83E charging, E8BE battery saver
    let glyph = if s.saver { '\u{E8BE}' } else if s.ac { '\u{E83E}' } else { char::from_u32(0xE850 + (p as u32 / 10).min(10)).unwrap_or('\u{E83F}') };
    let mut t = format!("{glyph} {p} %");
    if s.ac { t += " · charging"; }
    if s.saver { t += " · battery saver"; }
    if throttle() { t += " · background work paused"; }
    t
}
