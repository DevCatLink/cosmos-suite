//! Control Center backend (our replacement for Windows' Quick Settings, which can't be restyled):
//! radios (Wi-Fi, Bluetooth, "airplane" = all radios off) through Windows.Devices.Radios,
//! brightness through WMI (WmiMonitorBrightness), Wi-Fi networks through wlanapi, paired
//! Bluetooth devices, dark mode, battery details and the power actions.
//! Slow calls run on one MTA worker; the UI thread only reads shared state. Nothing polls:
//! radio state comes from StateChanged events, the rest is read when the panel opens.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, Default)]
pub struct WifiNet { pub ssid: String, pub profile: String, pub signal: u32, pub secure: bool, pub connected: bool }

/// A paired Bluetooth device as the Control Center shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtDevice {
    pub name: String,
    pub connected: bool,
    /// Battery % that Windows reports for it (hands-free devices such as Galaxy Buds).
    pub battery: Option<u8>,
    /// Has an audio service (headphones, speakers): a tap connects / disconnects it.
    pub audio: bool,
    /// Its device container (links it to its audio endpoints and battery property).
    pub container: Option<windows::core::GUID>,
}

#[derive(Default)]
pub struct Shared {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub brightness: Option<u8>,
    pub bt_devices: Vec<BtDevice>,
    pub radios_denied: bool,
}

enum Job { Refresh, Radio(RadioKind, bool), Airplane(bool), Brightness(u8), BtDevices, BtConnect(windows::core::GUID, bool) }

pub struct Control { pub shared: Arc<Mutex<Shared>>, tx: Sender<Job> }

impl Control {
    pub fn start(notify: HWND, msg: u32) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = channel::<Job>();
        let (sh, target, tx2) = (shared.clone(), notify.0 as isize, tx.clone());
        std::thread::Builder::new().name("control-center".into()).spawn(move || {
            crate::power::eco_thread();
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let post = move || unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); };
            if crate::modules::safe() { return; } // --safe: no radio/brightness/Bluetooth queries
            let allowed = Radio::RequestAccessAsync().and_then(|o| o.join()).map(|s| s == windows::Devices::Radios::RadioAccessStatus::Allowed).unwrap_or(false);
            sh.lock().unwrap().radios_denied = !allowed;
            let mut radios = radios_now(&tx2);
            let mut wmi: Option<brightness::Wmi> = None;
            // paired Bluetooth devices, live: connects/disconnects arrive as watcher events
            let bt = bt::Watch::start(tx2.clone());
            if bt.is_none() { crate::modules::log("Bluetooth: device watcher unavailable; reading devices when the panel opens"); }
            let _ = tx2.send(Job::Refresh);
            while let Ok(first) = rx.recv() {
                // slider drags queue many values: keep the newest brightness, one refresh
                let mut jobs = vec![first];
                jobs.extend(rx.try_iter());
                // a radio that came later (after the sign-in, a USB stick) or came back after standby
                if jobs.iter().any(|j| matches!(j, Job::Refresh)) && [RadioKind::WiFi, RadioKind::Bluetooth].iter().any(|k| radio_state(&radios, *k).is_none()) {
                    let now = radios_now(&tx2);
                    if now.len() >= radios.len() { radios = now; }
                }
                let last_b = jobs.iter().rposition(|j| matches!(j, Job::Brightness(_)));
                let (mut refreshed, mut bt_read) = (false, false);
                for (i, j) in jobs.iter().enumerate() {
                    if matches!(j, Job::Brightness(_)) && Some(i) != last_b { continue; }
                    if matches!(j, Job::Refresh) { if refreshed { continue; } refreshed = true; }
                    if matches!(j, Job::BtDevices) { if bt_read { continue; } bt_read = true; }
                    handle(j, &radios, &mut wmi, &sh, bt.as_ref());
                }
                post();
            }
        }).ok();
        Control { shared, tx }
    }

    pub fn refresh(&self) { let _ = self.tx.send(Job::Refresh); }
    pub fn set_radio(&self, kind: RadioKind, on: bool) { let _ = self.tx.send(Job::Radio(kind, on)); }
    pub fn airplane(&self, on: bool) { let _ = self.tx.send(Job::Airplane(on)); }
    pub fn set_brightness(&self, v: u8) { self.shared.lock().unwrap().brightness = Some(v); let _ = self.tx.send(Job::Brightness(v)); }
    /// Re-read the paired devices and their battery (the watcher keeps them live in between).
    pub fn load_bt_devices(&self) { let _ = self.tx.send(Job::BtDevices); }
    /// Connect or disconnect a paired audio device (see sound::bt_audio_connect).
    pub fn bt_connect(&self, container: windows::core::GUID, connect: bool) { let _ = self.tx.send(Job::BtConnect(container, connect)); }
}

