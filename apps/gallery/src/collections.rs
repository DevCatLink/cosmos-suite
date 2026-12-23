//! Favourites and albums: lists of photos in `collections.json` next to the settings. The photos themselves are
//! never touched, copied or moved. An entry remembers size and file time besides the path, so a photo that was
//! renamed or moved is found again. No Windows or app types here, so the tests run on any machine.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// One photo or video in a list.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Mark {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
    /// Deleted in Gallery: a copy elsewhere must not take its place. Restored from the Recycle Bin it counts again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub deleted: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Album { pub id: u64, pub name: String, #[serde(default)] pub items: Vec<Mark> }

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Data { #[serde(default)] favourites: Vec<Mark>, #[serde(default)] albums: Vec<Album> }

/// State of the file on disk, to notice changes made by a second Gallery window.
type Stamp = Option<(SystemTime, u64)>;

pub struct Collections {
    file: PathBuf,
    stamp: Stamp,
    /// The file exists but can't be read right now: saving would wipe it.
    locked: bool,
    data: Data,
    fav: HashSet<PathBuf>,
}

/// Writes the whole file in one step (`galaxy_window_state::write_atomic` in the app).
pub type Write = fn(&Path, &[u8]) -> std::io::Result<()>;

impl Collections {
    pub fn load(file: PathBuf) -> Self {
        let mut c = Collections { file, stamp: None, locked: false, data: Data::default(), fav: HashSet::new() };
        c.read();
        c
    }

    fn stamp_now(&self) -> Stamp { std::fs::metadata(&self.file).ok().and_then(|m| Some((m.modified().ok()?, m.len()))) }

    fn read(&mut self) {
        self.stamp = self.stamp_now();
        self.locked = false;
        match std::fs::read(&self.file) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(d) => self.data = d,
                // damaged: start empty, but keep the old file
                Err(_) => { let _ = std::fs::copy(&self.file, self.file.with_file_name("collections.broken.json")); self.data = Data::default(); }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => self.data = Data::default(),
            Err(_) => self.locked = true,
        }
        self.index();
    }

    fn index(&mut self) { self.fav = self.data.favourites.iter().map(|m| m.path.clone()).collect(); }

    /// Take over what another Gallery window saved. True: something may have changed.
    pub fn refresh(&mut self) -> bool {
        if !self.locked && self.stamp_now() == self.stamp { return false; }
        self.read();
        true
    }

    /// Change the lists and save them. If saving fails, nothing changes.
    fn change<R>(&mut self, write: Write, f: impl FnOnce(&mut Data) -> R) -> Result<R, String> {
        self.refresh();
        if self.locked { return Err("collections.json can't be read right now".into()); }
        let old = self.data.clone();
        let r = f(&mut self.data);
        if self.data != old {
            let saved = serde_json::to_vec_pretty(&self.data).map_err(|e| e.to_string()).and_then(|b| write(&self.file, &b).map_err(|e| e.to_string()));
            if let Err(e) = saved { self.data = old; return Err(e); }
            self.stamp = self.stamp_now();
            self.index();
        }
        Ok(r)
    }

    pub fn is_fav(&self, p: &Path) -> bool { self.fav.contains(p) }
    pub fn favourites(&self) -> &[Mark] { &self.data.favourites }
    pub fn albums(&self) -> &[Album] { &self.data.albums }
    pub fn album(&self, id: u64) -> Option<&Album> { self.data.albums.iter().find(|a| a.id == id) }

    pub fn set_fav(&mut self, write: Write, marks: &[Mark], on: bool) -> Result<(), String> {
        self.change(write, |d| if on { add(&mut d.favourites, marks); } else { remove(&mut d.favourites, marks); })
    }

    /// A new album; the name must be free (see `name_taken`).
    pub fn new_album(&mut self, write: Write, name: &str, marks: &[Mark]) -> Result<u64, String> {
        self.change(write, |d| {
            let id = d.albums.iter().map(|a| a.id).max().unwrap_or(0) + 1;
            let mut items = Vec::new();
            add(&mut items, marks);
            d.albums.push(Album { id, name: name.to_string(), items });
            d.albums.sort_by_cached_key(|a| a.name.to_lowercase());
            id
        })
    }

    pub fn name_taken(&self, name: &str, except: Option<u64>) -> bool {
        self.data.albums.iter().any(|a| Some(a.id) != except && a.name.to_lowercase() == name.to_lowercase())
    }

    pub fn rename_album(&mut self, write: Write, id: u64, name: &str) -> Result<(), String> {
        self.change(write, |d| {
            if let Some(a) = d.albums.iter_mut().find(|a| a.id == id) { a.name = name.to_string(); }
            d.albums.sort_by_cached_key(|a| a.name.to_lowercase());
        })
    }

    /// Only the list goes; the photos stay.
    pub fn delete_album(&mut self, write: Write, id: u64) -> Result<(), String> { self.change(write, |d| d.albums.retain(|a| a.id != id)) }

    /// How many were not in the album yet.
    pub fn add_to_album(&mut self, write: Write, id: u64, marks: &[Mark]) -> Result<usize, String> {
        self.change(write, |d| d.albums.iter_mut().find(|a| a.id == id).map_or(0, |a| add(&mut a.items, marks)))
    }

    pub fn remove_from_album(&mut self, write: Write, id: u64, marks: &[Mark]) -> Result<(), String> {
        self.change(write, |d| if let Some(a) = d.albums.iter_mut().find(|a| a.id == id) { remove(&mut a.items, marks); })
    }

    /// Gallery moved these files to the Recycle Bin.
    pub fn deleted(&mut self, write: Write, paths: &[PathBuf]) -> Result<(), String> {
        let gone: HashSet<&PathBuf> = paths.iter().collect();
        self.change(write, |d| for m in marks_mut(d) { if gone.contains(&m.path) { m.deleted = true; } })
    }

    /// Bring the entries in line with the catalog: note new sizes and times, and follow photos that were renamed or
    /// moved. `live`: size and time of a photo in the catalog. `all`: every photo in it. `present`: its drive is
    /// connected. `exists`: the file is there. Returns the entries that aren't in the catalog and weren't found again.
    pub fn sync<'a>(&mut self, write: Write, live: impl Fn(&Path) -> Option<(u64, i64)>, all: impl Iterator<Item = (&'a Path, u64, i64)>,
        present: impl Fn(&Path) -> bool, exists: impl Fn(&Path) -> bool) -> Result<Vec<PathBuf>, String> {
        let mut stale = false;
        let mut lost: HashMap<PathBuf, (u64, i64)> = HashMap::new();
        for m in self.data.favourites.iter().chain(self.data.albums.iter().flat_map(|a| &a.items)) {
            match live(&m.path) {
                Some(now) => stale |= m.deleted || now != (m.size, m.mtime),
                None if !m.deleted && !lost.contains_key(&m.path) && present(&m.path) => { lost.insert(m.path.clone(), (m.size, m.mtime)); }
                None => {}
            }
        }
        let mut same: HashMap<(u64, i64), Vec<&Path>> = lost.values().filter(|k| k.0 > 0).map(|k| (*k, Vec::new())).collect();
        if !same.is_empty() { for (p, size, mtime) in all { if let Some(v) = same.get_mut(&(size, mtime)) { v.push(p); } } }
        let mut moved: HashMap<PathBuf, PathBuf> = HashMap::new();
        for (old, key) in &lost {
            let Some(c) = same.get(key).filter(|c| !c.is_empty()) else { continue };
            // the same name in another folder, or the only file with this size and time; several copies: don't guess
            let named: Vec<&&Path> = c.iter().filter(|p| p.file_name() == old.file_name()).collect();
            let to = match (named.len(), c.len()) { (1, _) => *named[0], (0, 1) => c[0], _ => continue };
            // still there, only not in the catalog (its folder is excluded)
            if !exists(old) { moved.insert(old.clone(), to.to_path_buf()); }
        }
        if stale || !moved.is_empty() {
            let follow = |list: &mut Vec<Mark>| {
                for m in list.iter_mut() {
                    if let Some(to) = moved.get(&m.path) { m.path = to.clone(); }
                    if let Some((size, mtime)) = live(&m.path) { (m.size, m.mtime, m.deleted) = (size, mtime, false); }
                }
                let mut seen = HashSet::new();
                list.retain(|m| seen.insert(m.path.clone()));
            };
            self.change(write, |d| { follow(&mut d.favourites); for a in &mut d.albums { follow(&mut a.items); } })?;
        }
        Ok(lost.into_keys().filter(|p| !moved.contains_key(p)).collect())
    }
}

