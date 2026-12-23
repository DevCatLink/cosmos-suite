//! "Index all drives now" (Cosmos Index 0.5.0+): reads its progress file and the JSON lines of the
//! AI model download, and turns them into what the Cosmos Index card shows.
//!
//! Progress file: %LOCALAPPDATA%\GalaxyStudio\Index\all-drives.json, written by Cosmos Index.
//! Commands: `GalaxyIndex.exe --index-all start|pause|stop`, `--models-info recommended`,
//! `--install-models recommended [--force-metered]`.

use serde_json::Value;

/// A running state whose file is older than this means the indexer is gone.
pub const STALE_MS: u64 = 30_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State { #[default] Never, Running, Paused, Interrupted, Done, Failed }

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Status {
    pub state: State,
    pub phase: String,
    pub drives: Vec<String>,
    pub drive: String,
    pub found: u64,
    pub photos: (u64, u64),
    pub documents: (u64, u64),
    pub reason: String,
    pub error: String,
    pub updated: u64,
    pub finished_at: u64,
}

impl Status {
    /// `text` = the progress file (None = it doesn't exist), `now` = Unix time in ms.
    /// None = unreadable or from a newer format: keep what was shown before.
    pub fn parse(text: Option<&str>, now: u64) -> Option<Status> {
        let Some(text) = text else { return Some(Status::default()) };
        let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        if v["format"].as_u64() != Some(1) { return None; }
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        let pair = |k: &str| { let t = v[k]["total"].as_u64().unwrap_or(0); (v[k]["done"].as_u64().unwrap_or(0).min(t), t) };
        let updated = n("updated");
        let state = match v["state"].as_str()? {
            "scanning" | "indexing" => if now.abs_diff(updated) > STALE_MS { State::Interrupted } else { State::Running },
            "paused" => State::Paused,
            "done" => State::Done,
            "error" => State::Failed,
            _ => return None,
        };
        Some(Status { state, phase: s("phase"), drives: v["drives"].as_array().map(|a| a.iter().filter_map(|d| d.as_str().map(String::from)).collect()).unwrap_or_default(),
            drive: s("drive"), found: n("found"), photos: pair("photos"), documents: pair("documents"), reason: s("reason"), error: s("error"), updated, finished_at: n("finished_at") })
    }

    /// Share that is done. None while the drives are still being searched (the totals still grow).
    pub fn fraction(&self) -> Option<f32> {
        let total = self.photos.1 + self.documents.1;
        if self.phase == "files" || total == 0 { return None; }
        Some(((self.photos.0 + self.documents.0) as f64 / total as f64) as f32)
    }

    /// "1,204 of 5,310 photos, 37 of 412 documents" or "12,345 files found so far".
    pub fn counts(&self) -> String {
        let total = self.photos.1 + self.documents.1;
        if self.state == State::Done && total == 0 { return "no photos or documents found".into(); }
        if self.state != State::Done && (self.phase == "files" || total == 0) {
            return if self.found == 0 { "Looking for photos and documents".into() } else { format!("{} files found so far", thousands(self.found)) };
        }
        let mut out = vec![];
        for ((done, total), what) in [(self.photos, "photos"), (self.documents, "documents")] {
            if total > 0 { out.push(format!("{} of {} {what}", thousands(done), thousands(total))); }
        }
        out.join(", ")
    }

    /// Why it waits or what is left out, in plain words ("" = nothing to say).
    pub fn note(&self) -> &str {
        match self.reason.as_str() {
            "" | "stopped" => "",
            "gallery_old" => "Cosmos Gallery is older than 0.2.7, so only photos it already knew are covered.",
            "unplugged" => "It waits until the charger is plugged in.",
            "battery" => "It waits because the battery is low.",
            "gallery_scan" => "It waits for Cosmos Gallery to finish looking for photos.",
            "gallery_missing" => "Cosmos Gallery isn't installed, so only documents are covered.",
            "models" => "Photo search isn't downloaded yet, so only documents are covered.",
            _ => "It is waiting and continues by itself.",
        }
    }

    /// "drive C", "drives C, D"
    pub fn drive_list(&self) -> String {
        let l: Vec<&str> = self.drives.iter().map(|d| letter(d)).collect();
        format!("{} {}", if l.len() == 1 { "drive" } else { "drives" }, l.join(", "))
    }

    /// The last run was ended with "Stop".
    pub fn stopped(&self) -> bool { self.state == State::Done && self.reason == "stopped" }
}

/// "C:\\" → "C"
pub fn letter(drive: &str) -> &str { drive.trim_end_matches(['\\', ':']) }

/// 12345 → "12,345"
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(','); }
        out.push(c);
    }
    out
}

