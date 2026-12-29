//! Archives that were split into several files, read as if they were one. Two kinds:
//!
//! - cut into pieces: `film.zip.001`, `film.zip.002`… (7-Zip and many others; `.7z.001` too). Put
//!   one after the other they are the archive.
//! - a ZIP over several "disks": `film.z01`, `film.z02`… and `film.zip` as the last one (WinZip,
//!   WinRAR, zip -s). Its table of contents counts positions from the start of each disk.
//!
//! Any part can be opened. A part that isn't there is named before anything is unpacked.

use std::fs::File;
use std::io::{Error, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Parts cut into pieces need their full name for that, ".001" alone can be anything.
const CUT: [&str; 2] = [".zip", ".7z"];

/// What the name of a part says.
#[derive(Debug, PartialEq)]
pub(super) enum Part<'a> {
    /// "film.zip" + "002"
    Cut(&'a str, &'a str),
    /// "film", for .z01, .z02… The last part has the plain name film.zip.
    Disk(&'a str),
}

fn digits(s: &str, at_least: usize) -> bool { (at_least..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) }

pub(super) fn part_of(name: &str) -> Option<Part<'_>> {
    let (base, ext) = name.rsplit_once('.')?;
    if digits(ext, 3) {
        return CUT.iter().any(|x| base.len() > x.len() && base.get(base.len() - x.len()..).is_some_and(|e| e.eq_ignore_ascii_case(x))).then_some(Part::Cut(base, ext));
    }
    // (.z80 is source code or a saved game of old home computers. From the other parts it is still found.)
    let z = ext.get(..1).is_some_and(|z| z.eq_ignore_ascii_case("z")) && digits(&ext[1..], 2) && &ext[1..] != "80";
    (z && !base.is_empty()).then_some(Part::Disk(base))
}

fn missing(which: &str, name: &str) -> Error { Error::other(format!("{which} \"{name}\" is missing. All parts have to be in the same folder.")) }

/// One archive file, or all parts of a split one.
pub(super) struct Parts {
    /// path, first position, length
    files: Vec<(PathBuf, u64, u64)>,
    /// Is it a ZIP over several disks?
    disks: bool,
    len: u64,
    pos: u64,
    /// The part that is open: number and position in it.
    open: (usize, File, u64),
}

impl Parts {
    pub fn open(path: &Path) -> Result<Parts> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match part_of(&name) {
            Some(Part::Cut(base, _)) => Parts::new(cut(path, base)?, false),
            Some(Part::Disk(base)) => {
                let last = path.with_file_name(format!("{base}.zip"));
                if !last.is_file() { return Err(missing("the last part", &format!("{base}.zip"))); }
                Parts::of_zip(&last, base)
            }
            None if super::archive::is_zip(path) => Parts::of_zip(path, name.get(..name.len() - 4).unwrap_or(&name)),
            None => Parts::new(vec![path.to_path_buf()], false),
        }
    }

    /// A .zip: complete, or the last disk of several.
    fn of_zip(zip: &Path, base: &str) -> Result<Parts> {
        // (a damaged one is dealt with when its table of contents is read)
        let before = super::zip::disks_before(&mut File::open(zip)?).unwrap_or(0);
        let mut files = Vec::new();
        for n in 1..=before {
            let name = format!("{base}.z{n:02}");
            let p = zip.with_file_name(&name);
            // (the number comes from the file: the first part that isn't there ends the loop)
            if !p.is_file() { return Err(missing("the part", &name)); }
            files.push(p);
        }
        files.push(zip.to_path_buf());
        Parts::new(files, before > 0)
    }

    fn new(paths: Vec<PathBuf>, disks: bool) -> Result<Parts> {
        let mut files = Vec::with_capacity(paths.len());
        let mut len = 0u64;
        for p in paths {
            let n = std::fs::metadata(&p)?.len();
            files.push((p, len, n));
            len += n;
        }
        let first = File::open(&files[0].0)?;
        Ok(Parts { files, disks, len, pos: 0, open: (0, first, 0) })
    }

    pub fn len(&self) -> u64 { self.len }

    pub fn is_split(&self) -> bool { self.files.len() > 1 || part_of(&self.files[0].0.file_name().unwrap_or_default().to_string_lossy()).is_some() }

    pub fn has_disks(&self) -> bool { self.disks }

    /// The position in the whole of `offset` on a disk. Everything else counts from the very start.
    pub fn at(&self, disk: u32, offset: u64) -> Option<u64> {
        if !self.disks { return Some(offset); }
        self.files.get(disk as usize)?.1.checked_add(offset)
    }

    /// The internet mark, if any of the parts has it.
    pub fn zone(&self) -> Option<u8> { self.files.iter().filter_map(|f| super::rar::zone_of(&f.0)).max() }
}

