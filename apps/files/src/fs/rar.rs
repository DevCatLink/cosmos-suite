//! RAR archives. Unpacking uses RARLAB's own UnRAR code (vendor/unrar, RAR 1.5 to 7), but only to
//! decode: it hands over names and data, and this file creates the files, with the same path check
//! as for ZIP. An archive can't write outside the target folder, whatever its names or links say.
//! Packing uses an installed WinRAR; without one rar_pack.rs does it, which has nothing to do with
//! UnRAR's code.
//!
//! UnRAR source code may be used in any software to handle RAR archives without limitations free
//! of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR
//! compression algorithm, which is proprietary. Distribution of modified UnRAR source code in
//! separate form or as a part of other software is permitted, provided that full text of this
//! paragraph, starting from "UnRAR source code" words, is included in license, or in documentation
//! if license is not available, and in source code comments of resulting package.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsString, c_void};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use super::archive::{Listed, Route};
use super::zip::{Progress, collect, safe_rel};

/// Why a job ended without a result.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// The archive needs a password (`wrong`: the one given didn't fit).
    Password { wrong: bool },
    Text(String),
}

impl From<String> for Fail { fn from(s: String) -> Fail { Fail::Text(s) } }
impl From<&str> for Fail { fn from(s: &str) -> Fail { Fail::Text(s.into()) } }

// ---------------------------------------------------------------- UnRAR (vendor/rar_shim.cpp)

const NAME: usize = 4096;

#[repr(C)]
struct RawEntry { size: u64, mtime: u64, flags: u32, redir: u32, name: [u16; NAME], target: [u16; NAME] }

type Callback = extern "C" fn(u32, isize, isize, isize) -> i32;

unsafe extern "C" {
    fn gf_rar_open(path: *const u16, extract: i32, cb: Callback, user: isize, flags: *mut u32, err: *mut i32) -> *mut c_void;
    fn gf_rar_next(h: *mut c_void, e: *mut RawEntry) -> i32;
    fn gf_rar_decode(h: *mut c_void) -> i32;
    fn gf_rar_skip(h: *mut c_void) -> i32;
    fn gf_rar_close(h: *mut c_void);
}

const END: i32 = 10;
const NO_MEMORY: i32 = 11;
const BAD_DATA: i32 = 12;
const BAD_ARCHIVE: i32 = 13;
const UNKNOWN_FORMAT: i32 = 14;
const OPEN_FAILED: i32 = 15;
const READ_FAILED: i32 = 18;
const MISSING_PASSWORD: i32 = 22;
const BAD_PASSWORD: i32 = 24;
const LARGE_DICT: i32 = 25;

const SPLIT_BEFORE: u32 = 1;
const ENCRYPTED: u32 = 4;
const SOLID: u32 = 0x10;
const DIRECTORY: u32 = 0x20;
const HARD_LINK: u32 = 4;
const FILE_COPY: u32 = 5;

/// What the callback works on. Reached only through the raw pointer while UnRAR runs.
struct State {
    prog: Arc<Progress>,
    password: Option<Vec<u16>>,
    /// UnRAR asked for the password.
    asked: bool,
    out: Option<BufWriter<File>>,
    /// Bytes the current entry may still write (alternate streams that follow it are dropped).
    left: u64,
    write_error: Option<std::io::Error>,
    /// The next part of a multi-part archive that isn't there.
    missing: Option<String>,
    max_dict_kb: u64,
    big_dict_kb: Option<u64>,
}

extern "C" fn callback(msg: u32, user: isize, p1: isize, p2: isize) -> i32 {
    // SAFETY: `user` is the State that Archive owns, and nothing else touches it during the call
    let s = unsafe { &mut *(user as *mut State) };
    if s.prog.cancel.load(Ordering::Relaxed) { return -1; }
    match msg {
        // unpacked data: p1 = address, p2 = length
        1 => {
            let n = (p2.max(0) as u64).min(s.left) as usize;
            if let Some(w) = s.out.as_mut().filter(|_| n > 0) {
                // SAFETY: UnRAR passes a valid buffer of p2 bytes
                if let Err(e) = w.write_all(unsafe { std::slice::from_raw_parts(p1 as *const u8, n) }) { s.write_error = Some(e); return -1; }
                s.left -= n as u64;
                s.prog.done.fetch_add(n as u64, Ordering::Relaxed);
            }
            1
        }
        // password wanted: p1 = UTF-16 buffer, p2 = its length
        4 => {
            s.asked = true;
            let Some(pw) = &s.password else { return -1 };
            if p2 < 1 { return -1; }
            let n = pw.len().min(p2 as usize - 1);
            // SAFETY: the buffer holds p2 characters, n + 1 are written
            unsafe {
                std::ptr::copy_nonoverlapping(pw.as_ptr(), p1 as *mut u16, n);
                *(p1 as *mut u16).add(n) = 0;
            }
            1
        }
        // next part: p1 = its path, p2 = 0 when it is missing, 1 when it was opened
        3 if p2 == 0 => {
            let p = unsafe { windows::core::PCWSTR(p1 as *const u16).to_string() }.unwrap_or_default();
            s.missing = Some(Path::new(&p).file_name().unwrap_or_default().to_string_lossy().into_owned());
            -1
        }
        0 if p2 == 0 => -1,
        2 => -1,
        // the archive needs more memory than UnRAR's usual limit: p1 = KB
        5 => if p1 as u64 <= s.max_dict_kb { 1 } else { s.big_dict_kb = Some(p1 as u64); -1 },
        _ => 1,
    }
}

struct Entry { name: String, target: String, size: u64, mtime: u64, flags: u32, redir: u32 }

/// UnRAR keeps its error state in global variables, so only one archive is open at a time.
static UNRAR: Mutex<()> = Mutex::new(());

