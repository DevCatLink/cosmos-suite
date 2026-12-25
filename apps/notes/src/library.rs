//! The library: every note is a file in Documents\Cosmos Notes, folders are real folders. Pictures and
//! text of the notes are read on a thread and kept until the file changes.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::SystemTime;

use cosmos_notes_core::file;

use crate::editor::Format;

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    /// Folder below the library ("" at the top).
    pub folder: String,
    pub name: String,
    pub time: SystemTime,
    pub format: Format,
}

/// Which notes to show.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum View { #[default] All, Favourites, Recent, Folder(String) }

pub struct Seen { pub time: SystemTime, pub text: String, pub low: String, pub picture: Option<egui::TextureHandle> }

type Read = (PathBuf, SystemTime, Option<crate::draw::Bgra>, String);

pub struct Library {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub folders: Vec<String>,
    pub seen: HashMap<PathBuf, Seen>,
    pub view: View,
    pub search: String,
    pub marks: Marks,
    ask: Sender<(PathBuf, SystemTime)>,
    got: Receiver<Read>,
    asked: HashMap<PathBuf, SystemTime>,
}

/// Favourites (relative to the library, so the folder can move) and files opened last.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Marks { pub favourites: BTreeSet<String>, pub recent: Vec<PathBuf> }

fn marks_path() -> PathBuf { crate::app::data_dir().join("library.json") }

pub fn root() -> PathBuf { std::env::var_os("COSMOS_NOTES_DIR").map(PathBuf::from).unwrap_or_else(|| crate::system::documents().join("Cosmos Notes")) }

impl Library {
    pub fn new(ctx: &egui::Context) -> Library {
        let (ask, jobs) = channel::<(PathBuf, SystemTime)>();
        let (out, got) = channel::<Read>();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("previews".into()).spawn(move || {
            galaxy_power::background_thread();
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            while let Ok((p, t)) = jobs.recv() {
                let (pic, text) = peek(&p);
                if out.send((p, t, pic, text)).is_err() { break; }
                ctx.request_repaint();
            }
        });
        let marks = std::fs::read(marks_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut l = Library { root: root(), entries: Vec::new(), folders: Vec::new(), seen: HashMap::new(), view: View::All, search: String::new(), marks, ask, got, asked: HashMap::new() };
        l.scan();
        l
    }

    pub fn save_marks(&self) {
        let _ = std::fs::create_dir_all(crate::app::data_dir());
        if let Ok(b) = serde_json::to_vec_pretty(&self.marks) { let _ = file::save(&marks_path(), &b); }
    }

    /// Look at the folder again.
    pub fn scan(&mut self) {
        self.entries.clear();
        self.folders.clear();
        let root = self.root.clone();
        self.walk(&root, "", 0);
        self.entries.sort_by(|a, b| b.time.cmp(&a.time));
        self.folders.sort_by_key(|f| f.to_lowercase());
        if let View::Folder(f) = &self.view && !self.folders.contains(f) { self.view = View::All; }
    }

    fn walk(&mut self, dir: &Path, rel: &str, depth: u32) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with(['.', '~']) { continue; }
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if depth > 5 { continue; }
                let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
                self.folders.push(r.clone());
                self.walk(&e.path(), &r, depth + 1);
            } else if let Some(format) = Format::of(&e.path()) {
                let name = e.path().file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.entries.push(Entry { path: e.path(), folder: rel.into(), name, time: m.modified().unwrap_or(SystemTime::UNIX_EPOCH), format });
            }
        }
    }

    /// Take in what the thread has read.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((p, time, pic, text)) = self.got.try_recv() {
            let picture = pic.map(|b| {
                let px = b.px.chunks_exact(4).map(|c| egui::Color32::from_rgba_premultiplied(c[2], c[1], c[0], c[3])).collect();
                ctx.load_texture(p.to_string_lossy(), egui::ColorImage::new([b.w as usize, b.h as usize], px), egui::TextureOptions::LINEAR)
            });
            let low = text.to_lowercase();
            self.seen.insert(p, Seen { time, text, low, picture });
        }
    }

    /// Text and picture of a file; asked for when it isn't known yet.
    pub fn look(&mut self, e: &Entry) -> Option<&Seen> {
        if self.seen.get(&e.path).is_none_or(|s| s.time != e.time) && self.asked.get(&e.path) != Some(&e.time) {
            self.asked.insert(e.path.clone(), e.time);
            let _ = self.ask.send((e.path.clone(), e.time));
        }
        self.seen.get(&e.path)
    }

    pub fn key(&self, p: &Path) -> String { p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/") }
    pub fn favourite(&self, p: &Path) -> bool { self.marks.favourites.contains(&self.key(p)) }
    pub fn set_favourite(&mut self, p: &Path, on: bool) { let k = self.key(p); if on { self.marks.favourites.insert(k); } else { self.marks.favourites.remove(&k); } self.save_marks(); }

    pub fn opened(&mut self, p: &Path) {
        self.marks.recent.retain(|r| r != p);
        self.marks.recent.insert(0, p.to_path_buf());
        self.marks.recent.truncate(30);
        self.save_marks();
    }

    /// The file has a new name: its marks go along.
    pub fn moved(&mut self, from: &Path, to: &Path) {
        let (a, b) = (self.key(from), self.key(to));
        if self.marks.favourites.remove(&a) { self.marks.favourites.insert(b); }
        for r in &mut self.marks.recent { if r == from { *r = to.to_path_buf(); } }
        self.save_marks();
    }

    /// What the page shows, newest first.
    pub fn shown(&mut self) -> Vec<Entry> {
        let q = self.search.trim().to_lowercase();
        let mut v: Vec<Entry> = match &self.view {
            // files elsewhere on the PC only show up here
            View::Recent => self.marks.recent.iter().filter_map(|p| {
                let m = std::fs::metadata(p).ok()?;
                Some(Entry { path: p.clone(), folder: p.parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default(), name: p.file_stem()?.to_string_lossy().into_owned(), time: m.modified().ok()?, format: Format::of(p)? })
            }).collect(),
            View::All => self.entries.clone(),
            View::Favourites => self.entries.iter().filter(|e| self.favourite(&e.path)).cloned().collect(),
            View::Folder(f) => self.entries.iter().filter(|e| e.folder == *f || e.folder.starts_with(&format!("{f}/"))).cloned().collect(),
        };
        if !q.is_empty() {
            for e in &v { self.look(e); }
            v.retain(|e| e.name.to_lowercase().contains(&q) || self.seen.get(&e.path).is_some_and(|s| s.low.contains(&q)));
        }
        v
    }

    /// The folder new notes go to.
    pub fn target(&self) -> PathBuf { if let View::Folder(f) = &self.view { self.root.join(f) } else { self.root.clone() } }
}

