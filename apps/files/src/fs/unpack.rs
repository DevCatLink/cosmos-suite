//! .tar, .tar.gz and .7z: what they have in common. `tar.rs` and `sevenz.rs` go through an archive
//! entry by entry (`walk`); here the entries become a table of contents or files on the drive, with
//! the same rules as for .zip and .rar: names go through `zip::safe_rel`, links to other places are
//! left out, and nothing grows beyond the size it was announced with or the room on the drive.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Error, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::archive::{Listed, Route};
use super::rar::{self, Fail};
use super::zip::{Progress, safe_rel};

pub(super) enum What {
    File,
    Dir,
    /// The same file as an earlier one with this name.
    Link(Vec<u8>),
    /// A link to some other place, a device…: left out.
    Special,
}

pub(super) struct Head { pub name: Vec<u8>, pub what: What, pub size: u64, /** FILETIME, 0 = none */ pub mtime: u64 }

/// Progress and the cancel button.
pub(super) struct Ctl<'a> { pub cancel: &'a AtomicBool, pub done: &'a AtomicU64, pub total: &'a AtomicU64 }

impl Ctl<'_> {
    pub fn go_on(&self) -> std::io::Result<()> { if self.cancel.load(Ordering::Relaxed) { Err(Error::other("Cancelled")) } else { Ok(()) } }
}

/// Asked once for every entry, in order.
pub(super) type Want<'a> = &'a mut dyn FnMut(&Head) -> Result<bool, Fail>;
/// Gets the content of the wanted ones.
pub(super) type Each<'a> = &'a mut dyn FnMut(&Head, &mut dyn Read) -> Result<(), Fail>;

/// How the message about a file ends that didn't come out right.
pub(super) const DAMAGED: &str = "is damaged.";

/// More entries than any real archive has; each takes memory.
const MAX_ENTRIES: usize = 3_000_000;

fn walk(archive: &Path, password: Option<&str>, ctl: &Ctl, want: Want, each: Each) -> Result<(), Fail> {
    let mut n = 0;
    let mut want = |h: &Head| {
        n += 1;
        if n > MAX_ENTRIES { return Err("it holds too many files.".into()); }
        want(h)
    };
    if super::archive::is_7z(archive) { super::sevenz::walk(archive, password, ctl, &mut want, each) } else { super::tar::walk(archive, ctl, &mut want, each) }
}

/// The table of contents for browsing.
pub(super) fn list(archive: &Path, password: Option<&str>, cancel: &AtomicBool, to: &mut dyn FnMut(Listed)) -> Result<(), Fail> {
    let (done, total) = Default::default();
    let mut sizes: HashMap<PathBuf, u64> = HashMap::new();
    walk(archive, password, &Ctl { cancel, done: &done, total: &total }, &mut |h| {
        let Some(rel) = safe_rel(&h.name) else { return Ok(false) };
        let size = match &h.what {
            What::Special => return Ok(false),
            What::Link(of) => match safe_rel(of).and_then(|r| sizes.get(&r)) { Some(s) => *s, None => return Ok(false) },
            _ => h.size,
        };
        let dir = matches!(h.what, What::Dir);
        if !dir { sizes.insert(rel.clone(), size); }
        to(Listed { rel, dir, size, mtime: h.mtime });
        Ok(false)
    }, &mut |_, _| Ok(()))
}

