//! Picture files and folders of pictures, read on a thread of their own: a big photo or a slow disk
//! never holds up a recording. Looks once a second whether a file was changed, removed or came back.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::SetEvent;

use crate::imaging::Bgra;

/// A file and the longest side it is loaded with.
pub type Pic = (PathBuf, u32);
/// Tells whether a file is still the same. None: not there.
type Stamp = Option<(Option<SystemTime>, u64)>;

pub enum Done { Picture(Pic, Result<Bgra, String>), Folder(PathBuf, Vec<PathBuf>) }

#[derive(Default)]
struct State { pics: Vec<Pic>, folders: Vec<PathBuf>, known: HashMap<Pic, Stamp>, listed: HashMap<PathBuf, Stamp>, done: Vec<Done>, stop: bool }

pub struct Loader { shared: Arc<(Mutex<State>, Condvar)> }

fn stamp(p: &Path) -> Stamp { std::fs::metadata(p).ok().map(|m| (m.modified().ok(), if m.is_dir() { 0 } else { m.len() })) }

const TYPES: [&str; 10] = ["jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff", "heic", "heif"];
pub fn is_picture(p: &Path) -> bool { p.extension().is_some_and(|e| TYPES.iter().any(|t| e.eq_ignore_ascii_case(t))) }
pub fn is_video(p: &Path) -> bool { p.extension().is_some_and(|e| ["mp4", "mov", "m4v", "mkv", "webm", "avi", "wmv", "ts", "3gp"].iter().any(|t| e.eq_ignore_ascii_case(t))) }

/// The pictures of a folder in the order of their names, "2" before "10".
fn list(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_picture(p))
        .map(|p| (sort_key(&p.file_name().unwrap_or_default().to_string_lossy()), p)).collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

fn sort_key(name: &str) -> String {
    let (mut out, mut digits) = (String::new(), String::new());
    for c in name.to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() { digits.push(c); continue; }
        if !digits.is_empty() { out += &format!("{:0>20}", digits.trim_start_matches('0')); digits.clear(); }
        out.push(c);
    }
    out
}

impl Loader {
    pub fn new(wake: HANDLE) -> Loader {
        let shared: Arc<(Mutex<State>, Condvar)> = Arc::default();
        let (s2, wake) = (shared.clone(), wake.0 as isize);
        let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || {
            unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
            work(&s2.0, &s2.1, wake);
        });
        Loader { shared }
    }
    /// What is needed now. Files that are new here come through `take`, later again when they change.
    pub fn ask(&self, pics: Vec<Pic>, folders: Vec<PathBuf>) {
        let mut s = self.shared.0.lock().unwrap();
        if s.pics == pics && s.folders == folders { return; }
        s.known.retain(|k, _| pics.contains(k));
        s.listed.retain(|k, _| folders.contains(k));
        (s.pics, s.folders) = (pics, folders);
        drop(s);
        self.shared.1.notify_all();
    }
    /// Nothing more, not even a wake.
    pub fn end(&self) { self.shared.0.lock().unwrap().stop = true; self.shared.1.notify_all(); }
    pub fn take(&self) -> Vec<Done> { std::mem::take(&mut self.shared.0.lock().unwrap().done) }
}

// not waited for: it may be in the middle of a file on a network drive
impl Drop for Loader { fn drop(&mut self) { self.end(); } }

