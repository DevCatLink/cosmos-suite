//! .zip, .rar, .7z, .tar and .tar.gz files opened like folders, split ones too (`parts.rs`). A place inside one is written as a normal path that
//! goes through the archive: `C:\x\photos.zip\2024\a.jpg`. No such path exists on the drive, so
//! everything that needs a real file (opening, copying, dragging out, previews) unpacks just that
//! file first: into the folder the user picked, or into a private temp folder.
//!
//! Archives are only read here, never changed. Names go through `zip::safe_rel`, so nothing in an
//! archive can lead outside the folder it is unpacked into.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use super::parts::{Part, part_of};
use super::rar::{self, Fail};
use super::zip::{self, Progress};
use super::unpack;
use super::{ATTR_DIR, Entry};

/// One entry of an archive's table of contents.
pub struct Listed { pub rel: PathBuf, pub dir: bool, pub size: u64, pub mtime: u64 }

/// Where a file of the archive goes when it is unpacked, None = it isn't wanted.
pub type Route<'a> = &'a dyn Fn(&Path) -> Option<PathBuf>;

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn lower(p: &Path) -> String { p.to_string_lossy().to_lowercase() }

// ---------------------------------------------------------------- paths through an archive

/// (.gz alone is a single packed file, only .tar.gz is an archive.)
pub const EXT: &[&str] = &["zip", "rar", "7z", "tar", "tgz"];

const TAR_GZ: &str = ".tar.gz";

/// `name` in lower case.
pub fn is_archive_name(name: &str) -> bool { name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && EXT.contains(&e)) || name.len() > TAR_GZ.len() && name.ends_with(TAR_GZ) || part_of(name).is_some() }

pub fn is_archive(p: &Path) -> bool { p.file_name().is_some_and(|n| is_archive_name(&n.to_string_lossy().to_lowercase())) }

fn has_ext(p: &Path, x: &str) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x)) }

pub fn is_rar(p: &Path) -> bool { has_ext(p, "rar") }

/// Is it one, or a part of a split one?
fn kind_is(p: &Path, x: &str) -> bool {
    match part_of(&p.file_name().unwrap_or_default().to_string_lossy()) { Some(Part::Cut(base, _)) => has_ext(Path::new(base), x), Some(Part::Disk(_)) => x == "zip", None => has_ext(p, x) }
}

pub fn is_zip(p: &Path) -> bool { kind_is(p, "zip") }

pub(super) fn is_7z(p: &Path) -> bool { kind_is(p, "7z") }

/// The picture for a part of a split archive (.001 and .z01 say little themselves). None: not a part.
pub fn shown_ext(name: &str) -> Option<&'static str> {
    match part_of(name)? { Part::Cut(base, _) if !has_ext(Path::new(base), "zip") => Some("7z"), _ => Some("zip") }
}

/// The same for all parts of an archive.
fn set_key(p: &Path) -> String {
    let kind = if is_rar(p) { "rar" } else if is_zip(p) { "zip" } else if is_7z(p) { "7z" } else { return lower(p) };
    format!("{}\\{}.{kind}", p.parent().map(lower).unwrap_or_default(), stem(p).to_lowercase())
}

/// Are these all parts of one archive?
pub fn one_set(paths: &[PathBuf]) -> bool { paths.first().is_some_and(|f| { let k = set_key(f); paths.iter().all(|p| is_archive(p) && set_key(p) == k) }) }

/// The archive's name without its extension: the folder it is unpacked into.
pub fn stem(p: &Path) -> String {
    if is_rar(p) { return rar::stem(p); }
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    if let Some(Part::Cut(base, _)) = part_of(&name) { return stem(Path::new(base)); }
    match name.len().checked_sub(TAR_GZ.len()) {
        Some(n) if n > 0 && name.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(TAR_GZ)) => name[..n].to_string(),
        _ => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
    }
}

/// The archive `p` seems to lead into (or is), judged by the names alone: a folder can be called
/// "x.zip" too. Never touches the drive.
pub fn guess(p: &Path) -> Option<PathBuf> { archives(p).last().map(Path::to_path_buf) }

