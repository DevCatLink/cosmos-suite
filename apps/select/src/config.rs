//! User settings: %LOCALAPPDATA%\GalaxyStudio\Select\settings.json, the suite-wide look
//! (%LOCALAPPDATA%\GalaxyStudio\suite.json) and "start with Windows" (HKCU Run).

use std::path::PathBuf;

use windows::Win32::System::Registry::*;
use windows::core::HSTRING;

/// Global shortcut: Win32 MOD_* flags + virtual key.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

impl Hotkey {
    /// Win+Shift+A (the default).
    pub const DEFAULT: Hotkey = Hotkey { mods: MOD_WIN | MOD_SHIFT, vk: 'A' as u32 };
    /// Ctrl+Alt+S (used when the default is taken by another app).
    pub const FALLBACK: Hotkey = Hotkey { mods: MOD_CONTROL | MOD_ALT, vk: 'S' as u32 };

    pub fn label(self) -> String {
        let mut s = String::new();
        if self.mods & MOD_WIN != 0 { s.push_str("Win + "); }
        if self.mods & MOD_CONTROL != 0 { s.push_str("Ctrl + "); }
        if self.mods & MOD_ALT != 0 { s.push_str("Alt + "); }
        if self.mods & MOD_SHIFT != 0 { s.push_str("Shift + "); }
        s.push_str(&key_name(self.vk));
        s
    }
}

