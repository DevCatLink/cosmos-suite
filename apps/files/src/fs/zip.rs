//! Minimal, fast ZIP support (no extra crates): create (deflate, or "store" for files that are
//! already compressed such as JPEG/MP4/ZIP, which is several times faster and just as small) and
//! extract (store + deflate, ZIP64 sizes/offsets, UTF-8 names, split archives through parts.rs). Paths are sanitised on extract so a
//! hostile archive can't write outside the target folder ("zip slip").

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

use super::parts::Parts;
use super::rar::Fail;
use std::collections::hash_map::Entry;

/// Progress shared with the UI: bytes done / total, cancel flag.
#[derive(Default)]
pub struct Progress { pub done: AtomicU64, pub total: AtomicU64, pub cancel: AtomicBool }

fn io_err(s: &str) -> std::io::Error { std::io::Error::other(s.to_string()) }

const STORE_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "heic", "avif", "mp4", "mov", "mkv", "m4v", "webm", "mp3", "m4a", "aac", "ogg", "opus", "flac", "zip", "7z", "rar", "gz", "xz", "zst", "docx", "xlsx", "pptx", "cab", "msi", "appx", "msix"];

struct CdEntry { name: Vec<u8>, crc: u32, csize: u64, usize: u64, offset: u64, method: u16, dos_time: u32, is_dir: bool, encrypted: bool, mtime: u64 }

const PASSWORD: &str = "This archive is password-protected. Open it with Windows' own ZIP support.";

const PASSWORD_SPLIT: &str = "This split ZIP is password-protected, and Cosmos Files can't unpack that yet. 7-Zip and WinRAR can.";

fn password(f: &Parts) -> &'static str { if f.is_split() { PASSWORD_SPLIT } else { PASSWORD } }

fn dos_time(t: std::time::SystemTime) -> u32 {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let secs = secs + super::tz_offset_at(secs);
    let (y, m, d) = super::civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    if y < 1980 { return (1 << 21) | (1 << 16); }
    let date = (((y - 1980) as u32) << 9) | (m << 5) | d;
    let time = ((s / 3600) as u32) << 11 | (((s / 60) % 60) as u32) << 5 | ((s % 60) as u32 / 2);
    date << 16 | time
}

/// Every file under `sources` as (absolute path, name inside the archive). Linked folders
/// (junctions, symlinks) are followed, except one that leads back to a folder it is inside of:
/// that would never end. Folders that can't be read go to `unread`. Sources with the same name
/// (search results from several folders) get a number, or one would replace the other on unpacking.
pub(super) fn collect(sources: &[PathBuf], unread: &mut Vec<(PathBuf, std::io::Error)>) -> Vec<(PathBuf, String, bool)> {
    let mut out = Vec::new();
    let mut used = HashSet::new();
    for s in sources {
        let name = s.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 => name.split_at(i), _ => (name.as_str(), "") };
        let base = std::iter::once(name.clone()).chain((2..).map(|n| format!("{stem} ({n}){ext}"))).find(|n| used.insert(n.to_lowercase())).unwrap_or_default();
        // the real folders entered on the way down through links, for the loop check
        let mut stack = vec![(s.clone(), base, Rc::new(Vec::<PathBuf>::new()))];
        while let Some((p, name, mut real)) = stack.pop() {
            if p.is_dir() {
                let link = std::fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink());
                if link {
                    let Ok(target) = p.canonicalize() else { continue };
                    let parent = p.parent().and_then(|x| x.canonicalize().ok());
                    if real.iter().chain(parent.iter()).any(|r| r.starts_with(&target)) { continue; }
                    let mut v = (*real).clone();
                    v.extend(parent);
                    v.push(target);
                    real = Rc::new(v);
                }
                out.push((p.clone(), format!("{name}/"), true));
                match std::fs::read_dir(&p) {
                    Ok(rd) => for e in rd {
                        match e {
                            Ok(e) => stack.push((e.path(), format!("{name}/{}", e.file_name().to_string_lossy()), real.clone())),
                            Err(e) => { unread.push((p.clone(), e)); break; }
                        }
                    },
                    // Windows' own old links ("My Music" in Documents) can't be opened by anyone
                    Err(_) if link => {}
                    Err(e) => unread.push((p, e)),
                }
            } else {
                out.push((p, name, false));
            }
        }
    }
    out
}

