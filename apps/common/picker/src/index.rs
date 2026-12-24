//! The suite-wide media index and thumbnail cache layout (written by Cosmos Gallery, read by all apps).
//!
//! Index file: `%LOCALAPPDATA%\GalaxyStudio\Gallery\index.jsonl`
//! - line 1: header `{"splice_index":1,"written":<unix secs>,"count":<n>}` (bump `VERSION` on breaking changes)
//! - then one [`Entry`] per line (JSON object; unknown fields are ignored so the format can grow).
//!
//! Thumbnails: `%LOCALAPPDATA%\GalaxyStudio\Gallery\thumbs\<xx>\<key>.jpg`, JPEG, upright (EXIF orientation
//! applied), short side [`THUMB_SHORT`] px. The key is a hash of path + size + mtime, so an edited file gets
//! a fresh thumbnail automatically ([`thumb_path`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
/// Short side of cached thumbnails in pixels (cells are at most ~256 pt at 150 % scaling).
pub const THUMB_SHORT: u32 = 384;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Image, Video, Raw }

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Entry {
    pub path: PathBuf,
    pub kind: Kind,
    pub size: u64,
    /// Last write time, unix seconds (UTC).
    pub mtime: i64,
    #[serde(default)] pub width: u32,
    #[serde(default)] pub height: u32,
    /// Seconds (videos; 0 = unknown).
    #[serde(default)] pub duration: f32,
    /// When it was taken: local wall-clock time as seconds since 1970 (EXIF DateTimeOriginal,
    /// video creation time, else the file time). Compare/sort only, it has no time zone.
    #[serde(default)] pub taken: i64,
    /// "SAMSUNG NX300M" etc. (EXIF Make + Model).
    #[serde(default, skip_serializing_if = "String::is_empty")] pub camera: String,
    /// Why this looks like junk (thumbnail, cache, app asset…); None = a real photo/video.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub junk: Option<String>,
    /// Path of the cached thumbnail (may not exist yet).
    #[serde(default)] pub thumb: PathBuf,
    /// Metadata has been read from the file (not only the directory listing).
    #[serde(default)] pub probed: bool,
    /// Cloud placeholder (OneDrive "online-only"): never read its bytes, that would download it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub cloud: bool,
}

#[derive(Serialize, Deserialize)]
struct Header { splice_index: u32, #[serde(default)] written: i64, #[serde(default)] count: usize }

pub fn app_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Gallery")
}
pub fn index_path() -> PathBuf { app_dir().join("index.jsonl") }
pub fn thumb_dir() -> PathBuf { app_dir().join("thumbs") }

/// FNV-1a over the case-folded path, size and mtime.
pub fn thumb_key(path: &Path, size: u64, mtime: i64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| { h ^= b as u64; h = h.wrapping_mul(0x100_0000_01b3); };
    for c in path.to_string_lossy().chars().flat_map(char::to_lowercase) {
        let mut buf = [0u8; 4];
        for b in c.encode_utf8(&mut buf).bytes() { eat(b); }
    }
    for b in size.to_le_bytes() { eat(b); }
    for b in mtime.to_le_bytes() { eat(b); }
    h
}

pub fn thumb_path(path: &Path, size: u64, mtime: i64) -> PathBuf {
    let k = thumb_key(path, size, mtime);
    thumb_dir().join(format!("{:02x}", k >> 56)).join(format!("{k:016x}.jpg"))
}

pub const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "heic", "heif", "avif", "webp", "bmp", "gif", "tif", "tiff", "jxr", "wdp"];
pub const RAW_EXT: &[&str] = &["srw", "dng", "cr2", "cr3", "nef", "nrw", "arw", "orf", "rw2", "raf", "pef"];
pub const VIDEO_EXT: &[&str] = &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "3gp", "mts", "m2ts"];

pub fn kind_of(path: &Path) -> Option<Kind> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGE_EXT.contains(&e.as_str()) { Some(Kind::Image) }
    else if RAW_EXT.contains(&e.as_str()) { Some(Kind::Raw) }
    else if VIDEO_EXT.contains(&e.as_str()) { Some(Kind::Video) }
    else { None }
}

/// Read the index. None when missing or written by an incompatible version.
pub fn load() -> Option<Vec<Entry>> {
    let data = std::fs::read(index_path()).ok()?;
    let mut lines = data.split(|&b| b == b'\n');
    let h: Header = serde_json::from_slice(lines.next()?).ok()?;
    if h.splice_index != VERSION { return None; }
    let mut out = Vec::with_capacity(h.count);
    for l in lines {
        if l.is_empty() { continue; }
        if let Ok(e) = serde_json::from_slice::<Entry>(l) { out.push(e); }
    }
    Some(out)
}

