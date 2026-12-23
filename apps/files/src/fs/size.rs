//! How big a folder is: counted on a background thread, from the folder listings alone. No file is
//! opened, links are not followed, and OneDrive folders that are only online are not entered
//! (listing them would fetch them).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering as AO};
use std::time::{Duration, Instant};

use super::ATTR_REPARSE;

/// Not on this PC: opening (file) or listing (folder) it asks the cloud.
pub const RECALL: u32 = 0x0040_0000 | 0x0004_0000 | 0x1000;

/// Folders being listed right now, and file operations that need them free.
static LISTING: AtomicUsize = AtomicUsize::new(0);
static BLOCKED: AtomicUsize = AtomicUsize::new(0);

/// Windows can't rename, move or delete a folder while something inside it is being listed. As long
/// as this lives, nothing is counted.
pub struct Pause;

impl Pause {
    pub fn new() -> Pause {
        BLOCKED.fetch_add(1, AO::SeqCst);
        let t = Instant::now();
        while LISTING.load(AO::SeqCst) > 0 && t.elapsed() < Duration::from_millis(500) { std::thread::sleep(Duration::from_millis(1)); }
        Pause
    }
}

impl Drop for Pause { fn drop(&mut self) { BLOCKED.fetch_sub(1, AO::SeqCst); } }

#[derive(Default)]
struct Count { bytes: AtomicU64, online: AtomicU64, files: AtomicU64, folders: AtomicU64, unread: AtomicU64, state: AtomicU8, cancel: AtomicBool }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State { Counting, Stopped, Done }

#[derive(Clone, Copy, Debug)]
pub struct Totals {
    pub bytes: u64,
    /// The part of it that is only online.
    pub online: u64,
    pub files: u64,
    pub folders: u64,
    /// Folders that couldn't be looked into.
    pub unread: u64,
    pub state: State,
}

/// Stops when it is dropped.
pub struct Sizer { pub path: PathBuf, c: Arc<Count> }

impl Sizer {
    /// `wait`: only starts after this long, so that going through a list doesn't start one count after another.
    pub fn start(path: PathBuf, wait: Duration) -> Sizer {
        let c = Arc::new(Count::default());
        let (c2, top) = (c.clone(), path.clone());
        let t = std::thread::Builder::new().name("size".into()).stack_size(512 * 1024).spawn(move || {
            crate::power::background_thread();
            std::thread::sleep(wait);
            count(top, &c2);
            if BLOCKED.load(AO::SeqCst) > 0 { c2.cancel.store(true, AO::Relaxed); }
            c2.state.store(if c2.cancel.load(AO::Relaxed) { 1 } else { 2 }, AO::Release);
            crate::wake();
        });
        if t.is_err() { c.state.store(1, AO::Release); }
        Sizer { path, c }
    }

    pub fn stop(&self) { self.c.cancel.store(true, AO::Relaxed); }

    pub fn totals(&self) -> Totals {
        let c = &self.c;
        let state = match c.state.load(AO::Acquire) { 0 => State::Counting, 1 => State::Stopped, _ => State::Done };
        let n = |a: &AtomicU64| a.load(AO::Relaxed);
        Totals { bytes: n(&c.bytes), online: n(&c.online), files: n(&c.files), folders: n(&c.folders), unread: n(&c.unread), state }
    }
}

impl Drop for Sizer { fn drop(&mut self) { self.stop(); } }

fn count(top: PathBuf, c: &Count) {
    let mut todo = vec![top];
    let mut last = Instant::now();
    while let Some(dir) = todo.pop() {
        LISTING.fetch_add(1, AO::SeqCst);
        if c.cancel.load(AO::Relaxed) || BLOCKED.load(AO::SeqCst) > 0 { LISTING.fetch_sub(1, AO::SeqCst); c.cancel.store(true, AO::Relaxed); return; }
        let (mut bytes, mut online, mut files, mut folders) = (0u64, 0u64, 0u64, 0u64);
        let r = super::enumerate(&dir, 0, 1024, &c.cancel, |batch| {
            for e in batch {
                if !e.is_dir() {
                    files += 1;
                    bytes = bytes.saturating_add(e.size);
                    if e.attrs & RECALL != 0 { online = online.saturating_add(e.size); }
                    continue;
                }
                folders += 1;
                // junctions and links lead elsewhere. OneDrive's own folders are reparse points as
                // well, but Windows hides that from ordinary programs
                if e.attrs & ATTR_REPARSE != 0 { continue; }
                if e.attrs & RECALL != 0 { c.unread.fetch_add(1, AO::Relaxed); continue; }
                todo.push(dir.join(&*e.name));
            }
            BLOCKED.load(AO::SeqCst) == 0
        });
        LISTING.fetch_sub(1, AO::SeqCst);
        c.bytes.fetch_add(bytes, AO::Relaxed);
        c.online.fetch_add(online, AO::Relaxed);
        c.files.fetch_add(files, AO::Relaxed);
        c.folders.fetch_add(folders, AO::Relaxed);
        if r.is_err() { c.unread.fetch_add(1, AO::Relaxed); }
        if last.elapsed() > Duration::from_millis(250) { last = Instant::now(); crate::wake(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_a_folder() {
        let d = std::env::temp_dir().join(format!("galaxy-files-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        for (f, n) in [("1", 10), ("a/2", 200), ("a/b/3", 3000)] { std::fs::write(d.join(f), vec![0; n]).unwrap(); }
        let linked = std::os::windows::fs::symlink_dir(&d, d.join("a/loop")).is_ok();

        let wait = |s: &Sizer| { let t = Instant::now(); while s.totals().state == State::Counting && t.elapsed().as_secs() < 20 { std::thread::sleep(Duration::from_millis(5)); } s.totals() };
        let t = wait(&Sizer::start(d.clone(), Duration::ZERO));
        assert_eq!((t.bytes, t.files, t.unread, t.state), (3210, 3, 0, State::Done));
        // the link is a folder too, but isn't entered (Wine doesn't list it at all)
        println!("link created: {linked}, folders: {}", t.folders);
        assert!((2..=3).contains(&t.folders));
        let t = wait(&Sizer::start(d.join("missing"), Duration::ZERO));
        assert_eq!((t.bytes, t.unread), (0, 1));
        let s = Sizer::start(d.clone(), Duration::from_millis(100));
        s.stop();
        assert_eq!((wait(&s).state, s.totals().files), (State::Stopped, 0));
        // a file operation comes first
        let p = Pause::new();
        let t = wait(&Sizer::start(d.clone(), Duration::ZERO));
        assert_eq!((t.state, t.files), (State::Stopped, 0));
        drop(p);
        assert_eq!(wait(&Sizer::start(d.clone(), Duration::ZERO)).files, 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