/// Unpack what `route` gives a place, with dates and the internet mark. `written` gets the finished
/// files. Returns how many links and special files were left out.
pub(super) fn take(archive: &Path, route: Route, dest: &Path, password: Option<&str>, prog: &Arc<Progress>, written: &mut Vec<PathBuf>) -> Result<u32, Fail> {
    let zone = if super::archive::is_7z(archive) { super::parts::Parts::open(archive).ok().and_then(|p| p.zone()) } else { rar::zone_of(archive) };
    let free = rar::free_space(dest);
    let (mut need, mut left_out) = (0u64, 0u32);
    let mut sizes: HashMap<PathBuf, u64> = HashMap::new();
    // where files went (for links to them), and which name took a place first
    let mut places: HashMap<PathBuf, PathBuf> = HashMap::new();
    let mut taken: HashMap<String, PathBuf> = HashMap::new();
    let mut buf = vec![0u8; 256 << 10];
    walk(archive, password, &Ctl { cancel: &prog.cancel, done: &prog.done, total: &prog.total }, &mut |h| {
        let Some(rel) = safe_rel(&h.name).filter(|r| route(r).is_some()) else { return Ok(false) };
        let size = match &h.what {
            What::Special => { left_out += 1; return Ok(false); }
            What::Link(of) => match safe_rel(of).and_then(|r| sizes.get(&r)) { Some(s) => *s, None => { left_out += 1; return Ok(false); } },
            _ => h.size,
        };
        need = need.saturating_add(size);
        if let Some(free) = free.filter(|f| *f < need) { return Err(rar::no_room(need, free)); }
        if !matches!(h.what, What::Dir) { sizes.insert(rel, size); }
        Ok(true)
    }, &mut |h, content| {
        let text = |e: Error| Fail::Text(e.to_string());
        let Some((rel, mut out)) = safe_rel(&h.name).and_then(|r| route(&r).map(|o| (r, o))) else { return Ok(()) };
        if let What::Dir = h.what { return std::fs::create_dir_all(&out).map_err(text); }
        if let Some(d) = out.parent() { std::fs::create_dir_all(d).map_err(text)?; }
        // "README" and "readme" are one name here, but two files where the archive was made
        if taken.entry(out.to_string_lossy().to_lowercase()).or_insert_with(|| rel.clone()) != &rel {
            out = super::unique_name(out.parent().unwrap_or(dest), &rel.file_name().unwrap_or_default().to_string_lossy());
        }
        let f = match &h.what {
            What::Link(of) => {
                let Some(from) = safe_rel(of).and_then(|r| places.get(&r)).filter(|p| **p != out) else { return Ok(()) };
                let mut from = File::open(from).map_err(text)?;
                let size = from.metadata().map_err(text)?.len();
                write_out(&mut from, size, &rel, &out, prog, &mut buf)?
            }
            _ => write_out(content, h.size, &rel, &out, prog, &mut buf)?,
        };
        rar::finish(&f, &out, h.mtime, zone);
        if places.insert(rel, out.clone()).is_none() { written.push(out); }
        Ok(())
    })?;
    Ok(left_out)
}

/// One file. If it doesn't come out whole it is removed again.
fn write_out(content: &mut dyn Read, size: u64, rel: &Path, out: &Path, prog: &Progress, buf: &mut [u8]) -> Result<File, Fail> {
    let name = || rel.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut w = BufWriter::with_capacity(1 << 20, File::create(out).map_err(|e| Fail::Text(format!("{}: {e}", name())))?);
    let r = (|| {
        let mut n = 0u64;
        loop {
            if prog.cancel.load(Ordering::Relaxed) { return Err("Cancelled".into()); }
            let got = match content.read(buf) {
                Ok(0) if n == size => return w.flush().map_err(|e| Fail::Text(format!("{}: {e}", name()))),
                Ok(k) if k > 0 && n + k as u64 <= size => k,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                // the drive itself has a problem
                Err(e) if e.raw_os_error().is_some() => return Err(Fail::Text(e.to_string())),
                _ => return Err(Fail::Text(format!("{} {DAMAGED}", name()))),
            };
            w.write_all(&buf[..got]).map_err(|e| Fail::Text(format!("{}: {e}", name())))?;
            n += got as u64;
        }
    })();
    match r {
        Ok(()) => w.into_inner().map_err(|e| Fail::Text(e.to_string())),
        Err(e) => {
            // (without writing the rest first)
            drop(w.into_parts());
            let _ = std::fs::remove_file(out);
            Err(e)
        }
    }
}

/// " (2 links or special files left out)" or nothing.
pub(super) fn left_out(n: u32) -> String {
    match n { 0 => String::new(), 1 => " (1 link or special file left out)".into(), n => format!(" ({n} links or special files left out)") }
}

