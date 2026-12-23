//! Small JSON/binary files in the app's private files dir. Written atomically (tmp + rename) and
//! only when something changed, so flash writes stay rare.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use galaxy_link_proto::pair::{gen_uuid, TrustStore};
use galaxy_link_proto::tls::Identity;
use linkshared::Settings;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub struct Store { dir: PathBuf }

/// Extra facts about the paired laptop that the trust store doesn't hold.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PeerExtra {
    /// Last address that worked ("ip:port"): tried before mDNS, which saves a discovery round.
    pub last_addr: String,
    pub model: String,
}

/// An interrupted incoming file: MediaStore item (still IS_PENDING) to resume into.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Partial { pub uri: String, pub name: String }

impl Store {
    pub fn new(dir: &Path) -> Store { Store { dir: dir.to_path_buf() } }

    pub fn path(&self, name: &str) -> PathBuf { self.dir.join(name) }

    fn load<T: DeserializeOwned + Default>(&self, name: &str) -> T {
        galaxy_relay::read_state(&self.path(name))
    }

    fn save<T: Serialize>(&self, name: &str, v: &T) {
        if let Ok(b) = serde_json::to_vec_pretty(v) { let _ = galaxy_relay::write_state(&self.path(name), &b); }
    }

    /// This phone's TLS identity, created on first start.
    pub fn identity(&self, device_name: &str) -> Identity {
        let p = self.path("identity.bin");
        if let Some(id) = fs::read(&p).ok().and_then(|b| Identity::from_bytes(&b)) { return id; }
        let id = Identity::generate(device_name).expect("certificate generation");
        let _ = galaxy_relay::write_state(&p, &id.to_bytes());
        id
    }

    /// Stable device uuid (sent as `id` when pairing).
    pub fn device_id(&self) -> String {
        let p = self.path("device_id");
        if let Ok(s) = fs::read_to_string(&p) { if s.trim().len() == 36 { return s.trim().to_string(); } }
        let id = gen_uuid();
        let _ = galaxy_relay::write_state(&p, id.as_bytes());
        id
    }

    pub fn trust(&self) -> TrustStore { self.load("trust.json") }
    pub fn save_trust(&self, t: &TrustStore) { self.save("trust.json", t) }

    pub fn peer_extra(&self) -> PeerExtra { self.load("peer.json") }
    pub fn save_peer_extra(&self, p: &PeerExtra) { self.save("peer.json", p) }

    pub fn settings(&self) -> Settings { self.load("settings.json") }
    pub fn save_settings(&self, s: &Settings) { self.save("settings.json", s) }

    pub fn partials(&self) -> HashMap<String, Partial> { self.load("partials.json") }
    pub fn save_partials(&self, p: &HashMap<String, Partial>) { self.save("partials.json", p) }

    /// Apps that posted notifications (package -> label), for the per-app list in Settings.
    pub fn apps(&self) -> Vec<(String, String)> { self.load("apps.json") }
    pub fn save_apps(&self, a: &[(String, String)]) { self.save("apps.json", &a) }

    /// What the laptop last received of the calendar (event id -> content hash), for diffs.
    pub fn cal_sent(&self) -> HashMap<String, u64> { self.load("cal_sent.json") }
    pub fn save_cal_sent(&self, m: &HashMap<String, u64>) { self.save("cal_sent.json", m) }
}