/// Compress `sources` into the new archive `dest`. Removes the partial file on error or cancel.
pub fn create(sources: &[PathBuf], dest: &Path, prog: &Arc<Progress>) -> std::io::Result<()> {
    let mut unread = Vec::new();
    let files = collect(sources, &mut unread);
    // an archive that silently lacks a folder would be taken for a full copy
    if let Some((p, e)) = unread.first() { return Err(about(p, e)); }
    // (create_new: whatever another program put there meanwhile stays)
    let r = create_inner(files, File::create_new(dest)?, prog);
    if r.is_err() { let _ = std::fs::remove_file(dest); }
    r
}

/// The error with the name of the file it is about.
fn about(p: &Path, e: &std::io::Error) -> std::io::Error { io_err(&format!("{}: {e}", p.file_name().unwrap_or(p.as_os_str()).to_string_lossy())) }

fn create_inner(files: Vec<(PathBuf, String, bool)>, out: File, prog: &Arc<Progress>) -> std::io::Result<()> {
    let total: u64 = files.iter().filter(|f| !f.2).filter_map(|f| std::fs::metadata(&f.0).ok()).map(|m| m.len()).sum();
    prog.total.store(total.max(1), Ordering::Relaxed);
    let mut w = BufWriter::with_capacity(1 << 20, out);
    let mut cd: Vec<CdEntry> = Vec::new();
    let mut pos = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for (path, name, is_dir) in files {
        if prog.cancel.load(Ordering::Relaxed) { return Err(io_err("Cancelled")); }
        let md = std::fs::metadata(&path).map_err(|e| about(&path, &e))?;
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let method: u16 = if is_dir || STORE_EXT.contains(&ext.as_str()) { 0 } else { 8 };
        let dt = dos_time(md.modified().unwrap_or(std::time::UNIX_EPOCH));
        let nb = name.as_bytes().to_vec();
        // with some room: a file can grow meanwhile, and what can't be compressed gets a little bigger
        let big = !is_dir && (md.len() >= 0xF000_0000 || pos >= 0xFFFF_FFFF);
        // local header; crc and sizes are patched in after the data (no data descriptor: the most
        // compatible layout), ZIP64 extra when big
        let offset = pos;
        let mut h = Vec::with_capacity(30 + nb.len() + 20);
        h.extend(0x0403_4b50u32.to_le_bytes());
        h.extend((if big { 45u16 } else { 20u16 }).to_le_bytes());
        h.extend((0x0800u16).to_le_bytes()); // bit 11: UTF-8 names
        h.extend(method.to_le_bytes());
        h.extend(dt.to_le_bytes());
        h.extend([0u8; 12]); // crc, sizes: patched below
        h.extend((nb.len() as u16).to_le_bytes());
        h.extend((if big { 20u16 } else { 0 }).to_le_bytes());
        h.extend(&nb);
        if big { h.extend(1u16.to_le_bytes()); h.extend(16u16.to_le_bytes()); h.extend([0u8; 16]); }
        w.write_all(&h)?;
        pos += h.len() as u64;
        let mut crc = flate2::Crc::new();
        // what was really read: another program may still be writing to the file
        let (mut csize, mut usize_) = (0u64, 0u64);
        if !is_dir {
            let mut f = File::open(&path).map_err(|e| about(&path, &e))?;
            if method == 0 {
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 { break; }
                    crc.update(&buf[..n]);
                    w.write_all(&buf[..n])?;
                    csize += n as u64;
                    usize_ += n as u64;
                    prog.done.fetch_add(n as u64, Ordering::Relaxed);
                    if prog.cancel.load(Ordering::Relaxed) { return Err(io_err("Cancelled")); }
                }
            } else {
                let mut counter = Counter { w: &mut w, n: 0 };
                let mut enc = DeflateEncoder::new(&mut counter, Compression::new(5));
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 { break; }
                    crc.update(&buf[..n]);
                    enc.write_all(&buf[..n])?;
                    usize_ += n as u64;
                    prog.done.fetch_add(n as u64, Ordering::Relaxed);
                    if prog.cancel.load(Ordering::Relaxed) { return Err(io_err("Cancelled")); }
                }
                enc.finish()?;
                csize = counter.n;
            }
        }
        if !big && csize.max(usize_) >= 0xFFFF_FFFF { return Err(about(&path, &io_err("the file grew while it was being packed"))); }
        pos += csize;
        // patch crc + sizes into the local header
        w.seek(SeekFrom::Start(offset + 14))?;
        w.write_all(&crc.sum().to_le_bytes())?;
        if big {
            w.write_all(&[0xFF; 8])?;
            w.seek(SeekFrom::Start(offset + 30 + nb.len() as u64 + 4))?;
            w.write_all(&usize_.to_le_bytes())?;
            w.write_all(&csize.to_le_bytes())?;
        } else {
            w.write_all(&(csize as u32).to_le_bytes())?;
            w.write_all(&(usize_ as u32).to_le_bytes())?;
        }
        w.seek(SeekFrom::Start(pos))?;
        cd.push(CdEntry { name: nb, crc: crc.sum(), csize, usize: usize_, offset, method, dos_time: dt, is_dir, encrypted: false, mtime: 0 });
    }
    // central directory
    let cd_start = pos;
    for e in &cd {
        let need64 = e.csize >= 0xFFFF_FFFF || e.usize >= 0xFFFF_FFFF || e.offset >= 0xFFFF_FFFF;
        let mut h = Vec::with_capacity(46 + e.name.len() + 28);
        h.extend(0x0201_4b50u32.to_le_bytes());
        h.extend((0x0300u16 | 45).to_le_bytes()); // made by: "UNIX"-agnostic 4.5
        h.extend((if need64 { 45u16 } else { 20 }).to_le_bytes());
        h.extend(0x0800u16.to_le_bytes());
        h.extend(e.method.to_le_bytes());
        h.extend(e.dos_time.to_le_bytes());
        h.extend(e.crc.to_le_bytes());
        let clamp = |v: u64| if need64 { 0xFFFF_FFFFu32 } else { v as u32 };
        h.extend(clamp(e.csize).to_le_bytes());
        h.extend(clamp(e.usize).to_le_bytes());
        h.extend((e.name.len() as u16).to_le_bytes());
        h.extend((if need64 { 28u16 } else { 0 }).to_le_bytes());
        h.extend(0u16.to_le_bytes()); // comment
        h.extend(0u16.to_le_bytes()); // disk
        h.extend(0u16.to_le_bytes()); // internal attrs
        h.extend((if e.is_dir { 0x10u32 } else { 0x20 }).to_le_bytes()); // DOS attrs
        h.extend(clamp(e.offset).to_le_bytes());
        h.extend(&e.name);
        if need64 {
            h.extend(1u16.to_le_bytes()); h.extend(24u16.to_le_bytes());
            h.extend(e.usize.to_le_bytes()); h.extend(e.csize.to_le_bytes()); h.extend(e.offset.to_le_bytes());
        }
        w.write_all(&h)?;
        pos += h.len() as u64;
    }
    let cd_size = pos - cd_start;
    let n = cd.len() as u64;
    if n >= 0xFFFF || cd_start >= 0xFFFF_FFFF {
        // ZIP64 end record + locator
        let z64 = pos;
        let mut e = Vec::new();
        e.extend(0x0606_4b50u32.to_le_bytes()); e.extend(44u64.to_le_bytes());
        e.extend(45u16.to_le_bytes()); e.extend(45u16.to_le_bytes());
        e.extend(0u32.to_le_bytes()); e.extend(0u32.to_le_bytes());
        e.extend(n.to_le_bytes()); e.extend(n.to_le_bytes());
        e.extend(cd_size.to_le_bytes()); e.extend(cd_start.to_le_bytes());
        e.extend(0x0706_4b50u32.to_le_bytes()); e.extend(0u32.to_le_bytes()); e.extend(z64.to_le_bytes()); e.extend(1u32.to_le_bytes());
        w.write_all(&e)?;
    }
    let mut e = Vec::new();
    e.extend(0x0605_4b50u32.to_le_bytes());
    e.extend([0u8; 4]);
    e.extend((n.min(0xFFFF) as u16).to_le_bytes());
    e.extend((n.min(0xFFFF) as u16).to_le_bytes());
    e.extend((cd_size.min(0xFFFF_FFFF) as u32).to_le_bytes());
    e.extend((cd_start.min(0xFFFF_FFFF) as u32).to_le_bytes());
    e.extend(0u16.to_le_bytes());
    w.write_all(&e)?;
    w.flush()
}