/// Parts of `p` that are named like an archive, the innermost first.
fn archives(p: &Path) -> impl Iterator<Item = &Path> { p.ancestors().filter(|a| a.file_name().is_some() && is_archive(a)) }

/// (archive file, path inside it) if `p` really leads into an archive. Asks the drive.
pub fn split(p: &Path) -> Option<(PathBuf, PathBuf)> {
    let a = archives(p).find(|a| a.is_file())?;
    Some((a.to_path_buf(), p.strip_prefix(a).ok()?.to_path_buf()))
}

/// Archives that were taken out of another archive to look into them: temp copy → where it came
/// from, and the archive it was in.
static NESTED: Mutex<Vec<(PathBuf, PathBuf, PathBuf)>> = Mutex::new(Vec::new());

pub fn set_origin(copy: PathBuf, from: PathBuf, outer: PathBuf) { lock(&NESTED).push((copy, from, outer)); }

pub fn origin(p: &Path) -> Option<PathBuf> { lock(&NESTED).iter().find(|n| n.0 == p).map(|n| n.1.clone()) }

/// The real folder an archive is in (for one inside another: where the outermost one is).
pub fn home(archive: &Path) -> PathBuf {
    let outer = lock(&NESTED).iter().find(|n| n.0 == archive).map(|n| n.2.clone());
    match outer { Some(o) => home(&o), None => archive.parent().map(Path::to_path_buf).unwrap_or_default() }
}

/// Is `p` this archive or something in it, or in an archive around it?
pub fn covers(archive: &Path, p: &Path) -> bool {
    if p.starts_with(archive) { return true; }
    let outer = lock(&NESTED).iter().find(|n| n.0 == archive).map(|n| n.2.clone());
    outer.is_some_and(|o| covers(&o, p))
}

// ---------------------------------------------------------------- passwords

/// Passwords typed since the start, so that every file of an archive doesn't ask again. Only in
/// memory: never written anywhere.
static PASSWORDS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// (All parts of an archive share one.)
pub fn password(archive: &Path) -> Option<String> { let k = set_key(archive); lock(&PASSWORDS).iter().find(|p| p.0 == k).map(|p| p.1.clone()) }

pub fn set_password(archive: &Path, pw: Option<String>) {
    let k = set_key(archive);
    let mut g = lock(&PASSWORDS);
    g.retain(|p| p.0 != k);
    if let Some(pw) = pw { g.push((k, pw)); }
}

// ---------------------------------------------------------------- table of contents

struct Node { name: Box<str>, dir: bool, size: u64, mtime: u64, children: Vec<u32> }

/// An archive's files and folders as a tree. Node 0 is the archive itself.
pub struct Index { nodes: Vec<Node>, find: HashMap<(u32, Box<str>), u32>, total: u64 }

impl Index {
    fn new() -> Index {
        Index { nodes: vec![Node { name: "".into(), dir: true, size: 0, mtime: 0, children: Vec::new() }], find: HashMap::new(), total: 0 }
    }

    fn add(&mut self, e: Listed) {
        // deeper than any Windows program could open: such names are only there to cause trouble
        if e.rel.components().count() > 64 || e.rel.as_os_str().len() > 2000 { return; }
        let parts: Vec<_> = e.rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let mut at = 0u32;
        for (i, name) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let key = (at, name.to_lowercase().into_boxed_str());
            let dir = !last || e.dir;
            at = match self.find.get(&key) {
                Some(&n) => {
                    // the same name twice: the later one wins, as when unpacking
                    let node = &mut self.nodes[n as usize];
                    if node.dir != dir { return; }
                    if last { (node.size, node.mtime) = (e.size, e.mtime); }
                    n
                }
                None => {
                    // folders often have no entry of their own
                    let n = self.nodes.len() as u32;
                    let (size, mtime) = if last { (if dir { 0 } else { e.size }, e.mtime) } else { (0, 0) };
                    self.nodes.push(Node { name: name.as_str().into(), dir, size, mtime, children: Vec::new() });
                    self.nodes[at as usize].children.push(n);
                    self.find.insert(key, n);
                    n
                }
            };
        }
        self.total = self.total.saturating_add(e.size);
    }

    fn get(&self, inner: &Path) -> Option<&Node> {
        let mut at = 0u32;
        for c in inner.components() {
            let Component::Normal(c) = c else { return None };
            at = *self.find.get(&(at, c.to_string_lossy().to_lowercase().into_boxed_str()))?;
        }
        self.nodes.get(at as usize)
    }
}

