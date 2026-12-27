//! Copies of changes that aren't saved yet, for documents without automatic saving (Word, Markdown, text),
//! and for anything that couldn't be saved. After a sign-out, a crash or a power cut the next start opens
//! them again.
//!
//! `%LOCALAPPDATA%\GalaxyStudio\Notes\rescue\<session>\` holds `<n>.cosmosnote` with `<n>.json` beside it,
//! and `open`, which the running app keeps open: a folder whose `open` can be opened was left behind.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use cosmos_notes_core::{Doc, file};

use crate::editor::Format;
use crate::saver::Stamp;

pub fn folder() -> PathBuf { crate::app::data_dir().join("rescue") }

/// Where a copy comes from.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct About { pub path: Option<PathBuf>, pub format: Format, pub title: String, /** The Word file has parts that saving removes. */ pub lost: bool, /** The file the changes were made on. */ pub stamp: Option<Stamp> }

/// Belongs to the thread that writes files.
pub struct Rescue { root: PathBuf, open: Option<(File, PathBuf)>, kept: HashMap<u64, u64>, failed: HashSet<u64> }

impl Rescue {
    pub fn new(root: PathBuf) -> Rescue { Rescue { root, open: None, kept: HashMap::new(), failed: HashSet::new() } }

    fn dir(&mut self) -> std::io::Result<PathBuf> {
        if let Some((_, d)) = &self.open { return Ok(d.clone()); }
        let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let d = self.root.join(format!("{id}-{}", std::process::id()));
        std::fs::create_dir_all(&d)?;
        let f = File::options().write(true).create(true).truncate(true).share_mode(0).open(d.join("open"))?;
        self.open = Some((f, d.clone()));
        Ok(d)
    }

    pub fn keep(&mut self, key: u64, rev: u64, doc: &Doc, about: &About) {
        let r = (|| {
            let d = self.dir().map_err(|e| e.to_string())?;
            file::save(&d.join(format!("{key}.cosmosnote")), &file::write(doc, None)?)?;
            file::save(&d.join(format!("{key}.json")), &serde_json::to_vec(about).map_err(|e| e.to_string())?)
        })();
        if r.is_ok() { self.kept.insert(key, rev); }
    }
    /// The file itself is as new as the copy.
    pub fn saved(&mut self, key: u64, rev: u64) { if self.kept.get(&key).is_some_and(|r| *r <= rev) { self.forget(key); } }
    /// Keep it even when the app ends properly.
    pub fn failed(&mut self, key: u64) { self.failed.insert(key); }
    pub fn forget(&mut self, key: u64) {
        self.failed.remove(&key);
        if self.kept.remove(&key).is_some() && let Some((_, d)) = &self.open { remove(d, key); }
    }
    pub fn end(mut self) {
        for k in self.kept.keys().copied().collect::<Vec<_>>() { if !self.failed.contains(&k) { self.forget(k); } }
        let empty = self.kept.is_empty();
        if let Some((f, d)) = self.open.take() { drop(f); if empty { let _ = std::fs::remove_dir_all(d); } }
    }
}

fn remove(d: &Path, key: u64) { for e in ["json", "cosmosnote"] { let _ = std::fs::remove_file(d.join(format!("{key}.{e}"))); } }

/// A session that didn't end properly, with its copies.
pub struct Left { pub dir: PathBuf, pub docs: Vec<(About, Doc)> }

/// All of them, oldest first. Folders without a copy are cleaned up.
pub fn left(root: &Path) -> Vec<Left> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    let mut out = Vec::new();
    for dir in dirs {
        // fails while its app runs
        let Ok(held) = File::options().write(true).create(true).truncate(false).share_mode(0).open(dir.join("open")) else { continue };
        let mut found: Vec<(u64, About, Doc)> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).filter_map(|p| {
            let about = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            let doc = file::read(&std::fs::read(p.with_extension(file::EXT)).ok()?).ok()?;
            Some((p.file_stem()?.to_str()?.parse().unwrap_or(0), about, doc))
        }).collect();
        drop(held);
        found.sort_by_key(|f| f.0);
        let any_copy = std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| e.path().extension().is_some_and(|x| x == file::EXT));
        if !found.is_empty() { out.push(Left { dir, docs: found.into_iter().map(|f| (f.1, f.2)).collect() }); }
        // one that can't be read stays, so a newer version may still get it back
        else if !any_copy { let _ = std::fs::remove_dir_all(&dir); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmos_notes_core::text;

    #[test]
    fn unsaved_changes_come_back_only_after_a_bad_end() {
        let root = std::env::temp_dir().join(format!("notes-rescue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let a = |n: &str| About { path: Some(n.into()), format: Format::Plain, title: n.into(), lost: false, stamp: None };
        let mut r = Rescue::new(root.clone());
        r.keep(1, 5, &text::from_plain("first"), &a("a.txt"));
        r.keep(2, 7, &text::from_plain("second"), &a("b.txt"));
        assert!(left(&root).is_empty(), "the app still runs");
        r.saved(1, 4); // an older state was saved: the copy is still newer
        r.saved(2, 7);
        drop(r); // as if the app was ended
        let l = left(&root);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].docs.len(), 1);
        assert_eq!(l[0].docs[0].0, a("a.txt"));
        assert_eq!(text::to_plain(&l[0].docs[0].1).trim(), "first");
        std::fs::remove_dir_all(&l[0].dir).unwrap();

        let mut r = Rescue::new(root.clone());
        r.keep(1, 5, &text::from_plain("given up"), &a("a.txt"));
        r.keep(2, 5, &text::from_plain("no space"), &a("b.txt"));
        r.failed(2);
        r.end();
        let l = left(&root);
        assert_eq!(l.iter().flat_map(|l| &l.docs).map(|d| d.0.title.clone()).collect::<Vec<_>>(), ["b.txt"]);
        let _ = std::fs::remove_dir_all(root);
    }
}
