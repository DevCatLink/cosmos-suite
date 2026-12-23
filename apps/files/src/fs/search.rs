//! Recursive search on a background thread with live results.
//! Breadth-first (results near the start folder come first), pruned: no reparse points (junction
//! loops), no system folders that are huge and useless to search ($Recycle.Bin, WinSxS, …), hidden
//! folders only when hidden files are shown. A query with * or ? is a wildcard pattern, otherwise a
//! case-insensitive "contains"; several words must all match.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

use super::Entry;

pub const MAX_RESULTS: usize = 20_000;

pub struct Batch { pub dirs: Vec<PathBuf>, pub entries: Vec<Entry> }

pub struct Search {
    pub query: String,
    rx: Receiver<Batch>,
    cancel: Arc<AtomicBool>,
    pub done: Arc<AtomicBool>,
}

impl Search {
    pub fn start(root: PathBuf, query: &str, hidden: bool) -> Search {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let (c, d, r, q) = (cancel.clone(), done.clone(), root, Matcher::new(query));
        let _ = std::thread::Builder::new().name("search".into()).stack_size(8 << 20).spawn(move || {
            // inside a .zip or .rar the folders come from its table of contents
            let inside = super::archive::guess(&r).and_then(|_| super::archive::split(&r)).map(|x| x.0);
            let mut queue: VecDeque<PathBuf> = VecDeque::from([r]);
            let mut found = 0usize;
            let mut dir_base = 0u32;
            let mut pending = Batch { dirs: Vec::new(), entries: Vec::new() };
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
                    if tx.send(std::mem::replace(&mut pending, Batch { dirs: Vec::new(), entries: Vec::new() })).is_err() { return; }
                    crate::wake();
                    last = std::time::Instant::now();
                }
            }
            let _ = tx.send(pending);
            d.store(true, Ordering::Relaxed);
            crate::wake();
        });
        Search { query: query.to_string(), rx, cancel, done }
    }

    pub fn poll(&self) -> Vec<Batch> { self.rx.try_iter().collect() }
    pub fn finished(&self) -> bool { self.done.load(Ordering::Relaxed) }
}

impl Drop for Search {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); }
}

fn skip_dir(key: &str) -> bool {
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