/// 2125 → "2.1 GB", 480 → "480 MB" (decimal, like the download list).
pub fn size_mb(mb: u64) -> String { if mb >= 1000 { format!("{:.1} GB", mb as f64 / 1000.0) } else { format!("{mb} MB") } }

/// Answer of `--models-info recommended`.
#[derive(Clone, PartialEq, Debug)]
pub enum Models {
    /// Cosmos Index is older than 0.5.0: it knows neither this question nor `--index-all`.
    Unsupported,
    Installed,
    /// Size of what is still missing.
    Missing { download_mb: u64 },
}

impl Models {
    pub fn parse(stdout: &str) -> Models {
        for l in stdout.lines() {
            let Ok(v) = serde_json::from_str::<Value>(l.trim()) else { continue };
            match v["installed"].as_bool() {
                Some(true) => return Models::Installed,
                Some(false) => return Models::Missing { download_mb: v["download_mb"].as_u64().unwrap_or(0) },
                None => {}
            }
        }
        Models::Unsupported
    }
}

/// Progress of `--install-models recommended`, fed line by line.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Download {
    /// Bytes to download in all (from `--models-info`).
    pub total: u64,
    /// Finished packs.
    packs_done: u64,
    /// Size of the pack being downloaded and its files so far.
    pack: u64,
    files: Vec<(String, u64)>,
    pub converting: bool,
    pub error: String,
    /// Refused because this is phone data: ask, then run again with --force-metered.
    pub metered: bool,
}

impl Download {
    pub fn new(download_mb: u64) -> Download { Download { total: download_mb * 1_000_000, ..Default::default() } }

    pub fn line(&mut self, l: &str) {
        let Ok(v) = serde_json::from_str::<Value>(l.trim()) else { return };
        match v["t"].as_str().unwrap_or("") {
            "plan" => { self.pack = v["download_mb"].as_u64().unwrap_or(0) * 1_000_000; self.files.clear(); self.converting = false; }
            "progress" => {
                let (f, d) = (v["file"].as_str().unwrap_or("").to_string(), v["done"].as_u64().unwrap_or(0));
                match self.files.iter_mut().find(|x| x.0 == f) { Some(x) => x.1 = d, None => self.files.push((f, d)) }
            }
            "converting" => self.converting = true,
            "done" => { self.packs_done += self.pack; self.pack = 0; self.files.clear(); self.converting = false; }
            "error" => {
                // Cosmos Index prints a phone-data refusal twice, the second time without the mark
                if v["metered"].as_bool() == Some(true) { self.metered = true; }
                self.error = v["error"].as_str().unwrap_or("unknown error").to_string();
            }
            _ => {}
        }
    }

    pub fn done(&self) -> u64 {
        let cur = if self.converting { self.pack } else { self.files.iter().map(|f| f.1).sum() };
        (self.packs_done + cur).min(self.total)
    }

