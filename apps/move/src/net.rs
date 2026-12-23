//! How the laptops find each other. Direct first: the new one opens its own wireless link (Wi-Fi
//! Direct, no router and no internet), the old one joins it. If a laptop can't do that, or there is
//! a network cable, the same question goes out on every network they share.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::WiFiDirect::*;
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::*;
use windows::Security::Credentials::PasswordCredential;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::core::{GUID, HSTRING, PCWSTR};

use crate::code::Link;
use crate::proto::{FIND_PORT, PORT};

const ASK: &str = "GMOVE1?";
const HERE: &str = "GMOVE1!";
/// Windows gives itself this address on a wireless link it opens.
const HOST_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 137, 1);

// ---------------------------------------------------------------- new laptop

/// The open wireless link; closes when dropped.
pub enum Host { Direct(WiFiDirectAdvertisementPublisher, Option<WiFiDirectConnectionListener>), Hotspot(NetworkOperatorTetheringManager) }

impl Host {
    /// `fast`: Windows' mobile hotspot, because only that one lets a program ask for the 5 GHz band.
    /// It needs a network to share, so without one it is Wi-Fi Direct, on the band Windows picks.
    pub fn open(l: &Link, fast: bool) -> Result<Host, String> {
        if fast && let Some(h) = Self::hotspot(l) { return Ok(h); }
        Self::wifi_direct(l)
    }
    pub fn is_hotspot(&self) -> bool { matches!(self, Host::Hotspot(_)) }

    /// For this one time only: the name and password of the laptop's own hotspot stay as they are.
    fn hotspot(l: &Link) -> Option<Host> {
        let m = NetworkOperatorTetheringManager::CreateFromConnectionProfile(&NetworkInformation::GetInternetConnectionProfile().ok()?).ok()?;
        // already in use for something else: leave it alone
        if m.TetheringOperationalState().ok()? != TetheringOperationalState::Off { return None; }
        let c = NetworkOperatorTetheringSessionAccessPointConfiguration::new().ok()?;
        if !c.IsBandSupported(TetheringWiFiBand::FiveGigahertz).ok()? { return None; }
        c.SetSsid(&HSTRING::from(l.ssid.as_str())).ok()?;
        c.SetPassphrase(&HSTRING::from(l.passphrase.as_str())).ok()?;
        c.SetBand(TetheringWiFiBand::FiveGigahertz).ok()?;
        c.SetAuthenticationKind(TetheringWiFiAuthenticationKind::Wpa2).ok()?;
        let r = m.StartTetheringAsync2(&c).ok()?.join().ok()?;
        let host = Host::Hotspot(m);
        (r.Status().ok()? == TetheringOperationStatus::Success).then_some(host)
    }

    fn wifi_direct(l: &Link) -> Result<Host, String> {
        let e = |e: windows::core::Error| if e.message().is_empty() { format!("Windows error 0x{:08X}", e.code().0 as u32) } else { e.message() };
        let publisher = WiFiDirectAdvertisementPublisher::new().map_err(e)?;
        let ad = publisher.Advertisement().map_err(e)?;
        ad.SetIsAutonomousGroupOwnerEnabled(true).map_err(e)?;
        let s = ad.LegacySettings().map_err(e)?;
        s.SetIsEnabled(true).map_err(e)?;
        s.SetSsid(&HSTRING::from(l.ssid.as_str())).map_err(e)?;
        let c = PasswordCredential::new().map_err(e)?;
        c.SetPassword(&HSTRING::from(l.passphrase.as_str())).map_err(e)?;
        s.SetPassphrase(&c).map_err(e)?;
        // Windows asks the program about each device that joins, and keeps it only while we hold on to it.
        // Joining already took the link's password; the move itself is protected by the code again.
        let listener = WiFiDirectConnectionListener::new().ok();
        if let Some(li) = &listener {
            let kept = Arc::new(std::sync::Mutex::new(Vec::<WiFiDirectDevice>::new()));
            let _ = li.ConnectionRequested(&TypedEventHandler::new(move |_, args: windows::core::Ref<WiFiDirectConnectionRequestedEventArgs>| {
                let info: DeviceInformation = args.ok()?.GetConnectionRequest()?.DeviceInformation()?;
                let (id, kept) = (info.Id()?, kept.clone());
                std::thread::spawn(move || if let Ok(d) = WiFiDirectDevice::FromIdAsync(&id).and_then(|o| o.join()) { kept.lock().unwrap().push(d); });
                Ok(())
            }));
        }
        publisher.Start().map_err(e)?;
        let end = Instant::now() + Duration::from_secs(12);
        loop {
            match publisher.Status().map_err(e)? {
                WiFiDirectAdvertisementPublisherStatus::Started => return Ok(Host::Direct(publisher, listener)),
                WiFiDirectAdvertisementPublisherStatus::Aborted => return Err("Windows couldn't open the direct link (is Wi-Fi switched on?)".into()),
                _ if Instant::now() > end => return Err("Windows didn't open the direct link in time".into()),
                _ => std::thread::sleep(Duration::from_millis(150)),
            }
        }
    }
    pub fn up(&self) -> bool {
        match self {
            Host::Direct(p, _) => p.Status().is_ok_and(|s| s == WiFiDirectAdvertisementPublisherStatus::Started),
            Host::Hotspot(m) => m.TetheringOperationalState().is_ok_and(|s| s != TetheringOperationalState::Off),
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        match self {
            Host::Direct(p, _) => { let _ = p.Stop(); }
            Host::Hotspot(m) => { let _ = m.StopTetheringAsync().and_then(|o| o.join()); }
        }
    }
}

/// Answers "is the laptop with this code here?" until `stop`.
pub fn answer(tag: String, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, FIND_PORT)) else { return };
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let (ask, here) = (format!("{ASK}{tag}"), format!("{HERE}{tag}"));
        let mut b = [0u8; 64];
        while !stop.load(Ordering::Relaxed) {
            match s.recv_from(&mut b) {
                Ok((n, from)) if &b[..n] == ask.as_bytes() => { let _ = s.send_to(here.as_bytes(), from); }
                // Windows reports a closed port of an earlier reply here: not our problem
                _ => {}
            }
        }
    });
}

