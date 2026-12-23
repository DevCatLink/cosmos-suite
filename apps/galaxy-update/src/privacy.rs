//! The last look before anything goes to the update server: no login name, home address, key file
//! name, Windows user name, access code or private key in a release, not in its programs (also as
//! UTF-16 text) and not inside its archives. What to look for comes from this PC's own settings,
//! so none of it is built in here. More words, one per line: `Publish\private-words.txt`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::paths::Paths;
use crate::{access, sys};

/// Something that must not be published, and what it is in plain words (the only part ever shown).
struct Needle { text: Vec<u8>, what: &'static str, whole: bool }

pub struct Check { needles: Vec<Needle>, first: [bool; 256] }

/// User names too common to search for on their own; their folder (`Users\<name>\`) still counts.
const COMMON: &[&str] = &["user", "users", "admin", "administrator", "owner", "guest", "root", "home", "test"];

impl Check {
    pub fn of_this_pc(p: &Paths) -> Check {
        let c = Config::load_from(p);
        let mut words = vec![
            (c.user.clone(), "the server login name"), (c.lan_host.clone(), "the home network address"),
            (c.key_file.clone(), "the SSH key file name"), (std::env::var("USERNAME").unwrap_or_default(), "the Windows user name"),
        ];
        if let Some(code) = access::load(p) {
            words.push((code.grouped().replace('-', ""), "the access code"));
            words.push((code.grouped(), "the access code"));
        }
        for l in std::fs::read_to_string(p.publish().join("private-words.txt")).unwrap_or_default().trim_start_matches('\u{feff}').lines() {
            words.push((l.to_string(), "a word from private-words.txt"));
        }
        Check::new(words)
    }

    pub fn new(words: Vec<(String, &'static str)>) -> Check {
        let mut n = vec![];
        for (w, what) in words {
            let w = w.trim().to_lowercase();
            // the other addresses of the home network say as much as the server's own
            if let Ok(a) = w.parse::<std::net::Ipv4Addr>() && a.is_private() {
                let [a, b, c, _] = a.octets();
                n.push(Needle { text: format!("{a}.{b}.{c}.").into_bytes(), what, whole: false });
            }
            if w.is_empty() { continue; }
            for path in [format!("users\\{w}\\"), format!("users/{w}/"), format!("/home/{w}/")] { n.push(Needle { text: path.into_bytes(), what, whole: false }); }
            if w.len() >= 3 && !COMMON.contains(&w.as_str()) { n.push(Needle { text: w.into_bytes(), what, whole: true }); }
        }
        // in two parts, so this program doesn't find itself
        for kind in ["", "rsa ", "ec ", "dsa ", "openssh ", "encrypted "] {
            n.push(Needle { text: [b"-----begin ", kind.as_bytes(), b"private", b" key-----"].concat(), what: "a private key", whole: false });
        }
        let mut first = [false; 256];
        for x in &n { first[x.text[0] as usize] = true; }
        Check { needles: n, first }
    }

    /// What was found in this text or program, if anything.
    pub fn bytes(&self, data: &[u8]) -> Option<&'static str> {
        let low = data.to_ascii_lowercase();
        self.look(&low).or_else(|| {
            if !low.contains(&0) { return None; }
            // UTF-16 text in programs
            self.look(&low.into_iter().filter(|b| *b != 0).collect::<Vec<_>>())
        })
    }

    fn look(&self, low: &[u8]) -> Option<&'static str> {
        for (i, b) in low.iter().enumerate() {
            if !self.first[*b as usize] { continue; }
            for n in &self.needles {
                if !low[i..].starts_with(&n.text) { continue; }
                let (before, after) = (i.checked_sub(1).map(|j| low[j]), low.get(i + n.text.len()));
                let open = |c: Option<&u8>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
                if !n.whole || (open(before.as_ref()) && open(after)) { return Some(n.what); }
            }
        }
        None
    }

    /// Stops with an error that names the file and the kind of detail, never the detail itself.
    pub fn file(&self, path: &Path, shown: &str) -> Result<()> { self.file_at(path, shown, 0) }

    pub fn text(&self, text: &str, shown: &str) -> Result<()> {
        match self.bytes(text.as_bytes()) { Some(what) => Err(found(shown, what)), None => Ok(()) }
    }

    fn file_at(&self, path: &Path, shown: &str, depth: usize) -> Result<()> {
        self.text(shown, "a file name")?;
        let data = std::fs::read(path)?;
        if let Some(what) = self.bytes(&data) { return Err(found(shown, what)); }
        if !is_archive(shown, &data) { return Ok(()); }
        drop(data);
        if depth >= 4 { return Err(Error::Failed(format!("Nothing was published: {shown} has too many archives inside each other to check."))); }
        let names = tar(path, "-tf", None, shown)?;
        if let Some(what) = self.bytes(&names) { return Err(found(shown, what)); }
        if let Some(what) = self.bytes(&tar(path, "-xOf", None, shown)?) { return Err(found(shown, what)); }
        for name in String::from_utf8_lossy(&names).lines().filter(|n| is_inner_archive(n)) {
            let tmp = Temp::new(&tar(path, "-xOf", Some(name), shown)?)?;
            self.file_at(&tmp.0, &format!("{shown} > {name}"), depth + 1)?;
        }
        Ok(())
    }
}