/// Windows' radios, each reporting its changes as a refresh.
fn radios_now(tx: &Sender<Job>) -> Vec<Radio> {
    let v: Vec<Radio> = Radio::GetRadiosAsync().and_then(|o| o.join()).map(|v| v.into_iter().collect()).unwrap_or_default();
    for r in &v {
        let t = tx.clone();
        let _ = r.StateChanged(&TypedEventHandler::new(move |_, _| { let _ = t.send(Job::Refresh); Ok(()) }));
    }
    v
}

fn radio_state(radios: &[Radio], k: RadioKind) -> Option<bool> { radios.iter().find(|r| r.Kind().ok() == Some(k)).and_then(|r| r.State().ok()).map(|s| s == RadioState::On) }

fn handle(job: &Job, radios: &[Radio], wmi: &mut Option<brightness::Wmi>, sh: &Arc<Mutex<Shared>>, bt: Option<&bt::Watch>) {
    let set = |k: Option<RadioKind>, on: bool| {
        for r in radios.iter().filter(|r| k.is_none() || r.Kind().ok() == k) {
            let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|o| o.join());
        }
    };
    match job {
        Job::Refresh => {
            if wmi.is_none() { *wmi = brightness::Wmi::connect(); }
            // slow calls (WMI, WinRT radios) first, the shared lock only for the assignment
            let b = wmi.as_ref().and_then(|w| w.get());
            let (wifi, bt) = (radio_state(radios, RadioKind::WiFi), radio_state(radios, RadioKind::Bluetooth));
            let mut s = sh.lock().unwrap();
            s.wifi = wifi;
            s.bluetooth = bt;
            if b.is_some() { s.brightness = b; }
        }
        Job::Radio(k, on) => { set(Some(*k), *on); handle(&Job::Refresh, radios, wmi, sh, bt); }
        Job::Airplane(on) => { set(None, !*on); handle(&Job::Refresh, radios, wmi, sh, bt); }
        Job::Brightness(v) => {
            if wmi.is_none() { *wmi = brightness::Wmi::connect(); }
            if let Some(w) = wmi { w.set(*v); }
        }
        Job::BtDevices => {
            let d = match bt { Some(w) => w.devices(), None => bt_devices() };
            sh.lock().unwrap().bt_devices = d;
        }
        Job::BtConnect(c, on) => {
            if let Err(e) = crate::sound::bt_audio_connect(*c, *on) {
                crate::modules::log(&format!("Bluetooth: {} failed ({e}); opening Bluetooth settings", if *on { "connect" } else { "disconnect" }));
                crate::shell::open_path("ms-settings:bluetooth");
            }
        }
    }
}

/// Paired Bluetooth devices and whether each is connected, the Win32 way: the fallback when the
/// WinRT device watcher isn't available (no battery, no live updates).
fn bt_devices() -> Vec<BtDevice> {
    use windows::Win32::Devices::Bluetooth::*;
    let mut out = Vec::new();
    unsafe {
        let p = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: true.into(), fReturnRemembered: true.into(), fReturnConnected: true.into(),
            fReturnUnknown: false.into(), fIssueInquiry: false.into(), cTimeoutMultiplier: 0, ..Default::default()
        };
        let mut info = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
        let Ok(h) = BluetoothFindFirstDevice(&p, &mut info) else { return out };
        loop {
            let n = info.szName.iter().position(|&c| c == 0).unwrap_or(info.szName.len());
            let name = String::from_utf16_lossy(&info.szName[..n]);
            // class of device, major class 4 = audio/video
            let audio = (info.ulClassofDevice >> 8) & 0x1f == 4;
            if !name.is_empty() && !out.iter().any(|d: &BtDevice| d.name == name) { out.push(BtDevice { name, connected: info.fConnected.as_bool(), audio, ..Default::default() }); }
            info = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
            if BluetoothFindNextDevice(h, &mut info).is_err() { break; }
        }
        let _ = BluetoothFindDeviceClose(h);
    }
    out.sort_by_key(|d| !d.connected);
    out
}

