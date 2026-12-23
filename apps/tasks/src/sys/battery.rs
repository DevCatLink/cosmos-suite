//! Battery details straight from the battery driver (IOCTL_BATTERY_*): design vs full-charge
//! capacity (health), cycle count, and the live charge/discharge rate in milliwatts.

use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::*;
use windows::core::PCWSTR;

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub name: String,
    pub maker: String,
    pub chemistry: String,
    /// mWh
    pub designed: u32,
    pub full: u32,
    /// 0 when the battery doesn't report it.
    pub cycles: u32,
}

impl Info {
    pub fn health(&self) -> Option<f32> { (self.designed > 0 && self.full > 0).then(|| self.full as f32 / self.designed as f32 * 100.0) }
}

impl Now {
    pub fn percent(&self, i: &Info) -> Option<f32> { self.capacity_mwh.filter(|_| i.full > 0).map(|c| (c as f32 / i.full as f32 * 100.0).min(100.0)) }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Now {
    /// mW; negative = discharging. None when the driver doesn't know.
    pub rate_mw: Option<i32>,
    /// None when the driver doesn't know.
    pub capacity_mwh: Option<u32>,
    pub charging: bool,
    pub plugged: bool,
    /// Windows' estimate of time left on battery.
    pub remaining_s: Option<u32>,
}

pub struct Battery { h: HANDLE, tag: std::cell::Cell<u32> }

impl Drop for Battery { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.h); } } }

impl Battery {
    /// The first battery of the PC; None on desktops.
    pub fn open() -> Option<Self> {
        unsafe {
            let set = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
            let mut did = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            let ok = SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, 0, &mut did).is_ok();
            let mut path = None;
            if ok {
                let mut need = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(set, &did, None, 0, Some(&mut need), None);
                let mut buf = vec![0u64; need as usize / 8 + 2];
                let det = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*det).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(set, &did, Some(det), need, None, None).is_ok() {
                    path = Some(PCWSTR((*det).DevicePath.as_ptr()).to_string().unwrap_or_default());
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(set);
            let path = windows::core::HSTRING::from(path?);
            let h = CreateFileW(&path, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
            let b = Battery { h, tag: 0.into() };
            b.read_tag().then_some(b)
        }
    }

    /// The driver answers only with its current tag, and gives a new one when the battery's data
    /// changed (its full capacity, or after standby).
    fn read_tag(&self) -> bool {
        let mut tag = 0u32;
        let ok = self.ioctl(IOCTL_BATTERY_QUERY_TAG, &0u32, &mut tag) && tag != 0;
        if ok { self.tag.set(tag); }
        ok
    }

    fn ioctl<I, O>(&self, code: u32, input: &I, out: &mut O) -> bool {
        let mut n = 0u32;
        unsafe {
            DeviceIoControl(self.h, code, Some(input as *const I as _), std::mem::size_of::<I>() as u32,
                Some(out as *mut O as _), std::mem::size_of::<O>() as u32, Some(&mut n), None).is_ok()
        }
    }

    fn query<O: Default>(&self, level: BATTERY_QUERY_INFORMATION_LEVEL) -> Option<O> {
        let q = BATTERY_QUERY_INFORMATION { BatteryTag: self.tag.get(), InformationLevel: level, AtRate: 0 };
        let mut o = O::default();
        self.ioctl(IOCTL_BATTERY_QUERY_INFORMATION, &q, &mut o).then_some(o)
    }

    fn query_text(&self, level: BATTERY_QUERY_INFORMATION_LEVEL) -> String {
        let w: [u16; 128] = match self.query::<Wide>(level) { Some(w) => w.0, None => return String::new() };
        let n = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..n])
    }

    /// Name, health and the like. Asks the driver, which can take a moment: not for every tick.
    pub fn info(&self) -> Info {
        self.read_tag();
        let mut i = Info { name: self.query_text(BatteryDeviceName), maker: self.query_text(BatteryManufactureName), ..Default::default() };
        if let Some(b) = self.query::<BATTERY_INFORMATION>(BatteryInformation) {
            i.designed = b.DesignedCapacity;
            i.full = b.FullChargedCapacity;
            i.cycles = b.CycleCount;
            i.chemistry = String::from_utf8_lossy(&b.Chemistry).trim_matches(char::from(0)).trim().to_string();
        }
        i
    }

    /// Power and charge now. From Windows' own copy of the battery state: asking the driver itself
    /// (IOCTL_BATTERY_QUERY_STATUS) took up to 0.3 s for seconds on end on a Galaxy Book4 Edge.
    pub fn now(&self) -> Option<Now> {
        let mut s = SYSTEM_BATTERY_STATE::default();
        let r = unsafe { CallNtPowerInformation(SystemBatteryState, None, 0, Some(&mut s as *mut _ as _), std::mem::size_of::<SYSTEM_BATTERY_STATE>() as u32) };
        (r.is_ok() && s.BatteryPresent != 0).then(|| state(&s))
    }
}

fn state(s: &SYSTEM_BATTERY_STATE) -> Now {
    let plugged = s.AcOnLine != 0;
    // "discharging" can be set while plugged in; and some drivers leave out the minus sign
    let draining = s.Discharging != 0 && !plugged;
    Now {
        rate_mw: (s.Rate != 0x8000_0000).then(|| if draining { -(s.Rate as i32).abs() } else { s.Rate as i32 }),
        capacity_mwh: (s.RemainingCapacity != BATTERY_UNKNOWN_CAPACITY).then_some(s.RemainingCapacity),
        charging: s.Charging != 0,
        plugged,
        remaining_s: Some(s.EstimatedTime).filter(|&t| t != u32::MAX && t > 0),
    }
}

/// Fixed buffer for the string information levels.
struct Wide([u16; 128]);
impl Default for Wide { fn default() -> Self { Wide([0; 128]) } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_battery_state() {
        let b = SYSTEM_BATTERY_STATE { BatteryPresent: 1, Discharging: 1, MaxCapacity: 55872, RemainingCapacity: 44139, Rate: (-8400i32) as u32, EstimatedTime: 18000, ..Default::default() };
        let n = state(&b);
        assert_eq!((n.rate_mw, n.capacity_mwh, n.plugged, n.remaining_s), (Some(-8400), Some(44139), false, Some(18000)));
        assert_eq!(state(&SYSTEM_BATTERY_STATE { Rate: 8400, ..b }).rate_mw, Some(-8400));
        // plugged in and full, as the Book4 Edge says it
        let n = state(&SYSTEM_BATTERY_STATE { AcOnLine: 1, Rate: 0, EstimatedTime: u32::MAX, ..b });
        assert_eq!((n.rate_mw, n.charging, n.plugged, n.remaining_s), (Some(0), false, true, None));
        assert_eq!(state(&SYSTEM_BATTERY_STATE { AcOnLine: 1, Charging: 1, Discharging: 0, Rate: 30000, ..b }).rate_mw, Some(30000));
        assert_eq!(state(&SYSTEM_BATTERY_STATE { Rate: 0x8000_0000, ..b }).rate_mw, None);
    }
}
