//! Keeping the Galaxy Book S in check (the suite's power.rs pattern): helper threads run under
//! EcoQoS on the efficiency cores, and the battery state is read only when Windows says it changed.

/// Put the calling thread under Windows EcoQoS: the scheduler prefers the 8cx's Cortex-A55
/// efficiency cores and lower clocks for it. Used for data fetchers and the icon loader.
pub fn eco_thread() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let st = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &st as *const _ as _, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Power { pub on_ac: bool, pub percent: Option<u8>, pub saver: bool, pub charging: bool }

pub fn read() -> Power {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return Power { on_ac: true, ..Default::default() }; }
    // BatteryFlag 128 = no system battery (desktop): show no battery item at all
    let has_battery = s.BatteryFlag != 128 && s.BatteryFlag != 255;
    Power {
        // 0 = on battery, 1 = plugged in, 255 = unknown (some PCs without a battery)
        on_ac: s.ACLineStatus != 0,
        percent: (has_battery && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        saver: s.SystemStatusFlag == 1,
        charging: s.BatteryFlag & 8 != 0,
    }
}

/// Ask for WM_POWERBROADCAST/PBT_POWERSETTINGCHANGE when the battery percentage, the power source
/// or energy saver changes, so the bar never polls the battery.
pub fn register_notifications(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::System::Power::RegisterPowerSettingNotification;
    use windows::core::GUID;
    const GUIDS: [GUID; 3] = [
        GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1), // GUID_BATTERY_PERCENTAGE_REMAINING
        GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548), // GUID_ACDC_POWER_SOURCE
        GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5), // GUID_POWER_SAVING_STATUS
    ];
    for g in &GUIDS {
        // DEVICE_NOTIFY_WINDOW_HANDLE = 0; the handle is released when the process exits
        let _ = unsafe { RegisterPowerSettingNotification(windows::Win32::Foundation::HANDLE(hwnd.0), g, windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS(0)) };
    }
}
