//! Writes documents on a thread of its own, one after the other, so saving never stops the typing.
//!
//! It also makes sure that nothing gets lost on the way:
//! - A file that something else changed since we read it is never written over. Our version goes
//!   beside it under a name of its own.
//! - Documents that are only saved with Ctrl+S have a copy of their unsaved changes (rescue.rs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use cosmos_notes_core::{Doc, docx, file, text};

use crate::editor::Format;
use crate::library::free_name;
use crate::rescue::{About, Rescue};

/// A file as we last read or wrote it.
#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Stamp { pub time: SystemTime, pub len: u64, pub hash: u64 }
impl Stamp {
    fn quick(p: &Path) -> Option<(SystemTime, u64)> { let m = std::fs::metadata(p).ok()?; Some((m.modified().ok()?, m.len())) }
    pub fn hash(b: &[u8]) -> u64 { use std::hash::Hasher; let mut h = std::hash::DefaultHasher::new(); h.write(b); h.finish() }
    /// The file and its stamp. The time is read first: a change in between is noticed the next time.
    pub fn read(p: &Path) -> std::io::Result<(Vec<u8>, Stamp)> {
        let m = std::fs::metadata(p)?;
        let b = std::fs::read(p)?;
        let s = Stamp { time: m.modified()?, len: b.len() as u64, hash: Stamp::hash(&b) };
        Ok((b, s))
    }
    /// What the file holds now if that isn't what we know. Only its time differs: not a change.
    pub fn changed(&self, p: &Path) -> Option<(Vec<u8>, Stamp)> {
        if Stamp::quick(p)? == (self.time, self.len) { return None; }
        Stamp::read(p).ok().filter(|(_, s)| (s.len, s.hash) != (self.len, self.hash))
    }
}

pub struct Job { pub key: u64, pub rev: u64, pub doc: Doc, pub format: Format, pub path: PathBuf, pub preview: Option<Vec<u8>>, pub word: docx::Export,
    /// What the file should still be; None writes over it in any case.
    pub known: Option<Stamp> }

enum Msg {
    Write(Box<Job>),
    /// Keep a copy of changes that aren't saved.
    Keep(u64, u64, Box<Doc>, About),
    /// They aren't wanted any more.
    Drop(u64),
    /// Has something else changed the file?
    Look(u64, u64, PathBuf, Stamp),
}

pub enum Done {
    Saved { key: u64, rev: u64, path: PathBuf, stamp: Stamp, /** The file had changed, so it was left alone and ours is at `path`. */ beside: Option<PathBuf> },
    Failed { key: u64, rev: u64, path: PathBuf, why: String },
    /// Something else wrote the file while the editor was at `rev`.
    Changed { key: u64, rev: u64, path: PathBuf, bytes: Vec<u8>, stamp: Stamp },
    Nothing,
}

pub struct Saver { jobs: Option<Sender<Msg>>, done: Receiver<Done>, thread: Option<JoinHandle<()>>, pub waiting: usize }

fn write(j: &Job, path: &Path) -> Result<Stamp, String> {
    let bytes = match j.format {
        Format::Note => file::write(&j.doc, j.preview.as_deref())?,
        Format::Word => docx::write(&j.doc, &j.word)?,
        Format::Plain => text::to_plain(&j.doc).replace('\n', "\r\n").into_bytes(),
        Format::Markdown => text::to_markdown(&j.doc).into_bytes(),
    };
    if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
    file::save(path, &bytes)?;
    let (time, len) = Stamp::quick(path).unwrap_or((SystemTime::UNIX_EPOCH, bytes.len() as u64));
    Ok(Stamp { time, len, hash: Stamp::hash(&bytes) })
}

/// What something else wrote into the file. `ours`: what this thread wrote last, which the window may not
/// have known yet when it asked.
fn foreign(p: &Path, known: Stamp, ours: &HashMap<PathBuf, Stamp>) -> Option<(Vec<u8>, Stamp)> {
    known.changed(p).filter(|(_, s)| ours.get(p).is_none_or(|o| (o.len, o.hash) != (s.len, s.hash)))
}

fn save(j: &Job, ours: &mut HashMap<PathBuf, Stamp>) -> Done {
    let beside = j.known.and_then(|k| foreign(&j.path, k, ours)).map(|_| {
        let stem = j.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = j.path.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        free_name(j.path.parent().unwrap_or(Path::new("")), &format!("{stem} (my version)"), &ext)
    });
    let path = beside.clone().unwrap_or_else(|| j.path.clone());
    match write(j, &path) {
        Ok(stamp) => { ours.insert(path.clone(), stamp); Done::Saved { key: j.key, rev: j.rev, path, stamp, beside: beside.map(|_| j.path.clone()) } }
        Err(why) => Done::Failed { key: j.key, rev: j.rev, path, why },
    }
}

