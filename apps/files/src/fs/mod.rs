//! File-system model: directory entries, the streaming folder lister, sorting and formatting.
//!
//! Listing uses `FindFirstFileExW(FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH)`: no 8.3 names and
//! big kernel buffers, the fastest documented way to enumerate a folder. It runs on its own thread
//! and streams batches to the UI, so a 50,000-item folder shows its first rows within milliseconds
//! and a dead network share never freezes the window.

pub mod archive;
pub mod batch;
pub mod checksum;
pub mod drives;
pub mod parts;
pub mod rar;
pub mod rar_pack;
pub mod scan;
pub mod search;
pub mod sevenz;
pub mod size;
pub mod tar;
pub mod unpack;
pub mod watch;
pub mod zip;

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AO};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use windows::Win32::Storage::FileSystem::*;
use windows::core::HSTRING;

pub const ATTR_DIR: u32 = 0x10;
pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
pub const ATTR_REPARSE: u32 = 0x400;
/// OneDrive "online-only" placeholder: reading it downloads it.
pub const ATTR_OFFLINE_CLOUD: u32 = 0x0040_0000 | 0x1000;

/// One file or folder. Kept small: a 50k folder is ~6 MB.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: Box<str>,
    /// Lower-cased name: sort and filter key.
    pub key: Box<str>,
    pub attrs: u32,
    pub size: u64,
    /// Last write time, FILETIME (100 ns since 1601, UTC).
    pub mtime: u64,
    /// Index into the listing's directory table (search results come from many folders).
    pub dir: u32,
    /// Recycle Bin items: on-disk name and where the item came from.
    pub extra: Option<Box<Extra>>,
}

#[derive(Clone, Debug)]
pub struct Extra { pub real: String, pub orig: String }

impl Entry {
    pub fn new(name: String, attrs: u32, size: u64, mtime: u64, dir: u32) -> Self {
        let key = name.to_lowercase().into_boxed_str();
        Entry { name: name.into_boxed_str(), key, attrs, size, mtime, dir, extra: None }
    }
    #[inline] pub fn is_dir(&self) -> bool { self.attrs & ATTR_DIR != 0 }
    #[inline] pub fn is_hidden(&self) -> bool { self.attrs & (ATTR_HIDDEN | ATTR_SYSTEM) != 0 }
    #[inline] pub fn is_cloud(&self) -> bool { self.attrs & ATTR_OFFLINE_CLOUD != 0 }
    /// Lower-case extension without the dot ("" for folders and dot-files).
    pub fn ext(&self) -> &str {
        if self.is_dir() { return ""; }
        match self.key.rfind('.') { Some(i) if i > 0 => &self.key[i + 1..], _ => "" }
    }
    /// Name and extension with its dot ("photo", ".JPG"); folders and dot-files have none.
    pub fn split_name(&self) -> (&str, &str) {
        match self.name.rfind('.') { Some(i) if i > 0 && !self.is_dir() => self.name.split_at(i), _ => (&self.name, "") }
    }
    /// What tells it apart in its folder: the lower-case name; in the Recycle Bin, where one name can
    /// be there many times, the on-disk one.
    pub fn id(&self) -> &str { self.extra.as_ref().map(|x| x.real.as_str()).filter(|r| r.starts_with("$R")).unwrap_or(&self.key) }
    /// On-disk file name (differs from `name` only in the Recycle Bin).
    pub fn real_name(&self) -> &str { self.extra.as_ref().map(|x| x.real.as_str()).unwrap_or(&self.name) }
}

/// FILETIME → unix seconds.
pub fn ft_to_unix(ft: u64) -> i64 { (ft / 10_000_000) as i64 - 11_644_473_600 }