struct Counter<'a, W: Write> { w: &'a mut W, n: u64 }
impl<W: Write> Write for Counter<'_, W> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { let n = self.w.write(b)?; self.n += n as u64; Ok(n) }
    fn flush(&mut self) -> std::io::Result<()> { self.w.flush() }
}

fn u16_at(b: &[u8], i: usize) -> u16 { u16::from_le_bytes([b[i], b[i + 1]]) }
fn u32_at(b: &[u8], i: usize) -> u32 { u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) }
fn u64_at(b: &[u8], i: usize) -> u64 { u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) }

fn unix_to_ft(unix: i64) -> u64 { ((unix + 11_644_473_600).max(0) as u64) * 10_000_000 }

/// A ZIP date (local time, 2-second steps) as FILETIME, 0 = none.
fn from_dos(t: u32) -> u64 {
    let (y, m, d) = (1980 + (t >> 25) as i64, (t >> 21 & 15) as i64, (t >> 16 & 31) as i64);
    if m == 0 || m > 12 || d == 0 { return 0; }
    // days since 1970, the inverse of fs::civil
    let (y, mp) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + d - 1 - 719_468;
    let local = days * 86_400 + (t >> 11 & 31) as i64 * 3600 + (t >> 5 & 63) as i64 * 60 + (t & 31) as i64 * 2;
    let near = local - super::tz_offset_at(local);
    unix_to_ft(local - super::tz_offset_at(near))
}

