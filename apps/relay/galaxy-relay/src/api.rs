//! HTTP API of the daemon (JSON bodies, `Authorization: Bearer <device id>.<token>` on every call).
//!
//! | Call | Who | Answer |
//! |---|---|---|
//! | `GET /v1/status` | any device | [`Status`] |
//! | `POST /v1/items` + [`NewItem`] | sender | `201` [`UploadState`] (reserves quota) |
//! | `GET /v1/items/<id>` | sender | [`UploadState`] (how much the server has: resume point) |
//! | `PUT /v1/items/<id>?offset=N` + bytes | sender | [`UploadState`]; `N` must equal `received` |
//! | `POST /v1/items/<id>/done` | sender | [`UploadState`]; the item becomes visible to the recipient |
//! | `GET /v1/poll?since=S&wait=W` | any device | [`Poll`]; waits up to `W` s (≤ 280) until something changed after `S` |
//! | `GET /v1/items/<id>/data` (+ `Range: bytes=N-`) | recipient | the sealed bytes |
//! | `DELETE /v1/items/<id>` | recipient (= delivered) or sender (= cancel) | `204` |
//!
//! Errors: status code + [`ApiError`]. `429` = too many failed logins from this address, `507` =
//! quota or disk full, `413` = item too big.

use serde::{Deserialize, Serialize};

pub const PREFIX: &str = "/v1";
/// Longest long-poll the server allows (nginx is configured with a 300 s read timeout).
pub const MAX_WAIT_S: u64 = 280;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub version: String,
    pub quota_bytes: u64,
    pub used_bytes: u64,
    pub max_item_bytes: u64,
    pub expiry_days: u32,
    /// false when the disk is nearly full: new items are refused.
    pub accepting: bool,
    pub now_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewItem {
    /// Recipient device id.
    pub to: String,
    /// Exact sealed size in bytes.
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UploadState {
    pub id: String,
    pub size: u64,
    pub received: u64,
    pub complete: bool,
    pub expires_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InboxItem {
    pub id: String,
    pub from: String,
    pub size: u64,
    pub created_ms: i64,
    pub expires_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SentState {
    /// Still being uploaded.
    Uploading,
    /// On the server, waiting for the recipient.
    Waiting,
    /// The recipient downloaded and confirmed it.
    Delivered,
    /// Not picked up in time, or cancelled: deleted.
    Expired,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SentItem {
    pub id: String,
    pub to: String,
    pub size: u64,
    pub state: SentState,
    pub created_ms: i64,
    pub expires_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Poll {
    /// Change counter for this device; pass it back as `since` on the next poll.
    pub seq: u64,
    /// Complete items addressed to this device.
    pub inbox: Vec<InboxItem>,
    /// Items this device sent (also delivered/expired ones for a few days, so the sender can show it).
    pub sent: Vec<SentItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiError { pub error: String }

/// One entry of the devices file the laptop maintains (`/etc/galaxy-relay/devices/devices.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
    /// "laptop" or "phone" (shown in logs only).
    #[serde(default)]
    pub kind: String,
    /// SHA-256 (hex) of the device's token. The token itself never leaves the device.
    pub token_sha256: String,
    #[serde(default)]
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct DevicesFile {
    #[serde(default = "one")]
    pub v: u32,
    pub devices: Vec<DeviceEntry>,
}
fn one() -> u32 { 1 }

impl DevicesFile {
    /// Checks everything the server relies on (ids are path-safe, hashes are hashes, no duplicates).
    pub fn validate(&self) -> Result<(), String> {
        if self.devices.len() > 16 { return Err("at most 16 devices".into()); }
        let mut seen = std::collections::HashSet::new();
        for d in &self.devices {
            if !crate::valid_id(&d.id) { return Err(format!("bad device id {:?}", d.id)); }
            if d.token_sha256.len() != 64 || !d.token_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("bad token hash for {}", d.id));
            }
            if d.name.chars().count() > 64 || d.name.chars().any(char::is_control) { return Err("bad device name".into()); }
            if !seen.insert(&d.id) { return Err(format!("duplicate device {}", d.id)); }
        }
        Ok(())
    }
}

/// What `galaxy-relay info` / `devices-put` print for the laptop (read over SSH, so trusted).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ServerInfo {
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
    pub version: String,
    /// "192.168.1.10:47851", empty if the LAN listener is off.
    pub lan: String,
    /// SHA-256 of the LAN certificate (pinned by the clients).
    pub lan_fp: String,
    /// Public base URL, e.g. "https://relay.example.org" or "https://www.example.org/relay".
    pub public_url: String,
    pub devices: usize,
}
