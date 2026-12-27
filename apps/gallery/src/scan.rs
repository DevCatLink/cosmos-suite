//! Device scanner: finds every photo and video on this PC on one EcoQoS background thread and keeps
//! the shared index (`picker::index`) up to date.
//!
//! - Start-up: the saved index is sent to the UI at once, then an incremental pass runs.
//! - Roots: the user's known folders and added folders first (fast results), then — with "Scan the whole
//!   PC" on — the user profile and every fixed/removable drive (C:, microSD, USB, camera cards).
//! - Incremental: each folder's last-write time is remembered (`folders.json`). A folder without photos or
//!   videos whose time did not change is not listed again (its sub-folders are reused). Folders with media
//!   are always listed, because saving over a file doesn't change the folder's time. Only new or changed
//!   files are probed (EXIF/video header) and classified by `junk`.
//! - Live updates: the main user folders and removable drives are watched (FindFirstChangeNotification)
//!   and re-scanned ~1.5 s after a change.
//! - Power: the optional device pass pauses while `power::throttle()` (battery saver / low battery);
//!   scans the user asked for (added folder, F5) always run.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::exif;
use crate::junk;
use galaxy_picker::index::{self, Entry, Kind};
use galaxy_picker::wic;
use crate::power;

pub enum Msg {
    /// New or changed entries (also the whole saved index at start-up).
    Upsert(Vec<Entry>),
    Removed(Vec<PathBuf>),
    Progress(Progress),
    /// "Scan the whole PC" was switched on by a `--scan-all` request.
    WholeDevice,
}