/// The end of the file and where in it the end record starts.
fn end_record(f: &mut (impl Read + Seek), len: u64) -> std::io::Result<(Vec<u8>, Option<usize>)> {
    let tail = len.min(66_000 + 22);
    f.seek(SeekFrom::Start(len - tail))?;
    let mut t = vec![0u8; tail as usize];
    f.read_exact(&mut t)?;
    let eocd = (0..t.len().saturating_sub(21)).rev().find(|&i| u32_at(&t, i) == 0x0605_4b50);
    Ok((t, eocd))
}

/// Does a ZIP64 locator stand in front of the end record?
fn has_locator(t: &[u8], eocd: usize) -> bool { eocd >= 20 && u32_at(t, eocd - 20) == 0x0706_4b50 }

/// How many disks (.z01, .z02…) come before this .zip: 0 for a normal one.
pub(super) fn disks_before(zip: &mut File) -> Option<u32> {
    let len = zip.metadata().ok()?.len();
    let (t, eocd) = end_record(zip, len).ok()?;
    let eocd = eocd?;
    let n = u16_at(&t, eocd + 4) as u32;
    Some(if n == 0xFFFF && has_locator(&t, eocd) { u32_at(&t, eocd - 4).saturating_sub(1) } else { n })
}

/// Read the central directory.
fn read_cd(f: &mut Parts) -> std::io::Result<Vec<CdEntry>> {
    let len = f.len();
    let (t, eocd) = end_record(f, len)?;
    let tail = t.len() as u64;
    let eocd = eocd.ok_or_else(|| io_err(if f.is_split() { "the end of the archive isn't there. The last part is missing or damaged." } else { "This isn't a ZIP file (or it is damaged)." }))?;
    let mut cd_disk = u16_at(&t, eocd + 6) as u32;
    let damaged = || io_err("Damaged archive.");
    let mut count = u16_at(&t, eocd + 10) as u64;
    let mut cd_size = u32_at(&t, eocd + 12) as u64;
    let mut cd_start = u32_at(&t, eocd + 16) as u64;
    if has_locator(&t, eocd) {
        let z64 = f.at(u32_at(&t, eocd - 16), u64_at(&t, eocd - 20 + 8)).ok_or_else(damaged)?;
        f.seek(SeekFrom::Start(z64))?;
        let mut z = [0u8; 56];
        f.read_exact(&mut z)?;
        if u32_at(&z, 0) == 0x0606_4b50 { count = u64_at(&z, 32); cd_size = u64_at(&z, 40); cd_start = u64_at(&z, 48); cd_disk = u32_at(&z, 20); }
    }
    if cd_size > 512 << 20 { return Err(io_err("The archive's table of contents is too large.")); }
    let cd_start = f.at(cd_disk, cd_start).ok_or_else(damaged)?;
    let mut cd = vec![0u8; cd_size as usize];
    let mut table_at = |f: &mut Parts, at: u64| -> std::io::Result<bool> {
        f.seek(SeekFrom::Start(at))?;
        f.read_exact(&mut cd)?;
        Ok(count == 0 || cd.len() >= 4 && u32_at(&cd, 0) == 0x0201_4b50)
    };
    // something in front of the archive (a self-extracting one): all positions are off by its size
    let mut shift = 0;
    if !table_at(f, cd_start).unwrap_or(false) {
        shift = (len - tail + eocd as u64).checked_sub(cd_size).and_then(|at| at.checked_sub(cd_start)).unwrap_or(0);
        if f.has_disks() || !table_at(f, cd_start.saturating_add(shift))? { return Err(io_err("Damaged archive.")); }
    }
    // the count comes from the file: never trust it for an allocation
    let mut out = Vec::with_capacity(count.min(cd_size / 46 + 1) as usize);
    let mut i = 0;
    while i + 46 <= cd.len() && u32_at(&cd, i) == 0x0201_4b50 {
        let flags = u16_at(&cd, i + 8);
        let method = u16_at(&cd, i + 10);
        let crc = u32_at(&cd, i + 16);
        let mut csize = u32_at(&cd, i + 20) as u64;
        let mut usize_ = u32_at(&cd, i + 24) as u64;
        let (nl, xl, cl) = (u16_at(&cd, i + 28) as usize, u16_at(&cd, i + 30) as usize, u16_at(&cd, i + 32) as usize);
        let mut offset = u32_at(&cd, i + 42) as u64;
        let mut disk = u16_at(&cd, i + 34) as u32;
        let name = cd.get(i + 46..i + 46 + nl).ok_or_else(|| io_err("Damaged archive."))?.to_vec();
        let extra = cd.get(i + 46 + nl..i + 46 + nl + xl).unwrap_or(&[]);
        // ZIP64 extra field: only the values that are 0xFFFFFFFF in the header, in this order
        let dos_time = u32_at(&cd, i + 12);
        let mut mtime = 0;
        let mut x = 0;
        while x + 4 <= extra.len() {
            let (id, sz) = (u16_at(extra, x), u16_at(extra, x + 2) as usize);
            if id == 1 {
                let mut k = x + 4;
                if usize_ == 0xFFFF_FFFF && k + 8 <= extra.len() { usize_ = u64_at(extra, k); k += 8; }
                if csize == 0xFFFF_FFFF && k + 8 <= extra.len() { csize = u64_at(extra, k); k += 8; }
                if offset == 0xFFFF_FFFF && k + 8 <= extra.len() { offset = u64_at(extra, k); k += 8; }
                if disk == 0xFFFF && k + 4 <= extra.len() { disk = u32_at(extra, k); }
            }
            // the exact time in UTC, from Unix programs (seconds) or Windows ones (FILETIME)
            if id == 0x5455 && sz >= 5 && x + 9 <= extra.len() && extra[x + 4] & 1 != 0 && mtime == 0 {
                mtime = unix_to_ft(u32_at(extra, x + 5) as i32 as i64);
            }
            if id == 0x000A && sz >= 16 && x + 20 <= extra.len() && u16_at(extra, x + 8) == 1 { mtime = u64_at(extra, x + 12); }
            x += 4 + sz;
        }
        let is_dir = name.ends_with(b"/");
        let offset = f.at(disk, offset).ok_or_else(damaged)?.saturating_add(shift);
        out.push(CdEntry { name, crc, csize, usize: usize_, offset, method, dos_time, is_dir, encrypted: flags & 1 != 0, mtime: if mtime != 0 { mtime } else { from_dos(dos_time) } });
        i += 46 + nl + xl + cl;
    }
    // half a table of contents: better no archive than one that seems to have fewer files
    if (out.len() as u64) < count { return Err(io_err("Damaged archive.")); }
    Ok(out)
}

