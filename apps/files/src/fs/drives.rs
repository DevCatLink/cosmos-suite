//! Drives (with free space) and the user's known folders for the sidebar.
//! Volume labels and free space can block for seconds on a sleeping network drive or a slow SD card,
//! so they are read on a worker thread per drive; the sidebar shows the drive at once and fills in
//! the details when they arrive (or "not responding" after a timeout).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Storage::FileSystem::*;
use windows::core::HSTRING;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DriveKind { Fixed, Removable, Network, Optical, Other }

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub letter: char,
    pub kind: DriveKind,
    pub label: String,
    /// (free, total) bytes once known.
    pub space: Option<(u64, u64)>,
    /// Didn't answer within the timeout.
    pub unavailable: bool,
}

impl Drive {
    pub fn title(&self) -> String {
        let base = if !self.label.is_empty() { self.label.clone() } else {
            match self.kind {
                DriveKind::Fixed => "Local Disk".into(),
                DriveKind::Removable => "SD card".into(),
                DriveKind::Network => "Network drive".into(),
                DriveKind::Optical => "DVD drive".into(),
                DriveKind::Other => "Drive".into(),
            }
        };
        format!("{base} ({}:)", self.letter)
    }
}

/// Drive type of a path's drive letter (cached: asked for every visible thumbnail).
static TYPES: std::sync::Mutex<[Option<DriveKind>; 26]> = std::sync::Mutex::new([None; 26]);

pub fn drive_type(p: &Path) -> DriveKind {
    let s = p.as_os_str().to_string_lossy();
    let Some(c) = s.chars().next().filter(|c| c.is_ascii_alphabetic() && s[1..].starts_with(':')) else { return DriveKind::Other };
    let i = (c.to_ascii_uppercase() as u8 - b'A') as usize;
    if let Some(k) = TYPES.lock().unwrap()[i] { return k; }
    let k = kind_of_root(&format!("{c}:\\"));
    TYPES.lock().unwrap()[i] = Some(k);
    k
}

/// Forget cached drive types (a drive was added or removed).
pub fn forget_types() { *TYPES.lock().unwrap() = [None; 26]; }

fn kind_of_root(root: &str) -> DriveKind {
    match unsafe { GetDriveTypeW(&HSTRING::from(root)) } {
        3 => DriveKind::Fixed,
        2 => DriveKind::Removable,
        4 => DriveKind::Network,
        5 => DriveKind::Optical,
        _ => DriveKind::Other,
    }
}

/// Drive letters and types right now (no disk access, instant).
pub fn list() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    (0..26u32).filter(|i| mask & (1 << i) != 0).map(|i| {
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        Drive { kind: kind_of_root(&root), root: PathBuf::from(root), letter, label: String::new(), space: None, unavailable: false }
    }).filter(|d| d.kind != DriveKind::Other).collect()
}

/// Label + free space of every drive, each on its own short-lived worker; `done` collects them.
pub fn fill_details(drives: &[Drive], done: Arc<Mutex<Vec<(char, String, Option<(u64, u64)>)>>>) {
    // one wake-up after the timeout, so drives that never answered get marked "Not responding"
    let _ = std::thread::Builder::new().name("drive-timeout".into()).stack_size(32 * 1024).spawn(|| { std::thread::sleep(TIMEOUT + Duration::from_millis(300)); crate::wake(); });
    for d in drives {
        let (root, letter, done) = (d.root.clone(), d.letter, done.clone());
        let _ = std::thread::Builder::new().name("drive".into()).stack_size(64 * 1024).spawn(move || {
            crate::power::background_thread();
            let r = HSTRING::from(root.as_os_str());
            let mut name = [0u16; 261];
            let label = if unsafe { GetVolumeInformationW(&r, Some(&mut name), None, None, None, None) }.is_ok() {
                String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap_or(0)])
            } else { String::new() };
            let (mut free, mut total) = (0u64, 0u64);
            let space = unsafe { GetDiskFreeSpaceExW(&r, Some(&mut free as *mut u64), Some(&mut total as *mut u64), None) }.is_ok().then_some((free, total));
            done.lock().unwrap().push((letter, label, space));
            crate::wake();
        });
    }
}

/// How long a drive may take before the sidebar calls it unavailable.
pub const TIMEOUT: Duration = Duration::from_secs(6);

/// The user's folders: (sidebar name, Segoe Fluent glyph, path).
pub fn known_folders() -> Vec<(&'static str, &'static str, PathBuf)> {
    use windows::Win32::UI::Shell::*;
    let get = |id: &windows::core::GUID| -> Option<PathBuf> {
        unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
            s.map(PathBuf::from)
        }
    };
    let mut v = Vec::new();
    for (name, glyph, id) in [
        ("Desktop", "\u{E8FC}", &FOLDERID_Desktop),
        ("Downloads", "\u{E896}", &FOLDERID_Downloads),
        ("Documents", "\u{E8A5}", &FOLDERID_Documents),
        ("Pictures", "\u{EB9F}", &FOLDERID_Pictures),
        ("Videos", "\u{E714}", &FOLDERID_Videos),
        ("Music", "\u{EC4F}", &FOLDERID_Music),
    ] {
        if let Some(p) = get(id) { v.push((name, glyph, p)); }
    }
    v
}
