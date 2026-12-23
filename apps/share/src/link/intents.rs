//! Links from the phone apps that act on files they just sent (spec: galaxy-link-android/API.md):
//! - `galaxystudio:open?name=<file>`: open that received file with its default app.
//! - `galaxystudio:compose?to=&cc=&subject=&body=&attach=<file>…`: Cosmos Mail draft with those
//!   files attached (Mail's "Continue on laptop").
//! - `mailto:`: Cosmos Mail (or the default mail app).
//!
//! The link may arrive before the files (they're queued on the phone), so requests wait up to
//! 10 minutes for their files. Strict rules: only plain file names of files received from the
//! phone in this session (no paths, no ".."), and files that could run code are shown in
//! Cosmos Files instead of being opened.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const KEEP: Duration = Duration::from_secs(600);
/// Never started directly, even if the phone asks: shown in Files instead.
const RISKY: [&str; 15] = ["exe", "bat", "cmd", "ps1", "msi", "lnk", "vbs", "js", "scr", "com", "pif", "hta", "wsf", "jse", "cpl"];

struct Received { name: String, path: PathBuf, at: Instant }

enum Want {
    Open(String),
    Compose { to: String, cc: String, subject: String, body: String, attach: Vec<String> },
}

struct Pending { want: Want, at: Instant }

static RECEIVED: Mutex<Vec<Received>> = Mutex::new(Vec::new());
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());

fn hex(b: u8) -> Option<u8> { (b as char).to_digit(16).map(|d| d as u8) }

/// Percent-decoding for query values ('+' = space).
fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => { out.push(hex(*b.get(i + 1)?)? << 4 | hex(*b.get(i + 2)?)?); i += 3; }
            b'+' => { out.push(b' '); i += 1; }
            c => { out.push(c); i += 1; }
        }
    }
    String::from_utf8(out).ok()
}

fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~@".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn query(href: &str) -> Vec<(String, String)> {
    let q = href.split_once('?').map(|(_, q)| q).unwrap_or("");
    q.split('&').filter_map(|kv| { let (k, v) = kv.split_once('=')?; Some((decode(k)?, decode(v)?)) }).collect()
}

/// A plain file name, nothing that could point elsewhere.
fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 255 && !n.contains(['/', '\\', ':']) && !n.contains("..") && !n.chars().any(|c| c.is_control())
}

fn risky(p: &Path) -> bool {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).is_some_and(|e| RISKY.contains(&e.as_str()))
}

/// The saved path of a file with this (offered) name received in the last 10 minutes.
fn find(name: &str) -> Option<PathBuf> {
    let want = crate::qs::inbound::safe_name(name);
    let mut r = RECEIVED.lock().unwrap();
    r.retain(|x| x.at.elapsed() < KEEP);
    r.iter().rev().find(|x| x.name == want).map(|x| x.path.clone())
}

fn open(path: &Path) {
    if risky(path) {
        crate::log(&format!("link: not opening {} (program file), showing it in Files", path.display()));
        crate::sys::shell::show_in_files(path);
    } else {
        crate::sys::shell::open_path(path);
    }
}

fn mail_exe() -> Option<PathBuf> { crate::settings::sibling("GalaxyMail") }

/// Cosmos Mail with a `mailto:` (carries to/cc/subject/body) and `--attach` per file.
fn compose(to: &str, cc: &str, subject: &str, body: &str, files: &[PathBuf]) {
    let mut m = format!("mailto:{}", to.split(',').map(|a| encode(a.trim())).collect::<Vec<_>>().join(","));
    let mut sep = '?';
    for (k, v) in [("cc", cc), ("subject", subject), ("body", body)] {
        if !v.is_empty() { m.push(sep); m.push_str(k); m.push('='); m.push_str(&encode(v)); sep = '&'; }
    }
    match mail_exe() {
        Some(exe) => {
            let mut c = Command::new(exe);
            c.arg(&m);
            for f in files { c.arg("--attach").arg(f); }
            if let Err(e) = c.spawn() { crate::log(&format!("link: couldn't start Cosmos Mail: {e}")); }
        }
        // no Cosmos Mail: the default mail app gets the text; attachments can't go through mailto
        None => crate::sys::shell::open(&m),
    }
}

