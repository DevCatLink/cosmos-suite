//! `/etc/galaxy-relay/config.json` (no secrets in it; readable by the user's user so the laptop can
//! read the public URL and LAN address over SSH).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_PATH: &str = "/etc/galaxy-relay/config.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Plain HTTP for nginx. Must stay on loopback.
    pub local_listen: String,
    /// TLS listener on the home network (self-signed certificate, pinned by the clients). "" = off.
    pub lan_listen: String,
    /// How the devices reach the server from outside, through nginx.
    pub public_url: String,
    pub data_dir: PathBuf,
    pub devices_file: PathBuf,
    pub lan_cert: PathBuf,
    pub lan_key: PathBuf,
    /// Total space all stored items may use.
    pub quota_mb: u64,
    pub max_item_mb: u64,
    pub expiry_days: u32,
    /// New items are refused while the disk has less free space than this.
    pub min_free_mb: u64,
    /// Simultaneous connections (each long-poll holds one).
    pub max_connections: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            local_listen: format!("127.0.0.1:{}", galaxy_relay::LOCAL_PORT),
            lan_listen: String::new(),
            public_url: String::new(),
            data_dir: "/var/lib/galaxy-relay".into(),
            devices_file: "/etc/galaxy-relay/devices/devices.json".into(),
            lan_cert: "/etc/galaxy-relay/lan-cert.der".into(),
            lan_key: "/etc/galaxy-relay/lan-key.der".into(),
            quota_mb: 3 * 1024,
            max_item_mb: 2 * 1024,
            expiry_days: 14,
            min_free_mb: 10 * 1024,
            max_connections: 64,
        }
    }
}

impl Config {
    pub fn load(path: &str) -> Result<Config, String> {
        let txt = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let c: Config = serde_json::from_str(&txt).map_err(|e| format!("{path}: {e}"))?;
        c.check()?;
        Ok(c)
    }

    pub fn check(&self) -> Result<(), String> {
        let local: std::net::SocketAddr = self.local_listen.parse().map_err(|_| "local_listen must be ip:port".to_string())?;
        if !local.ip().is_loopback() { return Err("local_listen must be a loopback address (nginx terminates TLS)".into()); }
        if !self.lan_listen.is_empty() { self.lan_listen.parse::<std::net::SocketAddr>().map_err(|_| "lan_listen must be ip:port or empty".to_string())?; }
        if self.max_item_mb == 0 || self.max_item_mb > self.quota_mb { return Err("max_item_mb must be between 1 and quota_mb".into()); }
        if self.expiry_days == 0 || self.expiry_days > 90 { return Err("expiry_days must be 1..90".into()); }
        Ok(())
    }

    pub fn quota(&self) -> u64 { self.quota_mb << 20 }
    pub fn max_item(&self) -> u64 { self.max_item_mb << 20 }
    pub fn min_free(&self) -> u64 { self.min_free_mb << 20 }
    pub fn expiry_ms(&self) -> i64 { self.expiry_days as i64 * 86_400_000 }
}
