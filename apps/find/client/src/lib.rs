//! Client for Cosmos Find: every file on the PC by its name, at once.
//!
//! All calls block, so run them on a worker thread. `search` normally takes 10 to 50 ms and never longer
//! than `LONGEST`; after that it is an `Err`. Nothing here panics, starts a program or shows a window,
//! except `turn_on` and `turn_off`.
//!
//! ```ignore
//! match galaxy_find_client::search(&Query { text: "holiday", root: None, hidden: false, limit: 24 }) {
//!     Ok(a) => show(a.hits),                       // best first
//!     Err(Error::Off) => offer("Turn on instant file search"),
//!     Err(_) => {}                                 // search folder by folder, or show nothing
//! }
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// No call takes longer than this (`turn_on` and `turn_off` wait for the person in front of the PC).
pub const LONGEST: Duration = Duration::from_secs(3);
/// More hits than this never come.
pub const MAX_HITS: usize = 20_000;

pub struct Query<'a> {
    /// Every word must be in the name; with * or ? it is a pattern for the whole name. Any case.
    pub text: &'a str,
    /// Only below this folder; `None` = all drives.
    pub root: Option<&'a Path>,
    /// Also hidden and system files, and what is in such folders. Without it neither ever comes.
    pub hidden: bool,
    pub limit: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    /// `FILE_ATTRIBUTE_DIRECTORY` (0x10) and `FILE_ATTRIBUTE_HIDDEN` (0x2, for hidden or system files), no others.
    pub attrs: u32,
}
impl Hit { pub fn is_dir(&self) -> bool { self.attrs & 0x10 != 0 } }

#[derive(Clone, Debug, Default)]
pub struct Answer {
    /// Best first: the exact name, names that start with the text, then words inside; files of Windows and
    /// of programs come later. Only files whose folder the person may open. A file can be gone by now.
    pub hits: Vec<Hit>,
    /// There are more than `limit`.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// GalaxyFind.exe isn't there: offer nothing.
    NotInstalled,
    /// Not switched on yet: offer `turn_on`.
    Off,
    /// The list is being made, for some seconds after switching on.
    Building,
    /// `root` isn't in the list: network, USB stick, a drive that isn't NTFS, a linked folder.
    NotCovered,
    /// The question of Windows for an administrator was answered with No.
    Declined,
    Other(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::NotInstalled => "The file search isn't installed.",
            Error::Off => "Instant file search is off.",
            Error::Building => "The list of files is being made. Try again in a moment.",
            Error::NotCovered => "This folder isn't in the instant file search.",
            Error::Declined => "Nothing was changed.",
            Error::Other(s) => s,
        })
    }
}
impl std::error::Error for Error {}

pub fn search(q: &Query) -> Result<Answer, Error> {
    if q.text.trim().is_empty() { return Ok(Answer::default()); }
    let root = match q.root { Some(r) => Some(r.to_str().ok_or(Error::NotCovered)?), None => None };
    let v = ask(serde_json::json!({ "t": "search", "q": q.text, "root": root, "hidden": q.hidden, "limit": q.limit.min(MAX_HITS) }))?;
    let bad = || Error::Other("The file search sent an unexpected answer.".into());
    let dirs: Vec<&str> = v["dirs"].as_array().ok_or_else(bad)?.iter().filter_map(|d| d.as_str()).collect();
    let mut hits = Vec::new();
    for h in v["hits"].as_array().ok_or_else(bad)? {
        let (Some(d), Some(name), Some(f)) = (h[0].as_u64().and_then(|d| dirs.get(d as usize)), h[1].as_str(), h[2].as_u64()) else { return Err(bad()) };
        let slash = if d.ends_with('\\') { "" } else { "\\" };
        hits.push(Hit { path: format!("{d}{slash}{name}").into(), attrs: (f as u32 & 1) << 4 | (f as u32 & 2) });
    }
    Ok(Answer { hits, more: v["more"].as_bool().unwrap_or(false) })
}

/// Brings the lists up to date, so the first question is answered faster. Call it when the search opens.
pub fn warm() -> Result<(), Error> { ask(serde_json::json!({ "t": "warm" })).map(|_| ()) }

