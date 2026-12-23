//! The GameStream / Sunshine host API (the HTTP side of Moonlight): server info, pairing, app list,
//! launch/resume/quit, box art, discovery (mDNS) and wake-on-LAN.

pub mod cert;
pub mod discover;
pub mod host;
pub mod http;
pub mod pair;
pub mod xml;

/// Moonlight clients all send this fixed id; Sunshine tells clients apart by their certificate.
pub const UNIQUE_ID: &str = "0123456789ABCDEF";
pub const HTTP_PORT: u16 = 47989;
pub const HTTPS_PORT: u16 = 47984;

/// Random 32-hex-digit request id (`uuid=` on every request, like Moonlight).
pub fn request_uuid() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::getrandom(&mut b);
    xml::hex(&b)
}

/// Send the wake-on-LAN magic packet for `mac` ("AA:BB:CC:DD:EE:FF") to the broadcast address and
/// to the host's last known address, on the ports Moonlight uses.
pub fn wake(mac: &str, last_ip: Option<&str>) -> Result<(), String> {
    let bytes: Vec<u8> = mac.split([':', '-']).filter_map(|h| u8::from_str_radix(h, 16).ok()).collect();
    if bytes.len() != 6 { return Err("This host has no MAC address saved yet (connect to it once while it's on).".into()); }
    let mut pkt = vec![0xFFu8; 6];
    for _ in 0..16 { pkt.extend_from_slice(&bytes); }
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_broadcast(true).map_err(|e| e.to_string())?;
    let mut targets = vec!["255.255.255.255".to_string()];
    if let Some(ip) = last_ip.filter(|s| !s.is_empty()) { targets.push(ip.to_string()); }
    let mut sent = false;
    for t in &targets {
        for port in [9u16, 7, 47998, 47999, 48000, 48002, 48010] {
            if sock.send_to(&pkt, (t.as_str(), port)).is_ok() { sent = true; }
        }
    }
    if sent { Ok(()) } else { Err("Couldn't send the wake-up packet on this network.".into()) }
}
