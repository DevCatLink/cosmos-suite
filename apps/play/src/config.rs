//! Saved hosts (with their pinned certificates and per-host stream settings) and app settings,
//! in %LOCALAPPDATA%\GalaxyStudio\Play\ (hosts.json, settings.json).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::sys::shell::{data_dir, write_file};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Codec { Hevc, H264, Av1 }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum MouseMode { Relative, Absolute }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum TouchMode { Trackpad, Direct, Native }

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Audio { Stereo, Surround51 }

/// Per-host stream settings.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Stream {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub codec: Codec,
    /// HEVC Main10 / HDR (off by default: the picture is shown in SDR).
    pub hdr: bool,
    pub vsync: bool,
    pub frame_pacing: bool,
    pub audio: Audio,
    pub audio_on_host: bool,
    pub mouse: MouseMode,
    pub touch: TouchMode,
    /// Nintendo controllers: true = A/B and X/Y as labelled, false = by position (Xbox layout).
    pub nintendo_labels: bool,
    /// Let the host change game settings for the stream (GameStream "optimize game settings").
    pub sops: bool,
    pub fullscreen: bool,
}

pub struct Preset { pub name: &'static str, pub hint: &'static str, pub width: u32, pub height: u32, pub fps: u32, pub kbps: u32 }

pub const PRESETS: [Preset; 4] = [
    Preset { name: "Battery", hint: "720p · 60 fps · 10 Mbit/s", width: 1280, height: 720, fps: 60, kbps: 10_000 },
    Preset { name: "Balanced", hint: "1080p · 60 fps · 20 Mbit/s", width: 1920, height: 1080, fps: 60, kbps: 20_000 },
    Preset { name: "Best", hint: "1080p · 60 fps · 40 Mbit/s", width: 1920, height: 1080, fps: 60, kbps: 40_000 },
    Preset { name: "Sharp", hint: "1440p · 60 fps · 60 Mbit/s", width: 2560, height: 1440, fps: 60, kbps: 60_000 },
];

impl Default for Stream {
    fn default() -> Self {
        Stream { width: 1920, height: 1080, fps: 60, bitrate_kbps: 20_000, codec: Codec::Hevc, hdr: false, vsync: true, frame_pacing: false,
            audio: Audio::Stereo, audio_on_host: false, mouse: MouseMode::Relative, touch: TouchMode::Trackpad, nintendo_labels: false,
            sops: true, fullscreen: true }
    }
}

impl Stream {
    pub fn preset(&self) -> Option<usize> {
        PRESETS.iter().position(|p| p.width == self.width && p.height == self.height && p.fps == self.fps && p.kbps == self.bitrate_kbps)
    }
    pub fn apply_preset(&mut self, i: usize) {
        let p = &PRESETS[i];
        (self.width, self.height, self.fps, self.bitrate_kbps) = (p.width, p.height, p.fps, p.kbps);
    }
    /// Data use at this bitrate (GB per hour), for the metered-network question.
    pub fn gb_per_hour(&self) -> f32 { self.bitrate_kbps as f32 * 3600.0 / 8.0 / 1e6 }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(default)]
pub struct Host {
    /// The host's uniqueid (from serverinfo); empty until first contact.
    pub uuid: String,
    pub name: String,
    /// IP or host name used to reach it.
    pub address: String,
    pub mac: String,
    /// Pinned host certificate (hex DER); empty = not paired.
    pub cert_hex: String,
    pub https_port: u16,
    pub stream: Stream,
    /// Added by the user (kept even when discovery doesn't see it).
    pub manual: bool,
}

impl Host {
    pub fn paired(&self) -> bool { !self.cert_hex.is_empty() }
    pub fn cert(&self) -> Vec<u8> { crate::nv::xml::unhex(&self.cert_hex).unwrap_or_default() }
}

/// App-wide settings.
#[derive(Clone, Serialize, Deserialize, Debug)]
#[serde(default)]
pub struct Settings {
    /// On battery, stream with the Battery preset (unless the host's settings say "always").
    pub battery_preset_on_battery: bool,
    /// Ask before streaming on a metered network (phone hotspot).
    pub ask_on_metered: bool,
    pub stats_at_start: bool,
    /// Send Win, Alt+Tab etc. to the host while the stream has focus (Ctrl+Alt+Shift+Z toggles).
    pub capture_system_keys: bool,
    /// Name the gaming PC shows for this device (never empty after `load`).
    pub device_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { battery_preset_on_battery: true, ask_on_metered: true, stats_at_start: false, capture_system_keys: true,
            device_name: String::new() }
    }
}

fn load<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    let Ok(b) = std::fs::read(path) else { return T::default() };
    serde_json::from_slice(&b).unwrap_or_else(|_| {
        // keep a damaged file: the next save would overwrite it, pairings included
        let _ = std::fs::rename(path, path.with_extension("damaged.json"));
        T::default()
    })
}

