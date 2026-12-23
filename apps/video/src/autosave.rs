//! Automatic copies of the project, so a crash or a graphics driver reset costs a minute at most.
//!
//! About a minute after something was changed, a copy goes to
//! `%LOCALAPPDATA%\GalaxyStudio\Video\autosave\<project>\<unix seconds>.galaxyvideo`. The project's
//! own file is never touched. Older copies are thinned out (`thin`), and gone after 30 days.
//!
//! While there are changes that only a copy holds, a note `open-<process>-<seconds>.json` lies beside
//! the folders, held open so that nobody else can open it. Saving and closing remove it. A note that
//! can be opened at the next start belongs to an app that ended without either: its copy is offered.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const EVERY: Duration = Duration::from_secs(60);
const DAY: u64 = 86_400;
const EXT: &str = "galaxyvideo";

/// What a note says, and what is offered after a crash.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    /// The project's own file, empty if it was never saved.
    pub project: String,
    pub name: String,
    /// The newest copy.
    pub copy: PathBuf,
    pub playhead: f64,
}

struct Held { file: File, path: PathBuf }

#[derive(Default)]
struct Shared {
    held: Option<Held>,
    /// Counts saving, closing and opening: a copy still being written then no longer needs a note.
    round: u64,
}

pub struct Autosave {
    pub on: bool,
    shared: Arc<Mutex<Shared>>,
    /// When to look for changes. None: nothing happened since the last look.
    due: Option<Instant>,
    last: Vec<u8>,
    /// Folder of a project that has no file yet.
    unnamed: String,
    /// Copies left by an app that ended without saving, newest first.
    pub found: Vec<(PathBuf, Note)>,
}

pub fn now_secs() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

pub fn folder() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Video").join("autosave")
}

/// Is this one of the automatic copies (and not a file of the user's)?
pub fn is_copy(path: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    low(path).starts_with(&(low(&folder()) + "\\"))
}

/// Folder name for a project file (Windows ignores upper/lower case in paths).
fn key(project: &str) -> String {
    let h = project.to_lowercase().replace('/', "\\").bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    format!("p-{h:016x}")
}

fn unnamed_key() -> String { format!("new-{}-{}", now_secs(), std::process::id()) }

/// Which copies can go: the newest five stay, then one per 10 minutes for three hours, one per hour
/// for a day and one per day for 30 days. `times` in ascending order.
fn thin(times: &[u64], now: u64) -> Vec<u64> {
    let newest = times.len().saturating_sub(5);
    let mut kept: Option<u64> = None;
    let mut gone = Vec::new();
    // from the oldest on, so that what stayed last time stays again
    for (i, &t) in times.iter().enumerate() {
        let age = now.saturating_sub(t);
        let gap = if age < 3 * 3600 { 600 } else if age < DAY { 3600 } else { DAY };
        if age > 30 * DAY || (i < newest && kept.is_some_and(|k| t - k < gap)) { gone.push(t); } else { kept = Some(t); }
    }
    gone
}

/// The copies in a folder, oldest first.
fn copies_in(dir: &Path) -> Vec<u64> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<u64> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == EXT))
        .filter_map(|p| p.file_stem()?.to_str()?.parse().ok()).collect();
    v.sort_unstable();
    v
}

fn copy_path(dir: &Path, t: u64) -> PathBuf { dir.join(format!("{t}.{EXT}")) }

/// Open a note for ourselves alone. Fails while the app that made it is running.
fn open_alone(path: &Path, create: bool) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(create);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut o, 0);
    o.open(path)
}

impl Shared {
    fn note(&mut self, n: &Note) -> std::io::Result<()> {
        if self.held.is_none() {
            let path = folder().join(format!("open-{}-{}.json", std::process::id(), now_secs()));
            self.held = Some(Held { file: open_alone(&path, true)?, path });
        }
        let f = &mut self.held.as_mut().unwrap().file;
        let b = serde_json::to_vec(n)?;
        f.rewind()?;
        f.write_all(&b)?;
        f.set_len(b.len() as u64)?;
        f.sync_all()
    }
    fn done(&mut self) {
        self.round += 1;
        if let Some(h) = self.held.take() { drop(h.file); let _ = std::fs::remove_file(h.path); }
    }
}

