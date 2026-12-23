//! Cosmos Display settings (%LOCALAPPDATA%\GalaxyStudio\Display\settings.json), the suite theme
//! (suite.json) and well-known paths.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Where the tablet sits next to the laptop screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arrange { Left, Right, Above }

impl Arrange {
    pub const ALL: [Arrange; 3] = [Arrange::Left, Arrange::Right, Arrange::Above];
    pub fn label(self) -> &'static str { match self { Arrange::Left => "Left", Arrange::Right => "Right", Arrange::Above => "Above" } }
}

/// Quality presets. Resolution is the tablet-side size in landscape (portrait swaps it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset { Battery, Balanced, Smooth }

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Battery, Preset::Balanced, Preset::Smooth];
    pub fn label(self) -> &'static str { match self { Preset::Battery => "Battery", Preset::Balanced => "Balanced", Preset::Smooth => "Smooth 60" } }
    pub fn about(self) -> &'static str {
        match self {
            Preset::Battery => "1600 × 960 · up to 30 fps · 6 Mbit/s",
            Preset::Balanced => "2000 × 1200 · up to 60 fps · 12 Mbit/s",
            Preset::Smooth => "2000 × 1200 · 60 fps · 20 Mbit/s",
        }
    }
    /// (width, height) in landscape.
    pub fn size(self) -> (u32, u32) { match self { Preset::Battery => (1600, 960), _ => (2000, 1200) } }
    pub fn fps(self) -> u32 { match self { Preset::Battery => 30, _ => 60 } }
    pub fn kbps(self) -> u32 { match self { Preset::Battery => 6_000, Preset::Balanced => 12_000, Preset::Smooth => 20_000 } }
}

/// What to show on the tablet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModePref { Extend, Mirror, Window }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportPref { Auto, Tcp, Udp }

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Our identity in discovery / pairing.
    pub device_id: String,
    pub device_name: String,
    pub arrange: Arrange,
    /// Preset on AC power / on battery (SUITE: battery defaults to the Battery preset).
    pub preset_ac: Preset,
    pub preset_battery: Preset,
    pub mode: ModePref,
    pub transport: TransportPref,
    /// Start streaming as soon as a paired tablet connects.
    pub auto_start: bool,
    /// Accept touch / S Pen / keyboard from the tablet.
    pub input: bool,
    /// Ctrl+Alt+D toggles streaming.
    pub hotkey: bool,
    pub perf: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device_id: galaxy_display_proto::pair::gen_uuid(),
            device_name: computer_name().unwrap_or_else(|| "Galaxy Book S".into()),
            arrange: Arrange::Right,
            preset_ac: Preset::Balanced,
            preset_battery: Preset::Battery,
            mode: ModePref::Extend,
            transport: TransportPref::Auto,
            auto_start: true,
            input: true,
            hotkey: true,
            perf: false,
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let p = data_dir().join("settings.json");
        match read_state(&p, |b| serde_json::from_slice::<Settings>(b).ok()) {
            Ok(Some(s)) => s,
            // new, or damaged: keep what can be read, persist the generated device id
            Ok(None) => { let s = std::fs::read(&p).map(|b| Settings::salvage(&b)).unwrap_or_default(); s.save(); s }
            Err(_) => Settings::default(), // can't be read right now: leave the file alone
        }
    }

    /// Take over every entry that still makes sense (one unknown value must not cost the device id).
    fn salvage(data: &[u8]) -> Settings {
        let mut best = Settings::default();
        let Ok(serde_json::Value::Object(old)) = serde_json::from_slice(data) else { return best };
        for (k, v) in old {
            let Ok(mut all) = serde_json::to_value(&best) else { return best };
            all[k.as_str()] = v;
            if let Ok(s) = serde_json::from_value(all) { best = s; }
        }
        best
    }

    pub fn save(&self) {
        let _ = write_atomic(&data_dir().join("settings.json"), &serde_json::to_vec_pretty(self).unwrap_or_default());
    }

    /// The preset for the current power source.
    pub fn preset(&self) -> Preset {
        if crate::sys::power::status().ac { self.preset_ac } else { self.preset_battery }
    }
}

fn computer_name() -> Option<String> {
    use windows::Win32::System::SystemInformation::{ComputerNamePhysicalDnsHostname, GetComputerNameExW};
    let mut buf = [0u16; 256];
    let mut n = buf.len() as u32;
    unsafe { GetComputerNameExW(ComputerNamePhysicalDnsHostname, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n).ok()?; }
    let s = String::from_utf16_lossy(&buf[..n as usize]);
    (!s.is_empty()).then_some(s)
}

/// Write via a temp file + rename so a crash or power cut never leaves half a file. The temp name
/// is our own: a second copy (`--set` from the taskbar) or thread may write at the same time.
pub fn write_atomic(p: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    let tmp = p.with_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let r = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(data)?; f.sync_all() }).and_then(|_| std::fs::rename(&tmp, p));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// Read a state file. `Ok(None)` = there is none, or it is damaged (then a copy is kept as
/// `<name>.damaged`) and may be written anew. `Err` = it exists but can't be read: don't replace it.
pub fn read_state<T>(p: &Path, parse: impl Fn(&[u8]) -> Option<T>) -> std::io::Result<Option<T>> {
    let mut tries = 0;
    loop {
        match std::fs::read(p) {
            Ok(b) => {
                let v = parse(&b);
                if v.is_none() { let _ = std::fs::write(p.with_extension("damaged"), &b); }
                return Ok(v);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            // e.g. a virus scanner or backup holds it for a moment
            Err(e) => { tries += 1; if tries == 5 { return Err(e); } std::thread::sleep(std::time::Duration::from_millis(100)); }
        }
    }
}

/// %LOCALAPPDATA%\GalaxyStudio\Display
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("GalaxyStudio").join("Display");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn suite_json() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio").join("suite.json")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backdrop { Solid, Mica, Acrylic }

impl Backdrop {
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.82, Backdrop::Acrylic => 0.7 } }
}

/// The suite-wide backdrop choice (palette is always "Windows 11 × One UI": true black + blue).
pub fn suite_backdrop() -> Backdrop {
    let v: serde_json::Value = std::fs::read(suite_json()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    match v.get("backdrop").and_then(|b| b.as_str()) {
        Some("Mica") => Backdrop::Mica,
        Some("Acrylic") => Backdrop::Acrylic,
        _ => Backdrop::Solid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unknown_value_keeps_the_rest() {
        let s = Settings::salvage(br#"{"device_id":"abc","mode":"hologram","auto_start":false,"new_thing":1}"#);
        assert_eq!(s.device_id, "abc");
        assert!(!s.auto_start);
        assert_eq!(s.mode, ModePref::Extend);
        assert!(!Settings::salvage(b"\0\0\0").device_id.is_empty());
    }

    #[test]
    fn damaged_files_are_kept_as_a_copy() {
        let d = std::env::temp_dir().join(format!("galaxy-display-test-{}", std::process::id()));
        let p = d.join("x.json");
        assert!(read_state(&p, |b| Some(b.len())).unwrap().is_none());
        write_atomic(&p, b"abc").unwrap();
        write_atomic(&p, b"abcd").unwrap();
        assert_eq!(read_state(&p, |b| Some(b.len())).unwrap(), Some(4));
        assert!(read_state(&p, |_| None::<u8>).unwrap().is_none());
        assert_eq!(std::fs::read(d.join("x.damaged")).unwrap(), b"abcd");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "temp files left behind");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
