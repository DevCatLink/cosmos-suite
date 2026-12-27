//! Search in a folder and everything below it, on a background thread with live results.
//! Cosmos Find answers at once if it is on and knows the drive. Otherwise, folder by folder:
//! Breadth-first (results near the start folder come first), pruned: no reparse points (junction
//! loops), no system folders that are huge and useless to search ($Recycle.Bin, WinSxS, …), hidden
//! folders only when hidden files are shown. A query with * or ? is a wildcard pattern, otherwise a
//! case-insensitive "contains"; several words must all match.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};

use super::Entry;
use super::scan::Kind;

pub const MAX_RESULTS: usize = 20_000;

/// `group`: which copies belong together (scan.rs), else 0.
#[derive(Default)]
pub struct Batch { pub dirs: Vec<PathBuf>, pub entries: Vec<Entry>, pub group: u32 }

pub struct Search {
    pub query: String,
    pub kind: Kind,
    /// Files looked at so far (only the scans count).
    pub seen: Arc<AtomicU64>,
    rx: Receiver<Batch>,
    cancel: Arc<AtomicBool>,
    pub done: Arc<AtomicBool>,
}

impl Search {
    pub fn start(root: PathBuf, query: &str, hidden: bool) -> Search {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let (c, d, r, q, text) = (cancel.clone(), done.clone(), root, Matcher::new(query), query.to_string());
        let _ = std::thread::Builder::new().name("search".into()).stack_size(8 << 20).spawn(move || {
            // inside a .zip or .rar the folders come from its table of contents
            let inside = super::archive::guess(&r).and_then(|_| super::archive::split(&r)).map(|x| x.0);
            if inside.is_none() && let Ok(a) = galaxy_find_client::search(&galaxy_find_client::Query { text: &text, root: Some(&r), hidden, limit: MAX_RESULTS }) {
                let _ = from_index(a.hits.into_iter().map(|h| h.path), hidden, &c, |b| tx.send(b).map(|_| crate::wake()).is_ok());
                d.store(true, Ordering::Relaxed);
                crate::wake();
                return;
            }
            let mut queue: VecDeque<PathBuf> = VecDeque::from([r]);
            let mut found = 0usize;
            let mut dir_base = 0u32;
            let mut pending = Batch::default();
            let mut last = std::time::Instant::now();
            while let Some(dir) = queue.pop_front() {
                if c.load(Ordering::Relaxed) || found >= MAX_RESULTS { break; }
                let idx = dir_base + pending.dirs.len() as u32;
                let mut used = false;
                let mut subdirs = Vec::new();
                let mut each = |b: Vec<Entry>| {
                    for e in b {
                        if e.is_dir() && e.attrs & super::ATTR_REPARSE == 0 && (hidden || !e.is_hidden()) && !skip_dir(&e.key) {
                            subdirs.push(dir.join(&*e.name));
                        }
                        if !hidden && e.is_hidden() { continue; }
                        if q.matches(&e.key) && found < MAX_RESULTS {
                            found += 1;
                            used = true;
                            pending.entries.push(e);
                        }
                    }
                    true
                };
                match &inside {
                    Some(a) => if let Ok(b) = super::archive::read_dir(a, dir.strip_prefix(a).unwrap_or(&dir), idx, &c) { each(b); },
                    None => { let _ = super::enumerate(&dir, idx, 4096, &c, each); }
                }
                if used { pending.dirs.push(dir); }
                queue.extend(subdirs);
                if last.elapsed().as_millis() > 120 && !pending.entries.is_empty() {
                    dir_base += pending.dirs.len() as u32;
                    if tx.send(std::mem::replace(&mut pending, Batch::default())).is_err() { return; }
                    crate::wake();
                    last = std::time::Instant::now();
                }
            }
            let _ = tx.send(pending);
            d.store(true, Ordering::Relaxed);
            crate::wake();
        });
        Search { query: query.to_string(), kind: Kind::Name, seen: Default::default(), rx, cancel, done }
    }

