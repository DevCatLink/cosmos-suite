//! Power awareness for laptops (from Cosmos Gallery's power.rs, trimmed to
//! what Cosmos Files needs): every background thread (listing helpers, icons, thumbnails, search
//! helpers, watcher, zip) calls `background_thread()` first, which turns on EcoQoS (Windows runs
//! the thread on the efficient cores at low clocks) and lowers its priority, so the UI thread
//! and the chip stay cool. Threads the user is actively waiting for (folder listing,
//! preview, file operations) stay at normal priority.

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
