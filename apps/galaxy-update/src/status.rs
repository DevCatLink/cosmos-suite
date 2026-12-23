//! `%LOCALAPPDATA%\GalaxyStudio\Update\status.json`: what the last check found, for Cosmos Taskbar
//! (a badge) and anything else that wants to know without asking the server. Written atomically by
//! the Cosmos Update window and its background checker after every check. Format: SUITE.md
//! "Update status file".

use serde::{Deserialize, Serialize};

use crate::paths::{self, Paths};

pub const FORMAT: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct StatusApp {
    /// "galaxy" (a Cosmos Studio app) or "other" (winget).
    pub kind: String,
    /// Cosmos app id ("Video") or winget package id ("Microsoft.Edge").
    pub id: String,
    pub name: String,
    pub installed: String,
    pub available: String,
    /// galaxy: "available" | "downloaded" | "ready_to_install"; other: "available".
    pub state: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct StatusFile {
    pub format: u32,
    /// `galaxy` + `other`: what a badge shows.
    pub updates_available: u32,
    pub galaxy: u32,
    pub other: u32,
    /// Unix seconds of the Cosmos Studio check (0 = never).
    pub checked_at: u64,
    /// Unix seconds of the last winget list (0 = never; it's skipped on battery / phone data).
    pub other_checked_at: u64,
    /// The last Cosmos Studio check failed (no network, signature check failed…): the counts are
    /// from the check before it, and `error` says why in plain words.
    pub error: String,
    /// Only apps with something to install.
    pub apps: Vec<StatusApp>,
}

impl StatusFile {
    /// Build from both lists. `other` = None keeps the previous winget part (it wasn't checked this time).
    pub fn new(galaxy: Vec<StatusApp>, other: Option<Vec<StatusApp>>, checked_at: u64, other_checked_at: Option<u64>, prev: Option<&StatusFile>) -> StatusFile {
        let (other, other_at) = match other {
            Some(o) => (o, other_checked_at.unwrap_or(checked_at)),
            None => prev.map(|p| (p.apps.iter().filter(|a| a.kind == "other").cloned().collect(), p.other_checked_at)).unwrap_or_default(),
        };
        let (g, o) = (galaxy.len() as u32, other.len() as u32);
        StatusFile { format: FORMAT, updates_available: g + o, galaxy: g, other: o, checked_at, other_checked_at: other_at, error: String::new(), apps: galaxy.into_iter().chain(other).collect() }
    }

    /// The set of updates, to tell whether a notification about it was already shown.
    pub fn fingerprint(&self) -> String {
        let mut v: Vec<String> = self.apps.iter().map(|a| format!("{}:{}:{}", a.kind, a.id, a.available)).collect();
        v.sort();
        v.join("|")
    }

    /// "3 updates available" / "1 update available".
    pub fn headline(&self) -> String { headline(self.updates_available) }
}

pub fn headline(n: u32) -> String {
    match n { 0 => "Everything is up to date".into(), 1 => "1 update available".into(), n => format!("{n} updates available") }
}

pub fn dir(p: &Paths) -> std::path::PathBuf { p.root.join("Update") }
pub fn path(p: &Paths) -> std::path::PathBuf { dir(p).join("status.json") }

pub fn read(p: &Paths) -> Option<StatusFile> { paths::read_json(&path(p)) }

pub fn write(p: &Paths, s: &StatusFile) -> std::io::Result<()> { paths::write_json(&path(p), s) }

/// Keep the counts of the last good check but say why this one failed.
pub fn write_error(p: &Paths, error: &str) -> std::io::Result<()> {
    let mut s = read(p).unwrap_or(StatusFile { format: FORMAT, ..Default::default() });
    s.error = error.into();
    write(p, &s)
}