struct Archive { h: *mut c_void, st: *mut State, raw: Box<RawEntry>, _turn: MutexGuard<'static, ()> }

impl Drop for Archive {
    fn drop(&mut self) {
        // SAFETY: both pointers were made in open() and are used nowhere else
        unsafe { gf_rar_close(self.h); drop(Box::from_raw(self.st)); }
    }
}

impl Archive {
    fn open(path: &Path, extract: bool, password: Option<&str>, prog: &Arc<Progress>) -> Result<Archive, Fail> {
        Self::open_in_turn(UNRAR.lock().unwrap_or_else(|e| e.into_inner()), path, extract, password, prog)
    }

    fn open_in_turn(turn: MutexGuard<'static, ()>, path: &Path, extract: bool, password: Option<&str>, prog: &Arc<Progress>) -> Result<Archive, Fail> {
        let w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let st = Box::into_raw(Box::new(State {
            prog: prog.clone(), password: password.map(|p| p.encode_utf16().collect()), asked: false, out: None, left: 0,
            write_error: None, missing: None, max_dict_kb: memory() / 2 / 1024, big_dict_kb: None,
        }));
        let (mut flags, mut err) = (0, 0);
        // SAFETY: a NUL-terminated path, and State outlives the handle
        let h = unsafe { gf_rar_open(w.as_ptr(), extract as i32, callback, st as isize, &mut flags, &mut err) };
        if h.is_null() {
            let st = unsafe { Box::from_raw(st) };
            return Err(explain(&st, err, true));
        }
        // SAFETY: plain numbers, all zeros is valid
        Ok(Archive { h, st, raw: unsafe { Box::<RawEntry>::new_zeroed().assume_init() }, _turn: turn })
    }

    fn state(&mut self) -> &mut State { unsafe { &mut *self.st } }

    /// The next file or folder, None at the end.
    fn next(&mut self) -> Result<Option<Entry>, Fail> {
        match unsafe { gf_rar_next(self.h, &mut *self.raw) } {
            0 => {
                let text = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]);
                let r = &self.raw;
                Ok(Some(Entry { name: text(&r.name), target: text(&r.target), size: r.size, mtime: r.mtime, flags: r.flags, redir: r.redir }))
            }
            END => Ok(None),
            e => Err(explain(self.state(), e, true)),
        }
    }

    fn skip(&mut self) -> Result<(), Fail> {
        match unsafe { gf_rar_skip(self.h) } { 0 => Ok(()), e => Err(explain(self.state(), e, false)) }
    }

    /// Decode the current entry into `out` (None: only to get past it). The raw UnRAR result.
    fn decode(&mut self, out: Option<File>, size: u64) -> i32 {
        let s = self.state();
        s.left = if out.is_some() { size } else { 0 };
        s.out = out.map(|f| BufWriter::with_capacity(1 << 20, f));
        unsafe { gf_rar_decode(self.h) }
    }
}

/// UnRAR's error number in plain words. `header`: it came up while reading names, not data.
fn explain(s: &State, code: i32, header: bool) -> Fail {
    if s.prog.cancel.load(Ordering::Relaxed) { return "Cancelled".into(); }
    if let Some(e) = &s.write_error { return format!("{e}").into(); }
    if s.asked && s.password.is_none() { return Fail::Password { wrong: false }; }
    if let Some(m) = &s.missing { return format!("the part \"{m}\" is missing. All parts have to be in the same folder.").into(); }
    match code {
        MISSING_PASSWORD => Fail::Password { wrong: false },
        BAD_PASSWORD => Fail::Password { wrong: true },
        // older archives with hidden names have no password check: a wrong one just reads as garbage
        BAD_DATA | BAD_ARCHIVE if header && s.asked => Fail::Password { wrong: true },
        BAD_DATA => "the archive is damaged.".into(),
        BAD_ARCHIVE => "this isn't a RAR file, or it is damaged.".into(),
        UNKNOWN_FORMAT => "the archive was made by a newer RAR version.".into(),
        OPEN_FAILED | READ_FAILED => "the archive can't be read.".into(),
        NO_MEMORY => "there isn't enough memory for this archive.".into(),
        LARGE_DICT => match s.big_dict_kb {
            Some(kb) => format!("this archive needs {} of memory to unpack, too much for this PC.", super::size_label(kb.saturating_mul(1024))).into(),
            None => "this archive needs too much memory to unpack.".into(),
        },
        c => format!("the archive can't be unpacked (UnRAR error {c}).").into(),
    }
}

/// The PC's memory in bytes.
pub(super) fn memory() -> u64 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { m.ullTotalPhys } else { 4 << 30 }
}

pub(super) fn free_space(dir: &Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&super::long_path(dir), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

// ---------------------------------------------------------------- multi-part names

/// "film.part02.rar" → ("film", "02")
fn part_of(path: &Path) -> Option<(String, String)> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let stem = &name[..name.rfind('.')?];
    let dot = stem.rfind('.')?;
    let ext = &stem[dot + 1..];
    if !ext.get(..4)?.eq_ignore_ascii_case("part") { return None; }
    let digits = &ext[4..];
    (dot > 0 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| (stem[..dot].to_string(), digits.to_string()))
}