type Stamp = (u64, Option<SystemTime>);
type Cached = (PathBuf, Stamp, Arc<Index>);

/// The last few archives looked into, the newest last.
static CACHE: Mutex<Vec<Cached>> = Mutex::new(Vec::new());

/// Tells whether an archive changed.
pub fn stamp(archive: &Path) -> Option<Stamp> { std::fs::metadata(archive).ok().map(|m| (m.len(), m.modified().ok())) }

fn index(archive: &Path, cancel: &AtomicBool) -> Result<Arc<Index>, Fail> {
    let st = stamp(archive).ok_or("the archive can't be read.")?;
    if let Some(c) = lock(&CACHE).iter().find(|c| c.0 == archive && c.1 == st) { return Ok(c.2.clone()); }
    let mut ix = Index::new();
    if is_rar(archive) {
        rar::list(&rar::first_part(archive)?, password(archive).as_deref(), cancel, &mut |e| ix.add(e))?;
    } else if is_zip(archive) {
        zip::list(archive, &mut |e| ix.add(e)).map_err(|e| Fail::Text(e.to_string()))?;
    } else {
        unpack::list(archive, password(archive).as_deref(), cancel, &mut |e| ix.add(e))?;
    }
    let ix = Arc::new(ix);
    let mut g = lock(&CACHE);
    g.retain(|c| c.0 != archive);
    if g.len() >= 3 { g.remove(0); }
    g.push((archive.to_path_buf(), st, ix.clone()));
    Ok(ix)
}

/// What a folder inside an archive holds.
pub fn read_dir(archive: &Path, inner: &Path, dir_idx: u32, cancel: &AtomicBool) -> Result<Vec<Entry>, Fail> {
    let ix = index(archive, cancel)?;
    let node = ix.get(inner).filter(|n| n.dir).ok_or("this folder isn't in the archive (any more).")?;
    Ok(node.children.iter().map(|&i| {
        let n = &ix.nodes[i as usize];
        Entry::new(n.name.to_string(), if n.dir { ATTR_DIR } else { 0 }, n.size, n.mtime, dir_idx)
    }).collect())
}

// ---------------------------------------------------------------- unpack single files and folders

#[derive(Debug)]
pub struct Taken {
    /// Where the asked-for files and folders are now, in the order they were asked for.
    pub tops: Vec<PathBuf>,
    /// " (1 link left out)" or nothing.
    pub note: String,
}