#[derive(Clone, Default, Debug)]
pub struct Progress {
    pub active: bool,
    pub paused: bool,
    /// Media files seen in this pass.
    pub files: usize,
    pub dirs: usize,
    /// Files still waiting for their metadata.
    pub probing: usize,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Rules {
    pub whole_device: bool,
    /// Always scanned and never flagged as junk.
    pub include: Vec<PathBuf>,
    /// Never scanned.
    pub exclude: Vec<PathBuf>,
}

pub enum Cmd {
    /// Re-scan these roots (None = everything). `urgent` = the user asked: ignore power throttling.
    Rescan { roots: Option<Vec<PathBuf>>, urgent: bool },
    Rules(Rules),
    /// The UI learned something about a file (e.g. video duration from the thumbnailer).
    Update(Entry),
    /// The UI changed or removed a file itself (rotate, delete): forget it until the next pass.
    Forget(PathBuf),
    /// Scan every drive now and report it in scan.json (see `scanall`).
    ScanAll,
    /// A card or USB stick came or went, or may have been written to: look at them again.
    Cards,
}

pub struct Scanner { pub tx: Sender<Cmd>, pub rx: Receiver<Msg> }

impl Scanner {
    pub fn start(rules: Rules, wake: impl Fn() + Send + 'static) -> Scanner {
        let (tx, crx) = channel();
        let (mtx, rx) = channel();
        let tx2 = tx.clone();
        let _ = std::thread::Builder::new().name("scanner".into()).spawn(move || run(rules, crx, tx2, mtx, wake));
        Scanner { tx, rx }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
struct Folder { mtime: i64, subdirs: Vec<String> }

fn folders_path() -> PathBuf { index::app_dir().join("folders.json") }

fn lower(p: &Path) -> String { p.to_string_lossy().to_lowercase() }

/// `p` is `dir` or inside it (case-insensitive, Windows paths).
pub fn under(p: &Path, dir: &Path) -> bool {
    let (p, d) = (lower(p), lower(dir));
    let d = d.trim_end_matches('\\');
    p == d || (p.starts_with(d) && p.as_bytes().get(d.len()) == Some(&b'\\'))
}

/// Root folders of drives worth scanning: (root, removable) for fixed disks and removable media.
pub fn drives() -> Vec<(PathBuf, bool)> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let t = unsafe { GetDriveTypeW(&windows::core::HSTRING::from(root.as_str())) };
        // 2 = removable, 3 = fixed
        if t == 2 || t == 3 { out.push((PathBuf::from(root), t == 2)); }
    }
    out
}

struct State {
    map: HashMap<PathBuf, Entry>,
    folders: HashMap<PathBuf, Folder>,
    rules: Rules,
    tx: Sender<Msg>,
    wake: Box<dyn Fn() + Send>,
    dirty: bool,
    last_write: Instant,
    /// Requests that arrived while waiting.
    queued: Option<(Option<Vec<PathBuf>>, bool)>,
    /// Folders with a file that was being written during the pass: looked at again a little later.
    recheck: HashSet<PathBuf>,
    restart: bool,
    /// Cards and USB sticks that were scanned: those that are gone are looked at once more, which drops their photos.
    cards: Vec<PathBuf>,
    /// A `scanall` request waits for the next complete pass.
    scan_all: bool,
    save_error: Option<String>,
}

/// `--scan-all` without a window: one urgent pass over everything, on this thread.
/// Ok(false) = cancelled; what was found is saved and the next pass continues from there.
pub fn scan_once(mut rules: Rules) -> Result<bool, String> {
    rules.whole_device = true;
    power::background_thread();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut st = State::new(rules, channel().0, Box::new(|| {}));
    if let Some(v) = index::load() { st.map = v.into_iter().map(|e| (e.path.clone(), e)).collect(); }
    st.load_folders();
    let complete = st.pass(None, true);
    match st.save_error.take() { Some(e) => Err(e), None => Ok(complete) }
}

fn run(rules: Rules, rx: Receiver<Cmd>, self_tx: Sender<Cmd>, tx: Sender<Msg>, wake: impl Fn() + Send + 'static) {
    power::background_thread();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let mut st = State::new(rules, tx, Box::new(wake));
    // a windowless scan hands over to this window: show what is known, then continue from what it saved
    crate::scanall::wait_for_headless(|| if let Some(v) = index::load() { let _ = st.tx.send(Msg::Upsert(v)); (st.wake)(); });
    if let Some(v) = index::load() {
        st.map = v.iter().map(|e| (e.path.clone(), e.clone())).collect();
        let _ = st.tx.send(Msg::Upsert(v));
        (st.wake)();
    }
    st.load_folders();
    start_watcher(&st.rules, self_tx);
    // let the window come up first
    std::thread::sleep(Duration::from_millis(800));
    let mut pending = Some((None::<Vec<PathBuf>>, false));
    loop {
        if let Some((roots, urgent)) = pending.take() {
            // commands that arrived during the pass (UI updates) are applied first
            while let Ok(c) = rx.try_recv() { st.handle(c); }
            let full = roots.is_none() && st.scan_all;
            st.pass(roots, urgent || full);
            if full { st.scan_all = false; crate::scanall::finished(st.save_error.take().map_or(Ok(()), Err)); }
            while let Ok(c) = rx.try_recv() { st.handle_after_pass(c); }
            pending = st.queued.take();
            if st.restart { st.restart = false; pending = Some((None, false)); }
            continue;
        }
        let c = if st.recheck.is_empty() { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { rx.recv_timeout(Duration::from_secs(5)) };
        match c {
            Ok(c) => st.handle(c),
            Err(RecvTimeoutError::Timeout) => { pending = Some((Some(st.recheck.drain().collect()), false)); continue; }
            Err(RecvTimeoutError::Disconnected) => { if st.dirty { st.save(); } return }
        }
        // debounce bursts (a file copy fires many change notifications)
        let until = Instant::now() + Duration::from_millis(1500);
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(c) => st.handle(c),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => { if st.dirty { st.save(); } return }
            }
        }
        pending = st.queued.take();
        if st.restart { st.restart = false; if pending.is_none() { pending = Some((None, false)); } }
        if st.dirty { st.save(); }
    }
}

impl State {
    fn new(rules: Rules, tx: Sender<Msg>, wake: Box<dyn Fn() + Send>) -> State {
        State {
            map: HashMap::new(), folders: HashMap::new(), rules, tx, wake,
            dirty: false, last_write: Instant::now(), queued: None, recheck: HashSet::new(), restart: false, cards: Vec::new(), scan_all: false, save_error: None,
        }
    }

    fn load_folders(&mut self) {
        if let Ok(b) = std::fs::read(folders_path()) { self.folders = serde_json::from_slice(&b).unwrap_or_default(); }
    }

