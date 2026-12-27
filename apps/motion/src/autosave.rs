//! Safety copies of unsaved work, and what is left of a session that didn't end properly.
//!
//! Folder `autosave` in the app's data folder:
//! - `<project> 2026-12-23 14.05.33.galaxymotion`: a copy, itself a complete project. The newest one is
//!   written over until it is `KEEP_EVERY` old, then the next one begins, so older states stay.
//! - `open-<id>.txt`: "this session has unsaved work, its newest copy is …". Held open by the running
//!   app and removed when it ends, so one that can be opened belongs to a session that crashed.
//!
//! The person's own project file is never touched here.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use crate::app::write_atomic;
use crate::model::Project;

/// Longest time unsaved changes go without a copy.
const EVERY: Duration = Duration::from_secs(60);
/// A copy this old is left alone and a new one begins.
const KEEP_EVERY: Duration = Duration::from_secs(10 * 60);
/// Copies kept of one project, and of all together.
const KEEP: usize = 8;
const KEEP_ALL: usize = 40;
const EXT: &str = ".galaxymotion";

fn dir() -> PathBuf { crate::app::data_dir().join("autosave") }

/// One copy, as shown in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy { pub file: PathBuf, pub name: String, /// "2026-12-23 14:05"
    pub when: String, /// From a session that ended without saving it (crash, power cut).
    pub crashed: bool }

/// A project with where it came from; readable as a plain project too.
#[derive(serde::Serialize)]
struct Stored<'a> { #[serde(flatten)] project: &'a Project, autosave_of: Option<&'a Path> }
#[derive(serde::Deserialize)]
struct Origin { #[serde(default)] autosave_of: Option<PathBuf> }

enum Msg { Copy(Box<Project>, Option<PathBuf>), Settled, /** Everything before this is written. */ Reached(Sender<()>) }

/// Decides when a copy is due and has a thread of its own write it.
#[derive(Default)]
pub struct Autosave {
    /// First change that isn't in a copy yet.
    since: Option<Instant>,
    /// There is a copy newer than the person's file.
    ahead: bool,
    writer: Option<(Sender<Msg>, JoinHandle<()>)>,
    problem: Arc<Mutex<Option<String>>>,
}

impl Autosave {
    /// Call after an edit, a save, or another project: `dirty` = there is unsaved work.
    pub fn changed(&mut self, dirty: bool) {
        if dirty { self.since.get_or_insert_with(Instant::now); return; }
        self.since = None;
        if std::mem::take(&mut self.ahead) { self.send(Msg::Settled); }
    }

    /// When to look again.
    pub fn due(&self) -> Option<Instant> { self.since.map(|s| s + EVERY) }

    /// Copy the project if it is time (`now`: in any case).
    pub fn tick(&mut self, proj: &Project, path: Option<&Path>, now: bool) {
        if !(now || self.due().is_some_and(|d| d <= Instant::now())) { return; }
        self.since = None;
        self.ahead = true;
        self.send(Msg::Copy(Box::new(proj.clone()), path.map(Path::to_path_buf)));
    }

    /// Wait until the copies are on the disk (a few seconds at most).
    pub fn wait(&mut self) {
        if self.writer.is_none() { return; }
        let (tx, rx) = channel();
        self.send(Msg::Reached(tx));
        let _ = rx.recv_timeout(Duration::from_secs(4));
    }

    /// Why the last copy couldn't be written (once).
    pub fn problem(&self) -> Option<String> { self.problem.lock().ok()?.take() }