/// Names from older ZIP programs, in the PC's old DOS character set ("größe" from Windows' own ZIP).
fn oem(b: &[u8]) -> String {
    use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
    let mut w = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w)) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}

/// Safe relative path for an archive entry name (None = skip it).
pub(super) fn safe_rel(name: &[u8]) -> Option<PathBuf> {
    let s = String::from_utf8(name.to_vec()).unwrap_or_else(|_| oem(name));
    let s = s.replace('\\', "/");
    let mut p = PathBuf::new();
    for part in Path::new(&s).components() {
        match part {
            Component::Normal(c) => {
                let c = c.to_string_lossy();
                let clean: String = c.chars().map(|ch| if r#":*?"<>|"#.contains(ch) || (ch as u32) < 32 { '_' } else { ch }).collect();
                let clean = clean.trim_end_matches([' ', '.']);
                // "..." or "NUL" can't be a file here
                if super::check_name(clean).is_err() { p.push(format!("_{clean}")); } else { p.push(clean); }
            }
            Component::CurDir => {}
            _ => return None, // "..", drive letters, absolute paths
        }
    }
    (!p.as_os_str().is_empty()).then_some(p)
}

/// Extract `zip` into `dest` (created). Returns the number of files written.
pub fn extract(zip: &Path, dest: &Path, prog: &Arc<Progress>) -> std::io::Result<usize> {
    let mut f = Parts::open(zip)?;
    let cd = read_cd(&mut f)?;
    if cd.iter().any(|e| e.encrypted) { return Err(io_err(password(&f))); }
    prog.total.store(cd.iter().fold(0u64, |n, e| n.saturating_add(e.usize)).max(1), Ordering::Relaxed);
    std::fs::create_dir_all(dest)?;
    let zone = f.zone();
    let mut files = 0;
    let mut names: HashMap<String, &Vec<u8>> = HashMap::new();
    for e in &cd {
        if prog.cancel.load(Ordering::Relaxed) { return Err(io_err("Cancelled")); }
        let Some(rel) = safe_rel(&e.name) else { continue };
        let mut out = dest.join(&rel);
        if e.is_dir { std::fs::create_dir_all(&out)?; continue; }
        // "README" and "readme" are one name here, but two files where the archive was made
        match names.entry(out.to_string_lossy().to_lowercase()) {
            Entry::Vacant(v) => { v.insert(&e.name); }
            Entry::Occupied(o) => if *o.get() != &e.name { out = super::unique_name(out.parent().unwrap_or(dest), &rel.file_name().unwrap_or_default().to_string_lossy()); }
        }
        let done = unpack(&mut f, e, &rel, &out, prog)?;
        super::rar::finish(&done, &out, e.mtime, zone);
        files += 1;
    }
    Ok(files)
}

/// One file of the archive into `out`. A file that didn't come out whole is removed again.
fn unpack(f: &mut Parts, e: &CdEntry, rel: &Path, out: &Path, prog: &Arc<Progress>) -> std::io::Result<File> {
    if let Some(d) = out.parent() { std::fs::create_dir_all(d)?; }
    f.seek(SeekFrom::Start(e.offset))?;
    let mut lh = [0u8; 30];
    f.read_exact(&mut lh)?;
    if u32_at(&lh, 0) != 0x0403_4b50 { return Err(io_err("Damaged archive (bad local header).")); }
    let skip = u16_at(&lh, 26) as i64 + u16_at(&lh, 28) as i64;
    f.seek(SeekFrom::Current(skip))?;
    let raw = BufReader::with_capacity(1 << 20, f.take(e.csize));
    let reader: Box<dyn Read> = match e.method {
        0 => Box::new(raw),
        8 => Box::new(DeflateDecoder::new(raw)),
        m => return Err(io_err(&format!("Compression method {m} isn't supported (only Store and Deflate)."))),
    };
    let r = write_out(reader, e, rel, File::create(out)?, prog);
    if r.is_err() { let _ = std::fs::remove_file(out); }
    r
}

fn write_out(reader: impl Read, e: &CdEntry, rel: &Path, out: File, prog: &Arc<Progress>) -> std::io::Result<File> {
    // never more than the archive's table of contents says (a small file can unpack to terabytes)
    let mut reader = reader.take(e.usize.saturating_add(1));
    let mut w = BufWriter::with_capacity(1 << 20, out);
    let mut crc = flate2::Crc::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 { break; }
        crc.update(&buf[..n]);
        w.write_all(&buf[..n])?;
        prog.done.fetch_add(n as u64, Ordering::Relaxed);
        if prog.cancel.load(Ordering::Relaxed) { return Err(io_err("Cancelled")); }
    }
    let f = w.into_inner().map_err(|e| e.into_error())?;
    if crc.sum() != e.crc { return Err(io_err(&format!("{} is damaged (checksum mismatch).", rel.display()))); }
    Ok(f)
}