/// `dir\name.ext`, or with a number when that is taken.
pub fn free_name(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let name = clean(name);
    let mut p = dir.join(format!("{name}.{ext}"));
    let mut n = 2;
    while p.exists() { p = dir.join(format!("{name} ({n}).{ext}")); n += 1; }
    p
}

/// A name Windows accepts for a file.
pub fn clean(name: &str) -> String {
    let t: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
    let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let t = t.trim_end_matches(['.', ' ']).to_string();
    let first = t.split('.').next().unwrap_or("").to_uppercase();
    let taken = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL") || ((first.starts_with("COM") || first.starts_with("LPT")) && first.len() == 4 && first.ends_with(|c: char| c.is_ascii_digit()));
    if t.is_empty() { "Note".into() } else if taken { format!("{t}_") } else { t }
}

fn peek(p: &Path) -> (Option<crate::draw::Bgra>, String) {
    match Format::of(p) {
        Some(Format::Note) => { let (pic, text) = file::peek(p).unwrap_or_default(); (pic.and_then(|b| crate::draw::decode(&b, 640)), text) }
        // text of other files, for the search and the card
        Some(Format::Word) => (None, std::fs::read(p).ok().and_then(|b| cosmos_notes_core::docx::read(&b).ok()).map(|(d, _)| cosmos_notes_core::text::to_plain(&d)).unwrap_or_default()),
        _ => (None, std::fs::read(p).map(|b| decode_text(&b)).unwrap_or_default()),
    }
}

/// UTF-8 or UTF-16 with its mark, else the old Western European code page.
pub fn decode_text(b: &[u8]) -> String {
    let wide = |b: &[u8], be: bool| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect::<Vec<_>>());
    if b.starts_with(&[0xFF, 0xFE]) { return wide(&b[2..], false); }
    if b.starts_with(&[0xFE, 0xFF]) { return wide(&b[2..], true); }
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(t) => t.into(),
        Err(_) => {
            const HIGH: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ'];
            b.iter().map(|c| if (0x80..0xA0).contains(c) { HIGH[*c as usize - 0x80] } else { *c as char }).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        assert_eq!(clean("a/b: c?  d."), "a b c d");
        assert_eq!(clean("con"), "con_");
        assert_eq!(clean(" . "), "Note");
    }
    #[test]
    fn old_text() { assert_eq!(decode_text(b"M\xfcll \x80"), "Müll €"); assert_eq!(decode_text(&[0xFF, 0xFE, 0x41, 0]), "A"); }
}
