//! Persistent state: accounts, open tabs, split view, preferences, window position.
//! Stored as %LOCALAPPDATA%\GalaxyStudio\Chat\state.json. No passwords, cookies or page content are ever
//! stored here: sign-ins live only inside each account's WebView2 profile.
use std::io::Write;

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, w};

use crate::util::{data_dir, exe_path, wide};

pub const HOME_URL: &str = "https://claude.ai/new";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Account {
    pub id: u64,
    pub name: String,
    pub color: u32,
}
impl Account {
    /// WebView2 profile name. Derived from the id (not the display name) so renaming never moves data.
    pub fn profile(&self) -> String { format!("acc{}", self.id) }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SavedTab {
    pub account: u64,
    pub url: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct SavedSplit {
    pub left: usize,
    pub right: usize,
    pub focus: usize,
    pub ratio: f32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Prefs {
    /// Page zoom for every tab, in percent.
    pub zoom_pct: u32,
    /// "dark", "light" or "auto" (follow Windows) — the colour scheme pages are asked to use.
    pub page_scheme: String,
    pub restore_tabs: bool,
    /// Hidden tabs are suspended after this many seconds (0 = never).
    pub sleep_secs: u32,
    /// A tab that has slept this long is discarded: its webview is closed completely and the page
    /// reloads when the tab is opened again (0 = never).
    pub discard_secs: u32,
    /// Memory saver: "normal", "lean" (default) or "max" — see memory.rs.
    pub memory_mode: String,
    /// Extra sign-in (SSO) domains allowed to load inside a tab, e.g. "okta.com".
    pub extra_domains: Vec<String>,
}
impl Default for Prefs {
    fn default() -> Self {
        Prefs { zoom_pct: 100, page_scheme: "dark".into(), restore_tabs: true, sleep_secs: 30, discard_secs: 600, memory_mode: "lean".into(), extra_domains: Vec::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub struct WindowPos { pub x: i32, pub y: i32, pub w: i32, pub h: i32, pub maximized: bool }

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub accounts: Vec<Account>,
    pub next_account_id: u64,
    pub tabs: Vec<SavedTab>,
    pub active: usize,
    pub split: Option<SavedSplit>,
    pub prefs: Prefs,
    pub window: Option<WindowPos>,
    /// Profiles of removed accounts whose sign-in data is not deleted yet (retried at the next start).
    pub wipes: Vec<String>,
}

fn path() -> std::path::PathBuf { data_dir().join("state.json") }

/// Reads state.json. A damaged file is kept as state.damaged.json instead of being overwritten.
fn read_state() -> State {
    let mut tries = 0;
    let bytes = loop {
        match std::fs::read(path()) {
            Ok(b) => break b,
            // e.g. locked for a moment by a virus scanner: starting empty would forget the accounts
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 10 => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(50)); }
            Err(_) => return State::default(),
        }
    };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        let _ = std::fs::write(data_dir().join("state.damaged.json"), &bytes);
        State::default()
    })
}

/// The number in a profile folder's name ("acc12").
fn profile_id(folder: &str) -> Option<u64> { folder.to_ascii_lowercase().strip_prefix("acc")?.parse().ok() }

/// Highest account number that still has a browser profile on disk. A new account must never get the
/// number of an old one: it would open with that account's sign-in.
fn highest_profile() -> u64 {
    let Ok(dir) = std::fs::read_dir(data_dir().join("WebView2").join("EBWebView")) else { return 0 };
    dir.flatten().filter_map(|e| profile_id(&e.file_name().to_string_lossy())).max().unwrap_or(0)
}

pub fn load() -> State {
    let mut s = read_state();
    if s.accounts.is_empty() {
        s.next_account_id = s.next_account_id.max(highest_profile() + 1);
        s.accounts.push(Account { id: s.next_account_id, name: "Personal".into(), color: crate::theme::ACCOUNT_COLORS[0] });
        s.next_account_id += 1;
    }
    s.next_account_id = s.next_account_id.max(s.accounts.iter().map(|a| a.id + 1).max().unwrap_or(1));
    s.prefs.zoom_pct = s.prefs.zoom_pct.clamp(50, 250);
    s
}

pub fn save(s: &State) {
    let _ = std::fs::create_dir_all(data_dir());
    let tmp = path().with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(s) {
        // flushed before the rename: a power cut must not leave an empty file, which would lose the account list
        let written = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(text.as_bytes())?; f.sync_all() });
        if written.is_ok() { let _ = std::fs::rename(&tmp, path()); }
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Galaxy Chat");

/// "Start with Windows": a per-user Run entry (HKCU only), off by default.
pub fn autostart_enabled() -> bool {
    let mut size = 0u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let cmd = wide(&format!("\"{}\" --minimized", exe_path()));
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(bytes.as_ptr() as _), bytes.len() as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_folders() {
        assert_eq!(profile_id("acc12"), Some(12));
        assert_eq!(profile_id("Acc3"), Some(3));
        assert_eq!(profile_id("Default"), None);
        assert_eq!(profile_id("account"), None);
    }
}
