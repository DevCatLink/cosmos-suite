//! Where everything lives on the laptop. All paths hang off one root so tests can use a temp folder.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Paths { pub root: PathBuf }

impl Paths {
    /// `%LOCALAPPDATA%\GalaxyStudio` (or `~/.local/share/GalaxyStudio` when testing elsewhere).
    pub fn system() -> Paths {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
            .unwrap_or_else(std::env::temp_dir);
        Paths { root: base.join("GalaxyStudio") }
    }
    pub fn at(root: impl Into<PathBuf>) -> Paths { Paths { root: root.into() } }

    pub fn config(&self) -> PathBuf { self.root.join("update.json") }
    /// The access code for private downloads, encrypted by Windows (see access.rs).
    pub fn access(&self) -> PathBuf { self.root.join("access.dat") }
    pub fn updates(&self) -> PathBuf { self.root.join("Updates") }
    pub fn state(&self) -> PathBuf { self.updates().join("state.json") }
    pub fn ready(&self) -> PathBuf { self.updates().join("ready.json") }
    pub fn log(&self) -> PathBuf { self.updates().join("update.log") }
    pub fn app(&self, app: &str) -> PathBuf { self.updates().join(app) }
    pub fn stage(&self, app: &str, version: &str) -> PathBuf { self.app(app).join(version) }
    pub fn gaming_flag(&self) -> PathBuf { self.root.join("gaming.flag") }
    pub fn live(&self) -> PathBuf { self.root.join("live").join("Update.json") }
    pub fn publish(&self) -> PathBuf { self.root.join("Publish") }
}

/// `Video` → `GalaxyVideo.exe` (SUITE.md naming).
pub fn exe_name(app: &str) -> String { format!("Galaxy{app}.exe") }

/// `%USERPROFILE%\.ssh\<name>`. Only the path is ever used, never the file's contents.
pub fn ssh_key(name: &str) -> PathBuf {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_default();
    home.join(".ssh").join(name)
}

/// The key file to use: `.ssh\<name>` if it exists; otherwise, if exactly one other file in
/// `.ssh` contains that name and isn't a `.pub`, that one (`server` finds `server_laptop`).
/// Only file names and existence are looked at; no key is ever opened.
pub fn find_ssh_key(name: &str) -> Option<PathBuf> {
    if name.is_empty() { return None; }
    let exact = ssh_key(name);
    if exact.is_file() { return Some(exact); }
    let dir = exact.parent()?;
    let part = name.to_lowercase();
    let mut hits = std::fs::read_dir(dir).ok()?.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.contains(&part) && !n.ends_with(".pub") && e.path().is_file()
    }).map(|e| e.path());
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

/// Write via temp file + rename so readers (other apps, the taskbar) never see half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> { replace(path, bytes, false) }

/// The same for files that matter after a power cut (settings, the access code, install records):
/// on the disk before the old one is replaced, or it could come back empty.
pub fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> { replace(path, bytes, true) }

fn replace(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    // two threads of one app may write the same file
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let tmp = path.with_extension(format!("tmp{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let written = (|| { let mut f = std::fs::File::create(&tmp)?; f.write_all(bytes)?; if sync { f.sync_all()?; } Ok(()) })();
    written.and_then(|_| std::fs::rename(&tmp, path)).inspect_err(|_| { let _ = std::fs::remove_file(&tmp); })
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn write_json<T: serde::Serialize>(path: &Path, v: &T) -> std::io::Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?)
}
pub fn write_json_durable<T: serde::Serialize>(path: &Path, v: &T) -> std::io::Result<()> {
    write_durable(path, &serde_json::to_vec_pretty(v).map_err(std::io::Error::other)?)
}

pub fn now_secs() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
pub fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// Small rolling log in Updates\update.log (never contains key material: we never read the key).
pub fn log(p: &Paths, msg: &str) {
    use std::io::Write;
    let path = p.log();
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) { let _ = std::fs::rename(&path, path.with_extension("log.1")); }
    let _ = std::fs::create_dir_all(p.updates());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {msg}", now_secs());
    }
}