/// `Ok` = on and ready; otherwise `NotInstalled`, `Off`, `Building` or `Other`. Fast enough to ask each
/// time the search opens.
pub fn state() -> Result<(), Error> {
    let v = status()?;
    if v["drives"].as_array().is_some_and(|d| d.iter().any(|d| d["ready"] == true)) { Ok(()) } 
    else if v["drives"].as_array().is_some_and(|d| !d.is_empty() && d.iter().all(|d| d["failed"] == true)) { Err(failed()) }
    else { Err(Error::Building) }
}

/// `{"version":"0.1.0","drives":[{"drive":"C:","ready":true,"failed":false,"files":812345,"memory":29000000}]}`
pub fn status() -> Result<serde_json::Value, Error> { ask(serde_json::json!({ "t": "status" })) }

/// Installs and starts the service. Windows asks for an administrator; only call it after a click.
/// Afterwards the list needs some seconds (`Building`).
pub fn turn_on() -> Result<(), Error> { switch("--install") }
/// Stops and removes it, with its lists.
pub fn turn_off() -> Result<(), Error> { switch("--uninstall") }

fn switch(arg: &str) -> Result<(), Error> {
    let exe = exe().ok_or(Error::NotInstalled)?;
    let s = std::process::Command::new(exe).arg(arg).status().map_err(|e| Error::Other(format!("Couldn't start the file search: {e}")))?;
    match s.code() {
        Some(0) => Ok(()),
        Some(1223) => Err(Error::Declined), // ERROR_CANCELLED
        c => Err(Error::Other(format!("Couldn't change the file search (Windows' error {}).", c.unwrap_or(-1)))),
    }
}

/// GalaxyFind.exe ships in the folder of Cosmos Index.
pub fn exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    [dir.join("GalaxyFind.exe"), dir.parent()?.join("GalaxyIndex").join("GalaxyFind.exe")].into_iter().find(|p| p.is_file())
}

fn failed() -> Error { Error::Other("The file search couldn't read this PC's drives.".into()) }

fn ask(req: serde_json::Value) -> Result<serde_json::Value, Error> {
    let slow = || Error::Other("The file search didn't answer in time.".into());
    // a pipe has no time limit for reading: wait here, not in the thread that reads
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("find-client".into()).stack_size(256 << 10)
        .spawn(move || { let _ = tx.send(talk(req)); }).map_err(|e| Error::Other(e.to_string()))?;
    let v = rx.recv_timeout(LONGEST).map_err(|_| slow())??;
    match v["error"].as_str() {
        None => Ok(v),
        Some("building") => Err(Error::Building),
        Some("failed") => Err(failed()),
        Some("not_covered") => Err(Error::NotCovered),
        Some(e) => Err(Error::Other(format!("The file search refused the question ({e})."))),
    }
}

fn talk(req: serde_json::Value) -> Result<serde_json::Value, Error> {
    let other = |e: std::io::Error| Error::Other(format!("The file search didn't answer: {e}"));
    let mut tries = 0;
    let mut pipe = loop {
        match open() {
            Ok(p) => break p,
            // all its connections are in use: a moment later one is free
            Err(e) if e.raw_os_error() == Some(231) && tries < 40 => { tries += 1; std::thread::sleep(Duration::from_millis(25)); }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(if exe().is_some() { Error::Off } else { Error::NotInstalled }),
            Err(e) => return Err(other(e)),
        }
    };
    pipe.write_all(format!("{req}\n").as_bytes()).map_err(other)?;
    let mut line = String::new();
    BufReader::with_capacity(1 << 16, pipe).read_line(&mut line).map_err(other)?;
    serde_json::from_str(&line).map_err(|_| Error::Other("The file search sent an unexpected answer.".into()))
}

#[cfg(windows)]
fn open() -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // reading and writing, without the right to open more ends of the pipe, which the service refuses.
    // The service may act as us, to look only into folders that we may open.
    const SECURITY_IMPERSONATION: u32 = 2 << 16;
    std::fs::OpenOptions::new().access_mode(0x12019B).security_qos_flags(SECURITY_IMPERSONATION).open(r"\\.\pipe\CosmosFind")
}
#[cfg(not(windows))]
fn open() -> std::io::Result<std::fs::File> { Err(std::io::ErrorKind::NotFound.into()) }
