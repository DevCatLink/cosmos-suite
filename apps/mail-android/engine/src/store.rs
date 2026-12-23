//! The phone's mail cache: small JSON files instead of the laptop's SQLite (keeps the APK and the
//! background job small). Per account: the folder list, the newest headers per folder (bounded),
//! and downloaded messages as .eml files (bounded by size, oldest dropped first).
//! Writes are atomic (temp + rename): the UI and the background job may both write.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::account::Account;

/// Headers kept per folder.
pub const KEEP: usize = 400;
/// Downloaded messages kept per account (bytes).
pub const BODY_BUDGET: u64 = 60 << 20;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Head {
    pub uid: u32,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub attach: bool,
    pub size: u32,
    pub msgid: String,
    pub refs: String,
    pub snippet: String,
}

/// A message header row as fetched during sync.
pub struct NewMsg {
    pub uid: u32,
    pub msgid: String,
    pub thread: String,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: i64,
    pub flags: Vec<String>,
    pub attach: bool,
    pub size: u32,
    pub in_reply_to: String,
    pub refs: String,
}

impl Head {
    pub fn from_new(m: NewMsg) -> Head {
        let has = |f: &str| m.flags.iter().any(|x| x.eq_ignore_ascii_case(f));
        Head {
            uid: m.uid, seen: has("\\Seen"), flagged: has("\\Flagged"), answered: has("\\Answered"),
            subject: m.subject, from_name: m.from_name, from_addr: m.from_addr, to: m.to, cc: m.cc,
            date: m.date, attach: m.attach, size: m.size, msgid: m.msgid,
            refs: if m.refs.is_empty() { m.in_reply_to } else { m.refs }, snippet: String::new(),
        }
    }

    pub fn sender(&self) -> &str { if self.from_name.is_empty() { &self.from_addr } else { &self.from_name } }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderInfo { pub name: String, pub role: String, pub delim: String }

impl FolderInfo {
    pub fn label(&self) -> String {
        match self.role.as_str() {
            "inbox" => "Inbox".into(), "sent" => "Sent".into(), "drafts" => "Drafts".into(), "trash" => "Trash".into(),
            "junk" => "Spam".into(), "archive" => "Archive".into(), "all" => "All mail".into(), "starred" => "Starred".into(),
            "important" => "Important".into(),
            _ if self.delim.is_empty() => self.name.clone(),
            _ => self.name.rsplit(self.delim.as_str()).next().unwrap_or(&self.name).to_string(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FolderCache {
    pub uidvalidity: u32,
    pub uidnext: u32,
    /// Newest first.
    pub msgs: Vec<Head>,
    pub synced: i64,
}

pub struct Store { root: PathBuf }

impl Store {
    pub fn new(files_dir: &Path) -> Store {
        let root = files_dir.join("mail");
        let _ = std::fs::create_dir_all(&root);
        Store { root }
    }

    pub fn root(&self) -> &Path { &self.root }

    fn acct_dir(&self, a: &str) -> PathBuf {
        let d = self.root.join(safe(a));
        let _ = std::fs::create_dir_all(d.join("b"));
        d
    }

    pub fn accounts(&self) -> Vec<Account> {
        let p = self.root.join("accounts.json");
        read_json(&p).unwrap_or_else(|| {
            // unreadable: keep it for a rescue, adding an account writes a new one
            if p.exists() { let _ = std::fs::copy(&p, p.with_extension("damaged.json")); }
            Vec::new()
        })
    }
    pub fn save_accounts(&self, a: &[Account]) { write_json(&self.root.join("accounts.json"), &a); }

    pub fn folders(&self, acct: &str) -> Vec<FolderInfo> { read_json(&self.acct_dir(acct).join("folders.json")).unwrap_or_default() }
    pub fn save_folders(&self, acct: &str, f: &[FolderInfo]) { write_json(&self.acct_dir(acct).join("folders.json"), &f); }

    fn folder_file(&self, acct: &str, folder: &str) -> PathBuf { self.acct_dir(acct).join(format!("f_{}.json", key(folder))) }
    pub fn folder(&self, acct: &str, folder: &str) -> FolderCache { read_json(&self.folder_file(acct, folder)).unwrap_or_default() }
    pub fn save_folder(&self, acct: &str, folder: &str, c: &FolderCache) { write_json(&self.folder_file(acct, folder), c); }

    fn body_file(&self, acct: &str, folder: &str, uid: u32) -> PathBuf { self.acct_dir(acct).join("b").join(format!("{}_{uid}.eml", key(folder))) }
    pub fn body(&self, acct: &str, folder: &str, uid: u32) -> Option<Vec<u8>> { std::fs::read(self.body_file(acct, folder, uid)).ok() }
    pub fn has_body(&self, acct: &str, folder: &str, uid: u32) -> bool { self.body_file(acct, folder, uid).exists() }

    pub fn save_body(&self, acct: &str, folder: &str, uid: u32, raw: &[u8]) {
        let p = self.body_file(acct, folder, uid);
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, raw).is_ok() { let _ = std::fs::rename(&tmp, &p); }
        self.prune_bodies(acct);
    }

    /// The server numbered this folder's messages anew: the downloaded ones belong to other numbers now.
    pub fn drop_bodies(&self, acct: &str, folder: &str) {
        let pre = format!("{}_", key(folder));
        for e in std::fs::read_dir(self.acct_dir(acct).join("b")).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&pre) { let _ = std::fs::remove_file(e.path()); }
        }
    }

    /// Oldest downloaded messages go first once the account is over its budget.
    fn prune_bodies(&self, acct: &str) {
        let dir = self.acct_dir(acct).join("b");
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= BODY_BUDGET { return; }
        files.sort();
        for (_, len, p) in files {
            if total <= BODY_BUDGET * 3 / 4 { break; }
            if std::fs::remove_file(&p).is_ok() { total -= len; }
        }
    }

    pub fn remove_account(&self, acct: &str) { let _ = std::fs::remove_dir_all(self.root.join(safe(acct))); }

    pub fn bytes_used(&self) -> u64 {
        fn walk(p: &Path) -> u64 {
            std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| {
                let m = e.metadata().ok();
                if m.as_ref().is_some_and(|m| m.is_dir()) { walk(&e.path()) } else { m.map(|m| m.len()).unwrap_or(0) }
            }).sum()
        }
        walk(&self.root)
    }
}

pub fn read_json<T: for<'de> Deserialize<'de>>(p: &Path) -> Option<T> { std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()) }

pub fn write_json<T: Serialize>(p: &Path, v: &T) {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let Ok(b) = serde_json::to_vec(v) else { return };
    // on the disk before the rename: a crash or an empty battery must not leave an empty file
    let written = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(&b)?; f.sync_all() });
    if written.is_ok() { let _ = std::fs::rename(&tmp, p); } else { let _ = std::fs::remove_file(&tmp); }
}

fn safe(s: &str) -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect() }

/// Short stable file key for a folder name (any characters, any length).
fn key(folder: &str) -> String {
    let h = ring::digest::digest(&ring::digest::SHA256, folder.as_bytes());
    h.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect()
}