pub fn key_name(vk: u32) -> String {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).unwrap().to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x20 => "Space".into(),
        0x2C => "Print Screen".into(),
        0xC0 => "`".into(),
        0xBA => ";".into(),
        0xBF => "/".into(),
        0xDC => "\\".into(),
        _ => format!("Key {vk:#x}"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Side { #[default] Right, Left }

/// The highlighted action in the result sheet (also run by Enter).
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum DefaultAction { #[default] Google, Lens, Translate, CopyText }

impl DefaultAction {
    pub const ALL: [DefaultAction; 4] = [DefaultAction::Google, DefaultAction::Lens, DefaultAction::Translate, DefaultAction::CopyText];
    pub fn name(self) -> &'static str {
        match self {
            DefaultAction::Google => "Search Google",
            DefaultAction::Lens => "Google Lens",
            DefaultAction::Translate => "Translate",
            DefaultAction::CopyText => "Copy text",
        }
    }
}

/// How the overlay starts selecting.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Mode { #[default] Circle, Rectangle, Text }

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Config {
    #[serde(default = "d_hotkey")] pub hotkey: Hotkey,
    #[serde(default = "yes")] pub edge_handle: bool,
    #[serde(default)] pub edge_side: Side,
    /// Handle centre, as a fraction of the work-area height (the user can drag it).
    #[serde(default = "d_edge_pos")] pub edge_pos: f32,
    #[serde(default)] pub default_action: DefaultAction,
    #[serde(default)] pub start_mode: Mode,
    /// A lone tap of Right Ctrl opens Cosmos Select (Right Ctrl + C/V/… keep working).
    #[serde(default = "yes")] pub rctrl_tap: bool,
    /// Print on its own opens Cosmos Select instead of Windows' Snipping Tool.
    #[serde(default = "yes")] pub print_key: bool,
    /// Longest press that still counts as a tap.
    #[serde(default = "d_tap_ms")] pub rctrl_tap_ms: u32,
    /// Set once "start with Windows" was turned on by default (so turning it off sticks).
    #[serde(default)] pub autostart_seeded: bool,
}
fn d_hotkey() -> Hotkey { Hotkey::DEFAULT }
fn yes() -> bool { true }
fn d_edge_pos() -> f32 { 0.35 }
fn d_tap_ms() -> u32 { 400 }

impl Default for Config {
    fn default() -> Self { serde_json::from_str("{}").unwrap() }
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Select
pub fn dir() -> PathBuf { suite_dir().join("Select") }

/// Write a file through a temporary one next to it, flushed to the disk before it takes the real
/// name: a crash, a full disk or a power cut leaves the old file, never half of the new one.
fn write_atomic(path: &std::path::Path, data: &[u8]) -> bool {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".select.tmp");
    let tmp = PathBuf::from(tmp);
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    let ok = write().is_ok();
    if !ok { let _ = std::fs::remove_file(&tmp); }
    ok
}

impl Config {
    pub fn load() -> Self {
        let path = dir().join("settings.json");
        match std::fs::read(&path) {
            Ok(b) => Self::parse(&b).unwrap_or_else(|| {
                // keep the damaged file: the next save writes a new one
                let _ = std::fs::rename(&path, path.with_extension("json.damaged"));
                Self::not_first_start()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => Self::not_first_start(),
        }
    }

    fn parse(b: &[u8]) -> Option<Self> { serde_json::from_slice(b).ok() }

    /// Defaults for someone who already used the app: "start with Windows" stays as they set it.
    fn not_first_start() -> Self { Config { autostart_seeded: true, ..Self::default() } }

    pub fn save(&self) {
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(s) = serde_json::to_vec_pretty(self) { write_atomic(&d.join("settings.json"), &s); }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
}

/// The suite-wide look shared by every Cosmos Suite app (suite.json). Cosmos Select's overlay is
/// always the frozen screen; the look applies to its Settings window.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SuiteLook {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default = "d_palette")] pub palette: String,
}
fn d_palette() -> String { crate::ui::PALETTES[0].name.into() }

impl Default for SuiteLook {
    fn default() -> Self { SuiteLook { backdrop: Backdrop::default(), palette: d_palette() } }
}

impl SuiteLook {
    pub fn load() -> Self {
        std::fs::read(suite_dir().join("suite.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Write only our two keys into the file as it is now (SUITE.md "Settings change contract"):
    /// other apps' keys stay, and a file that doesn't parse is left alone. True when written.
    pub fn save(&self) -> bool {
        let d = suite_dir();
        let path = d.join("suite.json");
        let mut v = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice::<serde_json::Value>(&b) { Ok(v) if v.is_object() => v, _ => return false },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
            Err(_) => return false,
        };
        v["backdrop"] = serde_json::json!(self.backdrop);
        v["palette"] = serde_json::json!(self.palette);
        let _ = std::fs::create_dir_all(&d);
        serde_json::to_vec_pretty(&v).is_ok_and(|s| write_atomic(&path, &s))
    }

    pub fn palette_index(&self) -> usize {
        crate::ui::PALETTES.iter().position(|p| p.name == self.palette).unwrap_or(0)
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Galaxy Select";

/// Is "start with Windows" on (HKCU Run has our value)?
pub fn autostart() -> bool {
    let mut size = 0u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), &HSTRING::from(RUN_VALUE), RRF_RT_REG_SZ, None, None, Some(&mut size)).is_ok()
    }
}

/// Turn "start with Windows" on or off. The Run entry starts us in the background (`--background`).
pub fn set_autostart(on: bool) {
    unsafe {
        // HKCU\...\Run always exists
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), None, KEY_SET_VALUE, &mut key).is_err() { return; }
        if on {
            let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
            let cmd: Vec<u16> = format!("\"{exe}\" --background").encode_utf16().chain([0]).collect();
            let bytes = std::slice::from_raw_parts(cmd.as_ptr() as *const u8, cmd.len() * 2);
            let _ = RegSetValueExW(key, &HSTRING::from(RUN_VALUE), None, REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, &HSTRING::from(RUN_VALUE));
        }
        let _ = RegCloseKey(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_settings_are_kept_and_autostart_is_left_alone() {
        let base = std::env::temp_dir().join(format!("select-config-{}", std::process::id()));
        unsafe { std::env::set_var("LOCALAPPDATA", &base); }
        assert!(!Config::load().autostart_seeded, "first start");
        let mine = Config { autostart_seeded: true, rctrl_tap_ms: 250, ..Config::default() };
        mine.save();
        assert_eq!(Config::load(), mine);
        std::fs::write(dir().join("settings.json"), b"{\"rctrl_tap_ms\": 2").unwrap();
        assert_eq!(Config::load(), Config { autostart_seeded: true, ..Config::default() });
        assert!(dir().join("settings.json.damaged").is_file());
        // only our own temporary name was used, and it is gone
        assert!(!std::fs::read_dir(dir()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".tmp")));
        let _ = std::fs::remove_dir_all(base);
    }
}