/// Unpack `inner` (files and folders inside `archive`) into the existing folder `dest`. An empty
/// inner path stands for everything in the archive, straight into `dest`. Nothing that is already
/// in `dest` is overwritten: new files get a free name.
pub fn take(archive: &Path, inner: &[PathBuf], dest: &Path, prog: &Arc<Progress>) -> Result<Taken, Fail> {
    let ix = index(archive, &prog.cancel)?;
    let picked: HashSet<String> = inner.iter().map(|p| lower(p)).collect();
    let mut tops: Vec<PathBuf> = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    let mut places: HashMap<String, PathBuf> = HashMap::new();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for p in inner {
        let node = ix.get(p).ok_or_else(|| Fail::Text(format!("\"{}\" isn't in the archive any more.", p.display())))?;
        // search results can hold a folder and a file in it: the folder brings the file along
        if p.ancestors().skip(1).any(|a| !a.as_os_str().is_empty() && picked.contains(&lower(a))) { continue; }
        let top = if p.as_os_str().is_empty() { dest.to_path_buf() } else { free_name(dest, &node.name, node.dir, &mut used) };
        if node.dir { dirs.push(top.clone()); }
        places.insert(lower(p), top.clone());
        tops.push(top);
    }
    let route = |rel: &Path| rel.ancestors().find_map(|a| {
        let top = places.get(&lower(a))?;
        let rest = rel.strip_prefix(a).ok()?;
        Some(if rest.as_os_str().is_empty() { top.clone() } else { top.join(rest) })
    });
    let room = |need: u64| match rar::free_space(dest) { Some(free) if free < need => Err(rar::no_room(need, free)), _ => Ok(()) };
    let mut written: Vec<PathBuf> = Vec::new();
    let r = if is_rar(archive) {
        rar::take(archive, &route, &room, password(archive).as_deref(), prog, &mut written)
            .and_then(|rest| match rest.damaged() { Some(d) => Err(Fail::Text(d.replace(" and was left out.", if rest.more { ". Extract all gets the files that are still good." } else { "." }))), None => Ok(rest.left_out()) })
    } else if is_zip(archive) {
        zip::take(archive, &route, &room, prog, &mut written).map(|_| String::new())
    } else {
        unpack::take(archive, &route, dest, password(archive).as_deref(), prog, &mut written).map(unpack::left_out)
    };
    let r = r.and_then(|note| {
        for d in &dirs { std::fs::create_dir_all(d).map_err(|e| Fail::Text(e.to_string()))?; }
        // a link, or a name Windows can't use
        if let Some(t) = tops.iter().find(|t| !t.exists()) { return Err(Fail::Text(format!("\"{}\" can't be taken out of the archive.", t.file_name().unwrap_or_default().to_string_lossy()))); }
        Ok(note)
    });
    match r {
        Ok(note) => Ok(Taken { tops, note }),
        Err(e) => {
            // all or nothing: half a selection between the user's own files would be confusing
            for f in &written { let _ = std::fs::remove_file(f); }
            for d in dirs.iter().filter(|d| *d != dest) { rar::remove_empty(d); }
            Err(e)
        }
    }
}

/// "name", "name (2)" … whatever is free in `dir` and not in `used`.
fn free_name(dir: &Path, name: &str, is_dir: bool, used: &mut HashSet<String>) -> PathBuf {
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 && !is_dir => name.split_at(i), _ => (name, "") };
    let mut n = 1;
    loop {
        let p = dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        if !p.exists() && used.insert(lower(&p)) { return p; }
        n += 1;
    }
}

// ---------------------------------------------------------------- temp folders

/// This window's own temp folder. The open lock file tells other windows that it is in use.
struct Session { root: PathBuf, _lock: File, next: u32, keep: Vec<PathBuf> }

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn temp_base() -> PathBuf { std::env::temp_dir().join("GalaxyFiles") }

/// A new, empty folder for unpacked files. `keep`: a program runs from it, so it stays when the
/// window closes (and is cleared away another day).
pub fn temp(keep: bool) -> std::io::Result<PathBuf> {
    let mut g = lock(&SESSION);
    if g.is_none() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let root = temp_base().join(format!("s-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let _lock = std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0).open(root.join("lock"))?;
        *g = Some(Session { root, _lock, next: 1, keep: Vec::new() });
    }
    let s = g.as_mut().ok_or_else(|| std::io::Error::other("no temp folder"))?;
    let d = s.root.join(s.next.to_string());
    s.next += 1;
    std::fs::create_dir(&d)?;
    if keep { s.keep.push(d.clone()); }
    Ok(d)
}

fn is_temp(p: &Path) -> bool { p.starts_with(temp_base()) }

/// At the start: clear away what earlier windows left behind.
pub fn clean_old() {
    let _ = std::thread::Builder::new().name("cleanup".into()).spawn(|| {
        crate::power::background_thread();
        for e in std::fs::read_dir(temp_base()).into_iter().flatten().flatten() {
            if !e.file_name().to_string_lossy().starts_with("s-") { continue; }
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > Duration::from_secs(12 * 3600));
            // the lock can't be removed while its window is open
            let lock = e.path().join("lock");
            if old && (std::fs::remove_file(&lock).is_ok() || !lock.exists()) { wipe(&e.path()); }
        }
    });
}

