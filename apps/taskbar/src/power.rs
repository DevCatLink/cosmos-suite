//! Keeping the laptop cool (the suite's power.rs pattern): helper threads run under
//! EcoQoS on the efficiency cores, and the battery state is read only when Windows says it changed.

/// Put the calling thread under Windows EcoQoS: the scheduler prefers a laptop's
/// efficiency cores and lower clocks for it. Used for the icon loader.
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
        on_ac: s.ACLineStatus == 1,
        percent: (has_battery && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent),
        saver: s.SystemStatusFlag == 1 || saving(),
        charging: s.BatteryFlag & 8 != 0,
    }
}

/// GUID_ENERGY_SAVER_STATUS (Windows 11 24H2): the newer energy saver, which also runs while plugged
/// in. The older flag in SYSTEM_POWER_STATUS only knows the one for the battery.
const ENERGY_SAVER: windows::core::GUID = windows::core::GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
/// 0 = off, 1 = standard, 2 = high savings, as Windows last told us.
static SAVING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn saving() -> bool { SAVING.load(std::sync::atomic::Ordering::Relaxed) != 0 }

/// Take the energy saver's state from a WM_POWERBROADCAST message, if it is about that.
pub fn note_saver(w: usize, l: isize) {
    if let Some(v) = setting(w, l, &ENERGY_SAVER) && SAVING.swap(v, std::sync::atomic::Ordering::Relaxed) != v { crate::modules::log(&format!("power: energy saver {}", ["off", "standard", "high savings"].get(v as usize).unwrap_or(&"on"))); }
}

/// GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS: the built-in display's brightness (%) changed.
pub const BRIGHTNESS: windows::core::GUID = windows::core::GUID::from_u128(0x8ffee2c6_2d01_46be_adb9_398addc5b4ff);

/// The brightness in a WM_POWERBROADCAST / PBT_POWERSETTINGCHANGE message, if that's what it is.
pub fn brightness_change(w: usize, l: isize) -> Option<u8> {
    setting(w, l, &BRIGHTNESS).map(|v| v.min(100) as u8)
}

fn setting(w: usize, l: isize, id: &windows::core::GUID) -> Option<u32> {
    use windows::Win32::System::Power::POWERBROADCAST_SETTING;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;
    if w != PBT_POWERSETTINGCHANGE || l == 0 { return None; }
    let p = unsafe { &*(l as *const POWERBROADCAST_SETTING) };
    (p.PowerSetting == *id && p.DataLength >= 4).then(|| unsafe { std::ptr::read_unaligned(p.Data.as_ptr() as *const u32) })
}

/// GUID_CONSOLE_DISPLAY_STATE: the screen went off, came on or was dimmed.
const DISPLAY: windows::core::GUID = windows::core::GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

/// Whether the screen is on, from the same kind of message.
pub fn display_change(w: usize, l: isize) -> Option<bool> { setting(w, l, &DISPLAY).map(|v| v != 0) }

/// Time since the last key press, touch or mouse movement.
pub fn idle_ms() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut i = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !unsafe { GetLastInputInfo(&mut i) }.as_bool() { return u32::MAX; }
    unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(i.dwTime)
}

/// Ask for WM_POWERBROADCAST/PBT_POWERSETTINGCHANGE when the battery percentage, the power source
/// energy saver or the display brightness changes, so the bar never polls them.
pub fn register_notifications(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::System::Power::RegisterPowerSettingNotification;
    use windows::core::GUID;
    const GUIDS: [GUID; 6] = [
        GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1), // GUID_BATTERY_PERCENTAGE_REMAINING
        GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548), // GUID_ACDC_POWER_SOURCE
        GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5), // GUID_POWER_SAVING_STATUS
        ENERGY_SAVER,
        BRIGHTNESS,
        DISPLAY,
    ];
    // (WM_WTSSESSION_CHANGE: the PC was unlocked)
    let _ = unsafe { windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(hwnd, 0) };
    for g in &GUIDS {
        // DEVICE_NOTIFY_WINDOW_HANDLE = 0; the handle is released when the process exits
        let _ = unsafe { RegisterPowerSettingNotification(windows::Win32::Foundation::HANDLE(hwnd.0), g, windows::Win32::UI::WindowsAndMessaging::REGISTER_NOTIFICATION_FLAGS(0)) };
    }
}
