//! The phone's photos and videos (MediaStore, via GalleryActivity) and the albums built from them.

use std::sync::{Arc, Mutex};

use galaxykit::jvm;
use serde_json::json;

#[derive(Clone, Debug)]
pub struct Item {
    pub id: i64,
    pub video: bool,
    pub taken: i64,
    /// Local calendar day (days since 1970-01-01 in the phone's time zone).
    pub day: i32,
    pub w: u32,
    pub h: u32,
    pub dur_ms: u32,
    pub size: u64,
    pub album: u16,
    /// UTC offset at the time it was taken, minutes.
    pub off_min: i16,
    pub name: Box<str>,
    pub mime: Box<str>,
}

impl Item {
    /// Changes when the file does (edited under the same id): size, dimensions and date.
    pub fn version(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.size, self.w, self.h, self.taken).hash(&mut h);
        h.finish()
    }

    pub fn req(&self, size: u32) -> crate::thumbs::Req { crate::thumbs::Req { id: self.id, version: self.version(), video: self.video, size } }

    pub fn uri(&self) -> String {
        format!("content://media/external/{}/media/{}", if self.video { "video" } else { "images" }, self.id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum AlbumKind { Camera, Screenshots, GalaxyShare, Nx300m, Videos, Other }

#[derive(Clone, Debug)]
pub struct Album {
    pub name: String,
    pub kind: AlbumKind,
    /// MediaStore RELATIVE_PATH ("DCIM/Camera/"); empty for virtual albums.
    pub path: String,
    /// Indices into `Library::items`, newest first.
    pub items: Vec<u32>,
}

#[derive(Default)]
pub struct Library {
    pub items: Vec<Item>,
    pub albums: Vec<Album>,
    /// Folder albums by MediaStore path; index = Item::album.
    folders: Vec<Album>,
}

impl Library {
    pub fn parse(tsv: &[u8]) -> Library {
        let text = String::from_utf8_lossy(tsv);
        let mut lib = Library::default();
        let mut by_path: std::collections::HashMap<String, u16> = Default::default();
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 12 { continue; }
            let n = |i: usize| f[i].parse::<i64>().unwrap_or(0);
            let path = f[8].to_string();
            let album = *by_path.entry(path.clone()).or_insert_with(|| {
                lib.folders.push(Album { name: folder_name(&path), kind: kind_of(&path), path: path.clone(), items: vec![] });
                (lib.folders.len() - 1) as u16
            });
            let idx = lib.items.len() as u32;
            lib.folders[album as usize].items.push(idx);
            lib.items.push(Item {
                id: n(0), video: n(1) == 3, taken: n(2), day: n(3) as i32, w: n(4) as u32, h: n(5) as u32,
                dur_ms: n(6).clamp(0, u32::MAX as i64) as u32, size: n(7) as u64, album, off_min: (n(11) / 60_000) as i16, name: f[9].into(), mime: f[10].into(),
            });
        }
        lib.build_albums();
        lib
    }

    fn build_albums(&mut self) {
        // Special albums first (One UI order), then every other folder by size.
        let mut special: Vec<Album> = Vec::new();
        fn merge(v: &mut Vec<Album>, kind: AlbumKind, name: &str, mut items: Vec<u32>) {
            if items.is_empty() { return; }
            items.sort_unstable();
            v.push(Album { name: name.into(), kind, path: String::new(), items });
        }
        for (kind, name) in [(AlbumKind::Camera, "Camera"), (AlbumKind::Screenshots, "Screenshots"),
                             (AlbumKind::GalaxyShare, "Cosmos Share"), (AlbumKind::Nx300m, "NX300M")] {
            let items: Vec<u32> = self.folders.iter().filter(|a| a.kind == kind).flat_map(|a| a.items.iter().copied()).collect();
            merge(&mut special, kind, name, items);
        }
        // NX300M files can also sit in other folders (SAM_1234.JPG from the camera's Wi-Fi transfer).
        if let Some(nx) = special.iter_mut().find(|a| a.kind == AlbumKind::Nx300m) {
            let extra: Vec<u32> = self.items.iter().enumerate()
                .filter(|(_, it)| is_nx_name(&it.name) && self.folders[it.album as usize].kind != AlbumKind::Nx300m)
                .map(|(i, _)| i as u32).collect();
            nx.items.extend(extra);
            nx.items.sort_unstable();
        }
        merge(&mut special, AlbumKind::Videos, "Videos", self.items.iter().enumerate().filter(|(_, i)| i.video).map(|(i, _)| i as u32).collect());
        let mut others: Vec<Album> = self.folders.iter().filter(|a| a.kind == AlbumKind::Other).cloned().collect();
        others.sort_by(|a, b| b.items.len().cmp(&a.items.len()).then(a.name.cmp(&b.name)));
        special.extend(others);
        self.albums = special;
    }

    /// Where an album of the previous library is now (kind + folder identify it; its position changes).
    pub fn find_album(&self, old: Option<&Album>) -> Option<usize> {
        let old = old?;
        self.albums.iter().position(|a| a.kind == old.kind && a.path == old.path)
    }

    pub fn is_screenshot(&self, it: &Item) -> bool { self.folders[it.album as usize].kind == AlbumKind::Screenshots }

    pub fn path_of(&self, it: &Item) -> &str { &self.folders[it.album as usize].path }
}

fn folder_name(path: &str) -> String {
    let p = path.trim_end_matches('/');
    let leaf = p.rsplit('/').next().unwrap_or(p);
    if leaf.is_empty() { "Phone".into() } else { leaf.into() }
}

fn is_nx_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    n.starts_with("SAM_") && (n.ends_with(".JPG") || n.ends_with(".SRW") || n.ends_with(".MP4"))
}