/// What the archive is called without ".rar" and ".partN": the name of the folder to unpack into.
pub fn stem(path: &Path) -> String {
    part_of(path).map(|p| p.0).unwrap_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

/// Unpacking always starts with the first part, whichever one was picked.
pub(super) fn first_part(path: &Path) -> Result<PathBuf, Fail> {
    let Some((base, digits)) = part_of(path) else { return Ok(path.to_path_buf()) };
    if digits.trim_start_matches('0') == "1" { return Ok(path.to_path_buf()); }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // same spelling as the picked part: "base." + "part" + digits + ".rar"
    let (word, ext) = (&name[base.len()..base.len() + 5], &name[base.len() + 5 + digits.len()..]);
    let first = format!("{base}{word}{:0>w$}{ext}", 1, w = digits.len());
    let p = path.with_file_name(&first);
    if p.exists() { Ok(p) } else { Err(format!("the first part \"{first}\" is missing. All parts have to be in the same folder.").into()) }
}

// ---------------------------------------------------------------- unpack

/// Unpack `rar` into the new folder `dest`. Ok = the sentence for the user.
pub fn extract(rar: &Path, dest: &Path, password: Option<&str>, prog: &Arc<Progress>) -> Result<String, Fail> {
    let room = |total: u64| match dest.parent().and_then(free_space) {
        Some(free) if free < total => Err(no_room(total, free)),
        _ => std::fs::create_dir_all(dest).map_err(|e| Fail::Text(format!("{e}"))),
    };
    let mut written: Vec<PathBuf> = Vec::new();
    let r = take(rar, &|rel| Some(dest.join(rel)), &room, password, prog, &mut written);
    if matches!(r, Err(Fail::Password { .. })) {
        // the job starts over with another password: leave nothing behind
        for f in &written { let _ = std::fs::remove_file(f); }
    }
    let folder = dest.file_name().unwrap_or_default().to_string_lossy();
    let r = r.and_then(|got| match got.damaged() {
        Some(d) => Err(format!("{d} {} went to {folder}.", files(written.len())).into()),
        None => Ok(format!("Extracted {} to {folder}{}", files(written.len()), got.left_out())),
    });
    if r.is_err() { remove_empty(dest); }
    r
}

pub(super) fn no_room(total: u64, free: u64) -> Fail {
    format!("it needs {}, but only {} are free on this drive.", super::size_label(total), super::size_label(free)).into()
}

/// What didn't come out of an archive, although the job is done.
#[derive(Default)]
pub(super) struct Rest { pub links: u32, pub damaged: Vec<String>, /** other files came out fine */ pub more: bool }

impl Rest {
    pub fn damaged(&self) -> Option<String> {
        let more = if self.damaged.len() > 1 { format!(" and {} more", self.damaged.len() - 1) } else { String::new() };
        self.damaged.first().map(|d| format!("{d}{more} is damaged and was left out."))
    }
    pub fn left_out(&self) -> String { match self.links { 0 => String::new(), 1 => " (1 link left out)".into(), l => format!(" ({l} links left out)") } }
}

/// What the names say before anything is unpacked.
#[derive(Default)]
struct Plan {
    /// Bytes to decode, and bytes that end up on the drive.
    total: u64,
    size: u64,
    encrypted: bool,
    /// The last entry that is needed; the rest of the archive isn't read.
    last: usize,
    solid: bool,
    /// Wanted hard links and copies whose direct original isn't wanted: file with the data → their places.
    stand_in: HashMap<PathBuf, Vec<PathBuf>>,
}

fn plan(rar: &Path, route: Route, password: Option<&str>, prog: &Arc<Progress>) -> Result<Plan, Fail> {
    let mut p = Plan::default();
    let mut locked_files: HashSet<PathBuf> = HashSet::new();
    let mut points_to: HashMap<PathBuf, PathBuf> = HashMap::new();
    let (mut sum, mut i) = (0u64, 0);
    let mut a = Archive::open(rar, false, password, prog)?;
    while let Some(e) = a.next()? {
        if i == 0 && e.flags & SPLIT_BEFORE != 0 { return Err("this is a later part of a bigger archive. Unpack the first part instead.".into()); }
        let size = if e.flags & SPLIT_BEFORE == 0 && e.size < i64::MAX as u64 { e.size } else { 0 };
        let (rel, locked) = (safe_rel(e.name.as_bytes()), e.flags & ENCRYPTED != 0);
        // how UnRAR counts when it unpacks: a file that goes on in the next part is one entry
        if e.flags & SPLIT_BEFORE == 0 { i += 1; }
        sum = sum.saturating_add(size);
        p.solid |= e.flags & SOLID != 0;
        let repeats = (e.redir == HARD_LINK || e.redir == FILE_COPY).then(|| safe_rel(e.target.as_bytes())).flatten();
        if let Some(out) = rel.as_ref().and_then(|r| route(r)) {
            p.size = p.size.saturating_add(size);
            p.encrypted |= locked;
            p.last = i;
            p.total = sum;
            if let Some(mut t) = repeats.clone().filter(|t| route(t).is_none()) {
                // the data comes earlier in the archive, maybe by way of other links
                for _ in 0..64 { match points_to.get(&t) { Some(n) => t = n.clone(), None => break } }
                p.encrypted |= locked_files.contains(&t);
                p.stand_in.entry(t).or_default().push(out);
            }
        }
        if let Some(r) = rel {
            if locked { locked_files.insert(r.clone()); }
            if let Some(t) = repeats { points_to.insert(r, t); }
        }
        a.skip()?;
    }
    // only solid archives have to be decoded from the start
    if !p.solid { p.total = p.size; }
    Ok(p)
}

/// Unpack what `route` gives a place (None = not wanted). `room` is asked with the size first.
pub(super) fn take(rar: &Path, route: Route, room: &dyn Fn(u64) -> Result<(), Fail>, password: Option<&str>, prog: &Arc<Progress>, written: &mut Vec<PathBuf>) -> Result<Rest, Fail> {
    let rar = first_part(rar)?;
    // read all names first: sizes, a missing part or password shows before anything is written
    let plan = plan(&rar, route, password, prog)?;
    if plan.encrypted && password.is_none() { return Err(Fail::Password { wrong: false }); }
    room(plan.size)?;
    prog.total.store(plan.total.max(1), Ordering::Relaxed);

    let io = |e: std::io::Error| Fail::Text(format!("{e}"));
    let zone = zone_of(&rar);
    let mut a = Archive::open(&rar, true, password, prog)?;
    let mut made: HashSet<PathBuf> = HashSet::new();
    let mut rest = Rest::default();
    for _ in 0..plan.last {
        let Some(e) = a.next()? else { break };
        if prog.cancel.load(Ordering::Relaxed) { return Err("Cancelled".into()); }
        let rel = safe_rel(e.name.as_bytes());
        let is_dir = e.flags & DIRECTORY != 0;
        let mut out = rel.as_ref().and_then(|r| route(r));
        let mut copies = rel.as_ref().filter(|_| !is_dir && e.redir == 0).and_then(|r| plan.stand_in.get(r)).cloned().unwrap_or_default();
        if out.is_none() && !copies.is_empty() { out = Some(copies.remove(0)); }
        if rel.is_some() && out.is_none() {
            let code = unsafe { gf_rar_skip(a.h) };
            if !matches!(code, 0 | BAD_DATA) || prog.cancel.load(Ordering::Relaxed) { return Err(explain(a.state(), code, false)); }
            if plan.solid { prog.done.fetch_add(e.size, Ordering::Relaxed); }
            continue;
        }
        // hard links and copies repeat a file that came earlier in the archive
        if e.redir == HARD_LINK || e.redir == FILE_COPY {
            let from = safe_rel(e.target.as_bytes()).and_then(|r| route(&r)).filter(|f| made.contains(f));
            a.decode(None, 0);
            match (from, out) {
                (_, Some(out)) if made.contains(&out) => {}
                (Some(from), Some(out)) if from != out => {
                    let n = repeat(&from, &out).map_err(io)?;
                    prog.done.fetch_add(n.min(e.size), Ordering::Relaxed);
                    if made.insert(out.clone()) { written.push(out); }
                }
                _ => rest.links += 1,
            }
            continue;
        }
        if is_dir || e.redir != 0 || out.is_none() {
            // folders, and what is left out: symbolic links, junctions, names that lead elsewhere
            if let (true, 0, Some(out)) = (is_dir, e.redir, &out) { std::fs::create_dir_all(out).map_err(io)?; } else { rest.links += 1; }
            let code = a.decode(None, 0);
            if !matches!(code, 0 | BAD_DATA) { return Err(explain(a.state(), code, false)); }
            continue;
        }
        let (Some(out), Some(rel)) = (out, rel) else { continue };
        if let Some(d) = out.parent() { std::fs::create_dir_all(d).map_err(io)?; }
        let f = File::create(&out).map_err(|x| Fail::Text(format!("{} can't be written: {x}", rel.display())))?;
        if made.insert(out.clone()) { written.push(out.clone()); }
        let code = a.decode(Some(f), e.size);
        let s = a.state();
        let file = s.out.take().and_then(|w| w.into_inner().map_err(|x| s.write_error = Some(x.into_error())).ok());
        if code == 0 && s.write_error.is_none() {
            if let Some(f) = file { finish(&f, &out, e.mtime, zone); }
            for c in &copies {
                repeat(&out, c).map_err(io)?;
                if made.insert(c.clone()) { written.push(c.clone()); }
            }
            continue;
        }
        // incomplete: don't leave it looking like a good file
        drop(file);
        let _ = std::fs::remove_file(&out);
        written.retain(|w| *w != out);
        made.remove(&out);
        if code != BAD_DATA || s.write_error.is_some() || prog.cancel.load(Ordering::Relaxed) { return Err(explain(s, code, false)); }
        // RAR 4 has no password check: a wrong one shows as bad data from the first file on
        if e.flags & ENCRYPTED != 0 && written.is_empty() { return Err(Fail::Password { wrong: true }); }
        rest.damaged.push(rel.display().to_string());
    }
    rest.more = !written.is_empty();
    Ok(rest)
}

fn repeat(from: &Path, to: &Path) -> std::io::Result<u64> {
    if let Some(d) = to.parent() { std::fs::create_dir_all(d)?; }
    std::fs::copy(from, to)
}

/// The table of contents for browsing: every file and folder goes to `each`, links are left out.
/// `rar` is the first part.
pub(super) fn list(rar: &Path, password: Option<&str>, cancel: &AtomicBool, each: &mut dyn FnMut(Listed)) -> Result<(), Fail> {
    // someone is waiting in front of the window: don't wait for a long unpacking job
    let t = std::time::Instant::now();
    let turn = loop {
        match UNRAR.try_lock() {
            Ok(g) => break g,
            Err(std::sync::TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(_) if cancel.load(Ordering::Relaxed) => return Err("Cancelled".into()),
            Err(_) if t.elapsed() > Duration::from_secs(3) => return Err("another .rar file is being unpacked right now. Try again when that is finished.".into()),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let mut a = Archive::open_in_turn(turn, rar, false, password, &Arc::new(Progress::default()))?;
    let mut first = true;
    while let Some(e) = a.next()? {
        if cancel.load(Ordering::Relaxed) { return Err("Cancelled".into()); }
        if std::mem::take(&mut first) && e.flags & SPLIT_BEFORE != 0 { return Err("this is a later part of a bigger archive. Open the first part instead.".into()); }
        if e.flags & SPLIT_BEFORE == 0 && matches!(e.redir, 0 | HARD_LINK | FILE_COPY) {
            if let Some(rel) = safe_rel(e.name.as_bytes()) {
                let size = if e.size < i64::MAX as u64 { e.size } else { 0 };
                each(Listed { rel, dir: e.flags & DIRECTORY != 0, size, mtime: e.mtime });
            }
        }
        a.skip()?;
    }
    Ok(())
}

pub(super) fn files(n: usize) -> String { format!("{n} file{}", if n == 1 { "" } else { "s" }) }

/// Give a finished file its date and, if the archive came from the internet, Windows' mark for it.
pub(super) fn finish(f: &File, path: &Path, mtime: u64, zone: Option<u8>) {
    if let Some(z) = zone { let _ = std::fs::write(stream(path), format!("[ZoneTransfer]\r\nZoneId={z}\r\n")); }
    const UNIX: u64 = 116_444_736_000_000_000; // 1601 → 1970 in 100 ns steps
    if let Some(t) = mtime.checked_sub(UNIX).and_then(|t| SystemTime::UNIX_EPOCH.checked_add(Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100))) {
        let _ = f.set_modified(t);
    }
}

fn stream(p: &Path) -> OsString { let mut s = p.as_os_str().to_os_string(); s.push(":Zone.Identifier"); s }

/// The internet mark of a downloaded file (SmartScreen and Office's Protected View look at it).
pub(super) fn zone_of(p: &Path) -> Option<u8> {
    let s = std::fs::read(stream(p)).ok()?;
    let s = String::from_utf8_lossy(&s).into_owned();
    s.lines().find_map(|l| l.trim().strip_prefix("ZoneId=")?.trim().parse().ok()).filter(|z| (3..=4).contains(z))
}

/// Remove `dir` and the folders in it as far as they are empty (remove_dir refuses all others).
pub(super) fn remove_empty(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() { if e.file_type().is_ok_and(|t| t.is_dir()) { remove_empty(&e.path()); } }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Read a finished archive back completely: every checksum has to fit, with `count` entries of
/// `total` bytes in all.
pub(super) fn check(rar: &Path, count: usize, total: u64, prog: &Arc<Progress>) -> Result<(), Fail> {
    let (mut n, mut size) = (0, 0u64);
    let mut a = Archive::open(rar, true, None, prog)?;
    while let Some(e) = a.next()? {
        match a.decode(None, e.size) { 0 => {} c => return Err(explain(a.state(), c, false)) }
        n += 1;
        size += e.size;
    }
    if (n, size) != (count, total) { return Err("the finished archive isn't complete. Did the files change meanwhile?".into()); }
    Ok(())
}

// ---------------------------------------------------------------- pack (WinRAR's own rar.exe)

/// WinRAR's command-line program, if WinRAR is installed. Only from places that need admin rights
/// to change: the machine-wide registry entry and the Program Files folders.
pub fn packer() -> Option<PathBuf> {
    let from_registry = ["exe64", "exe32"].into_iter().filter_map(|v| {
        use windows::Win32::System::Registry::*;
        use windows::core::HSTRING;
        let mut buf = [0u16; 1024];
        let mut len = size_of_val(&buf) as u32;
        unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(r"SOFTWARE\WinRAR"), &HSTRING::from(v), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).ok().ok()?;
        }
        let exe = String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]);
        Path::new(&exe).parent().map(|d| d.join("Rar.exe"))
    });
    let from_folders = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].into_iter()
        .filter_map(std::env::var_os).map(|d| PathBuf::from(d).join(r"WinRAR\Rar.exe"));
    from_registry.chain(from_folders).find(|p| p.is_absolute() && p.is_file())
}