/// Read a note whose app is gone.
fn left_behind(path: &Path) -> Option<Note> {
    let mut b = Vec::new();
    open_alone(path, false).ok()?.read_to_end(&mut b).ok()?;
    serde_json::from_slice::<Note>(&b).ok().filter(|n| n.copy.is_file())
}

/// Write a copy, thin out the older ones, then note it.
fn write(shared: &Mutex<Shared>, round: u64, dir: &Path, t: u64, bytes: &[u8], mut note: Note) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    note.copy = copy_path(dir, t);
    crate::app::write_replace(&note.copy, bytes)?;
    let about = Note { copy: PathBuf::new(), ..note.clone() };
    let _ = std::fs::write(dir.join("about.json"), serde_json::to_vec(&about)?);
    for old in thin(&copies_in(dir), t) { let _ = std::fs::remove_file(copy_path(dir, old)); }
    let mut s = shared.lock().unwrap();
    // saved or closed meanwhile: nothing to offer
    if s.round == round { s.note(&note) } else { Ok(()) }
}

/// Something in the list of copies.
#[derive(Clone, Debug)]
pub struct Copy { pub path: PathBuf, pub time: u64, pub name: String }

impl Autosave {
    /// Looks for what an earlier run left behind.
    pub fn new(on: bool) -> Self {
        let mut found = Vec::new();
        for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
            let p = e.path();
            if !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("open-")) { continue; }
            match left_behind(&p) {
                Some(n) => found.push((p, n)),
                // empty or without its copy (removing one that is in use fails, as it should)
                None => { let _ = std::fs::remove_file(&p); }
            }
        }
        found.sort_by_key(|(_, n)| std::cmp::Reverse(time_of(&n.copy)));
        Autosave { on, shared: Default::default(), due: None, last: Vec::new(), unnamed: unnamed_key(), found }
    }

    /// Keys, mouse or files arrived: look for changes in a minute.
    pub fn touched(&mut self) { if self.on && self.due.is_none() { self.due = Some(Instant::now() + EVERY); } }
    pub fn due(&self) -> Option<Instant> { self.due }
    pub fn is_due(&self) -> bool { self.due.is_some_and(|t| Instant::now() >= t) }
    /// Not a good moment (in the middle of a drag): look again soon.
    pub fn later(&mut self) { self.due = Some(Instant::now() + Duration::from_secs(2)); }

    /// Keep `bytes` if they differ from the last copy. `wait`: be done when this returns.
    pub fn keep(&mut self, bytes: Vec<u8>, note: Note, wait: bool) {
        self.due = None;
        if bytes == self.last && self.shared.lock().unwrap().held.is_some() { return; }
        self.last.clone_from(&bytes);
        let dir = folder().join(if note.project.is_empty() { self.unnamed.clone() } else { key(&note.project) });
        let (shared, round) = (self.shared.clone(), self.shared.lock().unwrap().round);
        let run = move || if let Err(e) = write(&shared, round, &dir, now_secs(), &bytes, note) { crate::media::log(&format!("autosave failed: {e}")); };
        if wait { run(); } else { let _ = std::thread::Builder::new().name("autosave".into()).spawn(run); }
    }

    /// No changes that aren't in the project's own file.
    pub fn nothing_to_keep(&mut self) { self.due = None; self.last.clear(); self.shared.lock().unwrap().done(); }

    /// The project was saved as `path`: copies made before it had a file move along.
    pub fn saved(&mut self, path: &Path) {
        self.nothing_to_keep();
        let (from, to) = (folder().join(&self.unnamed), folder().join(key(&path.to_string_lossy())));
        if from.is_dir() && !to.exists() && std::fs::rename(&from, &to).is_ok() { self.unnamed = unnamed_key(); }
    }

    /// Another project is open now.
    pub fn new_project(&mut self) { self.nothing_to_keep(); self.unnamed = unnamed_key(); }

    /// The copy of `n` was opened: until it's saved, it stays noted under this app.
    pub fn restored(&mut self, old: &Path, n: &Note) {
        let _ = self.shared.lock().unwrap().note(n);
        let _ = std::fs::remove_file(old);
        self.due = None;
    }

    /// Before starting the app again: let the next one read the note. Returns the note's file.
    pub fn hand_over(&mut self) -> Option<PathBuf> { self.shared.lock().unwrap().held.take().map(|h| h.path) }

    /// The one note `hand_over` returned in the app before this one.
    pub fn take_over(&mut self, note: &Path) -> Option<(PathBuf, Note)> {
        let i = self.found.iter().position(|(p, _)| p == note)?;
        Some(self.found.remove(i))
    }

    /// Copies of this project, newest first, and the newest of each project that never had a file.
    pub fn list(&self, project: Option<&Path>) -> (Vec<Copy>, Vec<Copy>) {
        let about = |d: &Path| std::fs::read(d.join("about.json")).ok().and_then(|b| serde_json::from_slice::<Note>(&b).ok()).unwrap_or_default().name;
        let mine = folder().join(project.map_or_else(|| self.unnamed.clone(), |p| key(&p.to_string_lossy())));
        let name = about(&mine);
        let own = copies_in(&mine).into_iter().rev().map(|t| Copy { path: copy_path(&mine, t), time: t, name: name.clone() }).collect();
        let mut others: Vec<Copy> = std::fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path())
            .filter(|d| *d != mine && d.file_name().is_some_and(|n| n.to_string_lossy().starts_with("new-")))
            .filter_map(|d| copies_in(&d).last().map(|t| Copy { path: copy_path(&d, *t), time: *t, name: about(&d) })).collect();
        others.sort_by_key(|c| std::cmp::Reverse(c.time));
        others.truncate(10);
        (own, others)
    }
}