/// Try to complete a request now. Returns true when done.
fn try_run(w: &Want) -> bool {
    match w {
        Want::Open(name) => match find(name) { Some(p) => { open(&p); true } None => false },
        Want::Compose { to, cc, subject, body, attach } => {
            let files: Option<Vec<PathBuf>> = attach.iter().map(|n| find(n)).collect();
            match files { Some(f) => { compose(to, cc, subject, body, &f); true } None => false }
        }
    }
}

/// A `url{href}` from the phone. Returns true if it was one of ours (handled or refused).
pub fn handle(href: &str) -> bool {
    if href.len() > 16 * 1024 || href.chars().any(|c| c.is_control()) { return false; }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("mailto:") {
        crate::log("link: mailto from the phone");
        match mail_exe() {
            Some(exe) => { let _ = Command::new(exe).arg(href).spawn(); }
            None => crate::sys::shell::open(href),
        }
        return true;
    }
    let want = if lower.starts_with("galaxystudio:open") {
        let q = query(href);
        let Some(name) = q.iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()).filter(|n| valid_name(n)) else {
            crate::log("link: galaxystudio:open refused (missing or invalid name)");
            return true;
        };
        Want::Open(name)
    } else if lower.starts_with("galaxystudio:compose") {
        let q = query(href);
        let get = |k: &str| q.iter().filter(|(x, _)| x == k).map(|(_, v)| v.clone()).collect::<Vec<_>>().join(",");
        let attach: Vec<String> = q.iter().filter(|(k, _)| k == "attach").map(|(_, v)| v.clone()).collect();
        if attach.iter().any(|n| !valid_name(n)) {
            crate::log("link: galaxystudio:compose refused (invalid attachment name)");
            return true;
        }
        Want::Compose { to: get("to"), cc: get("cc"), subject: get("subject"), body: get("body"), attach }
    } else if lower.starts_with("galaxystudio:") {
        crate::log("link: unknown galaxystudio: link ignored");
        return true;
    } else {
        return false;
    };
    if !try_run(&want) {
        let mut p = PENDING.lock().unwrap();
        p.retain(|x| x.at.elapsed() < KEEP);
        p.push(Pending { want, at: Instant::now() });
    }
    true
}

/// A file from the phone was saved (`name` = the offered name after `safe_name`).
pub fn on_file_received(name: &str, path: &Path) {
    {
        let mut r = RECEIVED.lock().unwrap();
        r.retain(|x| x.at.elapsed() < KEEP);
        r.push(Received { name: name.to_string(), path: path.to_path_buf(), at: Instant::now() });
    }
    let ready: Vec<Want> = {
        let mut p = PENDING.lock().unwrap();
        p.retain(|x| x.at.elapsed() < KEEP);
        let (done, keep): (Vec<Pending>, Vec<Pending>) = std::mem::take(&mut *p).into_iter().partition(|x| match &x.want {
            Want::Open(n) => crate::qs::inbound::safe_name(n) == name,
            Want::Compose { attach, .. } => attach.iter().all(|n| find(n).is_some()),
        });
        *p = keep;
        done.into_iter().map(|x| x.want).collect()
    };
    for w in ready { try_run(&w); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_queries() {
        assert!(valid_name("IMG_0001.jpg"));
        for bad in ["", "../x", "a/b", "C:x", "a\\b", "a..b", "x\u{0}"] { assert!(!valid_name(bad), "{bad:?}"); }
        let q = query("galaxystudio:compose?to=a%40b.de&cc=c%40d.de&subject=Hi+there&attach=a.jpg&attach=b%20c.pdf");
        assert_eq!(q[0], ("to".into(), "a@b.de".into()));
        assert_eq!(q[2], ("subject".into(), "Hi there".into()));
        assert_eq!(q.iter().filter(|(k, _)| k == "attach").count(), 2);
        assert!(risky(Path::new("setup.EXE")) && risky(Path::new("x.lnk")) && !risky(Path::new("a.jpg")));
        assert_eq!(encode("Grüße & mehr"), "Gr%C3%BC%C3%9Fe%20%26%20mehr");
    }
}