    /// A command that waited for a pass: the pass may have told the UI about the file as it was before,
    /// so repeat how things stand now (a photo deleted meanwhile would stay as a ghost tile).
    fn handle_after_pass(&mut self, c: Cmd) {
        let now = match &c { Cmd::Forget(p) => Some(Msg::Removed(vec![p.clone()])), Cmd::Update(e) => Some(Msg::Upsert(vec![e.clone()])), _ => None };
        self.handle(c);
        if let Some(m) = now { let _ = self.tx.send(m); (self.wake)(); }
    }

    fn handle(&mut self, c: Cmd) {
        match c {
            Cmd::Rescan { roots, urgent } => {
                self.queued = Some(match (self.queued.take(), roots) {
                    (None, r) => (r, urgent),
                    (Some((None, u)), _) | (Some((_, u)), None) => (None, u || urgent),
                    (Some((Some(mut a), u)), Some(b)) => { a.extend(b); (Some(a), u || urgent) }
                });
            }
            Cmd::Rules(r) => {
                if r != self.rules {
                    self.rules = r;
                    // re-classify everything under the new include/exclude lists
                    let mut changed = Vec::new();
                    for e in self.map.values_mut() {
                        let j = classify(&self.rules, e);
                        if j != e.junk { e.junk = j; changed.push(e.clone()); }
                    }
                    if !changed.is_empty() { let _ = self.tx.send(Msg::Upsert(changed)); (self.wake)(); }
                    // new roots are walked and excluded folders skipped on the next pass
                    self.restart = true;
                    self.dirty = true;
                }
            }
            Cmd::Update(mut e) => {
                if let Some(old) = self.map.get_mut(&e.path) {
                    e.junk = classify(&self.rules, &e);
                    *old = e;
                    self.dirty = true;
                }
            }
            Cmd::ScanAll => {
                crate::app::Settings::turn_on_whole_device(); // now, also if the window is minimized
                let _ = self.tx.send(Msg::WholeDevice);
                (self.wake)();
                self.rules.whole_device = true;
                self.scan_all = true;
                self.queued = Some((None, true));
            }
            Cmd::Cards => {
                let now = self.on_cards(&drives());
                let mut roots = now.clone();
                roots.extend(std::mem::replace(&mut self.cards, now).into_iter().filter(|c| !roots.contains(c)).collect::<Vec<_>>());
                if !roots.is_empty() { self.handle(Cmd::Rescan { roots: Some(roots), urgent: false }); }
            }
            Cmd::Forget(p) => {
                self.map.remove(&p);
                if let Some(d) = p.parent() { self.folders.remove(d); }
                self.dirty = true;
            }
        }
    }

    fn send_progress(&self, p: &Progress) {
        crate::scanall::note(p);
        let _ = self.tx.send(Msg::Progress(p.clone()));
        (self.wake)();
    }

    fn roots(&self) -> Vec<PathBuf> {
        let mut r: Vec<PathBuf> = index::known_folders().into_iter().map(|x| x.2).collect();
        r.extend(self.rules.include.iter().cloned());
        if self.rules.whole_device {
            if let Some(home) = std::env::var_os("USERPROFILE") { r.push(PathBuf::from(home)); }
            r.extend(drives().into_iter().map(|d| d.0));
        }
        r
    }

    /// What to scan on cards and USB sticks: all of them, or only the folders the user added.
    fn on_cards(&self, drives: &[(PathBuf, bool)]) -> Vec<PathBuf> {
        let cards = drives.iter().filter(|d| d.1).map(|d| &d.0);
        if self.rules.whole_device { return cards.cloned().collect(); }
        let cards: Vec<_> = cards.collect();
        self.rules.include.iter().filter(|i| cards.iter().any(|c| under(i, c))).cloned().collect()
    }

    fn excluded(&self, p: &Path) -> bool { self.rules.exclude.iter().any(|x| under(p, x)) }
    fn included(&self, p: &Path) -> bool { self.rules.include.iter().any(|x| under(p, x)) }

    fn save(&mut self) {
        self.save_error = index::write(self.map.values()).err().map(|e| format!("The photo list couldn't be saved: {e}"));
        if let Ok(b) = serde_json::to_vec(&self.folders) { let _ = galaxy_window_state::write_atomic(&folders_path(), &b); }
        self.dirty = self.save_error.is_some(); // e.g. the disk is full: tried again later
        self.last_write = Instant::now();
    }