    pub fn fraction(&self) -> f32 { if self.total == 0 { 0.0 } else { (self.done() as f64 / self.total as f64) as f32 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = r#"{"format":1,"state":"indexing","phase":"photos","drives":["C:\\","D:\\"],"drive":"D:\\","found":12345,
        "photos":{"done":1204,"total":5310},"documents":{"done":0,"total":412},"reason":"","error":"","updated":1000000,"finished_at":0}"#;

    #[test]
    fn status_states() {
        assert_eq!(Status::parse(None, 5).unwrap().state, State::Never);
        let s = Status::parse(Some(RUN), 1_010_000).unwrap();
        assert_eq!(s.state, State::Running);
        assert_eq!(s.counts(), "1,204 of 5,310 photos, 0 of 412 documents");
        assert_eq!(s.drive_list(), "drives C, D");
        assert!(!s.stopped());
        let stop = r#"{"format":1,"state":"done","phase":"files","reason":"stopped"}"#;
        assert!(Status::parse(Some(stop), 0).is_some_and(|s| s.stopped() && s.note().is_empty()));
        assert!((s.fraction().unwrap() - 1204.0 / 5722.0).abs() < 1e-4);
        // the indexer is gone
        assert_eq!(Status::parse(Some(RUN), 1_040_000).unwrap().state, State::Interrupted);
        // paused and finished runs are never "interrupted", however old the file is
        for (st, want) in [("paused", State::Paused), ("done", State::Done), ("error", State::Failed)] {
            assert_eq!(Status::parse(Some(&RUN.replace("indexing", st)), u64::MAX).unwrap().state, want);
        }
    }

    #[test]
    fn no_percentage_while_searching() {
        let s = Status::parse(Some(&RUN.replace("\"photos\",\"drives", "\"files\",\"drives").replace("indexing", "scanning")), 1_000_000).unwrap();
        assert_eq!(s.fraction(), None);
        assert_eq!(s.counts(), "12,345 files found so far");
    }

    #[test]
    fn bad_files_are_ignored() {
        for t in ["", "{", "[]", r#"{"format":2,"state":"done"}"#, r#"{"format":1}"#, r#"{"format":1,"state":"new"}"#] {
            assert_eq!(Status::parse(Some(t), 0), None, "{t}");
        }
        // more done than there is
        let s = Status::parse(Some(r#"{"format":1,"state":"done","photos":{"done":9,"total":3}}"#), 0).unwrap();
        assert_eq!(s.fraction(), Some(1.0));
        let s = Status::parse(Some(r#"{"format":1,"state":"done","phase":"files"}"#), 0).unwrap();
        assert_eq!(s.counts(), "no photos or documents found");
    }

    #[test]
    fn models() {
        assert_eq!(Models::parse("GalaxyIndex.exe --status\n  --search \"x\"\n"), Models::Unsupported);
        assert_eq!(Models::parse(""), Models::Unsupported);
        assert_eq!(Models::parse(r#"{"installed":true,"missing":[],"download_mb":0}"#), Models::Installed);
        assert_eq!(Models::parse("{\"installed\":false,\"missing\":[\"vision\"],\"download_mb\":1147}\r\n"), Models::Missing { download_mb: 1147 });
        assert_eq!(size_mb(1147), "1.1 GB");
        assert_eq!(size_mb(480), "480 MB");
    }

    #[test]
    fn download() {
        let mut d = Download::new(1000);
        d.line(r#"{"t":"plan","pack":"a","download_mb":600}"#);
        d.line(r#"{"t":"progress","pack":"a","file":"x","done":100000000,"total":400000000}"#);
        d.line(r#"{"t":"progress","pack":"a","file":"x","done":300000000,"total":400000000}"#);
        d.line(r#"{"t":"progress","pack":"a","file":"y","done":50000000,"total":200000000}"#);
        assert_eq!(d.done(), 350_000_000);
        d.line(r#"{"t":"converting","pack":"a"}"#);
        assert!(d.converting && d.done() == 600_000_000);
        d.line(r#"{"t":"done","pack":"a","disk_mb":1}"#);
        d.line(r#"{"t":"plan","pack":"b","download_mb":401}"#);
        assert_eq!(d.done(), 600_000_000);
        d.line("not json");
        d.line(r#"{"t":"done","pack":"b"}"#);
        assert_eq!(d.fraction(), 1.0);
        d.line(r#"{"t":"error","metered":true,"error":"phone"}"#);
        d.line(r#"{"t":"error","error":"phone"}"#);
        assert!(d.metered && d.error == "phone");
    }
}
