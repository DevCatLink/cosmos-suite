//! Right-side status: clock, network and volume. Everything is pushed by Windows (connectivity
//! hint callbacks, WLAN notifications, endpoint-volume callbacks) and turned into one posted
//! message, so nothing here polls. The clock wakes once a minute, on the minute.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, SYSTEMTIME, WPARAM};
use windows::Win32::Media::Audio::Endpoints::*;
use windows::Win32::Media::Audio::*;
use windows::core::{GUID, PWSTR};

use crate::ffi::*;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{PCWSTR, Result};
use windows_core::implement;

static TARGET: AtomicIsize = AtomicIsize::new(0);
static NET_MSG: AtomicU32 = AtomicU32::new(0);
static VOL_MSG: AtomicU32 = AtomicU32::new(0);
static NET_POSTED: AtomicBool = AtomicBool::new(false);
static VOL_POSTED: AtomicBool = AtomicBool::new(false);

fn post(msg: &AtomicU32, flag: &AtomicBool) {
    if !flag.swap(true, Ordering::AcqRel) {
        unsafe { let _ = PostMessageW(Some(HWND(TARGET.load(Ordering::Relaxed) as _)), msg.load(Ordering::Relaxed), WPARAM(0), LPARAM(0)); }
    }
}

// ---------------------------------------------------------------- clock

pub struct Clock { pub time: String, pub date: String, pub long_date: String }

