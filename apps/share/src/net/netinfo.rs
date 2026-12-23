//! Network facts the UI and the phone link need: Wi-Fi name, own IPv4 addresses, default
//! gateways (the phone, when tethered to its hotspot), metered state, and change notifications.

use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};

use crate::hub::{self, Net};

fn v4(sa: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    unsafe {
        let p = sa.lpSockaddr;
        if p.is_null() || (*p).sa_family != AF_INET { return None; }
        let b = (*(p as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
        Some(Ipv4Addr::new(b.s_b1, b.s_b2, b.s_b3, b.s_b4))
    }
}

/// (own addresses, default gateways, address of the adapter with a gateway) of adapters that are up.
pub fn addresses() -> (Vec<Ipv4Addr>, Vec<Ipv4Addr>, Option<Ipv4Addr>) {
    let (mut ips, mut gws, mut primary) = (vec![], vec![], None);
    unsafe {
        let mut len = 16 * 1024u32;
        for _ in 0..3 {
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            let r = GetAdaptersAddresses(AF_INET.0 as u32, GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_DNS_SERVER | GAA_FLAG_SKIP_MULTICAST, None, Some(p), &mut len);
            if r == 111 { continue; } // ERROR_BUFFER_OVERFLOW: len now holds the needed size
            if r != 0 { break; }
            let mut a = p;
            while !a.is_null() {
                if (*a).OperStatus == IfOperStatusUp {
                    let mut mine = vec![];
                    let mut u = (*a).FirstUnicastAddress;
                    while !u.is_null() { if let Some(ip) = v4(&(*u).Address) { if !ip.is_loopback() && !ip.is_link_local() { mine.push(ip); } } u = (*u).Next; }
                    let mut has_gw = false;
                    let mut g = (*a).FirstGatewayAddress;
                    while !g.is_null() { if let Some(ip) = v4(&(*g).Address) { if !ip.is_unspecified() { gws.push(ip); has_gw = true; } } g = (*g).Next; }
                    if has_gw && primary.is_none() { primary = mine.first().copied(); }
                    ips.extend(mine);
                }
                a = (*a).Next;
            }
            break;
        }
    }
    (ips, gws, primary)
}

/// (network name, metered) of the internet connection.
pub fn profile() -> (Option<String>, bool) {
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return (None, false) };
    // The Wi-Fi SSID itself needs location permission on Windows 11 24H2+; the profile name
    // is the SSID for every Wi-Fi network Windows created automatically.
    let name = p.ProfileName().ok().map(|s| s.to_string_lossy()).filter(|s| !s.is_empty());
    let metered = p.GetConnectionCost().map(|c| {
        c.NetworkCostType().map(|t| t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown).unwrap_or(false)
            || c.Roaming().unwrap_or(false) || c.OverDataLimit().unwrap_or(false)
    }).unwrap_or(false);
    (name, metered)
}

pub fn read() -> Net {
    let (ssid, metered) = profile();
    let (ips, gateways, primary) = addresses();
    Net { ssid, metered, ips, gateways, primary }
}

static PENDING: AtomicBool = AtomicBool::new(false);

/// Refresh now and on every network change (debounced: Windows fires bursts of events).
pub fn start(on_change: fn()) {
    apply(on_change);
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        if !PENDING.swap(true, Ordering::AcqRel) {
            std::thread::spawn(move || {
                crate::power::background_thread();
                std::thread::sleep(Duration::from_millis(1500));
                PENDING.store(false, Ordering::Release);
                apply(on_change);
            });
        }
        Ok(())
    });
    // registered for the life of the process (never removed)
    let _ = NetworkInformation::NetworkStatusChanged(&handler);
}

fn apply(on_change: fn()) {
    let n = read();
    let changed = { let s = hub::lock(); s.net.ips != n.ips || s.net.gateways != n.gateways || s.net.ssid != n.ssid || s.net.metered != n.metered };
    hub::with(|s| s.net = n);
    if changed { on_change(); }
}