/// Windows refuses paths over MAX_PATH unless they carry the `\\?\` prefix.
pub fn long_path(p: &Path) -> HSTRING {
    let s = p.as_os_str().to_string_lossy();
    if s.len() < 240 || s.starts_with(r"\\?\") { return HSTRING::from(s.as_ref()); }
    if let Some(unc) = s.strip_prefix(r"\\") { return HSTRING::from(format!(r"\\?\UNC\{unc}")); }
    HSTRING::from(format!(r"\\?\{s}"))
}

/// Network path (UNC or a mapped network drive)? Those get longer timeouts and no thumbnails.
pub fn is_network(p: &Path) -> bool {
    let s = p.as_os_str().to_string_lossy();
    if s.starts_with(r"\\") && !s.starts_with(r"\\?\") { return true; }
    drives::drive_type(p) == drives::DriveKind::Network
}

// ---------------------------------------------------------------- listing

pub enum Msg {
    Batch(u64, Vec<Entry>),
    /// The folder is inside this archive (None: an ordinary folder that is only named like one).
    Archive(u64, Option<PathBuf>),
    /// The archive's names are protected too; `true`: the password given didn't fit.
    Locked(u64, bool),
    /// Finished: Ok(ms it took) or an error for the user.
    Done(u64, Result<u32, String>),
}

/// Enumerate one folder, streaming batches. Returns Err for a folder that can't be opened.
/// `each` gets batches of up to `batch` entries; return false from it to stop.
pub fn enumerate(dir: &Path, dir_idx: u32, batch: usize, cancel: &AtomicBool, mut each: impl FnMut(Vec<Entry>) -> bool) -> Result<(), String> {
    let pattern = long_path(&dir.join("*"));
    let mut fd = WIN32_FIND_DATAW::default();
    let h = unsafe {
        FindFirstFileExW(&pattern, FindExInfoBasic, &mut fd as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)
    };
    let h = match h {
        Ok(h) => h,
        Err(e) => {
            let code = (e.code().0 as u32) & 0xFFFF;
            return match code {
                2 | 18 => Ok(()), // ERROR_FILE_NOT_FOUND / NO_MORE_FILES on an empty root: nothing there
                3 => Err("This folder doesn't exist (any more).".into()),
                5 => Err("Access denied. Windows doesn't let this account open this folder.".into()),
                21 => Err("The drive isn't ready. Insert the card or disk and try again.".into()),
                53 | 67 | 64 | 1231 | 1222 => Err("The network location can't be reached.".into()),
                _ => Err(e.message().to_string()),
            };
        }
    };
    let mut out = Vec::with_capacity(batch.min(4096));
    let mut broken = None;
    loop {
        let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(fd.cFileName.len());
        let name = &fd.cFileName[..n];
        if !(name == [46] || name == [46, 46]) {
            let size = (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64;
            let mtime = (fd.ftLastWriteTime.dwHighDateTime as u64) << 32 | fd.ftLastWriteTime.dwLowDateTime as u64;
            out.push(Entry::new(String::from_utf16_lossy(name), fd.dwFileAttributes, size, mtime, dir_idx));
            if out.len() >= batch {
                if !each(std::mem::replace(&mut out, Vec::with_capacity(batch))) { break; }
            }
        }
        if cancel.load(AO::Relaxed) { break; }
        if let Err(e) = unsafe { FindNextFileW(h, &mut fd) } {
            // 18 = no more files. Anything else (the network went away, the card was pulled out): the
            // list isn't complete, and must not look as if the rest of the files were gone
            if (e.code().0 as u32) & 0xFFFF != 18 { broken = Some(e.message().to_string()); }
            break;
        }
    }
    unsafe { let _ = FindClose(h); }
    if !out.is_empty() { each(out); }
    match broken { Some(e) => Err(format!("The folder couldn't be read to the end. {e}")), None => Ok(()) }
}

/// A folder being listed on a background thread.
pub struct Lister {
    rx: Receiver<Msg>,
    cancel: Arc<AtomicBool>,
    pub started: Instant,
}

impl Lister {
    pub fn start(dir: PathBuf, generation: u64) -> Lister {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        // UnRAR needs more room than a plain listing
        let stack = if archive::guess(&dir).is_some() { 8 << 20 } else { 256 * 1024 };
        let _ = std::thread::Builder::new().name("list".into()).stack_size(stack).spawn(move || list_thread(dir, generation, tx, c));
        Lister { rx, cancel, started: Instant::now() }
    }
    pub fn poll(&self) -> Vec<Msg> { self.rx.try_iter().collect() }
}

impl Drop for Lister {
    fn drop(&mut self) { self.cancel.store(true, AO::Relaxed); }
}

fn list_thread(dir: PathBuf, generation: u64, tx: Sender<Msg>, cancel: Arc<AtomicBool>) {
    // The user is waiting for this one: normal priority (not EcoQoS).
    let t0 = Instant::now();
    if archive::guess(&dir).is_some() {
        let inside = archive::split(&dir);
        let _ = tx.send(Msg::Archive(generation, inside.as_ref().map(|x| x.0.clone())));
        if let Some((a, inner)) = inside {
            let r = match archive::read_dir(&a, &inner, 0, &cancel) {
                Ok(v) => { let _ = tx.send(Msg::Batch(generation, v)); Ok(t0.elapsed().as_millis() as u32) }
                Err(rar::Fail::Password { wrong }) => { let _ = tx.send(Msg::Locked(generation, wrong)); Err("This archive is protected with a password.".into()) }
                // "the archive is damaged." → "The archive is damaged."
                Err(rar::Fail::Text(e)) => Err(e.chars().take(1).flat_map(char::to_uppercase).chain(e.chars().skip(1)).collect()),
            };
            let _ = tx.send(Msg::Done(generation, r));
            crate::wake();
            return;
        }
    }
    let mut last = Instant::now();
    let mut pending: Vec<Entry> = Vec::new();
    let r = enumerate(&dir, 0, 1024, &cancel, |b| {
        pending.extend(b);
        // first batch right away (first frame), then ~every 60 ms so the UI re-sorts rarely
        if last.elapsed() > Duration::from_millis(60) || t0.elapsed() < Duration::from_millis(5) {
            if tx.send(Msg::Batch(generation, std::mem::take(&mut pending))).is_err() { return false; }
            crate::wake();
            last = Instant::now();
        }
        true
    });
    if !pending.is_empty() { let _ = tx.send(Msg::Batch(generation, pending)); }
    let _ = tx.send(Msg::Done(generation, r.map(|_| t0.elapsed().as_millis() as u32)));
    crate::wake();
}

// ---------------------------------------------------------------- sorting

/// Explorer-like "natural" order: "file2" < "file10", case-insensitive (keys are lower-case).
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        let (x, y) = (a[i], b[j]);
        if x.is_ascii_digit() && y.is_ascii_digit() {
            let si = i; while i < a.len() && a[i].is_ascii_digit() { i += 1; }
            let sj = j; while j < b.len() && b[j].is_ascii_digit() { j += 1; }
            let (mut da, mut db) = (&a[si..i], &b[sj..j]);
            while da.len() > 1 && da[0] == b'0' { da = &da[1..]; }
            while db.len() > 1 && db[0] == b'0' { db = &db[1..]; }
            let o = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
            if o != Ordering::Equal { return o; }
            let o = (i - si).cmp(&(j - sj));
            if o != Ordering::Equal { return o; }
        } else {
            if x != y { return x.cmp(&y); }
            i += 1; j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

// ---------------------------------------------------------------- formatting

pub fn size_label(n: u64) -> String {
    const U: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if n < 1024 { return format!("{n} bytes"); }
    let mut v = n as f64 / 1024.0;
    let mut u = 0;
    while v >= 1024.0 && u < U.len() - 1 { v /= 1024.0; u += 1; }
    if v >= 100.0 { format!("{v:.0} {}", U[u]) } else if v >= 10.0 { format!("{v:.1} {}", U[u]) } else { format!("{v:.2} {}", U[u]) }
}

/// 1234567 → "1,234,567".
pub fn grouped(n: u64) -> String {
    let d = n.to_string();
    d.char_indices().flat_map(|(i, c)| ((d.len() - i).is_multiple_of(3) && i > 0).then_some(',').into_iter().chain([c])).collect()
}

/// Local time zone offset in seconds (read once).
pub fn tz_offset() -> i64 {
    use std::sync::OnceLock;
    static TZ: OnceLock<i64> = OnceLock::new();
    *TZ.get_or_init(|| {
        use windows::Win32::System::Time::*;
        let mut tz = TIME_ZONE_INFORMATION::default();
        let r = unsafe { GetTimeZoneInformation(&mut tz) };
        let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
        -(bias as i64) * 60
    })
}

/// Local time zone offset in seconds at a given moment: a file from July shows summer time in
/// December too, as in Explorer.
pub fn tz_offset_at(unix: i64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    let ft = ((unix + 11_644_473_600).max(0) as u64) * 10_000_000;
    let utc = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut st, mut lt, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    let ok = unsafe {
        FileTimeToSystemTime(&utc, &mut st).is_ok() && SystemTimeToTzSpecificLocalTime(None, &st, &mut lt).is_ok() && SystemTimeToFileTime(&lt, &mut local).is_ok()
    };
    if !ok { return tz_offset(); }
    let l = (local.dwHighDateTime as u64) << 32 | local.dwLowDateTime as u64;
    (l as i64 - ft as i64) / 10_000_000
}

pub fn now_unix() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// Days since 1970 → (year, month, day).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// "21.12.2026 04:03" in local time (German-style dates).
pub fn date_label(ft: u64) -> String {
    if ft == 0 { return String::new(); }
    let t = ft_to_unix(ft);
    let t = t + tz_offset_at(t);
    let (y, m, d) = civil(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{d:02}.{m:02}.{y} {:02}:{:02}", s / 3600, (s / 60) % 60)
}

/// Date group like Explorer's "Group by date modified".
pub fn date_group(ft: u64) -> (u8, &'static str) {
    let now = now_unix() + tz_offset();
    let today = now.div_euclid(86_400);
    let day = (ft_to_unix(ft) + tz_offset()).div_euclid(86_400);
    let age = today - day;
    let (y, m, _) = civil(today);
    let (fy, fm, _) = civil(day);
    let wd = (today + 3).rem_euclid(7); // 0 = Monday
    if age <= 0 { (0, "Today") }
    else if age == 1 { (1, "Yesterday") }
    else if age <= wd { (2, "Earlier this week") }
    else if age <= wd + 7 { (3, "Last week") }
    else if fy == y && fm == m { (4, "Earlier this month") }
    else if (fy == y && fm + 1 == m) || (fy + 1 == y && fm == 12 && m == 1) { (5, "Last month") }
    else if fy == y { (6, "Earlier this year") }
    else { (7, "A long time ago") }
}

/// What kind of file this is, for thumbnails, preview and the "Open in Galaxy …" actions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Folder, Image, Raw, Video, Audio, Text, Pdf, Archive, Project, Other }

pub const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "heic", "heif", "avif", "webp", "bmp", "gif", "tif", "tiff", "jxr", "wdp", "ico"];
pub const RAW_EXT: &[&str] = &["srw", "dng", "cr2", "cr3", "nef", "nrw", "arw", "orf", "rw2", "raf", "pef"];
pub const VIDEO_EXT: &[&str] = &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "webm", "3gp", "mts", "m2ts"];
pub const AUDIO_EXT: &[&str] = &["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "wma"];
pub const TEXT_EXT: &[&str] = &[
    "txt", "md", "markdown", "log", "csv", "tsv", "ini", "cfg", "conf", "toml", "yaml", "yml", "json", "jsonl", "xml",
    "html", "htm", "css", "scss", "js", "mjs", "ts", "tsx", "jsx", "rs", "c", "h", "cpp", "hpp", "cc", "cs", "java",
    "kt", "go", "py", "rb", "php", "lua", "sh", "bash", "ps1", "psm1", "bat", "cmd", "sql", "swift", "dart", "gitignore",
    "gitattributes", "editorconfig", "reg", "srt", "vtt", "hlsl", "glsl", "wgsl", "svg", "plist", "gradle", "properties",
];

pub fn kind_of(e: &Entry) -> Kind {
    if e.is_dir() { return Kind::Folder; }
    if archive::is_archive_name(&e.key) { return Kind::Archive; }
    kind_of_ext(e.ext())
}

pub fn kind_of_ext(x: &str) -> Kind {
    if IMAGE_EXT.contains(&x) { Kind::Image }
    else if RAW_EXT.contains(&x) { Kind::Raw }
    else if VIDEO_EXT.contains(&x) { Kind::Video }
    else if AUDIO_EXT.contains(&x) { Kind::Audio }
    else if TEXT_EXT.contains(&x) { Kind::Text }
    else if x == "pdf" { Kind::Pdf }
    else if archive::EXT.contains(&x) { Kind::Archive }
    else if matches!(x, "galaxyvideo" | "splice" | "galaxymotion" | "splicemotion") { Kind::Project }
    else { Kind::Other }
}

/// Is `name` a valid Windows file name? Err = why not, in plain words.
pub fn check_name(name: &str) -> Result<(), String> {
    let t = name.trim_end_matches([' ', '.']);
    if t.is_empty() { return Err("A name can't be empty.".into()); }
    if let Some(c) = name.chars().find(|c| r#"\/:*?"<>|"#.contains(*c) || (*c as u32) < 32) {
        return Err(format!("A name can't contain {c}"));
    }
    let stem = t.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"];
    if reserved.contains(&stem.as_str()) { return Err(format!("{stem} is reserved by Windows.")); }
    Ok(())
}

/// A name not taken yet in `dir`: "name", "name (2)", "name (3)" …
pub fn unique_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() { return p; }
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 => (&name[..i], &name[i..]), _ => (name, "") };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn digit_groups() { assert_eq!([0, 999, 1000, 1234567].map(grouped), ["0", "999", "1,000", "1,234,567"]); }

    #[test]
    fn natural_order() {
        assert_eq!(natural("file2", "file10"), Ordering::Less);
        assert_eq!(natural("a", "b"), Ordering::Less);
        assert_eq!(natural("img_010", "img_9"), Ordering::Greater);
        assert_eq!(natural("x", "x1"), Ordering::Less);
    }
    #[test]
    fn names_split_at_the_extension() {
        let split = |n: &str, attrs| { let e = Entry::new(n.into(), attrs, 0, 0, 0); let (a, b) = e.split_name(); (a.to_string(), b.to_string()) };
        assert_eq!(split("Photo.JPG", 0), ("Photo".into(), ".JPG".into()));
        assert_eq!(split(".gitignore", 0), (".gitignore".into(), "".into()));
        assert_eq!(split("v1.2", ATTR_DIR), ("v1.2".into(), "".into()));
        // the lower-case form of this one is longer than the name itself
        assert_eq!(split("x.\u{130}", 0), ("x".into(), ".\u{130}".into()));
    }
    #[test]
    fn offset_now_matches_windows() { assert_eq!(tz_offset_at(now_unix()), tz_offset()); }
}