/// Paired Bluetooth devices through a DeviceWatcher on their association endpoints: the
/// documented, event-driven way (no polling). Classic and LE endpoints of one device (Galaxy Buds
/// pair both) are merged by name; "connected" is Windows' own System.Devices.Aep.IsConnected,
/// which also covers devices the Win32 enumeration reports wrongly. Battery: the level Windows
/// stores on the device's hands-free node ({104EA319-…} 2), read for connected devices.
mod bt {
    use std::collections::HashMap;
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher};
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::Foundation::Collections::IIterable;
    use windows::core::{GUID, HSTRING, IInspectable, Interface};

    use super::{BtDevice, Job};

    const CONNECTED: &str = "System.Devices.Aep.IsConnected";
    const CONTAINER: &str = "System.Devices.Aep.ContainerId";
    const AUDIO: &str = "System.Devices.Aep.Bluetooth.Cod.Services.Audio";
    const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
    /// Paired classic Bluetooth and Bluetooth LE association endpoints.
    const AQS: &str = "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True";

    pub struct Watch { watcher: DeviceWatcher, list: Arc<Mutex<HashMap<String, DeviceInformation>>> }

    impl Drop for Watch { fn drop(&mut self) { let _ = self.watcher.Stop(); } }

    fn props(keys: &[&str]) -> IIterable<HSTRING> { IIterable::<HSTRING>::from(keys.iter().map(|k| HSTRING::from(*k)).collect::<Vec<_>>()) }

    fn value(d: &DeviceInformation, key: &str) -> Option<IPropertyValue> {
        let v: IInspectable = d.Properties().ok()?.Lookup(&HSTRING::from(key)).ok()?;
        v.cast::<IPropertyValue>().ok()
    }

    impl Watch {
        pub fn start(tx: Sender<Job>) -> Option<Watch> {
            let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&HSTRING::from(AQS), &props(&[CONNECTED, CONTAINER, AUDIO]), DeviceInformationKind::AssociationEndpoint).ok()?;
            let list: Arc<Mutex<HashMap<String, DeviceInformation>>> = Arc::default();
            let (l, t) = (list.clone(), Mutex::new(tx.clone()));
            w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
                if let (Some(d), Ok(id)) = (d.cloned(), d.ok().and_then(|d| d.Id())) { l.lock().unwrap().insert(id.to_string_lossy(), d); }
                let _ = t.lock().unwrap().send(Job::BtDevices);
                Ok(())
            })).ok()?;
            let (l, t) = (list.clone(), Mutex::new(tx.clone()));
            w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
                if let Ok(u) = u.ok() && let Ok(id) = u.Id() && let Some(d) = l.lock().unwrap().get(&id.to_string_lossy()) { let _ = d.Update(u); }
                let _ = t.lock().unwrap().send(Job::BtDevices);
                Ok(())
            })).ok()?;
            let (l, t) = (list.clone(), Mutex::new(tx.clone()));
            w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
                if let Ok(u) = u.ok() && let Ok(id) = u.Id() { l.lock().unwrap().remove(&id.to_string_lossy()); }
                let _ = t.lock().unwrap().send(Job::BtDevices);
                Ok(())
            })).ok()?;
            let t = Mutex::new(tx);
            w.EnumerationCompleted(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(move |_, _| { let _ = t.lock().unwrap().send(Job::BtDevices); Ok(()) })).ok()?;
            w.Start().ok()?;
            Some(Watch { watcher: w, list })
        }

        /// The devices now (connected first), with battery levels read for the connected ones.
        pub fn devices(&self) -> Vec<BtDevice> {
            let snapshot: Vec<DeviceInformation> = self.list.lock().unwrap().values().cloned().collect();
            let mut out: Vec<BtDevice> = Vec::new();
            for d in snapshot {
                let name = d.Name().map(|n| n.to_string_lossy()).unwrap_or_default();
                if name.is_empty() { continue; }
                let dev = BtDevice {
                    connected: value(&d, CONNECTED).and_then(|v| v.GetBoolean().ok()).unwrap_or(false),
                    audio: value(&d, AUDIO).and_then(|v| v.GetBoolean().ok()).unwrap_or(false),
                    container: value(&d, CONTAINER).and_then(|v| v.GetGuid().ok()),
                    battery: None,
                    name,
                };
                // one row per device: its classic and LE endpoints merge (connected wins)
                match out.iter_mut().find(|x| x.name == dev.name) {
                    Some(x) => { x.connected |= dev.connected; x.audio |= dev.audio; if x.container.is_none() { x.container = dev.container; } }
                    None => out.push(dev),
                }
            }
            for d in out.iter_mut().filter(|d| d.connected) { d.battery = d.container.and_then(battery); }
            out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            out
        }
    }

    /// The battery level Windows keeps for a device (on a node of its container), if any.
    fn battery(container: GUID) -> Option<u8> {
        let aqs = format!("System.Devices.ContainerId:=\"{{{container:?}}}\"");
        let found = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&HSTRING::from(aqs), &props(&[BATTERY]), DeviceInformationKind::Device).ok()?.join().ok()?;
        found.into_iter().find_map(|d| value(&d, BATTERY).and_then(|v| v.GetUInt8().ok())).filter(|b| *b <= 100)
    }
}

