//! mDNS: advertise this laptop for Quick Share (receive mode) and Cosmos Link, and find
//! phones (Quick Share receivers for sending; the paired Cosmos Link phone).
//! One mdns-sd daemon serves everything; it sleeps in a poller between packets.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::hub::{self, QsDevice};
use crate::qs;

struct Mdns {
    daemon: ServiceDaemon,
    qs: Mutex<Option<ServiceInfo>>,
    link: Mutex<Option<ServiceInfo>>,
    qs_browsing: Mutex<bool>,
}

static M: OnceLock<Mdns> = OnceLock::new();
/// Our Quick Share endpoint id (random per start, like phones do).
static ENDPOINT_ID: OnceLock<[u8; 4]> = OnceLock::new();

fn host_name() -> String {
    let h = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "galaxy-book".into());
    format!("{}.local.", h.to_ascii_lowercase())
}

pub fn endpoint_id() -> [u8; 4] {
    *ENDPOINT_ID.get_or_init(|| {
        let r = qs::random_bytes::<4>();
        // endpoint ids are 4 printable characters
        r.map(|b| b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"[b as usize % 36])
    })
}

pub fn start() -> Result<(), String> {
    let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS: {e}"))?;
    let _ = daemon.set_ip_check_interval(30); // notice new Wi-Fi addresses without polling every 5 s
    let m = Mdns { daemon, qs: Mutex::new(None), link: Mutex::new(None), qs_browsing: Mutex::new(false) };
    if M.set(m).is_err() { return Ok(()); }
    refresh();
    Ok(())
}

fn m() -> Option<&'static Mdns> { M.get() }

/// (Re)register services from the current settings (name, visibility, ports).
pub fn refresh() {
    let Some(m) = m() else { return };
    let (name, visible, qs_port, link_port, link_id) = {
        let s = hub::lock();
        (s.settings.device_name.clone(), s.settings.visible, s.qs_port, s.link_port, s.settings.link_id.clone())
    };
    let host = host_name();
    // Quick Share
    if let Some(old) = m.qs.lock().unwrap().take() { let _ = m.daemon.unregister(old.get_fullname()); }
    if visible && qs_port != 0 {
        let n = qs::b64url(&qs::endpoint_info(&name, qs::DeviceKind::Laptop));
        match ServiceInfo::new(qs::SERVICE_TYPE, &qs::mdns_instance_name(endpoint_id()), &host, "", qs_port, &[("n", n.as_str())][..]) {
            Ok(si) => {
                let si = si.enable_addr_auto();
                if m.daemon.register(si.clone()).is_ok() { *m.qs.lock().unwrap() = Some(si); }
            }
            Err(e) => crate::log(&format!("mdns qs: {e}")),
        }
    }
    // Cosmos Link (always advertised: unpaired phones are refused at the TLS layer)
    if let Some(old) = m.link.lock().unwrap().take() { let _ = m.daemon.unregister(old.get_fullname()); }
    if link_port != 0 {
        let inst: String = name.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-').take(40).collect();
        let props = [("id", link_id.as_str()), ("name", name.as_str()), ("v", "1")];
        if let Ok(si) = ServiceInfo::new(galaxy_link_proto::SERVICE_TYPE, &inst, &host, "", link_port, &props[..]) {
            let si = si.enable_addr_auto();
            if m.daemon.register(si.clone()).is_ok() { *m.link.lock().unwrap() = Some(si); }
        }
    }
}

/// Withdraw every service (Cosmos Share stopping): phones stop seeing the laptop immediately.
pub fn shutdown() {
    let Some(m) = m() else { return };
    for slot in [&m.qs, &m.link] {
        let si = slot.lock().unwrap().take();
        if let Some(si) = si { if let Ok(rx) = m.daemon.unregister(si.get_fullname()) { let _ = rx.recv_timeout(std::time::Duration::from_secs(1)); } }
    }
}

/// Announce again (a phone just started looking: Android sometimes misses services that were
/// announced before its discovery began).
pub fn reannounce() {
    let Some(m) = m() else { return };
    if let Some(si) = m.qs.lock().unwrap().clone() { let _ = m.daemon.register(si); }
}

fn is_own(ip: &IpAddr) -> bool {
    match ip { IpAddr::V4(v4) => hub::lock().net.ips.contains(v4), _ => true }
}

/// Look for phones in Quick Share receive mode (only while the send picker is open: saves power).
pub fn browse_qs(on: bool) {
    let Some(m) = m() else { return };
    let mut b = m.qs_browsing.lock().unwrap();
    if *b == on { return; }
    *b = on;
    if !on {
        let _ = m.daemon.stop_browse(qs::SERVICE_TYPE);
        hub::with(|s| s.qs_devices.clear());
        return;
    }
    let Ok(rx) = m.daemon.browse(qs::SERVICE_TYPE) else { return };
    let _ = std::thread::Builder::new().name("mdns-qs".into()).spawn(move || {
        crate::power::background_thread();
        while let Ok(ev) = rx.recv() {
            match ev {
                ServiceEvent::ServiceResolved(info) => {
                    let Some(ip) = info.get_addresses_v4().into_iter().next().copied() else { continue };
                    if is_own(&IpAddr::V4(ip)) { continue; }
                    let Some(n) = info.get_property_val_str("n") else { continue };
                    let Some((kind, name)) = qs::b64url_decode(n).and_then(|b| qs::parse_endpoint_info(&b)) else { continue };
                    let dev = QsDevice { fullname: info.get_fullname().to_string(), name, kind, addr: SocketAddr::new(IpAddr::V4(ip), info.get_port()) };
                    hub::with(|s| {
                        s.qs_devices.retain(|d| d.fullname != dev.fullname);
                        s.qs_devices.push(dev);
                    });
                }
                ServiceEvent::ServiceRemoved(_, full) => hub::with(|s| s.qs_devices.retain(|d| d.fullname != full)),
                ServiceEvent::SearchStopped(_) => break,
                _ => {}
            }
        }
    });
}