pub fn addresses() -> Vec<Ipv4Addr> {
    if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter_map(|i| match i.ip() { IpAddr::V4(a) if !a.is_loopback() => Some(a), _ => None }).collect()
}

// ---------------------------------------------------------------- old laptop

/// One round of looking (about 2 s): asks on every network and tries the direct link's address.
pub fn find(tag: &str, own: Option<IpAddr>, joined: bool) -> Option<(TcpStream, bool)> {
    let mut to: Vec<IpAddr> = own.into_iter().collect();
    let ask = format!("{ASK}{tag}");
    let here = format!("{HERE}{tag}");
    let mut socks = vec![];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        let if_addrs::IfAddr::V4(a) = &i.addr else { continue };
        let Ok(s) = UdpSocket::bind((a.ip, 0)) else { continue };
        let _ = (s.set_broadcast(true), s.set_read_timeout(Some(Duration::from_millis(50))));
        for t in [Ipv4Addr::BROADCAST, a.broadcast.unwrap_or(Ipv4Addr::BROADCAST)] { let _ = s.send_to(ask.as_bytes(), (t, FIND_PORT)); }
        socks.push(s);
    }
    // and once wherever Windows would send it by itself
    if let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        let _ = (s.set_broadcast(true), s.set_read_timeout(Some(Duration::from_millis(50))));
        let _ = s.send_to(ask.as_bytes(), (Ipv4Addr::BROADCAST, FIND_PORT));
        #[cfg(feature = "selftest")]
        let _ = s.send_to(ask.as_bytes(), (Ipv4Addr::LOCALHOST, FIND_PORT));
        socks.push(s);
    }
    let end = Instant::now() + Duration::from_millis(800);
    let mut b = [0u8; 64];
    while Instant::now() < end && !socks.is_empty() {
        for s in &socks { while let Ok((n, from)) = s.recv_from(&mut b) { if &b[..n] == here.as_bytes() && !to.contains(&from.ip()) { to.push(from.ip()); } } }
    }
    // the direct link is the first choice whenever it is up
    if joined { to.retain(|a| *a != IpAddr::V4(HOST_IP)); to.insert(0, HOST_IP.into()); }
    to.iter().find_map(|a| TcpStream::connect_timeout(&SocketAddr::new(*a, PORT), Duration::from_millis(1500)).ok().map(|s| (s, *a == IpAddr::V4(HOST_IP))))
}

/// This laptop as a guest on the new one's link. The network is forgotten again when dropped, and
/// Windows then goes back to the usual one.
pub struct Guest { wlan: HANDLE, guid: GUID, name: HSTRING }