fn fmt(f: impl Fn(PWSTR, i32) -> i32) -> String {
    let mut buf = [0u16; 96];
    let n = f(PWSTR(buf.as_mut_ptr()), buf.len() as i32);
    if n <= 1 { return String::new(); }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

impl Clock {
    /// Formatted with the user's regional settings (24 h and dd.mm.yyyy in Germany).
    pub fn now() -> Self {
        let st = unsafe { GetLocalTime() };
        let loc = PCWSTR::null(); // LOCALE_NAME_USER_DEFAULT
        let t = &st as *const SYSTEMTIME as *const std::ffi::c_void;
        let time = fmt(|b, n| unsafe { GetTimeFormatEx(loc, TIME_NOSECONDS, t, PCWSTR::null(), b, n) });
        let date = fmt(|b, n| unsafe { GetDateFormatEx(loc, DATE_SHORTDATE, t, PCWSTR::null(), b, n, PCWSTR::null()) });
        let long_date = fmt(|b, n| unsafe { GetDateFormatEx(loc, DATE_LONGDATE, t, PCWSTR::null(), b, n, PCWSTR::null()) });
        Clock { time, date, long_date }
    }

    /// Milliseconds until the minute changes.
    pub fn ms_to_next_minute() -> u32 {
        let st: SYSTEMTIME = unsafe { GetLocalTime() };
        (60_000 - (st.wSecond as u32 * 1000 + st.wMilliseconds as u32)).max(50) + 30
    }
}

// ---------------------------------------------------------------- network

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Net {
    #[default] Offline,
    /// A wired adapter (interface type 6) carries the connection.
    Ethernet { internet: bool },
    /// `bars` 0..=3 (the four Wi-Fi glyphs); `signal` in % and `band` when Windows tells us.
    Wifi { bars: u8, ssid: String, internet: bool, signal: Option<u8>, band: Option<&'static str> },
    /// Mobile broadband (a SIM in the laptop).
    Mobile { internet: bool },
    /// Connected through something else (VPN-only, USB tethering…): a neutral "connected" glyph.
    Other { internet: bool },
}

impl Net {
    pub fn internet(&self) -> bool {
        match self { Net::Offline => false, Net::Ethernet { internet } | Net::Wifi { internet, .. } | Net::Mobile { internet } | Net::Other { internet } => *internet }
    }
}

pub struct Network { wlan: HANDLE, _hint: HANDLE, logged: std::cell::Cell<bool> }

unsafe extern "system" fn on_hint(_: *const core::ffi::c_void, _: ConnectivityHint) { post(&NET_MSG, &NET_POSTED); }
unsafe extern "system" fn on_wlan(_: *mut core::ffi::c_void, _: *mut core::ffi::c_void) { post(&NET_MSG, &NET_POSTED); }

/// Wi-Fi glyph level (0..=3) for a signal quality in % (0–25 / 26–50 / 51–75 / 76–100).
pub fn bars_for_quality(q: u32) -> u8 { match q { 0..=25 => 0, 26..=50 => 1, 51..=75 => 2, _ => 3 } }

/// The first read runs on the helper thread: the bar must not ask itself yet.
static NET_WAIT: AtomicBool = AtomicBool::new(false);

pub fn not_yet() -> bool {
    let wait = NET_WAIT.load(Ordering::Acquire);
    if wait { NET_POSTED.store(false, Ordering::Release); }
    wait
}

/// Ask Windows' network parts for the first time on a helper thread (slow right after a sign-in),
/// then let the bar read the state.
pub fn read_soon() {
    NET_WAIT.store(true, Ordering::Release);
    let _ = std::thread::Builder::new().name("network-first".into()).spawn(|| {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let _ = profile_info();
        NET_WAIT.store(false, Ordering::Release);
        post(&NET_MSG, &NET_POSTED);
    });
}

impl Network {
    pub fn new(target: HWND, msg: u32) -> Self {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        NET_MSG.store(msg, Ordering::Relaxed);
        let mut hint = HANDLE::default();
        unsafe { let _ = NotifyNetworkConnectivityHintChange(on_hint, std::ptr::null(), 0, &mut hint); }
        let mut wlan = HANDLE::default();
        let mut ver = 0u32;
        unsafe {
            if WlanOpenHandle(2, std::ptr::null(), &mut ver, &mut wlan) == 0 {
                // connect/disconnect (ACM) and signal-quality changes (MSM)
                let _ = WlanRegisterNotification(wlan, WLAN_SOURCE_ACM | WLAN_SOURCE_MSM, true.into(), on_wlan, std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
            } else { wlan = HANDLE::default(); }
        }
        Network { wlan, _hint: hint, logged: std::cell::Cell::new(false) }
    }

    /// The connection that carries the internet (or the local network), as Windows sees it.
    /// 0.3.0 showed "Ethernet" on Wi-Fi: since Windows 11 24H2 the WLAN connection query needs
    /// location access, and without it any connected adapter (even a virtual one) counted as
    /// wired. Now: WLAN query when allowed (signal %, SSID, band), else Windows' own connection
    /// profile (signal bars, adapter type), and Ethernet only for a real wired adapter.
    pub fn read(&self) -> Net {
        NET_POSTED.store(false, Ordering::Release);
        let mut hint = ConnectivityHint::default();
        let ok = unsafe { GetNetworkConnectivityHint(&mut hint) } == 0;
        let internet = ok && (hint.level == HINT_INTERNET || hint.level == HINT_CONSTRAINED_INTERNET);
        let local = internet || (ok && hint.level == HINT_LOCAL);
        let wlan = self.wifi();
        let profile = profile_info();
        if !self.logged.replace(true) {
            crate::modules::log(&format!("network: wlan query {}, connection profile {}", match &wlan { Ok(_) => "ok".to_string(), Err(e) => format!("unavailable (error {e})") },
                profile.as_ref().map(|p| format!("type {} wlan={} bars={:?}", p.iana, p.wlan, p.bars)).unwrap_or_else(|| "none".into())));
        }
        if let Ok(Some((q, ssid, band))) = wlan {
            return Net::Wifi { bars: bars_for_quality(q), ssid, internet, signal: Some(q.min(100) as u8), band };
        }
        if let Some(p) = profile {
            let internet = internet || p.internet;
            if p.wlan || p.iana == 71 {
                let bars = match p.bars.unwrap_or(4) { 0 | 1 => 0, 2 => 1, 3 | 4 => 2, _ => 3 };
                return Net::Wifi { bars, ssid: p.name, internet, signal: None, band: None };
            }
            if p.wwan { return Net::Mobile { internet }; }
            if p.iana == 6 { return Net::Ethernet { internet }; }
            return Net::Other { internet };
        }
        if local { Net::Other { internet } } else { Net::Offline }
    }

    /// Signal quality (0-100), SSID and band of the connected Wi-Fi interface. Err(code) when
    /// Windows refuses the query (e.g. 5 = access denied without location access).
    fn wifi(&self) -> std::result::Result<Option<(u32, String, Option<&'static str>)>, u32> {
        if self.wlan.is_invalid() { return Ok(None); }
        unsafe {
            let mut list: *mut WlanInterfaceList = std::ptr::null_mut();
            let e = WlanEnumInterfaces(self.wlan, std::ptr::null(), &mut list);
            if e != 0 || list.is_null() { return Err(e); }
            let n = (*list).count as usize;
            let items = std::slice::from_raw_parts((*list).items.as_ptr(), n);
            let mut out = Ok(None);
            for i in items.iter().filter(|i| i.state == WLAN_CONNECTED) {
                let mut size = 0u32;
                let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut kind = 0i32;
                let e = WlanQueryInterface(self.wlan, &i.guid, WLAN_OPCODE_CURRENT_CONNECTION, std::ptr::null(), &mut size, &mut data, &mut kind);
                if e == 0 && !data.is_null() {
                    let a = &*(data as *const WlanConnection);
                    let ssid = String::from_utf8_lossy(&a.ssid[..(a.ssid_len as usize).min(32)]).to_string();
                    let (q, _phy) = (a.signal_quality, a.phy_type);
                    WlanFreeMemory(data);
                    // the channel tells the band (1–14: 2.4 GHz, else 5 GHz; 6 GHz isn't told apart)
                    let mut ch: *mut core::ffi::c_void = std::ptr::null_mut();
                    let band = if WlanQueryInterface(self.wlan, &i.guid, WLAN_OPCODE_CHANNEL_NUMBER, std::ptr::null(), &mut size, &mut ch, &mut kind) == 0 && !ch.is_null() {
                        let c = *(ch as *const u32);
                        WlanFreeMemory(ch);
                        Some(if c <= 14 { "2.4 GHz" } else { "5 GHz" })
                    } else { None };
                    out = Ok(Some((q, ssid, band)));
                    break;
                }
                out = Err(e);
            }
            WlanFreeMemory(list as _);
            out
        }
    }
}

/// What Windows' connection profile for the internet says (WinRT NetworkInformation; no
/// location access needed for the signal bars).
struct ProfileInfo { wlan: bool, wwan: bool, iana: u32, bars: Option<u8>, name: String, internet: bool }

fn profile_info() -> Option<ProfileInfo> {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let wlan = p.IsWlanConnectionProfile().unwrap_or(false);
    let ssid = if wlan { p.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()).map(|s| s.to_string_lossy()).unwrap_or_default() } else { String::new() };
    Some(ProfileInfo {
        wlan,
        wwan: p.IsWwanConnectionProfile().unwrap_or(false),
        iana: p.NetworkAdapter().and_then(|a| a.IanaInterfaceType()).unwrap_or(0),
        bars: p.GetSignalBars().and_then(|b| b.Value()).ok(),
        name: if ssid.is_empty() { p.ProfileName().map(|s| s.to_string_lossy()).unwrap_or_default() } else { ssid },
        internet: p.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::InternetAccess || l == NetworkConnectivityLevel::ConstrainedInternetAccess),
    })
}

impl Network {
    fn first_iface(&self) -> Option<GUID> {
        unsafe {
            let mut list: *mut WlanInterfaceList = std::ptr::null_mut();
            if self.wlan.is_invalid() || WlanEnumInterfaces(self.wlan, std::ptr::null(), &mut list) != 0 || list.is_null() { return None; }
            let g = ((*list).count > 0).then(|| (*list).items[0].guid);
            WlanFreeMemory(list as _);
            g
        }
    }

    /// Ask the adapter for a fresh scan (results arrive as a WLAN notification → WM_NET).
    pub fn scan(&self) {
        if let Some(g) = self.first_iface() { unsafe { WlanScan(self.wlan, &g, std::ptr::null(), std::ptr::null(), std::ptr::null()); } }
    }

    /// Networks in range, strongest first, one entry per SSID.
    pub fn networks(&self) -> Vec<crate::control::WifiNet> {
        let mut out: Vec<crate::control::WifiNet> = Vec::new();
        let Some(g) = self.first_iface() else { return out };
        unsafe {
            let mut list: *mut WlanAvailableList = std::ptr::null_mut();
            if WlanGetAvailableNetworkList(self.wlan, &g, 0, std::ptr::null(), &mut list) != 0 || list.is_null() { return out; }
            let items = std::slice::from_raw_parts((*list).items.as_ptr(), (*list).count as usize);
            for n in items {
                let ssid = String::from_utf8_lossy(&n.ssid[..(n.ssid_len as usize).min(32)]).to_string();
                if ssid.is_empty() { continue; }
                let p = n.profile.iter().position(|&c| c == 0).unwrap_or(256);
                let net = crate::control::WifiNet {
                    ssid, profile: String::from_utf16_lossy(&n.profile[..p]), signal: n.signal,
                    secure: n.secure.as_bool(), connected: n.flags & WLAN_NET_CONNECTED != 0,
                };
                match out.iter_mut().find(|o| o.ssid == net.ssid) {
                    Some(o) => { if net.connected || (!net.profile.is_empty() && o.profile.is_empty()) { *o = net; } }
                    None => out.push(net),
                }
            }
            WlanFreeMemory(list as _);
        }
        out.sort_by_key(|n| (!n.connected, std::cmp::Reverse(n.signal)));
        out
    }

    /// Connect with a saved profile; false if there is none (the caller opens Windows' page).
    pub fn connect(&self, profile: &str) -> bool {
        let Some(g) = self.first_iface() else { return false };
        if profile.is_empty() { return false; }
        let w: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
        let p = WlanConnectionParameters { mode: 0, profile: PCWSTR(w.as_ptr()), ssid: std::ptr::null(), bssid_list: std::ptr::null(), bss_type: 3, flags: 0 };
        unsafe { WlanConnect(self.wlan, &g, &p, std::ptr::null()) == 0 }
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        unsafe {
            if !self._hint.is_invalid() { let _ = CancelMibChangeNotify2(self._hint); }
            if !self.wlan.is_invalid() { WlanCloseHandle(self.wlan, std::ptr::null()); }
        }
    }
}

// ---------------------------------------------------------------- volume

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeChanged;
impl IAudioEndpointVolumeCallback_Impl for VolumeChanged_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> { post(&VOL_MSG, &VOL_POSTED); Ok(()) }
}