    /// Pause optional work while the laptop is saving power.
    fn throttle_wait(&self, prog: &mut Progress) {
        // a whole-PC scan the user asked for also gets a paused pass going again
        let hold = || power::throttle() && !crate::scanall::active();
        if !hold() { return; }
        prog.paused = true;
        self.send_progress(prog);
        while hold() { std::thread::sleep(Duration::from_secs(1)); }
        prog.paused = false;
        self.send_progress(prog);
    }

    /// False when cancelled (only a windowless scan can be); the work so far is saved.
    fn pass(&mut self, roots: Option<Vec<PathBuf>>, urgent: bool) -> bool {
        let all = roots.is_none();
        if all { self.cards = self.on_cards(&drives()); }
        let roots = roots.unwrap_or_else(|| self.roots());
        let mut prog = Progress { active: true, ..Default::default() };
        self.send_progress(&prog);
        let media_dirs: HashSet<PathBuf> = self.map.keys().filter_map(|p| p.parent()).map(Path::to_path_buf).collect();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut batch: Vec<Entry> = Vec::new();
        let mut probe: Vec<PathBuf> = Vec::new();
        let mut last_flush = Instant::now();
        let mut stack: Vec<PathBuf> = roots.iter().rev().cloned().collect();
        while let Some(dir) = stack.pop() {
            if crate::scanall::cancelled() { self.save(); return false; }
            if !urgent { self.throttle_wait(&mut prog); }
            if !visited.insert(lower(&dir)) || self.excluded(&dir) { continue; }
            let Ok(md) = std::fs::metadata(&dir) else { continue };
            let mtime = md.modified().map(index::unix_of).unwrap_or(0);
            prog.dirs += 1;
            let has_media = media_dirs.contains(&dir);
            if let Some(f) = self.folders.get(&dir).filter(|f| f.mtime == mtime && !has_media) {
                // unchanged folder without media: only its sub-folders matter
                for s in f.subdirs.iter().rev() { stack.push(dir.join(s)); }
            } else {
                let mut subdirs = Vec::new();
                let Ok(rd) = std::fs::read_dir(&dir) else { continue };
                for ent in rd.flatten() {
                    let Ok(m) = ent.metadata() else { continue };
                    let path = ent.path();
                    if m.is_dir() {
                        use std::os::windows::fs::MetadataExt;
                        let name = ent.file_name().to_string_lossy().into_owned();
                        if junk::skip_dir(&name, m.file_attributes()) && !self.included(&path) { continue; }
                        subdirs.push(name);
                        stack.push(path);
                    } else if let Some(kind) = index::kind_of(&path) {
                        if path.to_str().is_none() { continue; } // the index is UTF-8 JSON
                        prog.files += 1;
                        let (size, mt) = (m.len(), m.modified().map(index::unix_of).unwrap_or(0));
                        seen.insert(path.clone());
                        let cloud = index::is_cloud(&m);
                        let state = match self.map.get(&path) {
                            None => Known::New,
                            Some(old) if old.size == size && old.mtime == mt => if old.cloud == cloud { Known::Same } else { Known::Moved },
                            // still being written (a copy, a recording): wait until it's done
                            Some(_) if (0..=2).contains(&(index::now_unix() - mt)) => { self.recheck.insert(dir.clone()); Known::Same }
                            Some(_) => Known::New,
                        };
                        if state == Known::Moved {
                            // OneDrive downloaded it or made it online-only; the file itself is the same
                            if let Some(old) = self.map.get_mut(&path) { old.cloud = cloud; batch.push(old.clone()); self.dirty = true; }
                        }
                        if state == Known::New {
                            let mut e = index::entry_from_fs(path.clone(), kind, &m);
                            e.junk = classify(&self.rules, &e);
                            if !e.cloud { probe.push(path.clone()); }
                            self.map.insert(path, e.clone());
                            batch.push(e);
                            self.dirty = true;
                        }
                    }
                }
                // Times are kept in whole seconds: a folder that changed just now may change again within
                // the same second, so its time isn't trusted yet.
                let settled = index::now_unix() - mtime > 2;
                let f = Folder { mtime: if settled { mtime } else { i64::MIN }, subdirs };
                if self.folders.get(&dir) != Some(&f) { self.folders.insert(dir.clone(), f); self.dirty = true; }
            }
            if last_flush.elapsed() > Duration::from_millis(300) {
                if !batch.is_empty() { let _ = self.tx.send(Msg::Upsert(std::mem::take(&mut batch))); }
                prog.probing = probe.len();
                self.send_progress(&prog);
                last_flush = Instant::now();
            }
            if self.dirty && self.last_write.elapsed() > Duration::from_secs(30) { self.save(); }
        }
        if !batch.is_empty() { let _ = self.tx.send(Msg::Upsert(std::mem::take(&mut batch))); }
        // files that disappeared (only below the roots of this pass)
        let gone: Vec<PathBuf> = self.map.keys()
            .filter(|p| !seen.contains(*p) && (all || roots.iter().any(|r| under(p, r))))
            .cloned().collect();
        if !gone.is_empty() {
            for p in &gone { self.map.remove(p); }
            let _ = self.tx.send(Msg::Removed(gone));
            self.dirty = true;
        }
        if all { self.folders.retain(|d, _| visited.contains(&lower(d))); }
        // ---- metadata for new/changed files, newest first
        // also those an earlier pass found but didn't get to (closed or stopped in between)
        let queued: HashSet<PathBuf> = probe.iter().cloned().collect();
        probe.extend(self.map.values().filter(|e| !e.probed && !e.cloud && seen.contains(&e.path) && !queued.contains(&e.path)).map(|e| e.path.clone()));
        probe.sort_by_key(|p| std::cmp::Reverse(self.map.get(p).map(|e| e.mtime).unwrap_or(0)));
        prog.probing = probe.len();
        self.send_progress(&prog);
        for (i, p) in probe.iter().enumerate() {
            if crate::scanall::cancelled() { self.save(); return false; }
            if !urgent { self.throttle_wait(&mut prog); }
            // let the visible thumbnails go first (at most ~3 s per file, so the pass still finishes)
            let mut waited = 0;
            while crate::work::THUMBS_WANTED.load(std::sync::atomic::Ordering::Relaxed) > 0 && waited < 100 {
                std::thread::sleep(Duration::from_millis(30));
                waited += 1;
            }
            let Some(mut e) = self.map.get(p).cloned() else { continue };
            probe_entry(&mut e);
            e.junk = classify(&self.rules, &e);
            self.map.insert(p.clone(), e.clone());
            self.dirty = true;
            batch.push(e);
            if batch.len() >= 64 || last_flush.elapsed() > Duration::from_millis(400) {
                let _ = self.tx.send(Msg::Upsert(std::mem::take(&mut batch)));
                prog.probing = probe.len() - i - 1;
                self.send_progress(&prog);
                last_flush = Instant::now();
            }
            if self.last_write.elapsed() > Duration::from_secs(30) { self.save(); }
        }
        if !batch.is_empty() { let _ = self.tx.send(Msg::Upsert(batch)); }
        if self.dirty { self.save(); }
        prog.active = false;
        prog.probing = 0;
        self.send_progress(&prog);
        true
    }
}