/// All pieces of `base` ("film.zip") next to `path`, in order.
fn cut(path: &Path, base: &str) -> Result<Vec<PathBuf>> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let key = base.to_lowercase();
    let mut found: Vec<(u32, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(Part::Cut(b, n)) = part_of(&name) && b.to_lowercase() == key && let Ok(n) = n.parse() && n > 0 { found.push((n, e.path())); }
    }
    found.sort();
    // (film.zip.001 next to film.zip.0001: whose parts belong together can't be told)
    found.dedup_by_key(|f| f.0);
    for (i, f) in found.iter().enumerate() {
        let n = i as u32 + 1;
        if f.0 != n { return Err(missing(if n == 1 { "the first part" } else { "the part" }, &format!("{base}.{n:03}"))); }
    }
    if found.is_empty() { return Err(missing("the first part", &format!("{base}.001"))); }
    Ok(found.into_iter().map(|f| f.1).collect())
}

impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if buf.is_empty() || self.pos >= self.len { return Ok(0); }
        // the last part that starts at or before here (empty ones have the same start as the next)
        let i = self.files.partition_point(|f| f.1 <= self.pos) - 1;
        let (path, start, len) = &self.files[i];
        let at = self.pos - start;
        if self.open.0 != i { self.open = (i, File::open(path)?, 0); }
        if self.open.2 != at { self.open.1.seek(SeekFrom::Start(at))?; self.open.2 = at; }
        let room = (len - at).min(buf.len() as u64) as usize;
        let n = self.open.1.read(&mut buf[..room])?;
        // shorter than it was a moment ago
        if n == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()); }
        self.open.2 += n as u64;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Parts {
    fn seek(&mut self, to: SeekFrom) -> Result<u64> {
        let p = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = p.ok_or_else(|| Error::from(std::io::ErrorKind::InvalidInput))?;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::archive;
    use crate::fs::rar::Fail;
    use crate::fs::zip::{self, Progress};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("galaxy-files-parts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn prog() -> Arc<Progress> { Arc::new(Progress::default()) }

    fn why(a: &Path) -> String {
        match archive::read_dir(a, Path::new(""), 0, &AtomicBool::new(false)) { Err(Fail::Text(t)) => t, Err(Fail::Password { .. }) => "password".into(), Ok(_) => "opened".into() }
    }

    #[test]
    fn part_names() {
        assert_eq!(part_of("film.zip.002"), Some(Part::Cut("film.zip", "002")));
        assert_eq!(part_of("Film.7Z.001"), Some(Part::Cut("Film.7Z", "001")));
        assert_eq!(part_of("größe.Z01"), Some(Part::Disk("größe")));
        assert_eq!(part_of("a.z100"), Some(Part::Disk("a")));
        for n in ["film.zip", "film.001", ".zip.001", "film.zip.01", "film.zip.0x1", ".z01", "game.z80", "a.z1", "a.zü1", "a.ü01", "a.zip.123456", "rar.rar.001", "z01"] { assert_eq!(part_of(n), None, "{n}"); }
        assert!(archive::is_archive(Path::new(r"C:\x\film.ZIP.001")) && archive::is_zip(Path::new(r"C:\x\film.zip.001")) && archive::is_zip(Path::new("film.z02")));
        assert!(!archive::is_zip(Path::new("film.7z.001")) && archive::is_archive(Path::new("film.7z.001")));
        for n in ["film.zip.001", "film.z01", "film.zip", "film.7z.003"] { assert_eq!(archive::stem(Path::new(n)), "film"); }
        let set = |v: &[&str]| archive::one_set(&v.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert!(set(&[r"C:\film.z01", r"C:\film.z02", r"C:\Film.zip"]) && set(&[r"C:\a.zip.001", r"C:\a.zip.002"]) && set(&[r"C:\a.part1.rar", r"C:\a.part2.rar"]));
        assert!(!set(&[r"C:\a.zip", r"C:\b.zip"]) && !set(&[r"C:\a.zip", r"C:\a.7z"]) && !set(&[r"C:\a.tar", r"C:\a.tgz"]) && !set(&[]));
    }

    /// Cut at every size: parts that end inside a header, the table of contents or the last record.
    #[test]
    fn cut_zip() {
        let d = dir("cut");
        std::fs::create_dir_all(d.join("in/sub")).unwrap();
        let mut x = 1u32;
        let noise: Vec<u8> = (0..5000).map(|_| { x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (x >> 24) as u8 }).collect();
        std::fs::write(d.join("in/noise.bin"), &noise).unwrap();
        std::fs::write(d.join("in/sub/größe.txt"), "hello ".repeat(700)).unwrap();
        zip::create(&[d.join("in")], &d.join("w.zip"), &prog()).unwrap();
        let whole = std::fs::read(d.join("w.zip")).unwrap();
        for size in [7, 100, 1021, whole.len() - 1, whole.len()] {
            let p = d.join(format!("p{size}"));
            std::fs::create_dir(&p).unwrap();
            for (i, c) in whole.chunks(size).enumerate() { std::fs::write(p.join(format!("w.zip.{:03}", i + 1)), c).unwrap(); }
            let some = p.join(if size < 1000 { "w.zip.004" } else { "w.zip.001" });
            assert_eq!(zip::extract(&some, &p.join("out"), &prog()).unwrap(), 2);
            assert_eq!(std::fs::read(p.join("out/in/noise.bin")).unwrap(), noise);
            assert_eq!(std::fs::read(p.join("out/in/sub/größe.txt")).unwrap(), std::fs::read(d.join("in/sub/größe.txt")).unwrap());
            // one file out of it
            std::fs::create_dir(p.join("one")).unwrap();
            let t = archive::take(&some, &[PathBuf::from(r"in\sub\größe.txt")], &p.join("one"), &prog()).unwrap();
            assert_eq!(t.tops, [p.join(r"one\größe.txt")]);
        }
        // parts that are missing: named, and nothing is written
        let p = d.join("p1021");
        let last = std::fs::read_dir(&p).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with("w.")).count();
        let last = p.join(format!("w.zip.{last:03}"));
        std::fs::rename(&last, p.join("away")).unwrap();
        // (not .001: its table of contents is still in the cache)
        let t = why(&p.join("w.zip.002"));
        assert!(t.contains("last part"), "{t} {}", last.display());
        std::fs::rename(p.join("away"), &last).unwrap();
        std::fs::rename(p.join("w.zip.002"), p.join("away")).unwrap();
        assert!(why(&p.join("w.zip.003")).starts_with("the part \"w.zip.002\" is missing"));
        std::fs::rename(p.join("w.zip.001"), p.join("away1")).unwrap();
        assert!(why(&p.join("w.zip.003")).starts_with("the first part \"w.zip.001\" is missing"));
        assert!(zip::extract(&p.join("w.zip.003"), &p.join("no"), &prog()).is_err() && !p.join("no").exists());
        // a lone last disk, and one without it
        std::fs::write(d.join("x.z01"), "x").unwrap();
        assert!(why(&d.join("x.z01")).starts_with("the last part \"x.zip\" is missing"));
        // the mark from the internet on any part
        if std::fs::write(d.join("p100/w.zip.002:Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n").is_ok() && crate::fs::rar::zone_of(&d.join("p100/w.zip.002")).is_some() {
            assert_eq!(Parts::open(&d.join("p100/w.zip.001")).unwrap().zone(), Some(3));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Archives made by other programs: GALAXY_SPLIT_SAMPLES=<folder>, each in a folder of its own
    /// that holds its parts, `expect` = the files that went in, and in `open` the part to open.
    #[test]
    fn split_samples() {
        let Some(s) = std::env::var_os("GALAXY_SPLIT_SAMPLES").map(PathBuf::from) else { return };
        fn files(d: &Path, base: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() { files(&e.path(), base, out); } else { out.push((e.path().strip_prefix(base).unwrap().to_path_buf(), std::fs::read(e.path()).unwrap())); }
            }
            out.sort();
        }
        let out = dir("samples");
        let mut n = 0;
        for e in std::fs::read_dir(&s).unwrap().flatten().filter(|e| e.path().join("open").exists()) {
            let name = e.file_name().to_string_lossy().into_owned();
            let a = e.path().join(std::fs::read_to_string(e.path().join("open")).unwrap().trim());
            let to = out.join(&name);
            let t = std::time::Instant::now();
            if archive::is_zip(&a) { zip::extract(&a, &to, &prog()).unwrap_or_else(|x| panic!("{name}: {x}")); }
            else { crate::fs::unpack::extract(&a, &to, Some("secret"), &prog()).unwrap_or_else(|x| panic!("{name}: {x:?}")); }
            let (mut want, mut got) = (Vec::new(), Vec::new());
            files(&s.join("expect"), &s.join("expect"), &mut want);
            files(&to, &to, &mut got);
            assert!(want == got, "{name} differs");
            assert_eq!(why(&a), if archive::is_zip(&a) || !name.contains("pwn") { "opened" } else { "password" }, "{name}");
            println!("{name}: {} files in {:?}", got.len(), t.elapsed());
            n += 1;
        }
        assert!(n > 0);
        let _ = std::fs::remove_dir_all(&out);
    }
}
