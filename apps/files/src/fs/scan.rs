//! Two looks at a folder and everything below it that take a whole pass before they can show
//! anything: files that exist more than once, and the biggest files. They run on the search's thread
//! and their results are shown like search results, in the order they come in here.
//!
//! Copies are compared byte for byte, not by name or date. Left out: empty files, files that are only
//! in OneDrive (reading would download them), links, and the folders of Windows and of installed
//! programs, where the same file belongs in several places.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{ATTR_REPARSE, Entry};
use super::search::{Batch, skip_dir};

#[path = "../../../common/copies/copies.rs"]
mod copies;

/// How many of the biggest files are shown.
pub const BIGGEST: usize = 500;

/// What a search looks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Name, Copies, Biggest }

/// The copies of one file, the one to keep first.
type Same = Vec<(PathBuf, Entry)>;

/// All files below `root`: (folder, entry).
fn files(root: &Path, kind: Kind, hidden: bool, cancel: &AtomicBool, seen: &AtomicU64) -> Vec<(PathBuf, Entry)> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    let mut last = std::time::Instant::now();
    while let Some(dir) = todo.pop() {
        if cancel.load(Ordering::Relaxed) { break; }
        // installed programs: only at the top of a drive, a folder of that name elsewhere is the user's
        let top = dir.parent().is_none();
        let _ = super::enumerate(&dir, 0, 4096, cancel, |batch| {
            for e in batch {
                if !hidden && e.is_hidden() || e.attrs & ATTR_REPARSE != 0 && !e.is_cloud() { continue; }
                if e.is_dir() {
                    let program = top && kind == Kind::Copies && matches!(&*e.key, "windows" | "program files" | "program files (x86)" | "programdata");
                    if !program && !skip_dir(&e.key) { todo.push(dir.join(&*e.name)); }
                } else if e.size > 0 && !(kind == Kind::Copies && e.is_cloud()) {
                    seen.fetch_add(1, Ordering::Relaxed);
                    out.push((dir.clone(), e));
                }
            }
            true
        });
        if last.elapsed().as_millis() > 250 { last = std::time::Instant::now(); crate::wake(); }
    }
    out
}

/// Split files of one size into groups with the same content; the others are left out.
fn compare(same_size: Vec<(PathBuf, Entry)>, cancel: &AtomicBool) -> Vec<Same> {
    let size = same_size.first().map_or(0, |x| x.1.size);
    let paths: Vec<PathBuf> = same_size.iter().map(|(dir, e)| PathBuf::from(super::long_path(&dir.join(&*e.name)).to_os_string())).collect();
    copies::same(&paths, size, cancel).into_iter().map(|g| g.into_iter().map(|i| same_size[i].clone()).collect()).collect()
}

/// The one to keep comes first: the oldest, then the shortest name ("photo.jpg" before "photo (2).jpg").
fn keep_first(g: &mut Same) {
    g.sort_by(|(d1, a), (d2, b)| (a.mtime, a.key.chars().count(), d1.as_os_str().len()).cmp(&(b.mtime, b.key.chars().count(), d2.as_os_str().len())).then_with(|| d1.cmp(d2)).then_with(|| a.key.cmp(&b.key)));
}

/// Run the scan; `send` gets the results and says whether anybody still wants them.
pub fn run(root: &Path, kind: Kind, hidden: bool, cancel: &AtomicBool, seen: &AtomicU64, mut send: impl FnMut(Batch) -> bool) {
    let mut all = files(root, kind, hidden, cancel, seen);
    let mut sender = Sender { known: HashMap::new(), next: 0 };
    if kind == Kind::Biggest {
        all.sort_by(|a, b| b.1.size.cmp(&a.1.size).then_with(|| a.1.key.cmp(&b.1.key)));
        all.truncate(BIGGEST);
        if !cancel.load(Ordering::Relaxed) { send(sender.batch(all, 0)); }
        return;
    }
    let mut by_size: HashMap<u64, Vec<(PathBuf, Entry)>> = HashMap::new();
    for f in all { by_size.entry(f.1.size).or_default().push(f); }
    let mut sizes: Vec<_> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    // what frees the most comes first
    sizes.sort_by_key(|(s, _)| Reverse(*s));
    let mut group = 0;
    for (_, v) in sizes {
        let mut same = compare(v, cancel);
        if cancel.load(Ordering::Relaxed) { return; }
        for g in &mut same { keep_first(g); }
        same.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].1.key.cmp(&b[0].1.key)));
        for g in same {
            group += 1;
            if !send(sender.batch(g, group)) { return; }
        }
    }
}

/// Numbers the folders of the results.
struct Sender { known: HashMap<PathBuf, u32>, next: u32 }

impl Sender {
    fn batch(&mut self, files: Vec<(PathBuf, Entry)>, group: u32) -> Batch {
        let mut b = Batch { dirs: Vec::new(), entries: Vec::new(), group };
        for (dir, mut e) in files {
            e.dir = *self.known.entry(dir).or_insert_with_key(|d| { b.dirs.push(d.clone()); self.next += 1; self.next - 1 });
            b.entries.push(e);
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    fn scan(root: &Path, kind: Kind) -> Vec<(u32, Vec<String>)> {
        let (mut dirs, mut out): (Vec<PathBuf>, Vec<(u32, Vec<String>)>) = (Vec::new(), Vec::new());
        run(root, kind, false, &AtomicBool::new(false), &AtomicU64::new(0), |b| {
            dirs.extend(b.dirs);
            out.push((b.group, b.entries.iter().map(|e| dirs[e.dir as usize].join(&*e.name).strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/")).collect()));
            true
        });
        out
    }

    #[test]
    fn copies_and_big_files() {
        let d = std::env::temp_dir().join(format!("galaxy-files-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        let put = |name: &str, data: &[u8], age: u64| {
            std::fs::write(d.join(name), data).unwrap();
            File::options().write(true).open(d.join(name)).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(age)).unwrap();
        };
        let mut big = vec![7u8; 700_000];
        put("a/photo.jpg", &big, 900);
        put("a/b/photo (2).jpg", &big, 900);
        put("copy.jpg", &big, 100);
        big[699_999] = 8; // same size, only the last byte differs
        put("almost.jpg", &big, 900);
        put("one.txt", b"hello", 50);
        put("a/two.txt", b"hello", 60);
        put("three.txt", b"world", 60);
        put("empty 1", b"", 0);
        put("empty 2", b"", 0);
        std::fs::hard_link(d.join("three.txt"), d.join("a/three link.txt")).ok();
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(scan(&d, Kind::Copies), [(1, names(&["a/photo.jpg", "a/b/photo (2).jpg", "copy.jpg"])), (2, names(&["a/two.txt", "one.txt"]))]);
        let top = scan(&d, Kind::Biggest);
        assert_eq!(top[0].1[..4], names(&["almost.jpg", "copy.jpg", "a/b/photo (2).jpg", "a/photo.jpg"])[..]);
        assert_eq!(top[0].1.len(), 8);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