    fn send(&mut self, m: Msg) {
        if self.writer.is_none() {
            let (tx, rx) = channel();
            let problem = self.problem.clone();
            let Ok(t) = std::thread::Builder::new().name("autosave".into()).spawn(move || write_copies(&dir(), rx, &problem)) else { return };
            self.writer = Some((tx, t));
        }
        if let Some((tx, _)) = &self.writer { let _ = tx.send(m); }
    }
}

impl Drop for Autosave {
    /// The app ends properly: what was saved or given up isn't offered again (the copies stay).
    fn drop(&mut self) {
        if let Some((tx, t)) = self.writer.take() { drop(tx); let _ = t.join(); }
    }
}

fn write_copies(dir: &Path, rx: Receiver<Msg>, problem: &Mutex<Option<String>>) {
    crate::power::background_thread();
    let mut note: Option<(File, PathBuf)> = None;
    let mut current: Option<(PathBuf, String, Instant)> = None;
    for m in rx {
        let r = match m {
            Msg::Copy(p, path) => (|| {
                std::fs::create_dir_all(dir)?;
                let name = file_name(&p.name);
                if current.as_ref().is_none_or(|(_, n, t)| *n != name || t.elapsed() >= KEEP_EVERY) {
                    let file = crate::app::free_path(dir, &format!("{name} {}", stamp()), EXT);
                    current = Some((file, name, Instant::now()));
                }
                let Some((file, ..)) = &current else { return Ok(()) };
                write_atomic(file, &serde_json::to_vec(&Stored { project: &p, autosave_of: path.as_deref() })?)?;
                if note.is_none() { note = Some(open_note(dir)?); }
                if let Some((f, _)) = &mut note { set(f, &file.to_string_lossy())?; }
                tidy(dir, file);
                Ok(())
            })(),
            Msg::Reached(tx) => { let _ = tx.send(()); Ok(()) }
            Msg::Settled => {
                current = None;
                note.as_mut().map_or(Ok(()), |(f, _)| set(f, ""))
            }
        };
        if let (Err::<(), std::io::Error>(e), Ok(mut p)) = (r, problem.lock()) { *p = Some(e.to_string()); }
    }
    if let Some((f, path)) = note { drop(f); let _ = std::fs::remove_file(path); }
}

/// This session's note, held so that nobody else can open it.
fn open_note(dir: &Path) -> std::io::Result<(File, PathBuf)> {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = dir.join(format!("open-{}-{id}.txt", std::process::id()));
    let f = File::options().write(true).create_new(true).share_mode(0).open(&path)?;
    Ok((f, path))
}

fn set(f: &mut File, text: &str) -> std::io::Result<()> {
    f.set_len(0)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Project name as part of a file name.
fn file_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control() && !"\\/:*?\"<>|".contains(*c)).take(80).collect();
    if n.trim().is_empty() { "Untitled".into() } else { n.trim().into() }
}

fn stamp() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// "Name 2026-12-23 14.05.33 (2).galaxymotion" → the name and "2026-12-23 14:05".
fn parse(file: &Path) -> Option<(String, String)> {
    let s = file.file_name()?.to_str()?.strip_suffix(EXT)?;
    let s = match s.rsplit_once(" (") { Some((a, b)) if b.ends_with(')') => a, _ => s };
    let at = s.len().checked_sub(20)?;
    let (name, t) = (s.get(..at)?, s.get(at..)?.strip_prefix(' ')?);
    let shape = t.bytes().zip(b"0000-00-00 00.00.00").all(|(c, p)| if *p == b'0' { c.is_ascii_digit() } else { c == *p });
    shape.then(|| (name.to_string(), t[..16].replace('.', ":")))
}

/// All copies, newest first.
fn copies(dir: &Path) -> Vec<Copy> {
    let mut v: Vec<(SystemTime, Copy)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.path();
        let (name, when) = parse(&file)?;
        Some((e.metadata().ok()?.modified().ok()?, Copy { file, name, when, crashed: false }))
    }).collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.0));
    v.into_iter().map(|x| x.1).collect()
}

/// Remove the oldest copies beyond the limits: never `current`, never one a crashed session left.
fn tidy(dir: &Path, current: &Path) {
    let keep: Vec<PathBuf> = notes(dir).into_iter().map(|n| n.1).collect();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    for (i, c) in copies(dir).into_iter().enumerate() {
        let n = seen.entry(c.name).or_default();
        *n += 1;
        if (*n > KEEP || i >= KEEP_ALL) && c.file != current && !keep.contains(&c.file) { let _ = std::fs::remove_file(&c.file); }
    }
}

/// Notes of sessions that no longer run: (note, newest copy or empty).
fn notes(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("open-") && n.ends_with(".txt")))
        .filter_map(|p| {
            let mut s = String::new();
            File::options().read(true).share_mode(0).open(&p).ok()?.read_to_string(&mut s).ok()?; // fails while its app runs
            Some((p, PathBuf::from(s)))
        }).collect()
}

