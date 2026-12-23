//! What the two laptops tell each other about, and what the window shows.

use std::sync::{Arc, Mutex};
use serde::{Deserialize, Serialize};

/// The switches on the new laptop, in the order things are copied.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub enum Cat { Keys, Suite, Desktop, Documents, Pictures, Downloads, Videos, Music, OneDrive, Home, Programs, Drive }

impl Cat {
    pub const ALL: [Cat; 12] = [Cat::Keys, Cat::Suite, Cat::Desktop, Cat::Documents, Cat::Pictures, Cat::Downloads, Cat::Videos, Cat::Music, Cat::OneDrive, Cat::Home, Cat::Programs, Cat::Drive];
    pub fn name(self) -> &'static str {
        match self {
            Cat::Keys => "Keys and saved sign-ins", Cat::Suite => "Cosmos Suite", Cat::Desktop => "Desktop", Cat::Documents => "Documents",
            Cat::Pictures => "Pictures", Cat::Downloads => "Downloads", Cat::Videos => "Videos", Cat::Music => "Music",
            Cat::OneDrive => "OneDrive files that aren't uploaded yet", Cat::Home => "Other files in your user folder",
            Cat::Programs => "Settings and saves of other programs", Cat::Drive => "Other folders on drive C:",
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Cat::Keys => "Phone app signing key, server and update keys, mail and stream sign-ins. Enough to upload updates from here. Checked twice.",
            Cat::Suite => "The Cosmos apps with their settings, libraries and photo index.",
            Cat::OneDrive => "They go in a folder of their own, so nothing in OneDrive is changed.",
            Cat::Programs => "Known programs and games go in place, the rest in a folder to pick from.",
            _ => "",
        }
    }
}

/// Where a path starts, on either laptop.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Root { Home, Desktop, Documents, Pictures, Downloads, Videos, Music, Public, Data, Roaming, LocalLow, Hold, Drive, Suite }

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    #[serde(rename = "c")] pub cat: Cat,
    #[serde(rename = "r")] pub root: Root,
    /// Below the root on the new laptop, with backslashes.
    #[serde(rename = "p")] pub rel: String,
    #[serde(rename = "s")] pub size: u64,
    /// FILETIME ticks
    #[serde(rename = "m")] pub mtime: u64,
    #[serde(rename = "t")] pub ctime: u64,
    /// read-only 1, hidden 2, system 4 (as in Windows' attributes)
    #[serde(rename = "a", default, skip_serializing_if = "is_zero")] pub attrs: u32,
    #[serde(rename = "d", default, skip_serializing_if = "std::ops::Not::not")] pub dir: bool,
}
fn is_zero(v: &u32) -> bool { *v == 0 }

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Program { pub id: String, pub source: String }

/// The old laptop's summary once it has looked at everything.
#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct Summary {
    pub home: String,
    pub computer: String,
    pub suite_root: Option<String>,
    pub programs: Vec<Program>,
    /// in OneDrive and already uploaded: they come from there, not from here
    pub onedrive_files: u64,
    pub onedrive_bytes: u64,
    /// folders and files that couldn't be read, or were left out on purpose, with the reason
    pub notes: Vec<String>,
}

/// Sealed for this Windows account on the old laptop, so opened there and sealed again on the new one.
#[derive(Serialize, Deserialize, Default)]
pub struct Extras {
    /// (path below GalaxyStudio, content)
    pub sealed: Vec<(String, Vec<u8>)>,
    pub sign_ins: Vec<SignIn>,
    pub registry: Vec<RegValue>,
    /// small files made for the move: (name in the "From …" folder, content)
    pub files: Vec<(String, Vec<u8>)>,
    pub notes: Vec<String>,
}
#[derive(Serialize, Deserialize)]
pub struct SignIn { pub target: String, pub user: String, pub secret: Vec<u8> }
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RegValue { pub key: String, pub name: String, pub kind: u32, pub data: Vec<u8> }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Stage { #[default] Linking, Looking, Choose, Copying, Finishing, Programs, Done, Failed }

/// Shared between the worker threads and the window.
#[derive(Default)]
pub struct State {
    pub stage: Stage,
    pub status: String,
    pub code: String,
    pub peer: String,
    pub connected: bool,
    pub direct: Option<bool>,
    /// not found for a while: the window says what to check
    pub hint: bool,
    pub found_files: u64,
    pub found_bytes: u64,
    pub cats: Vec<(Cat, u64, u64, bool)>,
    pub summary: Summary,
    pub programs_on: Vec<bool>,
    pub free: u64,
    pub total_bytes: u64,
    pub total_files: u64,
    pub done_bytes: u64,
    pub done_files: u64,
    pub current: String,
    pub started: Option<std::time::Instant>,
    pub start_bytes: u64,
    pub log: Vec<String>,
    pub problems: Vec<String>,
    pub report: Option<std::path::PathBuf>,
    pub keys_checked: usize,
    // from the window
    pub go: bool,
    pub quit: bool,
    /// Cosmos apps on the new laptop that wait for an answer before they close
    pub open_apps: Vec<String>,
    /// the direct link: Wi-Fi channel and speed in kbit/s
    pub link: Option<(u32, u32)>,
    /// (when, bytes) of the last seconds, for the speed
    pub pace: std::collections::VecDeque<(std::time::Instant, u64)>,
}
#[derive(Clone, Default)]
pub struct Shared(pub Arc<Mutex<State>>);
impl Shared {
    pub fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T { let r = f(&mut self.0.lock().unwrap()); crate::wake(); r }
    pub fn status(&self, t: impl Into<String>) { let t = t.into(); self.with(|s| s.status = t); }
    pub fn problem(&self, t: impl Into<String>) { let t = t.into(); self.with(|s| if s.problems.len() < 5000 { s.problems.push(t) }); }
}

impl State {
    /// Bytes per second over the last 15 seconds; None until there is something to go by.
    pub fn speed(&mut self) -> Option<f64> {
        let now = std::time::Instant::now();
        // a file that starts over takes its bytes back
        if self.pace.back().is_some_and(|p| p.1 > self.done_bytes) { self.pace.clear(); }
        if self.pace.back().is_none_or(|p| now.duration_since(p.0).as_millis() >= 400) { self.pace.push_back((now, self.done_bytes)); }
        while self.pace.front().is_some_and(|p| now.duration_since(p.0).as_secs() > 15) { self.pace.pop_front(); }
        let f = self.pace.front()?;
        let t = now.duration_since(f.0).as_secs_f64();
        (t > 3.0).then(|| (self.done_bytes - f.1) as f64 / t)
    }
    pub fn link_text(&self) -> Option<String> {
        let (ch, kbit) = self.link?;
        let band = if ch == 0 { "" } else if ch <= 14 { "2.4 GHz, " } else { "5 GHz, " };
        Some(format!("Wireless link: {band}up to {} Mbit/s.", kbit / 1000))
    }
    pub fn slow_band(&self) -> bool { self.link.is_some_and(|l| (1..=14).contains(&l.0)) }
}

pub fn bytes(b: u64) -> String {
    if (1..1024).contains(&b) { return "under 1 KB".into(); }
    const U: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (b as f64 / 1024.0, 0);
    while v >= 1000.0 && i < 3 { v /= 1024.0; i += 1; }
    if v < 10.0 && i > 0 { format!("{v:.1} {}", U[i]) } else { format!("{v:.0} {}", U[i]) }
}
