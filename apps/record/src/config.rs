//! User settings: %LOCALAPPDATA%\GalaxyStudio\Record\settings.json, the suite-wide look
//! (%LOCALAPPDATA%\GalaxyStudio\suite.json) and "start with Windows" (HKCU Run).

use std::path::PathBuf;

use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};
use windows::core::{HSTRING, PCWSTR};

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
    /// Start / stop recording. Win+Alt+R belongs to the Xbox Game Bar.
    pub const RECORD: Hotkey = Hotkey { mods: MOD_CONTROL | MOD_SHIFT, vk: 'R' as u32 };
    /// Screenshot. Ctrl+Shift+S is "Save as" in most apps, so all three modifiers.
    pub const SHOT: Hotkey = Hotkey { mods: MOD_CONTROL | MOD_ALT | MOD_SHIFT, vk: 'S' as u32 };
    /// Draw on the screen (only registered while recording).
    pub const DRAW: Hotkey = Hotkey { mods: MOD_CONTROL | MOD_SHIFT, vk: 'D' as u32 };
    /// Save the instant replay (only registered while the replay buffer is on).
    pub const REPLAY: Hotkey = Hotkey { mods: MOD_CONTROL | MOD_SHIFT, vk: 'B' as u32 };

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
    // these keys carry other characters on every keyboard (Ü, Ö, Ä on a German one)
    if matches!(vk, 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2) {
        let c = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
        if let Some(c) = char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace()) { return c.to_string(); }
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from_u32(vk).unwrap().to_string(),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "Page Up".into(),
        0x22 => "Page Down".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "←".into(),
        0x26 => "↑".into(),
        0x27 => "→".into(),
        0x28 => "↓".into(),
        0x2C => "Print Screen".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        _ => format!("Key {vk:#x}"),
    }
}

/// What a plain "start recording" (shortcut, tray click on Record, `--start`) records.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum TargetMode { #[default] Screen, Region, Window }

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Codec { H264, Hevc, Av1 }