/// All copies for the list, those of a crashed session marked.
pub fn list() -> Vec<Copy> { list_in(&dir()) }
fn list_in(dir: &Path) -> Vec<Copy> {
    let left = notes(dir);
    let mut v = copies(dir);
    for c in &mut v { c.crashed = left.iter().any(|n| n.1 == c.file); }
    v.sort_by_key(|c| !c.crashed);
    v
}

/// Copies of sessions that crashed (nothing when all ended properly).
pub fn left_over() -> Vec<Copy> {
    let mut v = list();
    v.retain(|c| c.crashed);
    v
}

/// The person has seen the offer: don't make it again. The copies stay in the list.
pub fn answered() { for (note, _) in notes(&dir()) { let _ = std::fs::remove_file(note); } }

/// Is this file one of the copies?
pub fn is_copy(file: &Path) -> bool { file.parent() == Some(&dir()) }

/// Where a copy's project was saved, if that file is still there and wasn't changed after the copy.
pub fn origin(copy: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let path = serde_json::from_slice::<Origin>(bytes).ok()?.autosave_of?;
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    (time(&path)? <= time(copy)?).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("motion-autosave-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_running_session_isnt_offered_a_crashed_one_is() {
        let d = folder("crash");
        let mut p = Project::new();
        p.name = "My: film (2)".into();
        let (tx, rx) = channel();
        let (d2, problem) = (d.clone(), Arc::new(Mutex::new(None)));
        let pr = problem.clone();
        let t = std::thread::spawn(move || write_copies(&d2, rx, &pr));
        tx.send(Msg::Copy(Box::new(p.clone()), Some("C:\\x.galaxymotion".into()))).unwrap();
        while copies(&d).is_empty() || !std::fs::read_dir(&d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("open-")) { std::thread::sleep(Duration::from_millis(5)); }
        let l = list_in(&d);
        assert_eq!((l.len(), l[0].name.as_str(), l[0].crashed), (1, "My film (2)", false));
        let bytes = std::fs::read(&l[0].file).unwrap();
        assert!(serde_json::from_slice::<Project>(&bytes).unwrap() == p, "a copy is a normal project");
        assert_eq!(origin(&l[0].file, &bytes), None, "the project's own file is gone");
        // written over, not one more
        tx.send(Msg::Copy(Box::new(p.clone()), None)).unwrap();
        drop(tx);
        t.join().unwrap();
        assert_eq!(list_in(&d), l, "ended properly: the copy stays, no note is left");
        assert!(problem.lock().unwrap().is_none());
        // a note nobody holds: that session crashed
        std::fs::write(d.join("open-1-2.txt"), l[0].file.to_str().unwrap()).unwrap();
        assert!(list_in(&d)[0].crashed);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_the_oldest_copies_go() {
        let d = folder("tidy");
        std::fs::create_dir_all(&d).unwrap();
        let file = |i: usize| d.join(format!("A 2026-12-23 10.00.{i:02}{EXT}"));
        for i in 0..12 {
            std::fs::write(file(i), "x").unwrap();
            File::options().write(true).open(file(i)).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64)).unwrap();
        }
        std::fs::write(d.join("B 2026-12-23 09.00.00.galaxymotion"), "x").unwrap();
        std::fs::write(d.join("mine.galaxymotion"), "x").unwrap();
        std::fs::write(d.join("open-1-2.txt"), file(0).to_str().unwrap()).unwrap();
        tidy(&d, &file(11));
        let left: Vec<bool> = (0..12).map(|i| file(i).exists()).collect();
        assert_eq!(left, [true, false, false, false, true, true, true, true, true, true, true, true]);
        assert!(d.join("mine.galaxymotion").exists() && copies(&d).iter().any(|c| c.name == "B"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn copies_are_named_by_project_and_time() {
        let p = |s: &str| parse(Path::new(s));
        assert_eq!(p("Ä (1) 2026-12-23 14.05.33 (2).galaxymotion"), Some(("Ä (1)".into(), "2026-12-23 14:05".into())));
        assert_eq!(p("2026-12-23 14.05.33.galaxymotion"), None);
        assert_eq!(p("ööööööööööööööö.galaxymotion"), None);
        assert!(parse(Path::new(&format!("x {}{EXT}", stamp()))).is_some());
        assert_eq!(file_name(" ?:"), "Untitled");
    }
}
