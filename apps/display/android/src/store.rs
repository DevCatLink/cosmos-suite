//! Small persistent state in the app's private files dir: our TLS identity, the paired laptops
//! (pinned certificate fingerprints) and the last address each was reached at.

use std::path::{Path, PathBuf};

use galaxy_display_proto::pair::{gen_uuid, TrustStore, TrustedPeer};
use galaxy_display_proto::tls::Identity;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub device_id: String,
    /// Laptop id -> last `ip:port` that worked (tried first, before discovery answers).
    pub last_addr: Vec<(String, String)>,
    /// Show the stats line while streaming.
    pub hud: bool,
    /// Identifies this tablet as a wireless display, and the PCs that may use it as one.
    pub display_id: String,
    pub display_pcs: Vec<String>,
}

pub struct Store {
    dir: PathBuf,
    pub identity: Identity,
    pub trust: TrustStore,
    pub prefs: Prefs,
}

fn write_atomic(p: &Path, data: &[u8]) {
    use std::io::Write;
    let tmp = p.with_extension("tmp");
    // on the disk before the rename, or an empty battery at the wrong moment leaves an empty file
    let ok = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(data)?; f.sync_all() });
    if ok.is_ok() { let _ = std::fs::rename(&tmp, p); }
}

impl Store {
    pub fn open(dir: PathBuf, name: &str) -> Store {
        let _ = std::fs::create_dir_all(&dir);
        let idp = dir.join("identity.bin");
        let identity = match std::fs::read(&idp).ok().and_then(|b| Identity::from_bytes(&b)) {
            Some(i) => i,
            None => {
                let i = Identity::generate(name).expect("certificate generation");
                write_atomic(&idp, &i.to_bytes());
                i
            }
        };
        let trust = std::fs::read(dir.join("trusted.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut prefs: Prefs = std::fs::read(dir.join("prefs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let fresh = prefs.device_id.is_empty() || prefs.display_id.is_empty();
        if prefs.device_id.is_empty() { prefs.device_id = gen_uuid(); }
        if prefs.display_id.is_empty() { prefs.display_id = gen_uuid().to_uppercase(); }
        let s = Store { dir, identity, trust, prefs };
        if fresh { s.save(); }
        s
    }

    pub fn save(&self) {
        write_atomic(&self.dir.join("trusted.json"), &serde_json::to_vec_pretty(&self.trust).unwrap_or_default());
        write_atomic(&self.dir.join("prefs.json"), &serde_json::to_vec_pretty(&self.prefs).unwrap_or_default());
    }

    pub fn pair(&mut self, p: TrustedPeer) { self.trust.trust(p); self.save(); }

    pub fn unpair(&mut self, id: &str) {
        self.trust.revoke(id);
        self.prefs.last_addr.retain(|(i, _)| i != id);
        self.save();
    }

    pub fn remember(&mut self, laptop_id: &str, addr: &str) {
        self.prefs.last_addr.retain(|(i, _)| i != laptop_id);
        self.prefs.last_addr.push((laptop_id.into(), addr.into()));
        self.save();
    }

    pub fn last_addr(&self, laptop_id: &str) -> Option<String> {
        self.prefs.last_addr.iter().find(|(i, _)| i == laptop_id).map(|(_, a)| a.clone())
    }
}
