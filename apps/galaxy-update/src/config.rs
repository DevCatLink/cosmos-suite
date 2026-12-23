//! `%LOCALAPPDATA%\GalaxyStudio\update.json` (what the user sets in Updates → Server settings) and
//! `Updates\state.json` (when the last check ran; written by whichever app or the taskbar checked).

use serde::{Deserialize, Serialize};

use crate::paths::{self, Paths};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// `owner/name` of the public GitHub repository whose branch `updates` holds the update lists and
    /// files. Empty = updates come from an own server (everything below but `channel` and `auto`).
    pub github: String,
    /// SSH server name.
    pub host: String,
    /// The same server's address on the owner's home network, tried first (3 s) so publishing and
    /// checks at home don't go out through the internet. Empty = don't.
    pub lan_host: String,
    /// SSH user; empty = whatever ssh would use (~/.ssh/config or the Windows user name).
    pub user: String,
    pub port: u16,
    /// Empty = this PC doesn't publish. Remote folder that holds the channels. Must end in `/galaxy-studio` (hard guard in transport).
    pub folder: String,
    /// File name inside %USERPROFILE%\.ssh.
    pub key_file: String,
    /// The same folder over HTTPS, for the phone and tablet.
    pub https_base: String,
    pub channel: String,
    /// Daily automatic check + download.
    pub auto: bool,
}

/// Where updates come from. `COSMOS_UPDATE_GITHUB=owner/name` names another repository when building.
const GITHUB: &str = match (option_env!("COSMOS_UPDATE_GITHUB"), option_env!("COSMOS_UPDATE_HOST")) {
    (Some(g), _) => g,
    (None, None) => "DevCatLink/cosmos-suite",
    (None, Some(_)) => "",
};

/// Your own update server instead of GitHub, given when building: `COSMOS_UPDATE_HOST=updates.example.com` (see INTEGRATION.md).
const HOST: &str = match option_env!("COSMOS_UPDATE_HOST") { Some(h) => h, None => "" };

/// Only what is public anyway can be built in: the server's name, enough to check and download. The login name, the home network address, the key file's name and
/// the server folder are private: they exist only in `update.json` on the PC that publishes.
impl Default for Config {
    fn default() -> Self {
        Config {
            github: GITHUB.into(),
            host: HOST.into(),
            lan_host: String::new(),
            user: String::new(),
            port: 22,
            folder: String::new(),
            key_file: String::new(),
            https_base: if HOST.is_empty() { String::new() } else { format!("https://{HOST}/galaxy-studio/") },
            channel: "stable".into(),
            auto: true,
        }
    }
}

impl Config {
    pub fn load_from(p: &Paths) -> Config { paths::read_json(&p.config()).unwrap_or_default() }
    pub fn load() -> Config { Self::load_from(&Paths::system()) }
    pub fn save_to(&self, p: &Paths) -> std::io::Result<()> { paths::write_json_durable(&p.config(), self) }
    pub fn save(&self) -> std::io::Result<()> { self.save_to(&Paths::system()) }

    /// Change some settings in the file as it is now. Every app shares this file and keeps its own copy
    /// in memory, so writing such a copy back would undo what another app changed meanwhile. A file that
    /// can't be read right now is left alone; a damaged one is kept as `update.json.damaged`.
    pub fn change(p: &Paths, f: impl FnOnce(&mut Config)) -> std::io::Result<Config> {
        let mut c = match std::fs::read(p.config()) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(c) => c,
                Err(_) => { std::fs::copy(p.config(), p.config().with_extension("json.damaged"))?; Config::default() }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e),
        };
        f(&mut c);
        c.save_to(p)?;
        Ok(c)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct State {
    /// Unix seconds of the last check attempt (successful or not).
    pub last_check: u64,
    pub last_ok: bool,
    /// Plain-language result of the last check ("Up to date", "Cosmos Video 1.0.1 downloaded", an error).
    pub last_result: String,
}

impl State {
    pub fn load_from(p: &Paths) -> State { paths::read_json(&p.state()).unwrap_or_default() }
    pub fn record(p: &Paths, ok: bool, result: &str) {
        let s = State { last_check: paths::now_secs(), last_ok: ok, last_result: result.into() };
        let _ = paths::write_json(&p.state(), &s);
    }
}
