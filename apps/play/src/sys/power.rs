//! Laptop state that matters for streaming: battery level and live power draw (battery driver
//! discharge rate), thermal/power throttling of the processor, metered networks (phone hotspot)
//! and whether Windows currently holds notifications back.

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::*;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, Default)]
pub struct PowerNow {
    pub on_battery: bool,
    /// 0–100, None without a battery.
    pub percent: Option<u8>,
    /// Discharge rate in mW (positive while discharging), when the driver reports it.
    pub draw_mw: Option<u32>,
    pub throttled: bool,
}

/// AC/battery and percentage (cheap; GetSystemPowerStatus).
pub fn status() -> (bool, Option<u8>) {
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) }.is_err() { return (false, None); }
    (s.ACLineStatus == 0, (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent))
}

/// The battery device, opened once per stream for the discharge rate.
pub struct Battery { h: HANDLE, tag: u32 }

impl Drop for Battery { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.h); } } }

impl Battery {
    pub fn open() -> Option<Battery> {
        unsafe {
            let set = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
            let mut did = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            let mut path = None;
            if SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, 0, &mut did).is_ok() {
                let mut need = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(set, &did, None, 0, Some(&mut need), None);
                let mut buf = vec![0u64; need as usize / 8 + 2];
                let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(set, &did, Some(det), need, None, None).is_ok() {
                    path = PCWSTR((*det).DevicePath.as_ptr()).to_string().ok();
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
            let path = windows::core::HSTRING::from(path?);
            let h = CreateFileW(&path, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
            let mut b = Battery { h, tag: 0 };
            let (wait, mut tag) = (0u32, 0u32);
            if !b.ioctl(IOCTL_BATTERY_QUERY_TAG, &wait, &mut tag) || tag == 0 { return None; }
            b.tag = tag;
            Some(b)
        }
    }

    fn ioctl<I, O>(&self, code: u32, input: &I, out: &mut O) -> bool {
        let mut n = 0u32;
        unsafe {
            DeviceIoControl(self.h, code, Some(input as *const I as _), std::mem::size_of::<I>() as u32,
                Some(out as *mut O as _), std::mem::size_of::<O>() as u32, Some(&mut n), None).is_ok()
        }
    }

    /// Discharge rate in mW (None while charging or unknown).
    pub fn draw_mw(&self) -> Option<u32> {
        let w = BATTERY_WAIT_STATUS { BatteryTag: self.tag, ..Default::default() };
        let mut s = BATTERY_STATUS::default();
        if !self.ioctl(IOCTL_BATTERY_QUERY_STATUS, &w, &mut s) { return None; }
        (s.Rate as u32 != 0x8000_0000 && s.Rate < 0).then(|| s.Rate.unsigned_abs())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcPower { number: u32, max_mhz: u32, current_mhz: u32, limit_mhz: u32, max_idle: u32, current_idle: u32 }

#[link(name = "powrprof")]
unsafe extern "system" {
    fn CallNtPowerInformation(level: i32, input: *const core::ffi::c_void, in_len: u32, output: *mut core::ffi::c_void, out_len: u32) -> i32;
}

/// True when Windows caps the CPU below its maximum clock (heat or power limit) — the usual reason a stream starts to stutter after a while.
pub fn throttled() -> bool {
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8);
    let mut pi = vec![ProcPower::default(); n];
    let ok = unsafe { CallNtPowerInformation(11, std::ptr::null(), 0, pi.as_mut_ptr() as _, (pi.len() * std::mem::size_of::<ProcPower>()) as u32) } == 0;
    ok && pi.iter().any(|p| p.limit_mhz > 0 && p.max_mhz > 0 && (p.limit_mhz as f32) < p.max_mhz as f32 * 0.97)
}

/// Metered connection (phone hotspot, roaming, over the data limit).
pub fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    let Ok(cost) = profile.GetConnectionCost() else { return false };
    let t = cost.NetworkCostType().unwrap_or(NetworkCostType::Unrestricted);
    (t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown) || cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false)
}

/// Whether Windows is holding toasts back right now (full-screen app / presentation / quiet time).
pub fn notifications_held() -> bool {
    use windows::Win32::UI::Shell::*;
    match unsafe { SHQueryUserNotificationState() } {
        Ok(s) => s != QUNS_ACCEPTS_NOTIFICATIONS,
        Err(_) => false,
    }
}