/// Everything into the new folder `dest`. Returns the message for the user.
pub fn extract(archive: &Path, dest: &Path, password: Option<&str>, prog: &Arc<Progress>) -> Result<String, Fail> {
    std::fs::create_dir_all(dest).map_err(|e| Fail::Text(e.to_string()))?;
    let folder = dest.file_name().unwrap_or_default().to_string_lossy();
    let mut written = Vec::new();
    match take(archive, &|rel| Some(dest.join(rel)), dest, password, prog, &mut written) {
        Ok(n) => Ok(format!("Extracted {} to {folder}{}", rar::files(written.len()), left_out(n))),
        Err(e) => {
            // the job starts over with another password: leave nothing behind
            if matches!(e, Fail::Password { .. }) { for f in &written { let _ = std::fs::remove_file(f); } }
            rar::remove_empty(dest);
            Err(match e {
                Fail::Text(t) if t.ends_with(DAMAGED) && !written.is_empty() => format!("{t} {} went to {folder}.", rar::files(written.len())).into(),
                e => e,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("galaxy-files-unpack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Everything below `d`: "folder/" and "file=content".
    fn tree(d: &Path) -> Vec<String> {
        fn walk(d: &Path, base: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let rel = e.path().strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if e.path().is_dir() { out.push(format!("{rel}/")); walk(&e.path(), base, out); }
                else { out.push(format!("{rel}={}", String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).trim_end())); }
            }
        }
        let mut v = Vec::new();
        walk(d, d, &mut v);
        v.sort();
        v
    }

    fn unpack(a: &Path, to: &Path, pw: Option<&str>) -> Result<String, Fail> { extract(a, to, pw, &Arc::new(Progress::default())) }

    /// One TAR entry; `edit` changes its header before the checksum is made.
    fn entry(name: &str, kind: u8, link: &str, data: &[u8], edit: impl Fn(&mut [u8])) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        h[136..148].copy_from_slice(b"14616101331\0");
        h[156] = kind;
        h[157..157 + link.len()].copy_from_slice(link.as_bytes());
        h[257..265].copy_from_slice(b"ustar\x0000");
        edit(&mut h);
        h[148..156].fill(b' ');
        let sum: u32 = h.iter().map(|b| *b as u32).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        h.extend(data);
        h.resize(h.len().next_multiple_of(512), 0);
        h
    }
    fn file(name: &str, data: &str) -> Vec<u8> { entry(name, b'0', "", data.as_bytes(), |_| {}) }
    fn gz(b: &[u8]) -> Vec<u8> { let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()); e.write_all(b).unwrap(); e.finish().unwrap() }

    #[test]
    fn tar_hostile_and_odd() {
        let d = dir("tar");
        let end = vec![0u8; 1024];
        let go = |name: &str, bytes: &[u8]| {
            let (a, to) = (d.join(name), d.join("in/out"));
            std::fs::write(&a, bytes).unwrap();
            std::fs::create_dir_all(d.join("in")).unwrap();
            let r = unpack(&a, &to, None);
            let t = if to.exists() { tree(&to) } else { Vec::new() };
            let _ = std::fs::remove_dir_all(&to);
            assert_eq!(std::fs::read_dir(d.join("in")).unwrap().count(), 0, "{name} wrote elsewhere");
            (r, t)
        };
        // nothing may leave the folder, by name or by link
        let (r, t) = go("evil.tar", &[file("../up.txt", "x"), file("/abs.txt", "x"), file("C:/drive.txt", "x"), file("a/../../up.txt", "x"), file("..\\back.txt", "x"),
            entry("link", b'2', "..", b"", |_| {}), file("link/through.txt", "kept inside"), entry("hard", b'1', "../../secret", b"", |_| {}), file("NUL", "nul"), file("ok.txt", "ok"), end.clone()].concat());
        assert_eq!(r.unwrap(), "Extracted 3 files to out (2 links or special files left out)");
        assert_eq!(t, ["_NUL=nul", "link/", "link/through.txt=kept inside", "ok.txt=ok"]);
        // a link to a file in the archive, the same name again, names that differ only in case
        let (r, t) = go("odd.tar", &[file("a.txt", "one"), entry("b.txt", b'1', "a.txt", b"", |_| {}), file("a.txt", "two"), file("A.txt", "three"), entry("d/", b'0', "", b"", |_| {}), end.clone()].concat());
        assert_eq!((r.unwrap().as_str(), t), ("Extracted 3 files to out", ["A (2).txt=three", "a.txt=two", "b.txt=one", "d/"].map(String::from).to_vec()));
        // long names, GNU and pax, and pax sizes
        let long = "n".repeat(120);
        let pax = |s: &str| { let mut n = s.len() + 2; while n != s.len() + 1 + n.to_string().len() + 1 { n += 1; } format!("{n} {s}\n") };
        let records = [pax("path=pax/ü.txt"), pax("size=3"), pax("mtime=1700000000.5")].concat();
        let (r, t) = go("long.tar", &[entry("././@LongLink", b'L', "", format!("{long}\0").as_bytes(), |_| {}), file("short", "gnu"),
            entry("x", b'x', "", records.as_bytes(), |_| {}), file("cut", "pax"), entry("p", b'0', "", b"prefix", |h| h[345..348].copy_from_slice(b"dir")), end.clone()].concat());
        assert!(r.is_ok());
        assert_eq!(t, ["dir/".to_string(), "dir/p=prefix".into(), format!("{long}=gnu"), "pax/".into(), "pax/ü.txt=pax".into()]);
        // damaged ones: an error, and never a file that isn't whole
        let good = [file("ok.txt", "ok"), file("cut.txt", &"c".repeat(3000)), end.clone()].concat();
        let whole = format!("cut.txt={}", "c".repeat(3000));
        for (name, bytes, says) in [
            ("no.tar", vec![7u8; 2000], "isn't a TAR"), ("empty.tar", Vec::new(), "isn't a TAR"), ("short.tar", good[..2000].to_vec(), "cut.txt is damaged. 1 file went to out."),
            ("header.tar", [good[..1024].to_vec(), vec![9; 512]].concat(), "damaged"), ("short.tar.gz", { let z = gz(&good); z[..z.len() - 12].to_vec() }, "archive"),
            ("huge.tar", entry("h", b'0', "", b"", |h| { h[124..136].fill(0xFF); h[124] = 0x80; }), "damaged"),
            ("big.tar", entry("h", b'0', "", b"", |h| h[124..136].copy_from_slice(b"77777777777\0")), ""),
            ("space.tar", entry("h", b'0', "", b"", |h| { h[124..136].fill(0); h[124] = 0x80; h[129] = 1; }), "are free"),
            ("name.tar", entry("h", b'L', "", b"", |h| h[124..136].copy_from_slice(b"77777777777\0")), "damaged"),
            ("pax.tar", [entry("x", b'x', "", b"99 path=a\n", |_| {}), file("a", "a")].concat(), "damaged")] {
            let (r, t) = go(name, &bytes);
            let Err(Fail::Text(e)) = r else { panic!("{name}: {r:?}") };
            assert!(e.contains(says) && t.iter().all(|f| f == "ok.txt=ok" || *f == whole), "{name}: {e} {}", t.len());
        }
        // the checksum at the end of the gzip file
        let mut z = gz(&good);
        let n = z.len();
        assert_eq!(go("good.tar.gz", &z).0.unwrap(), "Extracted 2 files to out");
        assert_eq!(go("two.tgz", &[gz(&good[..700]), gz(&good[700..]), b"more".to_vec()].concat()).0.unwrap(), "Extracted 2 files to out");
        z[n - 6] ^= 1;
        assert!(go("crc.tar.gz", &z).0.is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sevenz_files() {
        let d = dir("7z");
        let at = |n: &str| std::env::var_os("GALAXY_7Z_SAMPLES").map(|s| PathBuf::from(s).join(n)).filter(|p| p.exists()).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/7z").join(n));
        let want = ["small/", "small/eins.txt=eins", "small/sub/", "small/sub/größe.txt=zwei", "small/sub/leer.txt="];
        assert_eq!(unpack(&at("plain.7z"), &d.join("a"), None).unwrap(), "Extracted 3 files to a (1 link or special file left out)");
        assert_eq!(tree(&d.join("a")), want);
        let t = std::fs::metadata(d.join("a/small/eins.txt")).unwrap().modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(t.as_secs(), 1_714_979_289);
        for n in ["locked.7z", "locked-names.7z"] {
            for (pw, wrong) in [(None, false), (Some("nope"), true)] {
                let r = unpack(&at(n), &d.join("b"), pw);
                assert!(matches!(r, Err(Fail::Password { wrong: w }) if w == wrong), "{n} {pw:?}: {r:?}");
                assert!(!d.join("b").exists());
            }
            unpack(&at(n), &d.join("c"), Some("secret")).unwrap();
            assert_eq!(tree(&d.join("c")), want);
            std::fs::remove_dir_all(d.join("c")).unwrap();
        }
        std::fs::write(d.join("no.7z"), "no").unwrap();
        assert!(unpack(&d.join("no.7z"), &d.join("d"), None).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// With GALAXY_7Z_SAMPLES: unpack everything in `in` to `out` (compared by a script), then
    /// damaged ones in `fuzz`, which must never crash, hang or write elsewhere.
    #[test]
    fn unpack_corpus_and_fuzz() {
        let Some(s) = std::env::var_os("GALAXY_7Z_SAMPLES").map(PathBuf::from).filter(|s| s.join("in").exists()) else { return };
        for e in std::fs::read_dir(s.join("in")).unwrap().flatten() {
            let t = std::time::Instant::now();
            let r = unpack(&e.path(), &s.join("out").join(e.file_name()), Some("secret"));
            println!("{}: {r:?} {:?}", e.file_name().to_string_lossy(), t.elapsed());
        }
        let d = dir("fuzz");
        let (mut ok, mut bad, mut crashed, mut slowest) = (0, 0, Vec::new(), (std::time::Duration::ZERO, String::new()));
        for e in std::fs::read_dir(s.join("fuzz")).into_iter().flatten().flatten() {
            let (t, name) = (std::time::Instant::now(), e.file_name().to_string_lossy().into_owned());
            std::fs::create_dir_all(d.join("in")).unwrap();
            let r = std::panic::catch_unwind(|| {
                let _ = list(&e.path(), Some("secret"), &AtomicBool::new(false), &mut |_| {});
                unpack(&e.path(), &d.join("in/out"), Some("secret")).is_ok()
            });
            match r { Ok(true) => ok += 1, Ok(false) => bad += 1, Err(_) => crashed.push(name.clone()) }
            slowest = slowest.max((t.elapsed(), name));
            let _ = std::fs::remove_dir_all(d.join("in/out"));
        }
        println!("{ok} unpacked, {bad} refused, slowest {slowest:?}, crashed {crashed:?}");
        assert!(crashed.is_empty());
        assert!(tree(&d).iter().all(|t| t == "in/"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
