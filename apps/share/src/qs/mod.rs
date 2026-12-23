//! Quick Share (formerly Nearby Share) over Wi-Fi LAN: what Cosmos and other Android phones speak.
//!
//! Protocol knowledge and the message flow come from rquickshare (Martichou/rquickshare, GPL-3.0,
//! itself based on grishka/NearDrop); this is a rewrite for blocking std threads on Windows
//! (no tokio), with the .proto files from rquickshare / Chromium compiled by prost (see `proto/`).

pub mod crypto;
pub mod inbound;
pub mod outbound;

use std::io::{Read, Write};
use std::net::TcpStream;

use prost::Message;

#[allow(clippy::all, dead_code)]
pub mod proto {
    pub mod connections { include!("proto/location.nearby.connections.rs"); }
    pub mod securegcm { include!("proto/securegcm.rs"); }
    pub mod securemessage { include!("proto/securemessage.rs"); }
    pub mod sharing { include!("proto/sharing.nearby.rs"); }
}

use proto::connections as nc;
use proto::sharing as sh;

/// mDNS service type of Quick Share (the service id FC9F5ED42C8A).
pub const SERVICE_TYPE: &str = "_FC9F5ED42C8A._tcp.local.";
/// Frames larger than this are refused (the protocol never needs more; protects memory).
const MAX_FRAME: usize = 5 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind { Unknown = 0, Phone = 1, Tablet = 2, Laptop = 3 }

impl DeviceKind {
    pub fn from_raw(v: u8) -> Self { match v { 1 => Self::Phone, 2 => Self::Tablet, 3 => Self::Laptop, _ => Self::Unknown } }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = getrandom::fill(&mut b);
    b
}

/// Endpoint info: 1 byte (version|visibility|type<<1), 16 random bytes, name length, UTF-8 name.
pub fn endpoint_info(name: &str, kind: DeviceKind) -> Vec<u8> {
    let mut v = vec![(kind as u8) << 1];
    v.extend_from_slice(&random_bytes::<16>());
    let n = &name.as_bytes()[..name.len().min(255)];
    v.push(n.len() as u8);
    v.extend_from_slice(n);
    v
}

pub fn parse_endpoint_info(b: &[u8]) -> Option<(DeviceKind, String)> {
    if b.len() < 18 { return None; }
    let kind = DeviceKind::from_raw((b[0] >> 1) & 7);
    let n = b[17] as usize;
    let name = String::from_utf8_lossy(b.get(18..18 + n)?).into_owned();
    Some((kind, name))
}

/// mDNS instance name: base64url(0x23 | endpoint id (4) | service id FC9F5E | 0x0000).
pub fn mdns_instance_name(endpoint_id: [u8; 4]) -> String {
    let mut b = vec![0x23];
    b.extend_from_slice(&endpoint_id);
    b.extend_from_slice(&[0xFC, 0x9F, 0x5E, 0, 0]);
    b64url(&b)
}

pub fn b64url(data: &[u8]) -> String {
    galaxy_link_proto::ipc::base64(data).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62, b'_' | b'/' => 63, b'=' => break, _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((acc >> bits) as u8); }
    }
    Some(out)
}

/// 4-byte big-endian length + body.
pub fn read_frame(s: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut l = [0u8; 4];
    s.read_exact(&mut l)?;
    let n = u32::from_be_bytes(l) as usize;
    if n > MAX_FRAME { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large")); }
    let mut b = vec![0u8; n];
    s.read_exact(&mut b)?;
    Ok(b)
}

pub fn write_frame(s: &mut TcpStream, body: &[u8]) -> std::io::Result<()> {
    let mut v = Vec::with_capacity(body.len() + 4);
    v.extend_from_slice(&(body.len() as u32).to_be_bytes());
    v.extend_from_slice(body);
    s.write_all(&v)
}

// ---- small constructors for the frames both directions use

fn offline(t: nc::v1_frame::FrameType, f: impl FnOnce(&mut nc::V1Frame)) -> nc::OfflineFrame {
    let mut v1 = nc::V1Frame { r#type: Some(t.into()), ..Default::default() };
    f(&mut v1);
    nc::OfflineFrame { version: Some(nc::offline_frame::Version::V1.into()), v1: Some(v1) }
}

pub fn connection_response_accept() -> Vec<u8> {
    offline(nc::v1_frame::FrameType::ConnectionResponse, |v| {
        v.connection_response = Some(nc::ConnectionResponseFrame {
            response: Some(nc::connection_response_frame::ResponseStatus::Accept.into()),
            os_info: Some(nc::OsInfo { r#type: Some(nc::os_info::OsType::Windows.into()) }),
            ..Default::default()
        });
    }).encode_to_vec()
}

pub fn keep_alive(ack: bool) -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::KeepAlive, |v| v.keep_alive = Some(nc::KeepAliveFrame { ack: Some(ack) }))
}

pub fn disconnection() -> nc::OfflineFrame {
    offline(nc::v1_frame::FrameType::Disconnection, |v| v.disconnection = Some(Default::default()))
}

pub fn payload_frame(header: nc::payload_transfer_frame::PayloadHeader, offset: i64, flags: i32, body: Vec<u8>) -> nc::OfflineFrame {
    use nc::payload_transfer_frame::{PacketType, PayloadChunk};
    offline(nc::v1_frame::FrameType::PayloadTransfer, |v| {
        v.payload_transfer = Some(nc::PayloadTransferFrame {
            packet_type: Some(PacketType::Data.into()),
            payload_header: Some(header),
            payload_chunk: Some(PayloadChunk { offset: Some(offset), flags: Some(flags), body: Some(body) }),
            ..Default::default()
        });
    })
}

pub fn sharing_frame(t: sh::v1_frame::FrameType, f: impl FnOnce(&mut sh::V1Frame)) -> sh::Frame {
    let mut v1 = sh::V1Frame { r#type: Some(t.into()), ..Default::default() };
    f(&mut v1);
    sh::Frame { version: Some(sh::frame::Version::V1.into()), v1: Some(v1) }
}

pub fn paired_key_encryption() -> sh::Frame {
    sharing_frame(sh::v1_frame::FrameType::PairedKeyEncryption, |v| {
        v.paired_key_encryption = Some(sh::PairedKeyEncryptionFrame {
            secret_id_hash: Some(random_bytes::<6>().to_vec()),
            signed_data: Some(random_bytes::<72>().to_vec()),
            ..Default::default()
        });
    })
}

pub fn paired_key_result_unable() -> sh::Frame {
    sharing_frame(sh::v1_frame::FrameType::PairedKeyResult, |v| {
        v.paired_key_result = Some(sh::PairedKeyResultFrame {
            status: Some(sh::paired_key_result_frame::Status::Unable.into()),
        });
    })
}

pub fn random_i64() -> i64 { i64::from_le_bytes(random_bytes::<8>()) & i64::MAX }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoint_info_roundtrip() {
        let e = endpoint_info("Galaxy Book S", DeviceKind::Laptop);
        assert_eq!(parse_endpoint_info(&e), Some((DeviceKind::Laptop, "Galaxy Book S".into())));
        let n = mdns_instance_name([1, 2, 3, 4]);
        assert_eq!(b64url_decode(&n).unwrap(), vec![0x23, 1, 2, 3, 4, 0xFC, 0x9F, 0x5E, 0, 0]);
    }
}
