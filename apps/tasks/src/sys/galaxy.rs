//! Cosmos Suite apps: which are installed next to Cosmos Tasks, and the last line each wrote to
//! its perf.jsonl (start time to first frame, working set, CPU %, frame times) in performance-test
//! mode (`--perf` / GALAXY_PERF=1, see SUITE.md).

use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use super::shell;

/// (exe stem, data folder name, display name)
pub const APPS: &[(&str, &str, &str)] = &[
    ("GalaxyVideo", "Video", "Cosmos Studio"), ("GalaxyGallery", "Gallery", "Cosmos Gallery"), ("GalaxyPhoto", "Photo", "Cosmos Photo"),
    ("GalaxyMotion", "Motion", "Cosmos Motion"), ("GalaxyFiles", "Files", "Cosmos Files"), ("GalaxySettings", "Settings", "Cosmos Settings"),
    ("GalaxyChat", "Chat", "Cosmos AI"), ("GalaxySelect", "Select", "Cosmos Select"), ("GalaxyShare", "Share", "Cosmos Share"),
    ("GalaxyMail", "Mail", "Cosmos Mail"), ("GalaxyIndex", "Index", "Cosmos Index"), ("GalaxyRecord", "Record", "Cosmos Record"),
    ("GalaxyDisplay", "Display", "Cosmos Display"), ("GalaxyTasks", "Tasks", "Cosmos Tasks"), ("GalaxyDesktop", "Desktop", "Cosmos Desktop"),
    ("GalaxyTaskbar", "Taskbar", "Cosmos Taskbar"), ("GalaxyPlay", "Play", "Cosmos Play"), ("GalaxyMessenger", "Messenger", "Cosmos Messenger"),
    ("GalaxyWrite", "Write", "Cosmos Write"), ("GalaxyMusic", "Music", "Cosmos Music"), ("GalaxyLounge", "Lounge", "Cosmos Lounge"),
    ("GalaxyNotes", "Notes", "Cosmos Notes"), ("GalaxyCamera", "Camera", "Cosmos Camera"), ("GalaxyTrade", "Trade", "Cosmos Trade"),
    ("GalaxyUpdate", "Update", "Cosmos Update"),
];

pub fn exe(stem: &str) -> PathBuf { if stem == "GalaxyTasks" { shell::exe_path() } else { shell::sibling(stem) } }

pub fn perf_path(short: &str) -> PathBuf { shell::suite_dir().join(short).join("perf.jsonl") }

#[derive(Clone, Debug, Default)]
pub struct PerfLine {
    pub start_ms: Option<f32>,
    pub ws_mb: Option<f32>,
    pub cpu_pct: Option<f32>,
    pub frame_p95_ms: Option<f32>,
    /// Age of the file (s).
    pub age_s: u64,
}

/// What the Cosmos apps page needs from the disk about one app.
#[derive(Clone, Debug, Default)]
pub struct OnDisk { pub installed: bool, pub has_log: bool, pub perf: Option<PerfLine> }

pub fn look(stem: &str, short: &str) -> OnDisk {
    OnDisk { installed: exe(stem).exists(), has_log: perf_path(short).exists(), perf: last_perf(short) }
}

/// Last JSON line of an app's perf.jsonl that has the standard fields (reads only the last 8 KB).
fn last_perf(short: &str) -> Option<PerfLine> {
    let p = perf_path(short);
    let mut f = std::fs::File::open(&p).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(8192))).ok()?;
    let mut b = vec![]; // starts in the middle of a line, maybe of a character
    f.read_to_end(&mut b).ok()?;
    let s = String::from_utf8_lossy(&b);
    let age_s = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()).map(|d| d.as_secs()).unwrap_or(0);
    let mut start = None;
    let mut last = None;
    for l in s.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else { continue };
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
        if f("start_ms").is_some() { start = f("start_ms"); }
        if f("ws_mb").is_some() { last = Some(PerfLine { start_ms: f("start_ms"), ws_mb: f("ws_mb"), cpu_pct: f("cpu_pct"), frame_p95_ms: f("frame_p95_ms"), age_s }); }
    }
    let mut l = last?;
    if l.start_ms.is_none() { l.start_ms = start; }
    Some(l)
}