fn kind_of(path: &str) -> AlbumKind {
    let p = path.to_ascii_lowercase();
    if p.contains("nx300") { AlbumKind::Nx300m }
    else if p == "dcim/camera/" { AlbumKind::Camera }
    else if p.ends_with("screenshots/") || p.ends_with("screen recordings/") { AlbumKind::Screenshots }
    else if p.starts_with("download/galaxy share") { AlbumKind::GalaxyShare }
    else { AlbumKind::Other }
}

/// Loads the library on a worker thread (MediaStore can take a while with 20 000 items).
#[derive(Clone, Default)]
pub struct Loader { slot: Arc<Mutex<Option<(Library, u128)>>>, state: Arc<Mutex<Load>> }

#[derive(Clone, Copy, Default, PartialEq)]
enum Load { #[default] Idle, Busy, /** something changed while loading: once more afterwards */ Again }

impl Loader {
    pub fn start(&self) {
        {
            let mut s = self.state.lock().unwrap();
            if *s != Load::Idle { *s = Load::Again; return; }
            *s = Load::Busy;
        }
        let (slot, state) = (self.slot.clone(), self.state.clone());
        let started = std::thread::Builder::new().name("media".into()).spawn(move || loop {
            let t = std::time::Instant::now();
            // no answer = the query failed: keep showing what we have
            if let Some(b) = jvm::ui_bytes("media_query", json!({})) {
                *slot.lock().unwrap() = Some((Library::parse(&b), t.elapsed().as_millis()));
                jvm::repaint();
            }
            let mut s = state.lock().unwrap();
            if *s != Load::Again { *s = Load::Idle; break; }
            *s = Load::Busy;
        });
        if started.is_err() { *self.state.lock().unwrap() = Load::Idle; }
    }

    /// The finished library and how long the query took (ms).
    pub fn take(&self) -> Option<(Library, u128)> { self.slot.lock().unwrap().take() }
}

// ---------------------------------------------------------------- dates

/// (year, month 1-12, day 1-31) from days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn civil(days: i32) -> (i32, u32, u32) {
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((if m <= 2 { y + 1 } else { y }) as i32, m, d)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]; // 1970-01-01 was a Thursday

/// "Today", "Yesterday", "Sat 19 Dec", "19 Dec 2025".
pub fn day_label(day: i32, today: i32) -> String {
    if day == today { return "Today".into(); }
    if day == today - 1 { return "Yesterday".into(); }
    let (y, m, d) = civil(day);
    let (ty, _, _) = civil(today);
    let wd = WEEKDAYS[day.rem_euclid(7) as usize];
    if y == ty { format!("{wd} {d} {}", MONTHS[m as usize - 1]) } else { format!("{d} {} {y}", MONTHS[m as usize - 1]) }
}

/// Today's local day for a UTC offset.
pub fn today(offset_ms: i64) -> i32 {
    ((galaxykit::widgets::now_ms() + offset_ms).div_euclid(86_400_000)) as i32
}

pub fn date_time(it: &Item) -> String {
    let t = it.taken + it.off_min as i64 * 60_000;
    let day = t.div_euclid(86_400_000) as i32;
    let ms = t.rem_euclid(86_400_000);
    let (y, m, d) = civil(day);
    format!("{} {d} {} {y} · {:02}:{:02}", WEEKDAYS[day.rem_euclid(7) as usize], MONTHS[m as usize - 1], ms / 3_600_000, ms / 60_000 % 60)
}

pub fn duration(ms: u32) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_808), (2026, 12, 21));
        assert_eq!(day_label(20_808, 20_808), "Today");
        assert_eq!(day_label(20_806, 20_808), "Sat 19 Dec");
    }

    #[test]
    fn open_album_survives_resorting() {
        // id, media type, taken, day, w, h, duration, size, path, name, mime, offset
        let row = |id: i64, path: &str| format!("{id}\t1\t0\t0\t1\t1\t0\t1\t{path}\ta.jpg\timage/jpeg\t0\n");
        let old = Library::parse((row(1, "Pictures/A/") + &row(2, "Pictures/A/") + &row(3, "Pictures/B/")).as_bytes());
        let new = Library::parse((row(4, "Pictures/B/") + &row(5, "Pictures/B/") + &row(1, "Pictures/A/") + &row(2, "Pictures/A/") + &row(3, "Pictures/B/")).as_bytes());
        let a = old.albums.iter().position(|x| x.name == "A").unwrap();
        let now = new.find_album(old.albums.get(a)).unwrap();
        assert_ne!(a, now);
        assert_eq!(new.albums[now].name, "A");
        assert_eq!(Library::default().find_album(old.albums.get(a)), None);
    }
}