/// Built-in display brightness through WMI (the documented way on laptops).
mod brightness {
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Wmi::*;
    use windows::core::{BSTR, w};

    pub struct Wmi { svc: IWbemServices }

    impl Wmi {
        pub fn connect() -> Option<Self> {
            unsafe {
                let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
                let svc = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
                let _ = CoSetProxyBlanket(&svc, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
                Some(Wmi { svc })
            }
        }

        fn first(&self, q: &str) -> Option<IWbemClassObject> {
            unsafe {
                let en = self.svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
                let mut objs = [None];
                let mut n = 0u32;
                let _ = en.Next(WBEM_INFINITE, &mut objs, &mut n);
                objs[0].take()
            }
        }

        pub fn get(&self) -> Option<u8> {
            let o = self.first("SELECT CurrentBrightness FROM WmiMonitorBrightness")?;
            let mut v = VARIANT::default();
            unsafe { o.Get(w!("CurrentBrightness"), 0, &mut v, None, None).ok()?; }
            i32::try_from(&v).ok().map(|x| x.clamp(0, 100) as u8) // VT_UI1 coerces
        }

        pub fn set(&self, level: u8) {
            unsafe {
                let Some(inst) = self.first("SELECT * FROM WmiMonitorBrightnessMethods") else { return };
                let mut path = VARIANT::default();
                if inst.Get(w!("__PATH"), 0, &mut path, None, None).is_err() { return; }
                let Ok(path) = BSTR::try_from(&path) else { return };
                let mut class = None;
                if self.svc.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None).is_err() { return; }
                let Some(class) = class else { return };
                let mut sig = None;
                if class.GetMethod(w!("WmiSetBrightness"), 0, &mut sig, std::ptr::null_mut()).is_err() { return; }
                let Some(sig) = sig else { return };
                let Ok(args) = sig.SpawnInstance(0) else { return };
                let _ = args.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0);
                let _ = args.Put(w!("Brightness"), 0, &VARIANT::from(level as i32), 0);
                let _ = self.svc.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None);
            }
        }
    }
}

// ---------------------------------------------------------------- simple system toggles

const PERSONALIZE: windows::core::PCWSTR = windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

pub fn dark_mode() -> bool {
    use windows::Win32::System::Registry::*;
    let mut v = 1u32;
    let mut n = 4u32;
    let _ = unsafe { RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, windows::core::w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) };
    v == 0
}

/// Windows' own light/dark switch (apps + system), then tell running apps.
pub fn set_dark_mode(dark: bool) {
    use windows::Win32::System::Registry::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let v: u32 = if dark { 0 } else { 1 };
    unsafe {
        for name in [windows::core::w!("AppsUseLightTheme"), windows::core::w!("SystemUsesLightTheme")] {
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, name, REG_DWORD.0, Some(&v as *const _ as _), 4);
        }
    }
    // beside the bar: every window is asked in turn, and slow ones take their time
    std::thread::spawn(|| unsafe {
        let topic = windows::core::w!("ImmersiveColorSet");
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(topic.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    });
}

#[derive(Clone, Copy, Default)]
pub struct Battery { pub percent: Option<u8>, pub minutes_left: Option<u32>, pub watts: Option<f32>, pub charging: bool }

pub fn battery() -> Battery {
    let p = crate::power::read();
    let mut st = crate::ffi::SystemBatteryState::default();
    let ok = unsafe { crate::ffi::CallNtPowerInformation(5, std::ptr::null(), 0, &mut st as *mut _ as _, std::mem::size_of::<crate::ffi::SystemBatteryState>() as u32) } == 0;
    let mut s = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
    let _ = unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut s) };
    Battery {
        percent: p.percent,
        minutes_left: (s.BatteryLifeTime != u32::MAX && !p.on_ac).then_some(s.BatteryLifeTime / 60),
        // Rate is mW: negative while discharging
        watts: (ok && st.rate != 0 && st.rate != i32::MIN).then(|| st.rate.unsigned_abs() as f32 / 1000.0),
        charging: p.charging,
    }
}

/// (Beside the bar: the call only returns after the standby.)
pub fn sleep() { std::thread::spawn(|| unsafe { let _ = windows::Win32::System::Power::SetSuspendState(0, 0, 0); }); }
pub fn sign_out() { unsafe { let _ = crate::ffi::ExitWindowsEx(0, 0); } }
pub fn restart() { let _ = std::process::Command::new("shutdown.exe").args(["/r", "/t", "0"]).spawn(); }
pub fn shut_down() { let _ = std::process::Command::new("shutdown.exe").args(["/s", "/t", "0"]).spawn(); }
