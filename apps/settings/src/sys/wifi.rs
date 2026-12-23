//! Wi-Fi beyond the radio switch: the networks Windows remembers (WLAN API: list, Forget), the
//! connection in use and whether it's metered, the mobile hotspot (WinRT
//! NetworkOperatorTetheringManager) and the proxy (read only). Blocking: worker threads.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
use windows::Networking::NetworkOperators::{NetworkOperatorTetheringManager, TetheringCapability, TetheringOperationalState, TetheringOperationStatus};
use windows::core::{GUID, HSTRING};

use crate::reg::{self, Hive};

#[derive(Clone, Debug)]
pub struct Known { pub name: String, pub iface: GUID }

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub known: Vec<Known>,
    /// Connection used for the internet ("" = offline) and whether it costs data.
    pub connection: String,
    pub metered: bool,
    /// Hotspot: None = this connection can't be shared; Some((on, network name, clients)).
    pub hotspot: Option<(bool, String, u32)>,
    pub hotspot_why: String,
    /// Proxy: (manual on, server, setup script URL).
    pub proxy: (bool, String, String),
}

fn wstr(b: &[u16]) -> String { String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]) }

struct Wlan(HANDLE);
impl Wlan {
    fn open() -> Option<Wlan> {
        let (mut v, mut h) = (0u32, HANDLE::default());
        (unsafe { WlanOpenHandle(2, None, &mut v, &mut h) } == 0).then_some(Wlan(h))
    }
    fn interfaces(&self) -> Vec<GUID> {
        let mut p: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if unsafe { WlanEnumInterfaces(self.0, None, &mut p) } != 0 || p.is_null() { return vec![]; }
        let v = unsafe {
            let n = (*p).dwNumberOfItems as usize;
            std::slice::from_raw_parts((*p).InterfaceInfo.as_ptr(), n).iter().map(|i| i.InterfaceGuid).collect()
        };
        unsafe { WlanFreeMemory(p as _); }
        v
    }
}
impl Drop for Wlan { fn drop(&mut self) { unsafe { WlanCloseHandle(self.0, None); } } }

fn known() -> Vec<Known> {
    let Some(w) = Wlan::open() else { return vec![] };
    let mut out = vec![];
    for g in w.interfaces() {
        let mut p: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
        if unsafe { WlanGetProfileList(w.0, &g, None, &mut p) } != 0 || p.is_null() { continue; }
        unsafe {
            let n = (*p).dwNumberOfItems as usize;
            for i in std::slice::from_raw_parts((*p).ProfileInfo.as_ptr(), n) { out.push(Known { name: wstr(&i.strProfileName), iface: g }); }
            WlanFreeMemory(p as _);
        }
    }
    out
}

/// Forget a remembered network (its password is gone too: reconnecting asks for it again).
pub fn forget(name: &str, iface: GUID) -> Result<(), String> {
    let w = Wlan::open().ok_or("the Wi-Fi service isn't running")?;
    match unsafe { WlanDeleteProfile(w.0, &iface, &HSTRING::from(name), None) } { 0 => Ok(()), e => Err(format!("Windows refused (error {e})")) }
}

fn tethering() -> windows::core::Result<NetworkOperatorTetheringManager> {
    let p = NetworkInformation::GetInternetConnectionProfile()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&p)
}

pub fn read() -> Info {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut i = Info { known: known(), ..Default::default() };
    if let Ok(p) = NetworkInformation::GetInternetConnectionProfile() {
        i.connection = p.ProfileName().map(|n| n.to_string_lossy()).unwrap_or_default();
        i.metered = p.GetConnectionCost().and_then(|c| c.NetworkCostType()).is_ok_and(|t| t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown);
        match NetworkOperatorTetheringManager::GetTetheringCapabilityFromConnectionProfile(&p) {
            Ok(c) if c == TetheringCapability::Enabled => {
                if let Ok(m) = NetworkOperatorTetheringManager::CreateFromConnectionProfile(&p) {
                    let on = m.TetheringOperationalState().is_ok_and(|s| s == TetheringOperationalState::On);
                    let ssid = m.GetCurrentAccessPointConfiguration().and_then(|c| c.Ssid()).map(|s| s.to_string_lossy()).unwrap_or_default();
                    i.hotspot = Some((on, ssid, m.ClientCount().unwrap_or(0)));
                }
            }
            Ok(c) if c == TetheringCapability::DisabledByGroupPolicy => i.hotspot_why = "Turned off by a policy.".into(),
            Ok(_) => i.hotspot_why = "This connection can't be shared.".into(),
            Err(_) => i.hotspot_why = "Not available.".into(),
        }
    } else { i.hotspot_why = "Not connected to the internet.".into(); }
    let k = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    i.proxy = (reg::dword(Hive::Hkcu, k, "ProxyEnable") == Some(1), reg::string(Hive::Hkcu, k, "ProxyServer").unwrap_or_default(), reg::string(Hive::Hkcu, k, "AutoConfigURL").unwrap_or_default());
    i
}

/// Start or stop the mobile hotspot (blocking).
pub fn set_hotspot(on: bool) -> Result<(), String> {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let m = tethering().map_err(|e| e.message())?;
    let r = if on { m.StartTetheringAsync() } else { m.StopTetheringAsync() }.and_then(|op| op.join()).map_err(|e| e.message())?;
    if r.Status().is_ok_and(|s| s == TetheringOperationStatus::Success) { Ok(()) }
    else { Err(r.AdditionalErrorMessage().map(|m| m.to_string_lossy()).ok().filter(|m| !m.is_empty()).unwrap_or_else(|| "Windows couldn't change the hotspot".into())) }
}
