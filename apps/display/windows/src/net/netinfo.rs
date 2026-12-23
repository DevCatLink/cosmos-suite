//! Network facts: own IPv4 addresses (pairing screen, discovery), metered state (phone hotspot),
//! and how a tablet's address is reached (USB tethering, Wi-Fi, phone hotspot).

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use galaxy_display_proto::Link;
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};

fn v4(sa: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    unsafe {
        let p = sa.lpSockaddr;
        if p.is_null() || (*p).sa_family != AF_INET { return None; }
        let b = (*(p as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
        Some(Ipv4Addr::new(b.s_b1, b.s_b2, b.s_b3, b.s_b4))
    }
}

pub struct Adapter {
    pub ips: Vec<(Ipv4Addr, u8)>,
    pub usb: bool,
    pub wireless: bool,
}

/// Adapters that are up, with their IPv4 addresses + prefix lengths.
pub fn adapters() -> Vec<Adapter> {
    let mut out = vec![];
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
                    let mut ips = vec![];
                    let mut u = (*a).FirstUnicastAddress;
                    while !u.is_null() {
                        if let Some(ip) = v4(&(*u).Address) { if !ip.is_loopback() { ips.push((ip, (*u).OnLinkPrefixLength)); } }
                        u = (*u).Next;
                    }
                    let desc = (*a).Description.to_string().unwrap_or_default().to_lowercase();
                    // RNDIS / NCM = phone or tablet USB tethering
                    let usb = desc.contains("remote ndis") || desc.contains("rndis") || desc.contains("usb") || desc.contains("ncm");
                    let wireless = (*a).IfType == 71; // IF_TYPE_IEEE80211
                    if !ips.is_empty() { out.push(Adapter { ips, usb, wireless }); }
                }
                a = (*a).Next;
            }
            break;
        }
    }
    out
}

pub fn own_ips() -> Vec<Ipv4Addr> { adapters().into_iter().flat_map(|a| a.ips.into_iter().map(|(ip, _)| ip)).collect() }

fn same_subnet(a: Ipv4Addr, b: Ipv4Addr, prefix: u8) -> bool {
    let m = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32)) };
    u32::from(a) & m == u32::from(b) & m
}

/// How the tablet at `peer` reaches us.
pub fn classify(peer: Option<IpAddr>, metered: bool) -> Link {
    let Some(IpAddr::V4(p)) = peer else { return Link::Unknown };
    if p.is_loopback() { return Link::Usb; } // adb reverse
    for a in adapters() {
        if a.ips.iter().any(|&(ip, pre)| same_subnet(ip, p, pre)) {
            return if a.usb { Link::Usb } else if a.wireless && metered { Link::Hotspot } else { Link::Wifi };
        }
    }
    Link::Unknown
}

/// Internet connection is metered (phone hotspot): shown as "Using phone data" context.
pub fn metered() -> bool {
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    p.GetConnectionCost().map(|c| {
        c.NetworkCostType().map(|t| t != NetworkCostType::Unrestricted && t != NetworkCostType::Unknown).unwrap_or(false)
            || c.Roaming().unwrap_or(false) || c.OverDataLimit().unwrap_or(false)
    }).unwrap_or(false)
}

static PENDING: AtomicBool = AtomicBool::new(false);

/// Refresh now and on every network change (debounced: Windows fires bursts of events).
pub fn start() {
    apply();
    let handler = NetworkStatusChangedEventHandler::new(move |_| {
        if !PENDING.swap(true, Ordering::AcqRel) {
            std::thread::spawn(move || {
                crate::sys::power::background_thread();
                std::thread::sleep(Duration::from_millis(1500));
                PENDING.store(false, Ordering::Release);
                apply();
            });
        }
        Ok(())
    });
    // registered for the life of the process (the token is never used to unregister)
    let _ = NetworkInformation::NetworkStatusChanged(&handler);
}

fn apply() {
    let (ips, m) = (own_ips(), metered());
    crate::state::with(|s| { s.ips = ips; s.metered = m; });
}

#[cfg(test)]
mod tests {
    #[test]
    fn subnet() {
        use std::net::Ipv4Addr;
        assert!(super::same_subnet(Ipv4Addr::new(192, 168, 42, 10), Ipv4Addr::new(192, 168, 42, 129), 24));
        assert!(!super::same_subnet(Ipv4Addr::new(192, 168, 43, 10), Ipv4Addr::new(192, 168, 42, 129), 24));
    }
}