/// Pack `sources` into the new archive `dest` with `rar` (from `packer`).
pub fn create(rar: &Path, sources: &[PathBuf], dest: &Path, prog: &Arc<Progress>) -> Result<String, Fail> {
    let mut names = HashSet::new();
    if let Some(s) = sources.iter().find(|s| !names.insert(s.file_name().unwrap_or_default().to_string_lossy().to_lowercase())) {
        return Err(format!("two of the items are called \"{}\". In a RAR one would replace the other.", s.file_name().unwrap_or_default().to_string_lossy()).into());
    }
    // (WinRAR itself says when it couldn't read something)
    let total: u64 = collect(sources, &mut Vec::new()).iter().filter(|f| !f.2).filter_map(|f| std::fs::metadata(&f.0).ok()).map(|m| m.len()).sum();
    prog.total.store(total.max(1), Ordering::Relaxed);
    // the names go in a list file: no limit on their number, and none can be taken for a switch
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let list = std::env::temp_dir().join(format!("galaxy-files-{}-{stamp}.lst", std::process::id()));
    let r = run_rar(rar, sources, &list, dest, total, prog);
    let _ = std::fs::remove_file(&list);
    // `dest` was a free name when the job began, so what is there now is our own half archive
    if r.is_err() { let _ = std::fs::remove_file(dest); }
    r
}