/// Write the index atomically (temp file + rename), so readers never see half a file.
pub fn write<'a>(entries: impl ExactSizeIterator<Item = &'a Entry>) -> std::io::Result<()> {
    use std::io::Write;
    let p = index_path();
    std::fs::create_dir_all(app_dir())?;
    let tmp = p.with_extension("jsonl.part");
    {
        let mut w = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&tmp)?);
        let h = Header { splice_index: VERSION, written: now_unix(), count: entries.len() };
        serde_json::to_writer(&mut w, &h)?;
        w.write_all(b"\n")?;
        for e in entries {
            if serde_json::to_writer(&mut w, e).is_ok() { w.write_all(b"\n")?; }
        }
        w.flush()?;
    }
    std::fs::rename(&tmp, &p)
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn unix_of(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) { Ok(d) => d.as_secs() as i64, Err(e) => -(e.duration().as_secs() as i64) }
}

/// Current offset of local time from UTC in seconds (Windows time zone incl. daylight saving).
pub fn local_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

/// Local wall-clock time of a moment, with the daylight saving that applied then (`local_offset` is
/// today's, an hour off for the other half of the year).
pub fn to_local(t: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
    let (y, m, d, _) = civil(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    let utc = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s / 60 % 60) as u16, wSecond: (s % 60) as u16, ..Default::default() };
    let mut l = SYSTEMTIME::default();
    if !(1601..=9999).contains(&y) || unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut l) }.is_err() { return t + local_offset(); }
    from_civil(l.wYear as i64, l.wMonth as u32, l.wDay as u32, l.wHour as u32, l.wMinute as u32, l.wSecond as u32)
}

/// Online-only (OneDrive and other cloud folders): reading it would download it.
pub fn is_cloud(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    md.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0
}

/// Entry from file-system information only (fast; metadata is filled in later by a scanner).
pub fn entry_from_fs(path: PathBuf, kind: Kind, md: &std::fs::Metadata) -> Entry {
    let mtime = md.modified().map(unix_of).unwrap_or(0);
    let thumb = thumb_path(&path, md.len(), mtime);
    Entry { path, kind, size: md.len(), mtime, taken: to_local(mtime), thumb, cloud: is_cloud(md), ..Default::default() }
}

/// List media in a folder without an index (picker fallback). Depth-limited, newest first.
pub fn list_folder(dir: &Path, depth: u32, max: usize, out: &mut Vec<Entry>) {
    let mut stack = vec![(dir.to_path_buf(), 0u32)];
    while let Some((d, lvl)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if out.len() >= max { return; }
            let Ok(md) = e.metadata() else { continue };
            let p = e.path();
            if md.is_dir() {
                let n = e.file_name();
                let hidden = n.to_string_lossy().starts_with(['.', '$']);
                if lvl < depth && !hidden { stack.push((p, lvl + 1)); }
            } else if let Some(k) = kind_of(&p) {
                out.push(entry_from_fs(p, k, &md));
            }
        }
    }
}

/// Windows known folders (sidebar sources): (name, Segoe Fluent icon, path) for the ones that exist.
pub fn known_folders() -> Vec<(&'static str, &'static str, PathBuf)> {
    use windows::Win32::UI::Shell::*;
    let list: [(&str, &str, windows::core::GUID); 6] = [
        ("Pictures", "\u{E91B}", FOLDERID_Pictures),
        ("Camera Roll", "\u{E722}", FOLDERID_CameraRoll),
        ("Screenshots", "\u{E7B5}", FOLDERID_Screenshots),
        ("Videos", "\u{E714}", FOLDERID_Videos),
        ("Downloads", "\u{E896}", FOLDERID_Downloads),
        ("Desktop", "\u{E7F4}", FOLDERID_Desktop),
    ];
    let mut out = Vec::new();
    for (name, icon, id) in list {
        unsafe {
            if let Ok(p) = SHGetKnownFolderPath(&id, KNOWN_FOLDER_FLAG(0), None) {
                let s = p.to_string().unwrap_or_default();
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
                let pb = PathBuf::from(s);
                if pb.is_dir() && !out.iter().any(|(_, _, q): &(&str, &str, PathBuf)| *q == pb) { out.push((name, icon, pb)); }
            }
        }
    }
    out
}

// ---- dates (proleptic Gregorian, no time zone; `taken` is already local)

/// (year, month 1-12, day 1-31, weekday 0 = Monday) of a day number since 1970-01-01.
pub fn civil(days: i64) -> (i64, u32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + (m <= 2) as i64;
    let wd = (days + 3).rem_euclid(7) as u32; // 1970-01-01 was a Thursday
    (y, m, d, wd)
}

/// Seconds since 1970 of a civil date-time (inverse of `civil`).
pub fn from_civil(y: i64, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + (hh * 3600 + mm * 60 + ss) as i64
}

pub const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// "Saturday, 14 December 2026"
pub fn day_label(t: i64) -> String {
    let (y, m, d, wd) = civil(t.div_euclid(86_400));
    format!("{}, {} {} {}", WEEKDAYS[wd as usize], d, MONTHS[m as usize - 1], y)
}

/// "14 Dec 2026, 18:05"
pub fn datetime_label(t: i64) -> String {
    let (y, m, d, _) = civil(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{} {} {}, {:02}:{:02}", d, &MONTHS[m as usize - 1][..3], y, s / 3600, s / 60 % 60)
}

pub fn duration_label(secs: f32) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