// ---------------------------------------------------------------- browsing (fs/archive.rs)

/// The table of contents: every entry with a usable name goes to `each`.
pub(super) fn list(zip: &Path, each: &mut dyn FnMut(super::archive::Listed)) -> std::io::Result<()> {
    for e in read_cd(&mut Parts::open(zip)?)? {
        if let Some(rel) = safe_rel(&e.name) { each(super::archive::Listed { rel, dir: e.is_dir, size: e.usize, mtime: e.mtime }); }
    }
    Ok(())
}

/// Unpack only what `route` gives a place, with dates and the internet mark.
pub(super) fn take(zip: &Path, route: super::archive::Route, room: &dyn Fn(u64) -> Result<(), Fail>, prog: &Arc<Progress>, written: &mut Vec<PathBuf>) -> Result<(), Fail> {
    let text = |e: std::io::Error| Fail::Text(e.to_string());
    let mut f = Parts::open(zip).map_err(text)?;
    let cd = read_cd(&mut f).map_err(text)?;
    let want: Vec<(&CdEntry, PathBuf, PathBuf)> = cd.iter().filter_map(|e| { let rel = safe_rel(&e.name)?; let out = route(&rel)?; Some((e, rel, out)) }).collect();
    if want.iter().any(|w| w.0.encrypted) { return Err(password(&f).into()); }
    let total = want.iter().fold(0u64, |n, w| n.saturating_add(w.0.usize));
    room(total)?;
    prog.total.store(total.max(1), Ordering::Relaxed);
    let zone = f.zone();
    for (e, rel, out) in want {
        if prog.cancel.load(Ordering::Relaxed) { return Err("Cancelled".into()); }
        if e.is_dir { std::fs::create_dir_all(&out).map_err(text)?; continue; }
        let done = unpack(&mut f, e, &rel, &out, prog).map_err(text)?;
        super::rar::finish(&done, &out, e.mtime, zone);
        written.push(out);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_round_trip_and_linked_folders() {
        let d = std::env::temp_dir().join(format!("galaxy-files-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/b/text.txt"), "hello ".repeat(5000)).unwrap();
        std::fs::write(d.join("a/pic.jpg"), [7u8; 3000]).unwrap();
        // a link back to its own parent (needs the right to create links: skipped without it)
        let linked = std::os::windows::fs::symlink_dir(d.join("a"), d.join("a/b/loop")).is_ok();
        println!("link created: {linked}");
        let prog = Arc::new(Progress::default());
        create(&[d.join("a")], &d.join("a.zip"), &prog).unwrap();
        assert_eq!(extract(&d.join("a.zip"), &d.join("out"), &prog).unwrap(), 2);
        assert_eq!(std::fs::read(d.join("out/a/b/text.txt")).unwrap(), std::fs::read(d.join("a/b/text.txt")).unwrap());
        assert_eq!(std::fs::read(d.join("out/a/pic.jpg")).unwrap(), [7u8; 3000]);
        // dates come along (a ZIP counts in steps of two seconds)
        let when = |p: &str| std::fs::metadata(d.join(p)).unwrap().modified().unwrap();
        let (a, b) = (when("a/pic.jpg"), when("out/a/pic.jpg"));
        assert!(a.duration_since(b).or_else(|_| b.duration_since(a)).unwrap().as_secs() <= 2);
        // never over a file that is already there
        assert!(create(&[d.join("a")], &d.join("a/pic.jpg"), &prog).is_err());
        assert_eq!(std::fs::read(d.join("a/pic.jpg")).unwrap(), [7u8; 3000]);
        // the same name from two folders
        std::fs::write(d.join("pic.jpg"), "other").unwrap();
        create(&[d.join("a/pic.jpg"), d.join("pic.jpg")], &d.join("b.zip"), &prog).unwrap();
        assert_eq!(extract(&d.join("b.zip"), &d.join("out2"), &prog).unwrap(), 2);
        assert_eq!(std::fs::read(d.join("out2/pic (2).jpg")).unwrap(), b"other");
        // a self-extracting archive has a program in front; a cut-off table of contents is an error
        let zip = std::fs::read(d.join("b.zip")).unwrap();
        std::fs::write(d.join("sfx.zip"), [&[b'M'; 700][..], &zip].concat()).unwrap();
        assert_eq!(extract(&d.join("sfx.zip"), &d.join("out3"), &prog).unwrap(), 2);
        let mut short = zip.clone();
        let end = short.len() - 22;
        short[end + 10] = 9;
        std::fs::write(d.join("short.zip"), short).unwrap();
        assert!(extract(&d.join("short.zip"), &d.join("out4"), &prog).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