fn work(state: &Mutex<State>, news: &Condvar, wake: isize) {
    loop {
        let mut s = state.lock().unwrap();
        if s.stop { return; }
        let (pics, folders) = (s.pics.clone(), s.folders.clone());
        s = if pics.is_empty() && folders.is_empty() { news.wait(s).unwrap() } else { news.wait_timeout_while(s, Duration::from_secs(1), |s| !s.stop && s.pics == pics && s.folders == folders && s.pics.iter().all(|p| s.known.contains_key(p)) && s.folders.iter().all(|f| s.listed.contains_key(f))).unwrap().0 };
        if s.stop { return; }
        let (pics, folders) = (s.pics.clone(), s.folders.clone());
        drop(s);
        for f in folders {
            let now = stamp(&f);
            { let mut s = state.lock().unwrap(); if s.stop { return; }
                if !s.folders.contains(&f) || s.listed.insert(f.clone(), now) == Some(now) { continue; } }
            give(state, wake, Done::Folder(f.clone(), list(&f)));
        }
        for p in pics {
            let now = stamp(&p.0);
            { let mut s = state.lock().unwrap(); if s.stop { return; }
                if !s.pics.contains(&p) || s.known.insert(p.clone(), now) == Some(now) { continue; } }
            give(state, wake, Done::Picture(p.clone(), super::still::picture(&p.0, p.1)));
        }
    }
}

fn give(state: &Mutex<State>, wake: isize, d: Done) {
    let mut s = state.lock().unwrap();
    // the engine and its event may be gone
    if s.stop { return; }
    s.done.push(d);
    unsafe { let _ = SetEvent(HANDLE(wake as _)); }
}

// ---------- slideshow ----------

/// How long one picture fades into the next (100 ns).
pub const FADE: i64 = 5_000_000;

/// Which picture of a folder is shown.
#[derive(Default)]
pub struct Show {
    order: Vec<PathBuf>,
    shuffle: bool,
    round: u64,
    pub now: Option<PathBuf>,
    /// The one before, while it fades out.
    pub old: Option<PathBuf>,
    /// When `now` came.
    since: i64,
    seen: i64,
}

impl Show {
    /// The pictures that can be shown. The one on screen stays if it is still there.
    pub fn files(&mut self, files: Vec<PathBuf>, shuffle: bool) {
        self.shuffle = shuffle;
        self.order = files;
        if shuffle { self.mix(); }
    }

    fn at(&self) -> Option<usize> { self.now.as_ref().and_then(|n| self.order.iter().position(|p| p == n)) }

    /// The one after `now`.
    pub fn next(&self) -> Option<&PathBuf> { self.order.get(self.at().map_or(0, |i| i + 1)).or(self.order.first()) }

    /// Time goes on. `there`: is this picture loaded? True when another one is shown.
    pub fn step(&mut self, t: i64, secs: u32, there: impl Fn(&Path) -> bool) -> bool {
        // back after a while on another scene: this picture gets its full time again
        if t - self.seen > 3 * 10_000_000 { self.since = t; self.old = None; }
        self.seen = t;
        if self.old.is_some() && t - self.since >= FADE { self.old = None; }
        let gone = self.now.is_some() && self.at().is_none();
        if self.now.is_some() && !gone && t - self.since < secs.max(1) as i64 * 10_000_000 { return false; }
        let Some(n) = self.next().cloned() else { self.old = None; return self.now.take().is_some() };
        if self.now.as_ref() == Some(&n) { self.since = t; return false; }
        // the picture before stays until the next one is ready
        if !there(&n) { return false; }
        self.old = self.now.replace(n).filter(|_| !gone);
        self.since = t;
        if self.shuffle && self.now.as_ref() == self.order.last() { self.mix(); }
        true
    }

    /// How far the change to `now` is, 0..1.
    pub fn fade(&self, t: i64) -> f32 { if self.old.is_some() { ((t - self.since) as f32 / FADE as f32).clamp(0.0, 1.0) } else { 1.0 } }