fn found(shown: &str, what: &str) -> Error {
    Error::Failed(format!("Nothing was published: {shown} contains {what}. Everything on the server can end up with others, so build it without that first."))
}

const PACKED: &[&str] = &[".tar", ".gz", ".tgz", ".xz", ".bz2", ".zst", ".7z"];

/// By name or by content (a .zip or .apk always starts with PK).
fn is_archive(name: &str, data: &[u8]) -> bool {
    let n = name.to_lowercase();
    PACKED.iter().any(|e| n.ends_with(e)) || data.starts_with(b"PK\x03\x04") || data.starts_with(&[0x1f, 0x8b])
}

/// A name inside an archive that has to be looked into as well.
fn is_inner_archive(name: &str) -> bool {
    let n = name.to_lowercase();
    PACKED.iter().chain(&[".zip", ".apk", ".jar", ".docx", ".xlsx"]).any(|e| n.ends_with(e))
}

/// Windows' own tar.exe reads tar, gz, zip and the like. `-O` writes the contents to its output,
/// so nothing is unpacked to disk.
fn tar(archive: &Path, mode: &str, member: Option<&str>, shown: &str) -> Result<Vec<u8>> {
    let exe = if cfg!(windows) { PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32").join("tar.exe") } else { "tar".into() };
    let mut c = Command::new(exe);
    // in the archive's folder: "C:\…" would look like a host name to some versions
    if let Some(d) = archive.parent().filter(|d| !d.as_os_str().is_empty()) { c.current_dir(d); }
    c.arg(mode).arg(Path::new(".").join(archive.file_name().unwrap_or_default()));
    if let Some(m) = member { c.arg("--").arg(m); }
    let o = sys::no_window(c.stdin(Stdio::null())).output();
    match o {
        Ok(o) if o.status.success() => Ok(o.stdout),
        _ => Err(Error::Failed(format!("Nothing was published: couldn't look inside {shown} to check it for private details."))),
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new(data: &[u8]) -> Result<Temp> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let t = Temp(std::env::temp_dir().join(format!("galaxy-check-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))));
        std::fs::write(&t.0, data)?;
        Ok(t)
    }
}
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

#[cfg(test)]
mod tests {
    use super::*;

    fn check() -> Check {
        Check::new(vec![("maxmuster".into(), "the server login name"), ("192.168.7.20".into(), "the home network address"),
            ("home_key".into(), "the SSH key file name"), ("Admin".into(), "the Windows user name"), ("".into(), "x"), ("Max".into(), "a word from private-words.txt")])
    }

    #[test]
    fn finds_details_in_text_and_programs() {
        let c = check();
        let utf16: Vec<u8> = "xx C:\\Users\\Admin\\src".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        for (bad, what) in [(&b"ssh MaxMuster@srv"[..], "the server login name"), (b"http://192.168.7.99/", "the home network address"), (b"-i .ssh/home_key.pub", "the SSH key file name"),
            (b"Hello Max!", "a word from private-words.txt"), (&utf16, "the Windows user name"), (&[&b"-----BEGIN OPENSSH "[..], b"PRIVATE KEY-----"].concat(), "a private key")] {
            assert_eq!(c.bytes(bad), Some(what));
        }
        for good in [&b"Maximum, maxmusters, 192.168.70.20, admin rights"[..], b"BEGIN PUBLIC KEY", b"", b"home_keys"] { assert_eq!(c.bytes(good), None, "{good:?}"); }
    }

    #[test]
    fn looks_inside_archives() {
        let d = std::env::temp_dir().join(format!("gu-privacy-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let run = |a: &[&str]| assert!(Command::new("tar").current_dir(&d).args(a).status().unwrap().success());
        std::fs::write(d.join("good.txt"), "fine").unwrap();
        std::fs::write(d.join("bad.txt"), "from maxmuster").unwrap();
        run(&["-czf", "good.tar.gz", "good.txt"]);
        run(&["-czf", "inner.tar.gz", "bad.txt"]);
        run(&["-czf", "outer.tar.gz", "good.txt", "inner.tar.gz"]);
        std::fs::write(d.join("broken.tar.gz"), "not an archive").unwrap();
        let c = check();
        assert!(c.file(&d.join("good.tar.gz"), "good.tar.gz").is_ok());
        for f in ["inner.tar.gz", "outer.tar.gz", "broken.tar.gz"] {
            let e = c.file(&d.join(f), f).unwrap_err().to_string();
            assert!(e.starts_with("Nothing was published") && !e.contains("maxmuster"), "{e}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
