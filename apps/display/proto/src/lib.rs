//! # Cosmos Display protocol (laptop <-> tablet)
//!
//! The laptop (Galaxy Book S, `GalaxyDisplay.exe`) is the server, the tablet (Tab S6 Lite,
//! `GalaxyDisplay.apk`) the client. Pure Rust, no OS APIs: callers own sockets, threads and UI.
//!
//! ## Discovery ([`disc`])
//! The tablet broadcasts a probe to UDP [`DISCOVERY_PORT`]; every laptop running Cosmos Display
//! answers unicast with its id, name, TLS port and certificate fingerprint. Multicast/mDNS is
//! not used: Android filters multicast without a Wi-Fi multicast lock, and phone hotspots often
//! drop it. USB: `adb reverse tcp:47830 tcp:47830` lets the tablet reach the laptop on
//! `127.0.0.1`; with USB tethering the laptop answers probes on the tether interface.
//!
//! ## Control channel ([`chan`])
//! TLS 1.3 on TCP [`TCP_PORT`], certificates pinned exactly like Cosmos Link (reuses
//! `galaxy_link_proto::{pair, tls}`): the laptop shows a 6-digit code (and a QR code with
//! `galaxydisplay://pair?...` that the tablet's camera app opens), the tablet proves it knows the
//! code with `pair::proof`, both pin the other's certificate fingerprint.
//! Frames: `u32 BE header length` + JSON header ([`Msg`]) + optional binary payload of `len` bytes.
//!
//! ## Video
//! H.264 Annex-B access units, one per changed screen (idle = no frames).
//! - TCP mode: `video` messages on the TLS channel (used over USB, and when UDP is blocked).
//! - UDP mode ([`udp`]): AES-128-GCM packets keyed from the TLS session (exporter), ~1.1 KB
//!   chunks plus one XOR parity chunk per 8, so a single lost packet per group is repaired
//!   without a retransmit; a frame that can't be repaired makes the tablet ask for a key frame.
//!
//! The tablet acknowledges every displayed frame (`ack`), which bounds the frames in flight
//! (latency never builds up in buffers) and carries the measured latency back to the laptop.

pub mod chan;
pub mod disc;
pub mod frame;
pub mod msg;
pub mod udp;
pub mod wfd;

pub use galaxy_link_proto::{pair, tls};
pub use msg::*;

/// TLS control channel (TCP) and UDP video (same number, different protocol).
pub const TCP_PORT: u16 = 47830;
pub const UDP_PORT: u16 = 47830;
/// Discovery probes (UDP broadcast from the tablet).
pub const DISCOVERY_PORT: u16 = 47831;
/// Bumped on incompatible changes; sent in `hello`.
pub const PROTO_VERSION: u32 = 1;
/// Largest JSON header / payload accepted on the control channel.
pub const MAX_HEADER: usize = 64 * 1024;
pub const MAX_PAYLOAD: usize = 8 << 20;
/// Deep-link scheme the pairing QR code uses (registered by the Android app).
pub const PAIR_SCHEME: &str = "galaxydisplay";

/// Monotonic-enough wall clock in microseconds (used for latency measurement; both sides
/// estimate the offset between their clocks with ping/pong, so absolute agreement isn't needed).
pub fn now_us() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0)
}

/// Pairing QR payload: same fields as Cosmos Link's, with the Cosmos Display scheme.
pub fn pair_url(p: &pair::PairInfo) -> String {
    p.to_url().replacen("galaxylink://", "galaxydisplay://", 1)
}

pub fn parse_pair_url(url: &str) -> Option<pair::PairInfo> {
    let rest = url.trim().strip_prefix("galaxydisplay://")?;
    pair::PairInfo::parse(&format!("galaxylink://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pair_url_roundtrip() {
        let p = pair::PairInfo { host: "10.0.0.2:47830".into(), id: pair::gen_uuid(), code: "123456".into(), fp: "cd".repeat(32) };
        let u = pair_url(&p);
        assert!(u.starts_with("galaxydisplay://pair?host=10.0.0.2:47830"));
        assert_eq!(parse_pair_url(&u), Some(p));
        assert!(parse_pair_url("galaxylink://pair?host=a").is_none());
    }
}
