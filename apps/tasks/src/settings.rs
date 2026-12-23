//! User settings (%LOCALAPPDATA%\GalaxyStudio\Tasks\settings.json).

use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Processes grouped into Apps / Background / Windows.
    pub group: bool,
    /// Side menu with labels (off = icons only).
    pub nav: bool,
    /// Start-menu shortcut hotkey: on, modifier index into hotkey::MODS, letter.
    pub hotkey: bool,
    pub hotkey_mods: usize,
    pub hotkey_key: char,
    pub always_on_top: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { group: true, nav: true, hotkey: true, hotkey_mods: 0, hotkey_key: 'T', always_on_top: false }
    }
}

fn path() -> std::path::PathBuf { crate::sys::shell::data_dir().join("settings.json") }

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if !s.hotkey_key.is_ascii_uppercase() { s.hotkey_key = 'T'; }
        s
    }
    pub fn save(&self) {
        // tmp + rename: a crash or a full disk must not leave half a file
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = galaxy_window_state::write_atomic(&path(), &b); }
    }
    pub fn hotkey_label(&self) -> String {
        format!("{}+{}", crate::sys::hotkey::MODS[self.hotkey_mods.min(2)].0, self.hotkey_key)
    }
}