    fn mix(&mut self) {
        self.round += 1;
        let mut r = (self.round.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ crate::sys::qpc_100ns() as u64).max(1);
        for i in (1..self.order.len()).rev() {
            r ^= r << 13; r ^= r >> 7; r ^= r << 17;
            self.order.swap(i, (r % (i as u64 + 1)) as usize);
        }
        // the one on screen comes first in the new round, so the next is another
        if let Some(i) = self.at() { self.order.swap(0, i); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: i64 = 10_000_000;

    #[test]
    fn slides_go_round() {
        let f = |n: &[&str]| n.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut s = Show::default();
        s.files(f(&["a", "b", "c"]), false);
        assert!(!s.step(100 * S, 5, |_| false) && s.now.is_none());
        assert!(s.step(100 * S, 5, |_| true));
        assert_eq!((s.now.as_deref(), s.fade(100 * S)), (Some(Path::new("a")), 1.0));
        assert!(!s.step(103 * S, 5, |_| true));
        // the next one isn't loaded yet
        assert!(!s.step(105 * S, 5, |_| false) && s.now == Some("a".into()));
        assert!(s.step(106 * S, 5, |_| true));
        assert_eq!((s.now.clone(), s.old.clone(), s.fade(106 * S + FADE / 2)), (Some("b".into()), Some("a".into()), 0.5));
        // b was deleted
        s.files(f(&["a", "c"]), false);
        assert!(s.step(107 * S, 5, |_| true) && s.now == Some("a".into()) && s.old.is_none());
        // away on another scene for a minute
        assert!(!s.step(167 * S, 5, |_| true));
        assert!(!s.step(170 * S, 5, |_| true) && s.step(172 * S, 5, |_| true));
        s.files(Vec::new(), false);
        assert!(s.step(173 * S, 5, |_| true) && s.now.is_none() && !s.step(174 * S, 5, |_| true));
    }

    #[test]
    fn shuffled_slides_never_repeat() {
        let files: Vec<PathBuf> = (0..5).map(|i| i.to_string().into()).collect();
        let mut s = Show::default();
        s.files(files.clone(), true);
        let mut count = HashMap::new();
        let mut before = None;
        for i in 0..400 {
            s.step(i * S, 1, |_| true);
            assert_ne!(s.now, before);
            before = s.now.clone();
            *count.entry(before.clone()).or_insert(0) += 1;
        }
        assert!(count.len() == 5 && count.values().all(|n| *n >= 60), "{count:?}");
    }

    #[test]
    fn names_in_order() {
        let mut v = ["IMG_10.jpg", "IMG_2.jpg", "b.png", "img_002b.jpg"].map(sort_key);
        v.sort();
        assert_eq!(v, ["b.png", "IMG_2.jpg", "img_002b.jpg", "IMG_10.jpg"].map(sort_key));
        assert!(is_picture(Path::new("a.JPG")) && !is_picture(Path::new("a.mp4")) && is_video(Path::new("x/a.MKV")));
    }

    /// Files are loaded once, again when they change, and a broken one says so.
    #[test]
    fn loader_notices_changes() {
        let dir = std::env::temp_dir().join("record-pictures-test");
        let _ = std::fs::create_dir_all(&dir);
        let (a, b) = (dir.join("a.png"), dir.join("b.png"));
        let _ = std::fs::remove_file(&b);
        let img = |w| Bgra { w, h: 2, px: vec![255; w as usize * 8] };
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        crate::imaging::save_png(&img(3), &a).unwrap();
        let l = Loader::new(HANDLE::default());
        l.ask(vec![(a.clone(), 100), (b.clone(), 100)], vec![dir.clone()]);
        let wait = |n: usize| { let mut v = Vec::new(); for _ in 0..60 { v.append(&mut l.take()); if v.len() >= n { break; } std::thread::sleep(Duration::from_millis(50)); } v };
        let first = wait(3);
        assert!(matches!(&first[0], Done::Folder(_, f) if *f == [a.clone()]));
        assert!(matches!(&first[1], Done::Picture(_, Ok(i)) if i.w == 3) && matches!(&first[2], Done::Picture(p, Err(_)) if p.0 == b));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(l.take().is_empty());
        crate::imaging::save_png(&img(4), &b).unwrap();
        let more = wait(2);
        assert!(more.iter().any(|d| matches!(d, Done::Folder(_, f) if f.len() == 2)) && more.iter().any(|d| matches!(d, Done::Picture(p, Ok(i)) if p.0 == b && i.w == 4)), "{}", more.len());
    }
}