    /// Copies or the biggest files instead of names.
    pub fn scan(root: PathBuf, kind: Kind, hidden: bool) -> Search {
        let (tx, rx) = channel();
        let (cancel, done, seen) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let (c, d, n) = (cancel.clone(), done.clone(), seen.clone());
        let _ = std::thread::Builder::new().name("scan".into()).stack_size(8 << 20).spawn(move || {
            super::scan::run(&root, kind, hidden, &c, &n, |b| { let ok = tx.send(b).is_ok(); crate::wake(); ok });
            d.store(true, Ordering::Relaxed);
            crate::wake();
        });
        Search { query: String::new(), kind, seen, rx, cancel, done }
    }

    pub fn poll(&self) -> Vec<Batch> { self.rx.try_iter().collect() }
    pub fn finished(&self) -> bool { self.done.load(Ordering::Relaxed) }
}

impl Drop for Search {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); }
}

/// Cosmos Find knows names only: size and date come from the disk, and what is gone by now is left
/// out. In batches, so that the first files are on screen while the rest is still being read.
/// `None`: nobody wants the results any more.
fn from_index(paths: impl Iterator<Item = PathBuf>, hidden: bool, cancel: &AtomicBool, mut send: impl FnMut(Batch) -> bool) -> Option<()> {
    use std::os::windows::fs::MetadataExt;
    let mut known: HashMap<PathBuf, u32> = HashMap::new();
    let mut batch = Batch::default();
    let mut last = std::time::Instant::now();
    for p in paths {
        if cancel.load(Ordering::Relaxed) { return None; }
        let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { continue };
        let Ok(m) = std::fs::symlink_metadata(PathBuf::from(super::long_path(&p).to_os_string())) else { continue };
        let at = match known.get(dir) {
            Some(&i) => i,
            None => { let i = known.len() as u32; known.insert(dir.to_path_buf(), i); batch.dirs.push(dir.to_path_buf()); i }
        };
        let e = Entry::new(name.to_string_lossy().into_owned(), m.file_attributes(), if m.is_dir() { 0 } else { m.file_size() }, m.last_write_time(), at);
        if hidden || !e.is_hidden() { batch.entries.push(e); }
        if last.elapsed().as_millis() > 120 {
            if !send(std::mem::replace(&mut batch, Batch::default())) { return None; }
            last = std::time::Instant::now();
        }
    }
    send(batch).then_some(())
}

pub(super) fn skip_dir(key: &str) -> bool {
    matches!(key, "$recycle.bin" | "system volume information" | "winsxs" | "$windows.~bt" | "$windows.~ws" | "$sysreset" | "config.msi" | "node_modules" | ".git" | "__pycache__")
}

/// Query matcher shared by the as-you-type filter and the recursive search.
#[derive(Clone)]
pub struct Matcher { words: Vec<String>, wild: bool }

impl Matcher {
    pub fn new(q: &str) -> Matcher {
        let q = q.trim().to_lowercase();
        let wild = q.contains('*') || q.contains('?');
        let words = if wild { vec![q] } else { q.split_whitespace().map(str::to_string).collect() };
        Matcher { words, wild }
    }
    pub fn is_empty(&self) -> bool { self.words.is_empty() }
    pub fn matches(&self, key: &str) -> bool {
        if self.wild { return wildcard(self.words[0].as_bytes(), key.as_bytes()); }
        self.words.iter().all(|w| key.contains(w.as_str()))
    }
}

/// Length of the UTF-8 character that starts with this byte.
fn char_len(b: u8) -> usize { match b { 0xF0.. => 4, 0xE0.. => 3, 0xC0.. => 2, _ => 1 } }

