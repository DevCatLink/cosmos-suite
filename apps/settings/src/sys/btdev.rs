//! Paired Bluetooth devices (Windows.Devices.Enumeration with the Bluetooth / Bluetooth LE paired
//! selectors) and removing one (DeviceInformationPairing.UnpairAsync). Blocking: worker threads.

use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceUnpairingResultStatus};

#[derive(Clone, Debug)]
pub struct Dev { pub id: String, pub name: String, pub le: bool }

fn com() { unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); } }

pub fn paired() -> Vec<Dev> {
    com();
    let mut out: Vec<Dev> = vec![];
    for (le, sel) in [(false, BluetoothDevice::GetDeviceSelectorFromPairingState(true)), (true, BluetoothLEDevice::GetDeviceSelectorFromPairingState(true))] {
        let Ok(sel) = sel else { continue };
        let Ok(list) = DeviceInformation::FindAllAsyncAqsFilter(&sel).and_then(|op| op.join()) else { continue };
        for d in list {
            let name = d.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
            if name.is_empty() || out.iter().any(|o| o.name == name) { continue; }
            out.push(Dev { id: d.Id().map(|n| n.to_string_lossy()).unwrap_or_default(), name, le });
        }
    }
    out.sort_by_key(|d| d.name.to_lowercase());
    out
}

/// Remove (unpair) a device. Pairing it again needs the device in pairing mode.
pub fn remove(id: &str) -> Result<(), String> {
    com();
    let d = DeviceInformation::CreateFromIdAsync(&windows::core::HSTRING::from(id)).and_then(|op| op.join()).map_err(|e| e.message())?;
    let r = d.Pairing().and_then(|p| p.UnpairAsync()).and_then(|op| op.join()).map_err(|e| e.message())?;
    match r.Status() {
        Ok(s) if s == DeviceUnpairingResultStatus::Unpaired || s == DeviceUnpairingResultStatus::AlreadyUnpaired => Ok(()),
        _ => Err("Windows couldn't remove the device".into()),
    }
}
