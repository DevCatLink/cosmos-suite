//! Cosmos Share settings (%LOCALAPPDATA%\GalaxyStudio\Share\settings.json), the suite theme
//! (suite.json) and well-known paths (data folder, downloads, sibling Cosmos apps).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SharedFolder {
    /// Name the phone sees (first path component in `browse`).
    pub name: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Name phones see in their Quick Share sheet and in Cosmos Link.
    pub device_name: String,
    /// Default name of the PC these settings were last used on ("" = saved before 0.2.9).
    #[serde(default)]
    pub named_on: String,
    /// Advertise for Quick Share (receive mode).
    pub visible: bool,
    /// Quick Share senders whose transfers are accepted without asking (matched by device name,
    /// the only identity Quick Share exposes to non-contacts).
    pub auto_accept: Vec<String>,
    /// None = Downloads\Galaxy Share.
    pub download_dir: Option<PathBuf>,
    /// Listen for phones' Quick Share Bluetooth beacons and re-announce on Wi-Fi when one appears.
    pub ble_listen: bool,
    /// While picking a phone to send to, broadcast a Bluetooth beacon that wakes nearby phones.
    pub ble_wake: bool,
    // ---- Cosmos Link
    pub link_id: String,
    pub clipboard_sync: bool,
    pub mirror_notifications: bool,
    pub open_links: bool,
    pub shared_folders: Vec<SharedFolder>,
    pub perf: bool,
    /// Gateway address where the paired phone answered as a hotspot before.
    pub last_hotspot_gw: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            device_name: crate::sys::reg::default_device_name(),
            named_on: crate::sys::reg::default_device_name(),
            visible: true,
            auto_accept: vec![],
            download_dir: None,
            ble_listen: true,
            ble_wake: true,
            link_id: galaxy_link_proto::pair::gen_uuid(),
            clipboard_sync: false,
            mirror_notifications: true,
            open_links: true,
            shared_folders: vec![],
            perf: false,
            last_hotspot_gw: None,
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let p = data_dir().join("settings.json");
        let s = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Settings>(&b).ok());
        let fresh = s.is_none();
        let mut s = s.unwrap_or_default();
        let moved = s.moved_to(crate::sys::reg::default_device_name());
        if fresh || moved { s.save(); } // persist the generated link id and the new name
        s
    }

    /// Settings copied from another PC bring that PC's name along. If it is only the old default,
    /// take the one of `pc`; a name the user chose stays. Asked once per PC. True = changed.
    fn moved_to(&mut self, pc: String) -> bool {
        if self.named_on == pc { return false; }
        // up to 0.2.8 every ARM laptop was called "Galaxy Book S"
        let old = if self.named_on.is_empty() { "Galaxy Book S" } else { &self.named_on };
        if self.device_name == old { self.device_name = pc.clone(); }
        self.named_on = pc;
        true
    }

    pub fn save(&self) {
        let _ = write_atomic(&data_dir().join("settings.json"), &serde_json::to_vec_pretty(self).unwrap_or_default());
    }

    pub fn downloads(&self) -> PathBuf {
        let d = self.download_dir.clone().unwrap_or_else(|| known_downloads().join("Galaxy Share"));
        let _ = std::fs::create_dir_all(&d);
        d
    }
}

/// Write via a temp file + rename so a crash never leaves half a file. The data is on the disk
/// before the rename: after a power cut Windows could otherwise keep the new name with no content.
pub fn write_atomic(p: &Path, data: &[u8]) -> std::io::Result<()> { write_tmp_rename(p, data, true) }

/// [`write_atomic`] for files that are rewritten all the time and may be lost.
pub fn write_volatile(p: &Path, data: &[u8]) -> std::io::Result<()> { write_tmp_rename(p, data, false) }

fn write_tmp_rename(p: &Path, data: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    let tmp = p.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    if sync { f.sync_all()?; }
    drop(f);
    std::fs::rename(&tmp, p)
}

/// %LOCALAPPDATA%\GalaxyStudio\Share
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let d = base.join("GalaxyStudio").join("Share");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn suite_json() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio").join("suite.json")
}

/// The user's Downloads folder (honours a moved Downloads folder).
pub fn known_downloads() -> PathBuf {
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let s = p.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            if !s.is_empty() { return PathBuf::from(s); }
        }
    }
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Downloads")).unwrap_or_else(std::env::temp_dir)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backdrop { Solid, Mica, Acrylic }

impl Backdrop {
    /// Panel opacity over the backdrop (cards stay readable on Mica/Acrylic).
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

pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default()
}

/// `<own exe dir>\..\<Name>\<Name>.exe`, if that Cosmos app is installed.
pub fn sibling(name: &str) -> Option<PathBuf> {
    let p = exe_dir().parent()?.join(name).join(format!("{name}.exe"));
    p.is_file().then_some(p)
}

#[cfg(test)]
mod tests {
    use super::Settings;

    fn check(json: &str, pc: &str, name: &str) {
        let mut s: Settings = serde_json::from_str(json).unwrap();
        s.moved_to(pc.into());
        assert_eq!(s.device_name, name, "{json} on {pc}");
        assert!(!s.moved_to(pc.into()), "only once");
    }

    #[test]
    fn name_follows_the_pc_unless_chosen() {
        const EDGE: &str = "Galaxy Book4 Edge";
        check(r#"{"device_name":"Galaxy Book S"}"#, EDGE, EDGE);
        check(r#"{"device_name":"Galaxy Book S"}"#, "Galaxy Book S", "Galaxy Book S");
        check(r#"{"device_name":"My laptop"}"#, EDGE, "My laptop");
        check(r#"{"device_name":"Galaxy Book S","named_on":"Galaxy Book S"}"#, EDGE, EDGE);
        // chosen by the user on the new laptop: stays
        check(r#"{"device_name":"Galaxy Book S","named_on":"Galaxy Book4 Edge"}"#, EDGE, "Galaxy Book S");
    }
}