fn run_rar(rar: &Path, sources: &[PathBuf], list: &Path, dest: &Path, total: u64, prog: &Arc<Progress>) -> Result<String, Fail> {
    let mut names = vec![0xFEFFu16];
    for s in sources { names.extend(s.as_os_str().encode_wide()); names.extend([13, 10]); }
    let bytes: Vec<u8> = names.iter().flat_map(|c| c.to_le_bytes()).collect();
    File::options().write(true).create_new(true).open(list).and_then(|mut f| f.write_all(&bytes)).map_err(|e| Fail::Text(format!("{e}")))?;
    let mut at = OsString::from("@");
    at.push(list);
    const NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL: u32 = 0x4000;
    // -cfg- ignore the user's rar.ini, -ep1 names relative to the folder, -idcdn print only the
    // percentage, -scul the list is UTF-16, -y never wait for an answer
    let mut child = Command::new(rar).args(["a", "-cfg-", "-ep1", "-idcdn", "-scul", "-y", "--"]).arg(dest).arg(at)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .creation_flags(NO_WINDOW | BELOW_NORMAL).spawn()
        .map_err(|e| Fail::Text(format!("WinRAR can't be started: {e}")))?;
    let out = child.stdout.take();
    let p = prog.clone();
    let reader = std::thread::spawn(move || if let Some(o) = out { read_percent(o, total, &p) });
    let code = loop {
        if prog.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err("Cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(s)) => break s.code().unwrap_or(-1),
            Ok(None) => std::thread::sleep(Duration::from_millis(80)),
            Err(e) => return Err(format!("{e}").into()),
        }
    };
    let _ = reader.join();
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    match code {
        0 => Ok(format!("Created {name}")),
        // 1 = done, but not everything could be read
        1 if dest.is_file() => Ok(format!("Created {name}, but WinRAR couldn't read some of the files")),
        5 | 9 => Err("the archive can't be written. Is the drive full or write-protected?".into()),
        6 | 10 => Err("the files can't be opened.".into()),
        8 => Err("there isn't enough memory.".into()),
        c => Err(format!("WinRAR stopped with error {c}.").into()),
    }
}

