//! Discovery on UDP [`crate::DISCOVERY_PORT`]: the tablet broadcasts [`PROBE`]; each laptop answers
//! unicast with a [`Here`] JSON. Nothing secret is exchanged: identity is checked later by
//! certificate pinning, the fingerprint here only lets the tablet pick its paired laptop.

use serde::{Deserialize, Serialize};

pub const PROBE: &[u8] = b"GALAXY-DISPLAY-PROBE-1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Here {
    pub id: String,
    pub name: String,
    pub port: u16,
    /// SHA-256 of the laptop certificate.
    pub fp: String,
    #[serde(default)]
    pub v: u32,
}

impl Here {
    pub fn to_bytes(&self) -> Vec<u8> { serde_json::to_vec(self).unwrap_or_default() }
    pub fn parse(b: &[u8]) -> Option<Here> {
        let h: Here = serde_json::from_slice(b).ok()?;
        (h.port != 0 && h.fp.len() == 64).then_some(h)
    }
}

pub fn is_probe(b: &[u8]) -> bool { b == PROBE }