impl Codec {
    pub fn name(self) -> &'static str { match self { Codec::H264 => "H.264", Codec::Hevc => "HEVC", Codec::Av1 => "AV1" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Preset { BatterySaver, #[default] Balanced, Quality }

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::BatterySaver, Preset::Balanced, Preset::Quality];
    pub fn name(self) -> &'static str { match self { Preset::BatterySaver => "Battery saver", Preset::Balanced => "Balanced", Preset::Quality => "Quality" } }
    /// (frames per second, video kbit/s at 1080p, codec). `rec::own_size` decides the size.
    pub fn params(self) -> (u32, u32, Codec) {
        match self {
            Preset::BatterySaver => (30, 8_000, Codec::H264),
            Preset::Balanced => (60, 16_000, Codec::H264),
            // not HEVC: Windows only writes it into plain MP4 files, and those are lost in a crash
            Preset::Quality => (60, 30_000, Codec::H264),
        }
    }
    /// One plain line for the Settings list.
    pub fn plain(self) -> &'static str {
        match self {
            Preset::BatterySaver => "Longest battery, smaller files",
            Preset::Balanced => "Smooth, for most recordings",
            Preset::Quality => "Sharpest text, bigger files",
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Preset::BatterySaver => "30 fps · 8 Mbit/s · H.264",
            // the ARM build records bigger screens at their own size, with more data
            Preset::Balanced if cfg!(target_arch = "aarch64") => "60 fps · 16 Mbit/s at 1080p · H.264",
            Preset::Quality if cfg!(target_arch = "aarch64") => "60 fps · 30 Mbit/s at 1080p · H.264",
            Preset::Balanced => "60 fps · 16 Mbit/s · H.264",
            Preset::Quality => "60 fps · 30 Mbit/s · H.264",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum CamSize { Small, #[default] Medium, Large }

impl CamSize {
    /// Bubble diameter as a fraction of the video height.
    pub fn frac(self) -> f32 { match self { CamSize::Small => 0.18, CamSize::Medium => 0.26, CamSize::Large => 0.36 } }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Config {
    #[serde(default = "d_rec_key")] pub hotkey_record: Hotkey,
    #[serde(default = "d_shot_key")] pub hotkey_shot: Hotkey,
    #[serde(default = "d_draw_key")] pub hotkey_draw: Hotkey,
    #[serde(default = "d_replay_key")] pub hotkey_replay: Hotkey,
    #[serde(default)] pub target: TargetMode,
    #[serde(default)] pub preset: Preset,
    /// On battery, record with "Battery saver" (30 fps) whatever preset is picked.
    #[serde(default = "yes")] pub battery_saver_on_battery: bool,
    /// 0 = no countdown.
    #[serde(default = "d_countdown")] pub countdown: u32,
    #[serde(default = "yes")] pub cursor: bool,
    /// Ask Windows not to draw the yellow capture border (Windows 11).
    #[serde(default = "yes")] pub hide_border: bool,

    #[serde(default = "yes")] pub system_audio: bool,
    /// When recording a single window: only that app's sound.
    #[serde(default = "yes")] pub app_audio: bool,
    #[serde(default)] pub mic: bool,
    /// Endpoint id; None = the Windows default microphone.
    #[serde(default)] pub mic_device: Option<String>,
    #[serde(default = "d_gain")] pub mic_gain: f32,
    /// Take noise out of the voice itself (`rec::denoise`).
    #[serde(default)] pub denoise: bool,
    #[serde(default = "yes")] pub noise_gate: bool,
    #[serde(default = "d_gate")] pub gate_db: f32,
    /// The microphone on its own audio track (edit it separately in Cosmos Video).
    #[serde(default)] pub mic_track: bool,

    #[serde(default = "yes")] pub taps: bool,
    #[serde(default)] pub keys: bool,
    #[serde(default)] pub webcam: bool,
    /// Symbolic link; None = the first camera (the Galaxy Book S front camera).
    #[serde(default)] pub cam_device: Option<String>,
    #[serde(default)] pub cam_size: CamSize,
    /// Bubble centre as a fraction of the video (x, y).
    #[serde(default = "d_cam_pos")] pub cam_pos: (f32, f32),
    #[serde(default = "yes")] pub cam_mirror: bool,

    #[serde(default)] pub replay: bool,
    #[serde(default = "d_replay_secs")] pub replay_secs: u32,
    /// Keep the replay buffer running on battery (off: it pauses until the charger is back).
    #[serde(default)] pub replay_on_battery: bool,

    /// Screenshots are also copied to the clipboard.
    #[serde(default = "yes")] pub shot_clipboard: bool,

    /// Pen colour index for drawing on the screen.
    #[serde(default)] pub pen: usize,
    /// Floating toolbar position (screen pixels); None = top centre.
    #[serde(default)] pub pill_pos: Option<(i32, i32)>,
    #[serde(default)] pub autostart_seeded: bool,
}
fn d_rec_key() -> Hotkey { Hotkey::RECORD }
fn d_shot_key() -> Hotkey { Hotkey::SHOT }
fn d_draw_key() -> Hotkey { Hotkey::DRAW }
fn d_replay_key() -> Hotkey { Hotkey::REPLAY }
fn yes() -> bool { true }
fn d_countdown() -> u32 { 3 }
fn d_gain() -> f32 { 1.0 }
fn d_gate() -> f32 { -48.0 }
fn d_cam_pos() -> (f32, f32) { (0.86, 0.78) }
fn d_replay_secs() -> u32 { 30 }

impl Default for Config {
    fn default() -> Self { serde_json::from_str("{}").unwrap() }
}

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Record
pub fn dir() -> PathBuf { suite_dir().join("Record") }

pub(crate) fn write_atomic(dir: &std::path::Path, name: &str, bytes: &[u8]) {
    let _ = std::fs::create_dir_all(dir);
    // write + rename so a crash never leaves a half-written file
    let tmp = dir.join(format!("{name}.tmp"));
    if std::fs::write(&tmp, bytes).is_ok() { let _ = std::fs::rename(tmp, dir.join(name)); }
}

impl Config {
    pub fn load() -> Self {
        let mut c: Config = std::fs::read(dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        c.replay_secs = c.replay_secs.clamp(30, 120);
        c
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_vec_pretty(self) { write_atomic(&dir(), "settings.json", &s); }
    }

    /// The preset actually used now (battery rule applied).
    pub fn effective_preset(&self, on_ac: bool) -> Preset {
        if !on_ac && self.battery_saver_on_battery { Preset::BatterySaver } else { self.preset }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
}

/// The suite-wide look shared by every Cosmos Studio app (suite.json).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SuiteLook {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default = "d_palette")] pub palette: String,
    /// Keys other apps may add are kept when we write the file.
    #[serde(flatten)] pub other: serde_json::Map<String, serde_json::Value>,
}
fn d_palette() -> String { crate::ui::PALETTES[0].name.into() }

impl Default for SuiteLook {
    fn default() -> Self { SuiteLook { backdrop: Backdrop::default(), palette: d_palette(), other: Default::default() } }
}

impl SuiteLook {
    pub fn load() -> Self {
        std::fs::read(suite_dir().join("suite.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_vec_pretty(self) { write_atomic(&suite_dir(), "suite.json", &s); }
    }

    pub fn palette_index(&self) -> usize {
        crate::ui::PALETTES.iter().position(|p| p.name == self.palette).unwrap_or(0)
    }
}

/// Which of the two was used last, the small recorder or the big window. A file of its own, because
/// the big window is another process and the controls write settings.json from memory.
pub fn big_was_last() -> bool { std::fs::read(dir().join("mode")).is_ok_and(|b| b == b"big") }

pub fn set_last_mode(big: bool) {
    if big_was_last() != big { write_atomic(&dir(), "mode", if big { b"big" } else { b"small" }); }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Galaxy Record";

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
        let mut key = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE, None, &mut key, None).is_err() { return; }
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