/// When the window closes: remove the unpacked files, except those still on the clipboard, those
/// another app is only just opening, and folders a program was started from.
pub fn clean_exit(clipboard: &[PathBuf]) {
    let Some(s) = lock(&SESSION).take() else { return };
    let Session { root, _lock, keep, .. } = s;
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let p = e.path();
        let fresh = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|t| t < Duration::from_secs(60));
        if p.is_dir() && !fresh && !keep.contains(&p) && !clipboard.iter().any(|c| c.starts_with(&p)) { wipe(&p); }
    }
    drop(_lock);
    let _ = std::fs::remove_file(root.join("lock"));
    let _ = std::fs::remove_dir(&root); // only if nothing is left
}

/// Remove one of our temp folders. Read-only files too; links are removed, never followed.
pub fn wipe(dir: &Path) {
    if !is_temp(dir) { return; }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(t) = e.file_type() else { continue };
        let p = e.path();
        if t.is_dir() { wipe(&p); continue; }
        if std::fs::remove_file(&p).is_err() {
            set_read_only(&p, false);
            let _ = std::fs::remove_file(&p);
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Files opened from an archive are copies: read-only, so that nobody's changes get lost in a temp
/// folder (the other app asks where to save instead).
#[allow(clippy::permissions_set_readonly_false)]
pub fn set_read_only(p: &Path, on: bool) {
    if let Ok(m) = std::fs::metadata(p) { let mut r = m.permissions(); r.set_readonly(on); let _ = std::fs::set_permissions(p, r); }
}

/// Unpack one small file for the preview pane into a temp folder of its own (`wipe` it after use).
/// None: too big to do on every click, protected, damaged…
pub fn peek(archive: &Path, inner: &Path) -> Option<(PathBuf, PathBuf)> {
    const FILE: u64 = 24 << 20;
    const SOLID: u64 = 256 << 20;
    let prog = Arc::new(Progress::default());
    let ix = index(archive, &prog.cancel).ok()?;
    let node = ix.get(inner).filter(|n| !n.dir && n.size <= FILE)?;
    // all but .zip may have to be decoded from their start to get at one file
    if node.size == 0 || (!is_zip(archive) && ix.total > SOLID) { return None; }
    let dir = temp(false).ok()?;
    match take(archive, &[inner.to_path_buf()], &dir, &prog) {
        Ok(t) => Some((dir, t.tops.into_iter().next()?)),
        Err(_) => { wipe(&dir); None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(s: &str, dir: bool, size: u64) -> Listed { Listed { rel: PathBuf::from(s), dir, size, mtime: 5 } }

    #[test]
    fn archive_paths() {
        let d = std::env::temp_dir().join(format!("galaxy-files-arc-paths-{}", std::process::id()));
        std::fs::create_dir_all(d.join("folder.zip")).unwrap();
        std::fs::write(d.join("folder.zip/real.ZIP"), "x").unwrap();
        assert_eq!(guess(&d.join("folder.zip/real.ZIP/a")), Some(d.join("folder.zip")));
        assert_eq!(split(&d.join("folder.zip/real.ZIP/a/b")), Some((d.join("folder.zip/real.ZIP"), PathBuf::from(r"a\b"))));
        assert_eq!(split(&d.join("folder.zip/a")), None);
        assert_eq!(guess(Path::new(r"C:\x\y")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn index_tree() {
        let mut ix = Index::new();
        ix.add(listed(r"a\b\c.txt", false, 3));
        ix.add(listed(r"A\B", true, 0));
        ix.add(listed(r"a\b\C.TXT", false, 7)); // the same file again
        ix.add(listed(r"a\b\c.txt\below", false, 1)); // a file can't hold files
        ix.add(listed(&r"x\".repeat(5000), true, 0));
        assert_eq!(ix.nodes.len(), 4);
        assert_eq!(ix.get(Path::new(r"a\b\c.txt")).map(|n| n.size), Some(7));
        assert!(ix.get(Path::new(r"a\b\c.txt\below")).is_none());
        assert!(ix.get(Path::new(r"..\a")).is_none());
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("galaxy-files-arc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(a: &Path, inner: &str) -> Result<Vec<String>, Fail> {
        let mut v: Vec<String> = read_dir(a, Path::new(inner), 0, &AtomicBool::new(false))?.iter().map(|e| format!("{}{}", e.name, if e.is_dir() { "/" } else { "" })).collect();
        v.sort();
        Ok(v)
    }

    fn get(a: &Path, inner: &[&str], to: &Path) -> Result<Vec<String>, Fail> {
        let inner: Vec<PathBuf> = inner.iter().map(PathBuf::from).collect();
        take(a, &inner, to, &Arc::new(Progress::default())).map(|t| t.tops.iter().map(|p| p.strip_prefix(to).unwrap().display().to_string()).collect())
    }

    #[test]
    fn zip_browse_and_take() {
        let d = dir("zip");
        std::fs::create_dir_all(d.join("in/sub/leer")).unwrap();
        std::fs::write(d.join("in/größe.txt"), "g").unwrap();
        std::fs::write(d.join("in/sub/n.txt"), "0123456789".repeat(9000)).unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_720_000_000); // summer time
        File::options().write(true).open(d.join("in/größe.txt")).unwrap().set_modified(old).unwrap();
        let a = d.join("a.zip");
        zip::create(&[d.join("in")], &a, &Arc::new(Progress::default())).unwrap();
        assert_eq!(names(&a, "").unwrap(), ["in/"]);
        assert_eq!(names(&a, "in").unwrap(), ["größe.txt", "sub/"]);
        assert_eq!(names(&a, r"IN\SUB").unwrap(), ["leer/", "n.txt"]);
        assert!(names(&a, "nope").is_err());
        assert!(names(&a, r"in\größe.txt").is_err());
        let out = d.join("out");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("größe.txt"), "mine").unwrap();
        // a taken name gets a number, the file in the picked folder comes with the folder
        assert_eq!(get(&a, &[r"in\größe.txt", r"in\sub", r"in\sub\n.txt"], &out).unwrap(), ["größe (2).txt", "sub"]);
        assert_eq!(std::fs::read_to_string(out.join("größe.txt")).unwrap(), "mine");
        assert_eq!(std::fs::metadata(out.join("größe (2).txt")).unwrap().modified().unwrap(), old);
        assert!(out.join("sub/leer").is_dir());
        assert_eq!(std::fs::read(out.join("sub/n.txt")).unwrap(), std::fs::read(d.join("in/sub/n.txt")).unwrap());
        // everything
        let all = d.join("all");
        std::fs::create_dir(&all).unwrap();
        get(&a, &[""], &all).unwrap();
        assert!(all.join("in/sub/n.txt").is_file());
        // a damaged file leaves nothing behind
        let mut b = std::fs::read(&a).unwrap();
        let at = b.windows(5).position(|w| w == b"n.txt").unwrap() + 40;
        b[at] ^= 0x55;
        let bad = d.join("bad.zip");
        std::fs::write(&bad, b).unwrap();
        let none = d.join("none");
        std::fs::create_dir(&none).unwrap();
        println!("{:?}", get(&bad, &[r"in\sub"], &none).unwrap_err());
        assert_eq!(std::fs::read_dir(&none).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The .rar samples of a test run (see rar.rs): GALAXY_RAR_SAMPLES=<folder>.
    #[test]
    fn rar_browse_and_take() {
        let Some(s) = std::env::var_os("GALAXY_RAR_SAMPLES").map(PathBuf::from) else { return };
        let d = dir("rar");
        for (name, pw) in [("plain", None), ("solid", None), ("pw", Some("secret")), ("hpw", Some("geheim-ü")), ("vol.part1", None), ("vol.part3", None), ("volpw.part2", Some("secret")), ("links", None)] {
            let a = s.join(format!("{name}.rar"));
            let to = d.join(name);
            std::fs::create_dir(&to).unwrap();
            if let Some(pw) = pw {
                assert_eq!(get(&a, &[r"src\sub\numbers.txt"], &to).unwrap_err(), Fail::Password { wrong: false }, "{name}");
                set_password(&a, Some("nope".into()));
                assert_eq!(get(&a, &[r"src\sub\numbers.txt"], &to).unwrap_err(), Fail::Password { wrong: true }, "{name}");
                assert_eq!(std::fs::read_dir(&to).unwrap().count(), 0, "{name}");
                set_password(&a, Some(pw.into()));
            }
            println!("{name}: {:?} {:?}", names(&a, "").unwrap(), names(&a, "src").unwrap());
            // hard links and copies whose original isn't asked for, files after skipped ones
            for f in [r"src\hard.txt", r"src\sub\copy.txt", r"src\sub\ü\größe 日本.txt", r"src\big.bin", r"src\sub\numbers.txt"] {
                let got = get(&a, &[f], &to).unwrap_or_else(|e| panic!("{name}: {f}: {e:?}"));
                assert!(std::fs::read(to.join(&got[0])).unwrap() == std::fs::read(s.join(f)).unwrap(), "{name}: {f}");
            }
            get(&a, &[r"src\sub", r"src\leer"], &to).unwrap();
            assert!(std::fs::read(to.join(r"sub\ü\größe 日本.txt")).unwrap() == std::fs::read(s.join(r"src\sub\ü\größe 日本.txt")).unwrap());
            assert!(to.join("leer").is_dir());
        }
        // hostile and damaged ones: nothing may land outside the folder
        let cage = d.join("cage/a/b");
        std::fs::create_dir_all(&cage).unwrap();
        for name in ["evil", "huge", "lies", "dmg-data", "dmg-cut", "dmg-empty", "dmg-text", "dmg-solid", "novol/vol.part1", "nofirst/vol.part2"] {
            let to = cage.join(name.replace('/', "-"));
            std::fs::create_dir(&to).unwrap();
            let a = s.join(format!("{name}.rar"));
            println!("{name}: {:?} -> {:?}", names(&a, ""), get(&a, &[""], &to));
        }
        assert_eq!(std::fs::read_dir(d.join("cage")).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(d.join("cage/a")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Randomly damaged archives, listed and unpacked: no crash, no hang.
    #[test]
    fn archive_fuzz() {
        let d = dir("fuzz");
        std::fs::create_dir_all(d.join("in/x/y")).unwrap();
        std::fs::write(d.join("in/x/a.txt"), "hello ".repeat(300)).unwrap();
        std::fs::write(d.join("in/x/y/b.jpg"), [9u8; 700]).unwrap();
        zip::create(&[d.join("in")], &d.join("ok.zip"), &Arc::new(Progress::default())).unwrap();
        let good = std::fs::read(d.join("ok.zip")).unwrap();
        let (mut x, mut ok, mut bad) = (7u64, 0, 0);
        let mut rnd = move || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as usize };
        std::fs::create_dir(d.join("cage")).unwrap();
        for n in 0..3000 {
            let mut b = good.clone();
            for _ in 0..1 + rnd() % 4 { let i = rnd() % b.len(); b[i] = rnd() as u8; }
            if n % 5 == 0 { b.truncate(rnd() % good.len()); }
            let a = d.join(format!("cage/f{n}.zip"));
            std::fs::write(&a, b).unwrap();
            let to = d.join("cage/to");
            std::fs::create_dir_all(&to).unwrap();
            if names(&a, "").is_ok() && get(&a, &[""], &to).is_ok() { ok += 1; } else { bad += 1; }
            std::fs::remove_file(&a).unwrap();
            std::fs::remove_dir_all(&to).unwrap();
        }
        println!("{ok} unpacked, {bad} refused");
        assert_eq!(std::fs::read_dir(d.join("cage")).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn temp_folders() {
        let a = temp(false).unwrap();
        std::fs::write(a.join("f.txt"), "x").unwrap();
        set_read_only(&a.join("f.txt"), true);
        wipe(&a);
        assert!(!a.exists());
        // nothing outside our own temp folder
        let d = dir("wipe");
        wipe(&d);
        assert!(d.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