/// Default speaker changed (headphones plugged in, Bluetooth): re-attach to the new endpoint.
#[implement(IMMNotificationClient)]
struct DeviceChanged;
impl IMMNotificationClient_Impl for DeviceChanged_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            VOL_REATTACH.store(true, Ordering::Release);
            post(&VOL_MSG, &VOL_POSTED);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &windows::Win32::Foundation::PROPERTYKEY) -> Result<()> { Ok(()) }
}

static VOL_REATTACH: AtomicBool = AtomicBool::new(false);

pub struct Volume {
    enumerator: Option<IMMDeviceEnumerator>,
    _dev_cb: Option<IMMNotificationClient>,
    ep: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)>,
}

impl Volume {
    pub fn new(msg: u32) -> Self {
        VOL_MSG.store(msg, Ordering::Relaxed);
        let enumerator: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        let dev_cb: IMMNotificationClient = DeviceChanged.into();
        if let Some(e) = &enumerator { unsafe { let _ = e.RegisterEndpointNotificationCallback(&dev_cb); } }
        let mut v = Volume { enumerator, _dev_cb: Some(dev_cb), ep: None };
        v.attach();
        v
    }

    fn attach(&mut self) {
        if let Some((ep, cb)) = self.ep.take() { unsafe { let _ = ep.UnregisterControlChangeNotify(&cb); } }
        let Some(e) = &self.enumerator else { return };
        unsafe {
            let Ok(dev) = e.GetDefaultAudioEndpoint(eRender, eConsole) else { return };
            let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
            let cb: IAudioEndpointVolumeCallback = VolumeChanged.into();
            let _ = ep.RegisterControlChangeNotify(&cb);
            self.ep = Some((ep, cb));
        }
    }