fn save<T: Serialize>(file: &str, v: &T) {
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(b) = serde_json::to_vec_pretty(v) { let _ = write_file(&data_dir().join(file), &b); }
}

/// A name an earlier version filled in by itself. It may come from another laptop, because settings
/// can be copied to a new one, so it's replaced with this device's name. Typed names stay.
fn automatic_name(n: &str) -> bool {
    let n = n.trim();
    n.is_empty() || n == "Galaxy Book S" || ["Cosmos Play", "Galaxy Play"].contains(&n) || ((n.starts_with("Cosmos Play (") || n.starts_with("Galaxy Play (")) && n.ends_with(')')) // COSMOS-KEEP: also the older default name
}

/// Resolutions to choose from: the usual ones, the screen's own when it isn't one of them, and the
/// current one when it is neither (chosen on another screen).
pub fn resolutions(screen: (u32, u32), current: (u32, u32)) -> Vec<(u32, u32, String)> {
    let mut v: Vec<(u32, u32, String)> = [(1280, 720), (1600, 900), (1920, 1080), (2560, 1440)].map(|(w, h)| (w, h, format!("{h}p"))).into();
    // landscape also when the screen is turned; video encoders need even sizes
    let own = (screen.0.max(screen.1) & !1, screen.0.min(screen.1) & !1);
    let missing = |v: &[(u32, u32, String)], r: (u32, u32)| r.1 > 0 && !v.iter().any(|x| (x.0, x.1) == r);
    if missing(&v, own) { v.push((own.0, own.1, "This screen".into())); }
    if missing(&v, current) { v.push((current.0, current.1, format!("{} × {}", current.0, current.1))); }
    v
}

/// Frame rates to choose from: the usual ones, the screen's own above 60 when it isn't one of them,
/// and the current one (chosen on another screen).
pub fn frame_rates(refresh_x100: i32, current: u32) -> Vec<u32> {
    let mut v = vec![30, 60, 90, 120];
    let own = ((refresh_x100.max(0) + 50) / 100) as u32;
    for f in [own, current] { if f > 60 && f <= 480 && !v.contains(&f) { v.push(f); } }
    v.sort_unstable();
    v
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Self = load(&data_dir().join("settings.json"));
        if automatic_name(&s.device_name) { s.device_name = galaxy_device_info::device_name(); }
        s
    }
    pub fn save(&self) { save("settings.json", self) }
}

pub fn load_hosts() -> Vec<Host> { load(&data_dir().join("hosts.json")) }
pub fn save_hosts(h: &[Host]) { save("hosts.json", &h.to_vec()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_resolution() {
        let names = |s, c| resolutions(s, c).into_iter().map(|r| r.2).collect::<Vec<_>>();
        let usual = ["720p", "900p", "1080p", "1440p"];
        assert_eq!(names((1920, 1080), (1920, 1080)), usual);
        assert_eq!(names((0, 0), (1280, 720)), usual);
        let r = resolutions((2880, 1800), (1920, 1080));
        assert_eq!(r[4], (2880, 1800, "This screen".to_string()));
        assert_eq!(resolutions((1800, 2880), (2880, 1800)), r);
        assert_eq!(resolutions((1707, 1067), (1280, 720))[4].0, 1706);
        // chosen on the laptop's own screen, now on another monitor
        assert_eq!(names((1920, 1080), (2880, 1800))[4], "2880 × 1800");
        assert_eq!(names((3840, 2160), (2880, 1800))[4..], ["This screen", "2880 × 1800"]);
    }

    #[test]
    fn own_frame_rate() {
        assert_eq!(frame_rates(6000, 60), [30, 60, 90, 120]);
        assert_eq!(frame_rates(14400, 60), [30, 60, 90, 120, 144]);
        assert_eq!(frame_rates(16498, 144), [30, 60, 90, 120, 144, 165]);
        assert_eq!(frame_rates(11988, 120), [30, 60, 90, 120]);
        assert_eq!(frame_rates(0, 60), [30, 60, 90, 120]);
    }

    #[test]
    fn device_names() {
        for n in ["", " ", "Galaxy Book S", "Cosmos Play", "Cosmos Play (OLD-PC)"] { assert!(automatic_name(n), "{n}"); }
        for n in ["Galaxy Book4 Edge", "Sofa", "Cosmos Player", "My Galaxy Book S"] { assert!(!automatic_name(n), "{n}"); }
        assert!(!galaxy_device_info::device_name().is_empty());
    }

    #[test]
    fn damaged_file_is_kept() {
        let d = std::env::temp_dir().join(format!("gp-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("hosts.json");
        write_file(&p, br#"[{"name":"PC","cert_hex":"ab"}]"#).unwrap();
        assert_eq!(load::<Vec<Host>>(&p)[0].name, "PC");
        std::fs::write(&p, br#"[{"name":"PC","cert_"#).unwrap();
        assert!(load::<Vec<Host>>(&p).is_empty());
        assert!(!p.exists() && d.join("hosts.damaged.json").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