fn marks_mut(d: &mut Data) -> impl Iterator<Item = &mut Mark> { d.favourites.iter_mut().chain(d.albums.iter_mut().flat_map(|a| a.items.iter_mut())) }

fn add(list: &mut Vec<Mark>, marks: &[Mark]) -> usize {
    let mut have: HashSet<PathBuf> = list.iter().map(|m| m.path.clone()).collect();
    let before = list.len();
    // a name that isn't valid Unicode can't be written to the file (and would stop all saving)
    list.extend(marks.iter().filter(|m| m.path.to_str().is_some() && have.insert(m.path.clone())).cloned());
    list.len() - before
}

fn remove(list: &mut Vec<Mark>, marks: &[Mark]) {
    let out: HashSet<&PathBuf> = marks.iter().map(|m| &m.path).collect();
    list.retain(|m| !out.contains(&m.path));
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: Write = |p, b| std::fs::write(p, b);
    const FAIL: Write = |_, _| Err(std::io::Error::other("disk full"));

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gallery-collections-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("collections.json")
    }
    fn m(p: &str, size: u64, mtime: i64) -> Mark { Mark { path: p.into(), size, mtime, deleted: false } }
    type Cat = Vec<(PathBuf, u64, i64)>;
    fn cat(v: &[(&str, u64, i64)]) -> Cat { v.iter().map(|x| (x.0.into(), x.1, x.2)).collect() }
    fn sync(c: &mut Collections, cat: &Cat, present: bool, exists: bool) -> Vec<PathBuf> {
        c.sync(W, |p| cat.iter().find(|x| x.0 == p).map(|x| (x.1, x.2)), cat.iter().map(|x| (x.0.as_path(), x.1, x.2)), |_| present, |_| exists).unwrap()
    }

    #[test]
    fn lists_survive_a_restart() {
        let f = file("restart");
        let mut c = Collections::load(f.clone());
        c.set_fav(W, &[m("a.jpg", 1, 1), m("b.jpg", 2, 2), m("a.jpg", 1, 1)], true).unwrap();
        c.set_fav(W, &[m("b.jpg", 2, 2)], false).unwrap();
        let id = c.new_album(W, "Trip", &[m("a.jpg", 1, 1)]).unwrap();
        assert_eq!(c.add_to_album(W, id, &[m("a.jpg", 1, 1), m("c.jpg", 3, 3)]).unwrap(), 1);
        c.new_album(W, "beach", &[]).unwrap();
        let c = Collections::load(f);
        assert!(c.is_fav(Path::new("a.jpg")) && !c.is_fav(Path::new("b.jpg")));
        assert_eq!(c.favourites().len(), 1);
        assert_eq!(c.albums().iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["beach", "Trip"]);
        assert_eq!(c.album(id).unwrap().items.len(), 2);
        assert!(c.name_taken("TRIP", None) && !c.name_taken("TRIP", Some(id)));
    }

    #[test]
    fn follows_a_renamed_or_moved_photo() {
        let mut c = Collections::load(file("move"));
        c.set_fav(W, &[m("x/a.jpg", 10, 5), m("x/b.jpg", 20, 6)], true).unwrap();
        let id = c.new_album(W, "A", &[m("x/a.jpg", 10, 5)]).unwrap();
        // a renamed; b moved, with a renamed copy next to it
        let lost = sync(&mut c, &cat(&[("x/new.jpg", 10, 5), ("y/b.jpg", 20, 6), ("y/b copy.jpg", 20, 6), ("z.jpg", 10, 7)]), true, false);
        assert!(lost.is_empty());
        assert!(c.is_fav(Path::new("x/new.jpg")) && c.is_fav(Path::new("y/b.jpg")));
        assert_eq!(c.favourites().len(), 2);
        assert_eq!(c.album(id).unwrap().items[0].path, Path::new("x/new.jpg"));
    }

    #[test]
    fn stays_put_when_in_doubt() {
        for (name, present, exists, copies) in [("card out", false, false, 1), ("excluded", true, true, 1), ("two copies", true, false, 2)] {
            let mut c = Collections::load(file(name));
            c.set_fav(W, &[m("x/a.jpg", 10, 5)], true).unwrap();
            let k = cat(&[("p.jpg", 10, 5), ("q.jpg", 10, 5)][..copies]);
            assert_eq!(sync(&mut c, &k, present, exists).len(), present as usize, "{name}");
            assert!(c.is_fav(Path::new("x/a.jpg")), "{name}");
        }
    }

    #[test]
    fn deleted_photo_does_not_jump_to_a_copy_and_comes_back() {
        let mut c = Collections::load(file("deleted"));
        c.set_fav(W, &[m("x/a.jpg", 10, 5)], true).unwrap();
        c.deleted(W, &["x/a.jpg".into()]).unwrap();
        assert!(sync(&mut c, &cat(&[("y/a.jpg", 10, 5)]), true, false).is_empty());
        assert!(!c.is_fav(Path::new("y/a.jpg")));
        sync(&mut c, &cat(&[("x/a.jpg", 10, 5)]), true, true);
        assert!(!c.favourites()[0].deleted);
    }

    #[test]
    fn edited_photo_is_still_followed_afterwards() {
        let mut c = Collections::load(file("edited"));
        c.set_fav(W, &[m("a.jpg", 10, 5)], true).unwrap();
        sync(&mut c, &cat(&[("a.jpg", 11, 9)]), true, true);
        sync(&mut c, &cat(&[("b.jpg", 11, 9)]), true, false);
        assert!(c.is_fav(Path::new("b.jpg")));
    }

    #[test]
    fn two_windows_do_not_overwrite_each_other() {
        let f = file("two");
        let (mut a, mut b) = (Collections::load(f.clone()), Collections::load(f));
        a.set_fav(W, &[m("a.jpg", 1, 1)], true).unwrap();
        b.set_fav(W, &[m("b.jpg", 1, 1)], true).unwrap();
        assert!(a.refresh());
        assert!(a.is_fav(Path::new("a.jpg")) && a.is_fav(Path::new("b.jpg")));
        assert!(!a.refresh());
    }

    #[test]
    fn damaged_file_is_kept_and_a_failed_save_changes_nothing() {
        let f = file("broken");
        std::fs::write(&f, b"{\"favourites\": [").unwrap();
        let mut c = Collections::load(f.clone());
        assert_eq!(std::fs::read(f.with_file_name("collections.broken.json")).unwrap(), b"{\"favourites\": [");
        assert!(c.set_fav(FAIL, &[m("a.jpg", 1, 1)], true).is_err());
        assert!(!c.is_fav(Path::new("a.jpg")));
        c.set_fav(W, &[m("a.jpg", 1, 1)], true).unwrap();
        assert!(Collections::load(f).is_fav(Path::new("a.jpg")));
    }
}