    /// (level 0..1, muted), None without a speaker.
    pub fn read(&mut self) -> Option<(f32, bool)> {
        VOL_POSTED.store(false, Ordering::Release);
        if VOL_REATTACH.swap(false, Ordering::AcqRel) { self.attach(); }
        let (ep, _) = self.ep.as_ref()?;
        unsafe { Some((ep.GetMasterVolumeLevelScalar().ok()?, ep.GetMute().map(|m| m.as_bool()).unwrap_or(false))) }
    }

    /// Set an absolute level (Control Center slider).
    pub fn set(&mut self, v: f32) {
        if let Some((ep, _)) = self.ep.as_ref() {
            unsafe {
                let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
                if v > 0.0 { let _ = ep.SetMute(false, std::ptr::null()); }
            }
        }
    }

    /// Change by `delta` (0..1 scale); unmutes when turning up, like the Windows flyout.
    pub fn nudge(&mut self, delta: f32) -> Option<f32> {
        let (ep, _) = self.ep.as_ref()?;
        unsafe {
            let v = ((ep.GetMasterVolumeLevelScalar().ok()? + delta) * 50.0).round() / 50.0;
            let v = v.clamp(0.0, 1.0);
            let _ = ep.SetMasterVolumeLevelScalar(v, std::ptr::null());
            if delta > 0.0 { let _ = ep.SetMute(false, std::ptr::null()); }
            Some(v)
        }
    }
}

impl Volume {
    pub fn toggle_mute(&mut self) -> Option<bool> {
        let (ep, _) = self.ep.as_ref()?;
        unsafe { let m = !ep.GetMute().ok()?.as_bool(); ep.SetMute(m, std::ptr::null()).ok()?; Some(m) }
    }

    /// Mute/unmute the default communications microphone (Fn mic key in shell mode).
    pub fn toggle_mic(&mut self) -> Option<bool> {
        let e = self.enumerator.as_ref()?;
        unsafe {
            let dev = e.GetDefaultAudioEndpoint(eCapture, eCommunications).ok()?;
            let ep = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()?;
            let m = !ep.GetMute().ok()?.as_bool();
            ep.SetMute(m, std::ptr::null()).ok()?;
            Some(m)
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        if let Some((ep, cb)) = self.ep.take() { unsafe { let _ = ep.UnregisterControlChangeNotify(&cb); } }
        if let (Some(e), Some(cb)) = (&self.enumerator, &self._dev_cb) { unsafe { let _ = e.UnregisterEndpointNotificationCallback(cb); } }
    }
}