/// What a pass finds out about a file: new or changed, only its cloud state changed, or as before.
#[derive(PartialEq)]
enum Known { New, Moved, Same }

fn classify(rules: &Rules, e: &Entry) -> Option<String> {
    if rules.include.iter().any(|x| under(&e.path, x)) { return None; }
    junk::classify(e, &lower(&e.path))
}

/// Read the facts the grid needs: date taken, camera, size, video duration.
pub fn probe_entry(e: &mut Entry) {
    e.probed = true;
    match e.kind {
        Kind::Image | Kind::Raw => {
            if let Some(ex) = exif::read(&e.path) {
                if let Some(t) = ex.taken { e.taken = t; }
                e.camera = ex.camera();
                (e.width, e.height) = (ex.width, ex.height);
                if ex.orientation >= 5 { (e.width, e.height) = (e.height, e.width); }
            }
            if e.width == 0 && e.kind == Kind::Image {
                if let Some((w, h)) = wic::image_size(&e.path) { (e.width, e.height) = (w, h); }
            }
        }
        Kind::Video => {
            let ext = e.path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "3gp") {
                if let Some((d, created, w, h)) = exif::mp4_info(&e.path) {
                    e.duration = d;
                    (e.width, e.height) = (w, h);
                    // ignore unset creation times (946684800 = 2000-01-01) and ones in the future
                    if created > 946_684_800 && created < index::now_unix() + 86_400 { e.taken = index::to_local(created); }
                }
            }
        }
    }
}

