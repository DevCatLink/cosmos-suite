//! Reads .7z files through the crate `sevenz-rust2` (Apache-2.0, pure Rust). Only the blocks with
//! wanted files are unpacked, one thread at a time, with a limit on the memory an archive may ask for.

use std::cell::Cell;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::Ordering;

use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, Error, Password};

use super::parts::Parts;
use super::rar::{Fail, memory};
use super::unpack::{Ctl, Each, Head, Want, What};

/// For the table of contents.
const HEADER_KB: usize = 512 << 10;

fn head(e: &ArchiveEntry) -> Head {
    // 7-Zip on Linux puts the Unix file type in the upper half; 0x400 marks a link made on Windows
    let a = if e.has_windows_attributes { e.windows_attributes } else { 0 };
    let unix = if a & 0x8000 != 0 { a >> 28 } else { 0 };
    let what = if e.is_directory { What::Dir } else if e.is_anti_item || a & 0x400 != 0 || !matches!(unix, 0 | 8) { What::Special } else { What::File };
    let mtime = if e.has_last_modified_date { u64::from(e.last_modified_date) } else { 0 };
    Head { name: e.name.clone().into_bytes(), size: if matches!(what, What::File) && e.has_stream { e.size } else { 0 }, what, mtime }
}

/// `password`: was one given, `locked`: is it about protected data.
fn explain(e: Error, password: bool, locked: bool) -> Fail {
    let wrong = || Fail::Password { wrong: true };
    match e {
        Error::PasswordRequired => Fail::Password { wrong: password },
        Error::MaybeBadPassword(_) if locked => wrong(),
        Error::ChecksumVerificationFailed | Error::NextHeaderCrcMismatch if password && locked => wrong(),
        Error::BadSignature(_) => "this isn't a 7z archive.".into(),
        Error::UnsupportedCompressionMethod(_) | Error::Unsupported(_) | Error::ExternalUnsupported | Error::UnsupportedVersion { .. } => "it was packed with a method that Cosmos Files doesn't know.".into(),
        Error::MaxMemLimited { actaul_kb, .. } => format!("unpacking it takes {} of memory, more than this PC can spare.", super::size_label((actaul_kb as u64).saturating_mul(1024))).into(),
        Error::Io(e, _) | Error::FileOpen(e, _) if e.raw_os_error().is_some() => Fail::Text(e.to_string()),
        _ => "the archive is damaged.".into(),
    }
}

/// Counts what is unpacked, and stops when the user cancels.
struct Counted<'a, 'b> { r: &'a mut dyn Read, ctl: &'a Ctl<'b> }

impl Read for Counted<'_, '_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.ctl.go_on()?;
        let n = self.r.read(b)?;
        self.ctl.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Does the table of contents, which is at the end, lie behind what is there?
fn cut_off(f: &mut Parts) -> bool {
    let mut h = [0u8; 32];
    let whole = f.read_exact(&mut h).is_ok();
    let at = |i: usize| u64::from_le_bytes(h[i..i + 8].try_into().unwrap_or_default());
    let _ = f.seek(SeekFrom::Start(0));
    whole && h.starts_with(b"7z") && at(12).saturating_add(at(20)).saturating_add(32) > f.len()
}

pub(super) fn walk(path: &Path, password: Option<&str>, ctl: &Ctl, want: Want, each: Each) -> Result<(), Fail> {
    let text = |e: std::io::Error| Fail::Text(e.to_string());
    let mut parts = Parts::open(path).map_err(text)?;
    if parts.is_split() && cut_off(&mut parts) { return Err("the end of the archive isn't there. The last part is missing or damaged.".into()); }
    let mut f = BufReader::with_capacity(256 << 10, parts);
    let pw = password.map(Password::from).unwrap_or_else(Password::empty);
    let given = password.is_some();
    // (protected names: what goes wrong with a password is most likely the password)
    let a = Archive::read_with_memory_limit(&mut f, &pw, HEADER_KB).map_err(|e| explain(e, given, given))?;
    let mut wanted = Vec::with_capacity(a.files.len());
    for e in &a.files { ctl.go_on().map_err(|e| Fail::Text(e.to_string()))?; wanted.push(want(&head(e))?); }
    let base = a.files.as_ptr() as usize;
    let index = |e: &ArchiveEntry| (e as *const ArchiveEntry as usize - base) / size_of::<ArchiveEntry>();
    // files without content and folders are in no block
    for (e, _) in a.files.iter().zip(&wanted).filter(|(e, w)| **w && !e.has_stream) { each(&head(e), &mut std::io::empty())?; }

    let spare_kb = (memory() / 2 / 1024) as usize;
    macro_rules! block { ($i:expr) => { BlockDecoder::new_with_memory_limit(1, spare_kb, $i, &a, &pw, &mut f) } }
    let is_wanted = |e: &ArchiveEntry| e.has_stream && wanted[index(e)];
    // block, its first entry, number of entries up to the last wanted one
    let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
    let mut total = 0u64;
    for i in 0..a.blocks.len() {
        let d = block!(i);
        let Some(last) = d.entries().iter().rposition(is_wanted) else { continue };
        total = d.entries()[..=last].iter().filter(|e| e.has_stream).fold(total, |t, e| t.saturating_add(e.size));
        jobs.push((i, index(&d.entries()[0]), last + 1));
    }
    ctl.total.store(total.max(1), Ordering::Relaxed);
    for (i, first, mut left) in jobs {
        let locked = (first..first + left).any(|n| a.is_file_encrypted(n));
        let mut fail = None;
        // the file being unpacked, for the message if the data turns out to be damaged
        let at = Cell::new(first);
        let r = block!(i).for_each_entries(&mut |e, r| {
            at.set(index(e));
            let mut r = Counted { r, ctl };
            let done = if is_wanted(e) { each(&head(e), &mut r) } else {
                std::io::copy(&mut r, &mut std::io::sink()).map(|_| ()).map_err(|_| Fail::Text(String::new()))
            };
            if let Err(e) = done { fail = Some(e); return Err(Error::Other("stopped".into())); }
            left -= 1;
            Ok(left > 0)
        });
        ctl.go_on().map_err(|e| Fail::Text(e.to_string()))?;
        match (r, fail) {
            // something with the drive, or damaged data: in a protected archive that is a wrong password
            (_, Some(Fail::Text(t))) if t.is_empty() || t.ends_with(super::unpack::DAMAGED) => {
                // (an archive is locked as a whole: if the first file came out, the password was right)
                if locked && at.get() == first { return Err(Fail::Password { wrong: given }); }
                return Err(if t.is_empty() { "the archive is damaged.".into() } else { Fail::Text(t) });
            }
            (_, Some(f)) => return Err(f),
            (Err(e), None) => return Err(explain(e, given, locked)),
            (Ok(_), None) => {}
        }
    }
    Ok(())
}