/// `*` = any run, `?` = any one character (names are lower-case UTF-8).
fn wildcard(p: &[u8], s: &[u8]) -> bool {
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && p[pi] == b'?' { pi += 1; si += char_len(s[si]); }
        else if pi < p.len() && p[pi] != b'*' && p[pi] == s[si] { pi += 1; si += 1; }
        else if pi < p.len() && p[pi] == b'*' { star = Some(pi); mark = si; pi += 1; }
        else if let Some(st) = star { pi = st + 1; mark += char_len(s[mark]); si = mark; }
        else { return false; }
    }
    while pi < p.len() && p[pi] == b'*' { pi += 1; }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hits_of_the_index_become_rows() {
        let top = std::env::temp_dir().join(format!("galaxy-files-find-{}", std::process::id()));
        std::fs::create_dir_all(top.join("a")).unwrap();
        for f in ["a/1.txt", "a/2.txt", "3.txt"] { std::fs::write(top.join(f), f).unwrap(); }
        let (mut dirs, mut rows) = (Vec::new(), Vec::new());
        let hits = ["a/1.txt", "3.txt", "gone.txt", "a/2.txt", "a"].map(|f| top.join(f.replace('/', "\\")));
        from_index(hits.into_iter(), false, &AtomicBool::new(false), |b| { dirs.extend(b.dirs); rows.extend(b.entries); true }).unwrap();
        let got: Vec<(PathBuf, u64, bool)> = rows.iter().map(|e| (dirs[e.dir as usize].join(&*e.name), e.size, e.is_dir())).collect();
        assert_eq!(got, [(top.join("a").join("1.txt"), 7, false), (top.join("3.txt"), 5, false), (top.join("a").join("2.txt"), 7, false), (top.join("a"), 0, true)]);
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// Cosmos Find must be on (or serving the folder for a test): both ways have to find the same.
    #[test]
    #[ignore]
    fn real_find_and_walk_agree() {
        let root = PathBuf::from(std::env::var("GALAXY_FIND_FOLDER").expect("GALAXY_FIND_FOLDER"));
        for text in ["txt", "a e", "*.zip", "f1?.txt", "ü"] {
            let t = std::time::Instant::now();
            let hits = galaxy_find_client::search(&galaxy_find_client::Query { text, root: Some(&root), hidden: false, limit: MAX_RESULTS }).unwrap().hits;
            let asked = t.elapsed();
            let s = Search::start(root.clone(), text, false);
            while !s.finished() { std::thread::sleep(std::time::Duration::from_millis(5)); }
            let mut rows = Vec::new();
            let mut dirs = Vec::new();
            for b in s.poll() { dirs.extend(b.dirs); rows.extend(b.entries); }
            let mut a: Vec<String> = rows.iter().map(|e| dirs[e.dir as usize].join(&*e.name).to_string_lossy().to_lowercase()).collect();
            let mut b: Vec<String> = hits.iter().map(|h| h.path.to_string_lossy().to_lowercase()).collect();
            let mut walked = Vec::new();
            let mut todo = vec![root.clone()];
            while let Some(d) = todo.pop() {
                for e in std::fs::read_dir(d).unwrap().flatten() {
                    if e.path().is_dir() { todo.push(e.path()); }
                    if Matcher::new(text).matches(&e.file_name().to_string_lossy().to_lowercase()) { walked.push(e.path().to_string_lossy().to_lowercase()); }
                }
            }
            a.sort(); b.sort(); walked.sort();
            println!("{text}: {} in {asked:?}", a.len());
            assert_eq!(a, b);
            assert_eq!(a, walked);
        }
    }

    #[test]
    fn matcher() {
        assert!(Matcher::new("*.jpg").matches("holiday.jpg"));
        assert!(!Matcher::new("*.jpg").matches("holiday.jpeg"));
        assert!(Matcher::new("hol day").matches("holiday 2024.png"));
        assert!(Matcher::new("img_?1").matches("img_01"));
        assert!(Matcher::new("m?nchen*").matches("münchen 2024.jpg"));
        assert!(Matcher::new("*?n.jpg").matches("schön.jpg") && !Matcher::new("sch??n.jpg").matches("schön.jpg"));
        assert!(Matcher::new("*.jpg*").matches("a.jpg.jpg") && !Matcher::new("?").matches(""));
    }
}
