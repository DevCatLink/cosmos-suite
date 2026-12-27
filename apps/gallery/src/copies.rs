//! "Copies" in the sidebar: photos and videos that are on this PC more than once, compared byte for byte.
//!
//! Memory cards and USB sticks are left out: the photo on the card is not a copy somebody wants to tidy
//! away, and the one on the PC must never be offered for deletion because the card has it too. Files
//! that are only in OneDrive are left out as well (reading would download them).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::app::{App, Source, under_lower};

#[path = "../../common/copies/copies.rs"]
mod compare;

/// A file as it was when it was compared.
#[derive(Clone, PartialEq, Debug)]
pub struct Seen { pub path: PathBuf, pub size: u64, pub mtime: i64 }

/// One photo with all its copies, the one to keep first.
type Same = Vec<Seen>;

#[derive(Default)]
pub struct Copies {
    pub busy: bool,
    /// Files with the size of another one: how many are done, how many there are.
    pub done: Arc<AtomicUsize>,
    pub total: usize,
    pub groups: Vec<Same>,
    cancel: Arc<AtomicBool>,
    slot: Arc<Mutex<Option<Vec<Same>>>>,
}

/// The one to keep first: `loved` (a favourite or in an album), then the oldest file, then the shortest
/// name ("photo.jpg" before "photo (2).jpg").
fn keep_first(g: &mut Same, loved: &HashSet<PathBuf>) {
    g.sort_by_cached_key(|s| (!loved.contains(&s.path), s.mtime, s.path.file_name().map_or(0, |n| n.len()), s.path.as_os_str().len(), s.path.clone()));
}

fn find(files: Vec<Seen>, loved: &HashSet<PathBuf>, cancel: &AtomicBool, step: impl Fn(usize)) -> Vec<Same> {
    let mut by_size: HashMap<u64, Vec<Seen>> = HashMap::new();
    for f in files { by_size.entry(f.size).or_default().push(f); }
    let mut out: Vec<Same> = Vec::new();
    for (size, v) in by_size.into_iter().filter(|(_, v)| v.len() > 1) {
        let paths: Vec<PathBuf> = v.iter().map(|s| s.path.clone()).collect();
        out.extend(compare::same(&paths, size, cancel).into_iter().map(|g| g.into_iter().map(|i| v[i].clone()).collect()));
        if cancel.load(Ordering::Relaxed) { return Vec::new(); }
        step(v.len());
    }
    for g in &mut out { keep_first(g, loved); }
    // what frees the most comes first
    out.sort_by(|a, b| (b[0].size * (b.len() as u64 - 1)).cmp(&(a[0].size * (a.len() as u64 - 1))).then_with(|| a[0].path.cmp(&b[0].path)));
    out
}

impl App {
    /// Show the copies and look for them (again).
    pub fn find_copies(&mut self) {
        self.set_source(Source::Copies);
        self.copies.cancel.store(true, Ordering::Relaxed);
        let cards: Vec<String> = crate::scan::drives().into_iter().filter(|d| d.1).map(|d| d.0.to_string_lossy().to_lowercase().trim_end_matches('\\').to_string()).collect();
        let files: Vec<Seen> = self.items.iter().filter(|i| !i.gone && i.e.junk.is_none() && !i.e.cloud && i.e.size > 0 && !cards.iter().any(|c| under_lower(&i.lower, c)))
            .map(|i| Seen { path: i.e.path.clone(), size: i.e.size, mtime: i.e.mtime }).collect();
        let mut sizes: HashMap<u64, usize> = HashMap::new();
        for f in &files { *sizes.entry(f.size).or_default() += 1; }
        let loved: HashSet<PathBuf> = self.marks.favourites().iter().chain(self.marks.albums().iter().flat_map(|a| &a.items)).map(|m| m.path.clone()).collect();
        self.copies = Copies { busy: true, total: sizes.values().filter(|n| **n > 1).sum(), ..Default::default() };
        let (cancel, slot, done, wake) = (self.copies.cancel.clone(), self.copies.slot.clone(), self.copies.done.clone(), self.wake.clone());
        let r = std::thread::Builder::new().name("copies".into()).spawn(move || {
            crate::power::background_thread();
            let last = Mutex::new(std::time::Instant::now());
            let groups = find(files, &loved, &cancel, |n| {
                done.fetch_add(n, Ordering::Relaxed);
                let mut l = last.lock().unwrap();
                if l.elapsed().as_millis() > 250 { *l = std::time::Instant::now(); wake(); }
            });
            if cancel.load(Ordering::Relaxed) { return; }
            *slot.lock().unwrap() = Some(groups);
            wake();
        });
        if r.is_err() { self.copies.busy = false; }
        self.view_dirty = true;
    }

    pub fn poll_copies(&mut self) {
        if !self.copies.busy { return; }
        if self.source != Source::Copies { self.copies.cancel.store(true, Ordering::Relaxed); self.copies.busy = false; return; }
        let got = self.copies.slot.lock().unwrap().take();
        if let Some(g) = got { self.copies.groups = g; self.copies.busy = false; self.view_dirty = true; }
    }

    /// Item ids of the groups as they are now: files that were deleted or changed since are left out.
    pub fn copy_groups(&self) -> Vec<Vec<u32>> {
        self.copies.groups.iter().map(|g| g.iter().filter_map(|s| {
            let i = *self.by_path.get(&s.path)?;
            let it = &self.items[i as usize];
            (!it.gone && (it.e.size, it.e.mtime) == (s.size, s.mtime)).then_some(i)
        }).collect::<Vec<u32>>()).filter(|g| g.len() > 1).collect()
    }

    /// Every copy on screen but the first of its group.
    pub fn extra_copies(&self) -> Vec<u32> {
        let v = &self.view;
        v.groups.iter().enumerate().flat_map(|(n, g)| {
            let end = v.groups.get(n + 1).map_or(v.ids.len(), |x| x.0);
            v.ids[(g.0 + 1).min(end)..end].iter().copied()
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_with_the_one_to_keep_first() {
        let d = std::env::temp_dir().join(format!("gallery-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut big = vec![7u8; 600_000];
        let put = |name: &str, data: &[u8], mtime: i64| { std::fs::write(d.join(name), data).unwrap(); Seen { path: d.join(name), size: data.len() as u64, mtime } };
        let mut files = vec![put("photo (2).jpg", &big, 5), put("photo.jpg", &big, 5), put("later.jpg", &big, 9), put("s1.jpg", b"small", 1), put("s2.jpg", b"small", 2), put("other.jpg", b"SMALL", 1)];
        big[599_999] = 8; // same size, only the last byte differs
        files.push(put("almost.jpg", &big, 1));
        files.push(Seen { path: d.join("gone.jpg"), size: 5, mtime: 0 });
        let names = |g: &Vec<Same>| g.iter().map(|g| g.iter().map(|s| s.path.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let go = |loved: &[&str]| names(&find(files.clone(), &loved.iter().map(|n| d.join(n)).collect(), &AtomicBool::new(false), |_| {}));
        assert_eq!(go(&[]), [vec!["photo.jpg", "photo (2).jpg", "later.jpg"], vec!["s1.jpg", "s2.jpg"]]);
        assert_eq!(go(&["later.jpg", "s2.jpg"]), [vec!["later.jpg", "photo.jpg", "photo (2).jpg"], vec!["s2.jpg", "s1.jpg"]]);
        assert!(find(files, &HashSet::new(), &AtomicBool::new(true), |_| {}).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