/// Watch the main user folders; a change queues a rescan of that root.
/// Not cards and USB sticks: Windows couldn't remove them safely while they are watched (see `Cmd::Cards`).
fn start_watcher(rules: &Rules, tx: Sender<Cmd>) {
    let mut roots: Vec<PathBuf> = index::known_folders().into_iter().map(|x| x.2).collect();
    roots.extend(rules.include.iter().cloned());
    let cards: Vec<PathBuf> = drives().into_iter().filter(|d| d.1).map(|d| d.0).collect();
    roots.retain(|r| !cards.iter().any(|c| under(r, c)));
    watch(roots, tx);
}

fn watch(roots: Vec<PathBuf>, tx: Sender<Cmd>) {
    let _ = std::thread::Builder::new().name("watcher".into()).stack_size(128 * 1024).spawn(move || {
        use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
        use windows::Win32::Storage::FileSystem::*;
        use windows::Win32::System::Threading::{INFINITE, WaitForMultipleObjects};
        power::background_thread();
        let mut hs: Vec<(HANDLE, PathBuf)> = Vec::new();
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        for r in roots {
            if hs.len() >= 63 { break; }
            if let Ok(h) = unsafe { FindFirstChangeNotificationW(&windows::core::HSTRING::from(r.as_os_str()), true, filter) } {
                if !h.is_invalid() { hs.push((h, r)); }
            }
        }
        while !hs.is_empty() {
            let handles: Vec<HANDLE> = hs.iter().map(|x| x.0).collect();
            let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
            let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            let Some((h, root)) = hs.get(i) else { return };
            if tx.send(Cmd::Rescan { roots: Some(vec![root.clone()]), urgent: false }).is_err() { return; }
            // changes come in bursts; what happens during the pause is still reported afterwards
            std::thread::sleep(Duration::from_millis(500));
            if unsafe { FindNextChangeNotification(*h) }.is_err() {
                // the drive or folder is gone: without this the dead handle would report changes forever
                unsafe { let _ = FindCloseChangeNotification(*h); }
                hs.remove(i);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    /// A folder of its own per test; the index goes into a temporary folder too, never the user's.
    fn setup(name: &str) -> (PathBuf, State, Receiver<Msg>) {
        static DATA: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let base = DATA.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("galaxy-gallery-test-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            unsafe { std::env::set_var("LOCALAPPDATA", &d) };
            d
        });
        assert!(index::app_dir().starts_with(base));
        let dir = base.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        // the test folder is below AppData\Local\Temp, which counts as junk unless it's included
        let rules = Rules { include: vec![dir.clone()], ..Default::default() };
        (dir, State::new(rules, tx, Box::new(|| {})), rx)
    }

    fn put(p: &Path, text: &str, age: u64) {
        std::fs::write(p, text).unwrap();
        age_of(p, age);
    }

    fn age_of(p: &Path, age: u64) {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS: also opens folders
        let f = std::fs::OpenOptions::new().write(true).custom_flags(0x0200_0000).open(p).unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_secs(index::now_unix() as u64 - age)).unwrap();
    }

    #[test]
    fn file_saved_over_is_noticed() {
        let (dir, mut st, _rx) = setup("saved-over");
        let p = dir.join("a.jpg");
        put(&p, "one", 1000);
        age_of(&dir, 1000);
        st.pass(Some(vec![dir.clone()]), true);
        assert_eq!(st.map[&p].size, 3);
        put(&p, "longer", 500);
        age_of(&dir, 1000); // the folder's time stays the same
        st.pass(Some(vec![dir.clone()]), true);
        assert_eq!(st.map[&p].size, 6);
        assert!(st.map[&p].probed && st.recheck.is_empty());
        st.dirty = false;
        st.pass(Some(vec![dir]), true);
        assert!(!st.dirty, "nothing changed, nothing to save");
    }

    #[test]
    fn cards_come_and_go() {
        let (dir, mut st, rx) = setup("cards");
        let drive = |d: &str| vec![(PathBuf::from("C:\\"), false), (PathBuf::from(d), true)];
        assert!(st.on_cards(&drive("E:\\")).is_empty(), "only the folders the user chose");
        assert_eq!(st.on_cards(&drive(dir.to_str().unwrap())), [dir.clone()]);
        st.rules.whole_device = true;
        assert_eq!(st.on_cards(&drive("E:\\")), [PathBuf::from("E:\\")]);
        // a card that is pulled out: its photos go, others stay
        let (card, other) = (dir.join("card"), dir.join("other"));
        for d in [&card, &other] { std::fs::create_dir_all(d).unwrap(); put(&d.join("a.jpg"), "one", 1000); }
        st.pass(Some(vec![dir.clone()]), true);
        assert_eq!(st.map.len(), 2);
        std::fs::remove_dir_all(&card).unwrap();
        st.cards = vec![card.clone()];
        st.handle(Cmd::Cards);
        let (roots, _) = st.queued.take().unwrap();
        assert!(roots.as_ref().unwrap().contains(&card));
        st.pass(Some(vec![card.clone()]), true);
        assert_eq!(st.map.keys().collect::<Vec<_>>(), [&other.join("a.jpg")]);
        assert!(rx.try_iter().any(|m| matches!(m, Msg::Removed(v) if v == [card.join("a.jpg")])));
    }

    #[test]
    fn file_being_written_waits() {
        let (dir, mut st, _rx) = setup("being-written");
        let p = dir.join("a.mp4");
        put(&p, "one", 1000);
        st.pass(Some(vec![dir.clone()]), true);
        put(&p, "growing", 0);
        st.pass(Some(vec![dir.clone()]), true);
        assert_eq!(st.map[&p].size, 3);
        assert!(st.recheck.contains(&dir));
        age_of(&p, 10);
        st.pass(Some(vec![dir]), true);
        assert_eq!(st.map[&p].size, 7);
    }

    #[test]
    fn photo_added_within_the_same_second_is_found() {
        let (dir, mut st, _rx) = setup("same-second");
        put(&dir.join("notes.txt"), "x", 0);
        st.pass(Some(vec![dir.clone()]), true);
        let t = std::fs::metadata(&dir).unwrap().modified().unwrap();
        put(&dir.join("a.jpg"), "one", 0);
        std::fs::OpenOptions::new().write(true).open(dir.join("a.jpg")).unwrap();
        age_of(&dir, (index::now_unix() - index::unix_of(t)) as u64);
        st.pass(Some(vec![dir.clone()]), true);
        assert!(st.map.contains_key(&dir.join("a.jpg")));
    }

    #[test]
    fn deleted_during_a_pass_leaves_no_ghost() {
        let (dir, mut st, rx) = setup("ghost");
        let p = dir.join("a.jpg");
        put(&p, "one", 1000);
        st.pass(Some(vec![dir]), true);
        st.handle_after_pass(Cmd::Forget(p.clone()));
        assert!(matches!(rx.try_iter().last(), Some(Msg::Removed(v)) if v == [p]));
        assert!(st.map.is_empty());
    }

    #[test]
    fn watched_folder_that_vanishes_goes_quiet() {
        let (dir, _st, _rx) = setup("vanishes");
        let sub = dir.join("card");
        std::fs::create_dir_all(&sub).unwrap();
        let (tx, rx) = channel();
        watch(vec![sub.clone()], tx);
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(sub.join("a.jpg"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
        std::fs::remove_dir_all(&sub).unwrap();
        std::thread::sleep(Duration::from_secs(2));
        while rx.try_recv().is_ok() {}
        std::thread::sleep(Duration::from_secs(2));
        assert_eq!(rx.try_iter().count(), 0);
    }

    #[test]
    fn local_time_follows_daylight_saving_of_the_date() {
        // the same wall clock a year of days later or not: never off by more than the zone's two offsets
        let now = index::now_unix();
        assert_eq!(index::to_local(now), now + index::local_offset());
        let off = |t: i64| index::to_local(t) - t;
        println!("UTC offset in January {} s, in July {} s", off(1_768_478_400), off(1_784_116_800));
        assert!((off(1_768_478_400) - off(1_784_116_800)).abs() <= 7200);
    }
}