fn run(m: Msg, ours: &mut HashMap<PathBuf, Stamp>, rescue: &mut Rescue) -> Done {
    match m {
        Msg::Write(j) => {
            let d = save(&j, ours);
            match &d {
                Done::Saved { .. } if j.key != 0 => rescue.saved(j.key, j.rev),
                // it may have been closed meanwhile: then this is the only copy
                Done::Failed { .. } if j.key != 0 => { rescue.keep(j.key, j.rev, &j.doc, &About { path: Some(j.path.clone()), format: j.format, title: String::new(), lost: false, stamp: j.known }); rescue.failed(j.key); }
                _ => {}
            }
            d
        }
        Msg::Keep(key, rev, doc, about) => { rescue.keep(key, rev, &doc, &about); Done::Nothing }
        Msg::Drop(key) => { rescue.forget(key); Done::Nothing }
        Msg::Look(key, rev, path, known) => match foreign(&path, known, ours) { Some((bytes, stamp)) => Done::Changed { key, rev, path, bytes, stamp }, None => Done::Nothing },
    }
}

impl Saver {
    pub fn new(ctx: &egui::Context) -> Saver {
        let (jobs, rx) = channel::<Msg>();
        let (tx, done) = channel();
        let ctx = ctx.clone();
        let thread = std::thread::Builder::new().name("save".into()).spawn(move || {
            let (mut ours, mut rescue) = (HashMap::new(), Rescue::new(crate::rescue::folder()));
            while let Ok(m) = rx.recv() {
                let (key, rev, path) = match &m { Msg::Write(j) => (j.key, j.rev, j.path.clone()), _ => (0, 0, PathBuf::new()) };
                let d = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(m, &mut ours, &mut rescue)))
                    .unwrap_or_else(|_| if path.as_os_str().is_empty() { Done::Nothing } else { Done::Failed { key, rev, path, why: "The file couldn't be written.".into() } });
                let _ = tx.send(d);
                ctx.request_repaint();
            }
            // ended properly: only what couldn't be saved is offered at the next start
            rescue.end();
        }).ok();
        Saver { jobs: Some(jobs), done, thread, waiting: 0 }
    }
    fn send(&mut self, m: Msg) { if self.jobs.as_ref().is_some_and(|s| s.send(m).is_ok()) { self.waiting += 1; } }
    pub fn write(&mut self, j: Job) { self.send(Msg::Write(Box::new(j))); }
    pub fn keep(&mut self, key: u64, rev: u64, doc: Doc, about: About) { self.send(Msg::Keep(key, rev, Box::new(doc), about)); }
    pub fn forget(&mut self, key: u64) { self.send(Msg::Drop(key)); }
    pub fn look(&mut self, key: u64, rev: u64, path: PathBuf, known: Stamp) { self.send(Msg::Look(key, rev, path, known)); }
    pub fn poll(&mut self) -> Vec<Done> { let v: Vec<Done> = self.done.try_iter().collect(); self.waiting -= v.len().min(self.waiting); v }
    /// Wait until everything sent so far is done, for `max` at most.
    pub fn settle(&mut self, max: Duration) -> Vec<Done> {
        let until = Instant::now() + max;
        let mut v = self.poll();
        while self.waiting > 0 {
            let Ok(d) = self.done.recv_timeout(until.saturating_duration_since(Instant::now())) else { break };
            self.waiting -= 1;
            v.push(d);
        }
        v
    }
    /// Wait until everything is written (before closing).
    pub fn finish(&mut self) -> Vec<Done> { self.jobs = None; if let Some(t) = self.thread.take() { let _ = t.join(); } self.poll() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("notes-saver-{n}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    fn job(p: &Path, t: &str, known: Option<Stamp>) -> Job { Job { key: 1, rev: 2, doc: text::from_plain(t), format: Format::Plain, path: p.into(), preview: None, word: Default::default(), known } }

    #[test]
    fn a_file_changed_elsewhere_is_left_alone() {
        let d = dir("beside");
        let p = d.join("list.txt");
        std::fs::write(&p, "old").unwrap();
        let known = Stamp::read(&p).unwrap().1;
        let mut ours = HashMap::new();
        // ours twice in a row, the second one queued with what was known before the first
        for t in ["one", "two two"] { assert!(matches!(save(&job(&p, t, Some(known)), &mut ours), Done::Saved { beside: None, .. })); }
        assert_eq!(std::fs::read_to_string(&p).unwrap().trim(), "two two");
        std::fs::write(&p, "from the other PC").unwrap();
        let theirs = foreign(&p, known, &ours).unwrap().1;
        assert!(foreign(&p, theirs, &ours).is_none(), "the window has taken it in");
        let Done::Saved { path, beside, .. } = save(&job(&p, "mine", Some(known)), &mut ours) else { panic!() };
        assert_eq!((beside, path.clone()), (Some(p.clone()), d.join("list (my version).txt")));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "from the other PC");
        assert_eq!(std::fs::read_to_string(path).unwrap().trim(), "mine");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_another_time_is_no_change() {
        let d = dir("time");
        let p = d.join("a.txt");
        std::fs::write(&p, "same").unwrap();
        let mut s = Stamp::read(&p).unwrap().1;
        assert!(s.changed(&p).is_none());
        s.time -= Duration::from_secs(60);
        assert!(s.changed(&p).is_none());
        std::fs::write(&p, "else").unwrap(); // as long as before
        assert!(s.changed(&p).is_some());
        std::fs::remove_file(&p).unwrap();
        assert!(s.changed(&p).is_none(), "a file that is gone can be written again");
        let _ = std::fs::remove_dir_all(d);
    }
}