impl Guest {
    pub fn join(l: &Link) -> Result<Guest, String> {
        let fail = |what: &str, c: u32| format!("{what} ({})", std::io::Error::from_raw_os_error(c as i32));
        unsafe {
            let (mut v, mut h) = (0u32, HANDLE::default());
            let r = WlanOpenHandle(2, None, &mut v, &mut h);
            if r != 0 { return Err(fail("Windows' Wi-Fi service isn't running", r)); }
            let mut p = std::ptr::null_mut::<WLAN_INTERFACE_INFO_LIST>();
            let r = WlanEnumInterfaces(h, None, &mut p);
            let guid = if r == 0 && !p.is_null() {
                let g = ((*p).dwNumberOfItems > 0).then(|| (*p).InterfaceInfo[0].InterfaceGuid);
                WlanFreeMemory(p as _);
                g
            } else { None };
            let Some(guid) = guid else { WlanCloseHandle(h, None); return Err("This laptop has no Wi-Fi that is switched on".into()) };
            // both values are our own hex and letters: nothing in them needs escaping
            let xml = format!(r#"<?xml version="1.0"?><WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1"><name>{n}</name><SSIDConfig><SSID><name>{n}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>manual</connectionMode><MSM><security><authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{k}</keyMaterial></sharedKey></security></MSM></WLANProfile>"#, n = l.ssid, k = l.passphrase);
            let mut why = 0u32;
            // 2 = WLAN_PROFILE_USER: for this account only, so no admin rights are needed
            let r = WlanSetProfile(h, &guid, 2, &HSTRING::from(xml), PCWSTR::null(), true, None, &mut why);
            if r != 0 { WlanCloseHandle(h, None); return Err(fail("Windows didn't accept the direct link", r)); }
            let g = Guest { wlan: h, guid, name: HSTRING::from(l.ssid.as_str()) };
            steady(h, &g.guid);
            g.connect();
            Ok(g)
        }
    }
    /// Asks Windows to connect (again); it looks for the link by itself.
    pub fn connect(&self) {
        let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(self.name.as_ptr()), pDot11Ssid: std::ptr::null_mut(), pDesiredBssidList: std::ptr::null_mut(), dot11BssType: dot11_BSS_type_any, dwFlags: 0 };
        unsafe { WlanConnect(self.wlan, &self.guid, &p, None); }
    }
}
impl Drop for Guest { fn drop(&mut self) { unsafe { WlanDeleteProfile(self.wlan, &self.guid, &self.name, None); WlanCloseHandle(self.wlan, None); } } }
// SAFETY: the WLAN handle may be used from any thread
unsafe impl Send for Guest {}

/// No searching for other networks and no power saving pauses on this Wi-Fi while `h` is open.
unsafe fn steady(h: HANDLE, guid: &GUID) {
    let (off, on) = (0i32, 1i32);
    unsafe {
        WlanSetInterface(h, guid, wlan_intf_opcode_background_scan_enabled, 4, &off as *const _ as _, None);
        WlanSetInterface(h, guid, wlan_intf_opcode_media_streaming_mode, 4, &on as *const _ as _, None);
    }
}

/// Tells both windows every few seconds how fast the link is, as long as the connection lives.
pub fn watch_link(w: &crate::proto::SharedWriter, sh: &crate::model::Shared) {
    let (w, sh) = (Arc::downgrade(w), sh.clone());
    std::thread::spawn(move || {
        while let Some(w) = w.upgrade() {
            if let Some(l) = link_now() {
                sh.with(|s| s.link = Some(l));
                if w.lock().unwrap().json(crate::proto::LINK, &l).is_err() { return; }
            }
            drop(w);
            std::thread::sleep(Duration::from_secs(4));
        }
    });
}

/// This laptop's Wi-Fi: (channel, kbit/s it sends with).
fn link_now() -> Option<(u32, u32)> {
    unsafe {
        let (mut v, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut v, &mut h) != 0 { return None; }
        let mut p = std::ptr::null_mut::<WLAN_INTERFACE_INFO_LIST>();
        let guid = (WlanEnumInterfaces(h, None, &mut p) == 0 && !p.is_null()).then(|| { let g = ((*p).dwNumberOfItems > 0).then(|| (*p).InterfaceInfo[0].InterfaceGuid); WlanFreeMemory(p as _); g }).flatten();
        let ask = |op, size: u32| {
            let (mut n, mut d) = (0u32, std::ptr::null_mut::<std::ffi::c_void>());
            (WlanQueryInterface(h, &guid?, op, None, &mut n, &mut d, None) == 0 && !d.is_null() && n >= size).then_some(d)
        };
        let ch = ask(wlan_intf_opcode_channel_number, 4).map(|d| { let c = *(d as *const u32); WlanFreeMemory(d); c });
        let rate = ask(wlan_intf_opcode_current_connection, std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() as u32).map(|d| { let r = (*(d as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.ulTxRate; WlanFreeMemory(d); r });
        WlanCloseHandle(h, None);
        Some((ch.unwrap_or(0), rate?))
    }
}