pub fn time_of(copy: &Path) -> u64 { copy.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse().ok()).unwrap_or(0) }

/// Once per start, in the background: copies older than 30 days, unless something still points at them.
pub fn clean_up(needed: Vec<PathBuf>) {
    let now = now_secs();
    for d in std::fs::read_dir(folder()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        for t in copies_in(&d) {
            let p = copy_path(&d, t);
            if now.saturating_sub(t) > 30 * DAY && !needed.contains(&p) { let _ = std::fs::remove_file(p); }
        }
        if copies_in(&d).is_empty() && std::fs::remove_file(d.join("about.json")).is_ok() { let _ = std::fs::remove_dir(&d); }
    }
}

/// "today, 14:32" / "21 Dec, 09:05" in the PC's own time zone.
#[cfg(windows)]
pub fn when(secs: u64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::{SystemInformation::GetLocalTime, Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime}};
    let ft = (secs + 11_644_473_600) * 10_000_000;
    let (mut utc, mut t) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToSystemTime(&FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 }, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut t);
        let n = GetLocalTime();
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(t.wMonth.clamp(1, 12) - 1) as usize];
        let day = if (n.wYear, n.wMonth, n.wDay) == (t.wYear, t.wMonth, t.wDay) { "today".to_string() } else { format!("{} {month}", t.wDay) };
        format!("{day}, {:02}:{:02}", t.wHour, t.wMinute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ignore_case_and_slashes() {
        assert_eq!(key("C:\\V\\Trip.galaxyvideo"), key("c:/v/trip.GALAXYVIDEO"));
        assert_ne!(key("C:\\V\\Trip.galaxyvideo"), key("C:\\V\\Trip2.galaxyvideo"));
    }

    /// A copy every minute for two days: few remain, spread over the whole time.
    #[test]
    fn old_copies_are_thinned_out() {
        let start = 1_800_000_000u64;
        let mut have: Vec<u64> = Vec::new();
        for m in 0..2 * 24 * 60 {
            let now = start + m * 60;
            have.push(now);
            let gone = thin(&have, now);
            have.retain(|t| !gone.contains(t));
            assert!(have.len() <= 5 + 19 + 22 + 2, "{}", have.len());
        }
        let now = *have.last().unwrap();
        assert_eq!(have[0], start); // the very first is still there
        assert!((0..5).all(|i| have.contains(&(now - i * 60))));
        for (h, near) in [(1, 600), (2, 600), (5, 3600), (20, 3600)] {
            assert!(have.iter().any(|t| t.abs_diff(now - h * 3600) <= near), "nothing from {h} h ago");
        }
        assert_eq!(thin(&[10, 20], 31 * DAY), [10, 20]);
        assert!(thin(&[now - 60, now], now).is_empty());
    }
}