/// rar.exe rewrites " 42%" in place; turn it into bytes done.
fn read_percent(mut r: impl Read, total: u64, prog: &Progress) {
    let (mut buf, mut n) = ([0u8; 512], None::<u64>);
    while let Ok(len @ 1..) = r.read(&mut buf) {
        for &b in &buf[..len] {
            match b {
                b'0'..=b'9' => n = Some((n.unwrap_or(0) * 10 + (b - b'0') as u64).min(1000)),
                b'%' => if let Some(p) = n.take().filter(|p| *p <= 100) { prog.done.store((total as u128 * p as u128 / 100) as u64, Ordering::Relaxed); },
                _ => n = None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("galaxy-files-rar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn tree(d: &Path) -> Vec<String> {
        fn walk(d: &Path, base: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                let r = p.strip_prefix(base).unwrap().display().to_string().replace('\\', "/");
                if p.is_dir() { out.push(format!("{r}/")); walk(&p, base, out); } else { out.push(r); }
            }
        }
        let mut v = Vec::new();
        walk(d, d, &mut v);
        v.sort();
        v
    }

    /// From the source folder, or on another PC from the samples folder.
    fn sample(name: &str) -> PathBuf {
        let away = std::env::var_os("GALAXY_RAR_SAMPLES").map(|s| PathBuf::from(s).join("formats").join(name)).filter(|p| p.exists());
        away.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/rar").join(name))
    }

    fn unpack(rar: &Path, to: &Path, pw: Option<&str>) -> Result<String, Fail> { extract(rar, to, pw, &Arc::new(Progress::default())) }

    #[test]
    fn rar_formats_2_to_5() {
        let d = dir("formats");
        for name in ["rar2-unix-owner", "rar3-solid", "rar3-subdirs", "rar3-symlink-unix", "rar5-crc", "rar5-hlink", "rar5-dups", "rar5-subdirs", "rar5-symlink-win", "unicode"] {
            let out = d.join(name);
            let r = unpack(&sample(&format!("{name}.rar")), &out, None);
            println!("{name}: {r:?} {:?}", tree(&out));
            assert!(r.is_ok());
            assert!(!tree(&out).is_empty());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rar_passwords() {
        let d = dir("passwords");
        for (name, pw) in [("rar4-encrypted-data", "12345678"), ("rar4-encrypted-header", "12345678"), ("rar4-encrypted-partially", "12345678"), ("rar5-psw", "password"), ("rar5-hpsw", "password")] {
            let (rar, out) = (sample(&format!("{name}.rar")), d.join(name));
            assert_eq!(unpack(&rar, &out, None), Err(Fail::Password { wrong: false }), "{name}");
            assert_eq!(unpack(&rar, &out, Some("nope")), Err(Fail::Password { wrong: true }), "{name}");
            assert!(!out.exists(), "{name}: nothing may be left behind");
            let r = unpack(&rar, &out, Some(pw));
            println!("{name}: {r:?} {:?}", tree(&out));
            assert!(r.is_ok(), "{name}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rar_part_names() {
        assert_eq!(stem(Path::new(r"C:\x\film.part02.rar")), "film");
        assert_eq!(stem(Path::new(r"C:\x\a.b.rar")), "a.b");
        assert_eq!(stem(Path::new(r"C:\x\party.rar")), "party");
        assert_eq!(stem(Path::new(r"C:\x\größe.pärt1.rar")), "größe.pärt1");
        let d = dir("parts");
        std::fs::write(d.join("f.Part001.RAR"), "").unwrap();
        assert_eq!(first_part(&d.join("f.Part012.RAR")).unwrap(), d.join("f.Part001.RAR"));
        assert!(first_part(&d.join("g.part2.rar")).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn rar_percent() {
        let p = Progress::default();
        read_percent(&b"\x08\x08\x08\x08  7%\x08\x08\x08\x08 42%  "[..], 1000, &p);
        assert_eq!(p.done.load(Ordering::Relaxed), 420);
    }

    /// Bigger, hostile and damaged archives, made for a test run: GALAXY_RAR_SAMPLES=<folder>.
    #[test]
    fn rar_samples() {
        let Some(s) = std::env::var_os("GALAXY_RAR_SAMPLES").map(PathBuf::from) else { return };
        let d = dir("samples");
        let box_ = d.join("a/b/c");
        std::fs::create_dir_all(&box_).unwrap();
        std::fs::write(d.join("a/b/secret.txt"), "secret").unwrap();
        for (name, pw) in [("plain", None), ("solid", None), ("pw", Some("secret")), ("hpw", Some("geheim-ü")), ("vol.part1", None), ("vol.part3", None), ("volpw.part2", Some("secret")), ("links", None)] {
            let out = box_.join(name);
            let r = unpack(&s.join(format!("{name}.rar")), &out, pw);
            println!("{name}: {r:?} {}", tree(&out).len());
            assert!(r.is_ok());
            for f in ["big.bin", "sub/numbers.txt", "sub/copy.txt", "hard.txt", "sub/ü/größe 日本.txt"] {
                assert!(std::fs::read(out.join("src").join(f)).unwrap() == std::fs::read(s.join("src").join(f)).unwrap(), "{name}: {f}");
            }
            assert!(out.join("src/leer").is_dir());
        }
        for name in ["evil", "huge", "lies", "dmg-data", "dmg-cut", "dmg-empty", "dmg-text", "dmg-solid", "novol/vol.part1", "nofirst/vol.part2"] {
            let out = box_.join("x").join(name.replace('/', "-"));
            std::fs::create_dir_all(box_.join("x")).unwrap();
            let r = unpack(&s.join(format!("{name}.rar")), &out, None);
            println!("{name}: {r:?}\n    {:?}", tree(&out));
        }
        // nothing outside the folders it was given
        assert_eq!(tree(&d.join("a")).into_iter().filter(|p| !p.starts_with("b/c/")).collect::<Vec<_>>(), ["b/", "b/secret.txt"]);
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Archives from other projects' tests, valid and broken; `files.txt` lists what came out.
    #[test]
    fn rar_corpus() {
        let Some(s) = std::env::var_os("GALAXY_RAR_SAMPLES").map(PathBuf::from) else { return };
        let out = s.join("corpus-out");
        std::fs::create_dir_all(&out).unwrap();
        for e in std::fs::read_dir(s.join("corpus")).unwrap().flatten() {
            let to = out.join(e.file_name());
            println!("{}: {:?} {}", e.file_name().to_string_lossy(), unpack(&e.path(), &to, None), tree(&to).len());
        }
    }

    /// Randomly damaged archives must never crash, hang or write elsewhere.
    #[test]
    fn rar_fuzz() {
        let Some(s) = std::env::var_os("GALAXY_RAR_SAMPLES").map(PathBuf::from) else { return };
        let d = dir("fuzz");
        let (mut ok, mut bad, mut slowest) = (0, 0, Duration::ZERO);
        for e in std::fs::read_dir(s.join("fuzz")).unwrap().flatten() {
            let t = std::time::Instant::now();
            for pw in [None, Some("password")] {
                if unpack(&e.path(), &d.join("in/out"), pw).is_ok() { ok += 1; } else { bad += 1; }
                let _ = std::fs::create_dir_all(d.join("in"));
            }
            slowest = slowest.max(t.elapsed());
            let _ = std::fs::remove_dir_all(d.join("in/out"));
        }
        println!("{ok} unpacked, {bad} refused, slowest {slowest:?}");
        assert_eq!(tree(&d), ["in/"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Our own packer: all kinds of content, unpacked with UnRAR and compared.
    #[test]
    fn rar_pack_without_winrar() {
        let d = dir("ownpack");
        let keep = std::env::var_os("GALAXY_RAR_KEEP").map(PathBuf::from);
        std::fs::create_dir_all(d.join("in/Ordner ü/leer")).unwrap();
        std::fs::create_dir_all(d.join("in/Ordner ü/tief/er")).unwrap();
        let mut x = 1u64;
        let mut noise = |n: usize| -> Vec<u8> { (0..n / 8 + 1).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).take(n).collect() };
        let numbers: String = (0..3_000_000).map(|i| i.to_string()).collect();
        let mixed: Vec<u8> = (0..40).flat_map(|i| if i % 3 == 0 { noise(100_000) } else { numbers.as_bytes()[i * 1000..i * 1000 + 90_000].to_vec() }).collect();
        for (n, c) in [("Ordner ü/zahlen.txt", numbers.into_bytes()), ("Ordner ü/leer.txt", vec![]), ("Ordner ü/nullen.bin", vec![0; 9_000_000]), ("Ordner ü/tief/er/日本 😀.txt", b"x".to_vec()),
            ("Ordner ü/zufall.bin", noise(3_000_001)), ("Ordner ü/mix.dat", mixed), ("Ordner ü/app.exe", std::fs::read(std::env::current_exe().unwrap()).unwrap().into_iter().take(12_000_000).collect()), ("-r @日本.txt", b"tricky name".to_vec())] {
            std::fs::write(d.join("in").join(n), c).unwrap();
        }
        let src = [d.join("in/Ordner ü"), d.join("in/-r @日本.txt")];
        let prog = Arc::new(Progress::default());
        let t = std::time::Instant::now();
        let r = crate::fs::rar_pack::create(&src, &d.join("aus ü.rar"), &prog);
        println!("{r:?} in {:?}: {} of {} bytes, archive {}", t.elapsed(), prog.done.load(Ordering::Relaxed), prog.total.load(Ordering::Relaxed), std::fs::metadata(d.join("aus ü.rar")).unwrap().len());
        assert_eq!(r, Ok("Created aus ü.rar".into()));
        unpack(&d.join("aus ü.rar"), &d.join("out"), None).unwrap();
        assert_eq!(tree(&d.join("in")), tree(&d.join("out")));
        for f in tree(&d.join("in")).iter().filter(|f| !f.ends_with('/')) {
            let (a, b) = (d.join("in").join(f), d.join("out").join(f));
            assert!(std::fs::read(&a).unwrap() == std::fs::read(&b).unwrap(), "{f}");
            assert_eq!(std::fs::metadata(&a).unwrap().modified().unwrap(), std::fs::metadata(&b).unwrap().modified().unwrap(), "{f}");
        }
        if let Some(k) = keep { std::fs::copy(d.join("aus ü.rar"), k.join("own.rar")).unwrap(); }
        // two sources with the same name stay apart
        std::fs::write(d.join("-r @日本.txt"), "another").unwrap();
        crate::fs::rar_pack::create(&[src[1].clone(), d.join("-r @日本.txt")], &d.join("zwei.rar"), &prog).unwrap();
        unpack(&d.join("zwei.rar"), &d.join("out2"), None).unwrap();
        assert_eq!(tree(&d.join("out2")).len(), 2);
        crate::fs::rar_pack::create(&src, &d.join("aus3.rar"), &prog).unwrap();
        // a damaged archive doesn't pass the check, and one that lacks something neither
        let mut bytes = std::fs::read(d.join("aus ü.rar")).unwrap();
        assert!(check(&d.join("aus ü.rar"), 3, 5, &prog).is_err());
        let half = bytes.len() / 2; bytes[half] ^= 0x55;
        std::fs::write(d.join("bad.rar"), bytes).unwrap();
        let (n, size) = (tree(&d.join("in")).len(), prog.total.load(Ordering::Relaxed));
        assert_eq!(check(&d.join("aus ü.rar"), n, size, &prog), Ok(()));
        assert_eq!(check(&d.join("bad.rar"), n, size, &prog), Err("the archive is damaged.".into()));
        // an existing file is never replaced; cancelled: nothing stays
        std::fs::write(d.join("da.rar"), "mine").unwrap();
        assert!(crate::fs::rar_pack::create(&src, &d.join("da.rar"), &prog).is_err());
        assert_eq!(std::fs::read(d.join("da.rar")).unwrap(), b"mine");
        std::fs::write(d.join("noise.bin"), noise(150_000_000)).unwrap();
        let p2 = Arc::new(Progress::default());
        let p3 = p2.clone();
        let t = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(60)); p3.cancel.store(true, Ordering::Relaxed); });
        let t0 = std::time::Instant::now();
        let r = crate::fs::rar_pack::create(&[d.join("noise.bin")], &d.join("half.rar"), &p2);
        t.join().unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        println!("{r:?} {left:?} {:?}", t0.elapsed());
        assert_eq!(r, Err("Cancelled".into()));
        assert_eq!(left, ["-r @日本.txt", "aus ü.rar", "aus3.rar", "bad.rar", "da.rar", "in", "noise.bin", "out", "out2", "zwei.rar"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// By hand, for big folders: GALAXY_RAR_IN is packed as GALAXY_RAR_KEEP\own-big.rar.
    #[test]
    #[ignore]
    fn rar_pack_folder() {
        let (Some(src), Some(to)) = (std::env::var_os("GALAXY_RAR_IN"), std::env::var_os("GALAXY_RAR_KEEP")) else { return };
        let dest = PathBuf::from(to).join("own-big.rar");
        let _ = std::fs::remove_file(&dest);
        let prog = Arc::new(Progress::default());
        let t = std::time::Instant::now();
        let r = crate::fs::rar_pack::create(&[src.into()], &dest, &prog);
        println!("{r:?} in {:?}: {} of {} bytes", t.elapsed(), prog.done.load(Ordering::Relaxed), prog.total.load(Ordering::Relaxed));
        assert!(r.is_ok());
    }

    /// The real WinRAR, where it is installed: pack, then unpack with our own code and compare.
    #[test]
    fn rar_pack_with_winrar() {
        let exe = std::env::var_os("GALAXY_RAR_EXE").map(PathBuf::from).or_else(packer);
        let Some(exe) = exe else { println!("WinRAR isn't installed: skipped"); return };
        println!("{}", exe.display());
        let d = dir("pack");
        std::fs::create_dir_all(d.join("in/Ordner ü/leer")).unwrap();
        std::fs::write(d.join("in/Ordner ü/zahlen.txt"), (0..200_000).map(|i| i.to_string()).collect::<String>()).unwrap();
        std::fs::write(d.join("in/-r @日本.txt"), "tricky name").unwrap();
        std::fs::write(d.join("in/@list.txt"), "not a list").unwrap();
        let prog = Arc::new(Progress::default());
        let r = create(&exe, &[d.join("in/Ordner ü"), d.join("in/-r @日本.txt"), d.join("in/@list.txt")], &d.join("aus ü.rar"), &prog);
        println!("{r:?}, progress {} of {}", prog.done.load(Ordering::Relaxed), prog.total.load(Ordering::Relaxed));
        assert!(r.is_ok());
        let u = unpack(&d.join("aus ü.rar"), &d.join("out"), None);
        println!("{u:?}");
        assert_eq!(tree(&d.join("in")), tree(&d.join("out")));
        for f in ["Ordner ü/zahlen.txt", "-r @日本.txt", "@list.txt"] { assert!(std::fs::read(d.join("in").join(f)).unwrap() == std::fs::read(d.join("out").join(f)).unwrap()); }
        // cancelled halfway: rar.exe is gone, no half archive stays
        let mut x = 1u64;
        let noise: Vec<u8> = (0..80_000_000 / 8).flat_map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x.to_le_bytes() }).collect();
        std::fs::write(d.join("noise.bin"), noise).unwrap();
        let p2 = Arc::new(Progress::default());
        let p3 = p2.clone();
        let t = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(400)); p3.cancel.store(true, Ordering::Relaxed); p3.done.load(Ordering::Relaxed) });
        let r = create(&exe, &[d.join("noise.bin")], &d.join("half.rar"), &p2);
        println!("{r:?} after {} bytes; folder: {:?}", t.join().unwrap(), std::fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        assert_eq!(r, Err("Cancelled".into()));
        assert!(!d.join("half.rar").exists());
        prog.cancel.store(true, Ordering::Relaxed);
        assert_eq!(create(&exe, &[d.join("in")], &d.join("no.rar"), &prog), Err("Cancelled".into()));
        assert!(!d.join("no.rar").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
