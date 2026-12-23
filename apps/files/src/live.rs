//! Now Bar live activity (SUITE.md "Now Bar / live activities"): while Cosmos Files compresses or
//! extracts a ZIP or RAR, %LOCALAPPDATA%\\GalaxyStudio\\live\\Files.json describes it so Cosmos Taskbar can
//! show the progress. Written atomically (temp + rename), at most once a second, and deleted when
//! the job ends. No actions are offered (a second process can't cancel this window's job).

use std::path::PathBuf;
use std::time::{Duration, Instant};

fn path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("live").join("Files.json")
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

#[derive(Default)]
pub struct Live { last: Option<Instant>, shown: bool }

impl Live {
    /// Publish (throttled to 1/s) the running job, or clear it when `job` is None.
    pub fn update(&mut self, job: Option<(&str, f32)>) {
        match job {
            Some((title, progress)) => {
                if self.last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) { return; }
                self.last = Some(Instant::now());
                let v = serde_json::json!({
                    "id": "files-zip", "app": "Files", "icon": "\u{F012}", "title": title,
                    "text": format!("{:.0} %", progress * 100.0), "progress": progress, "actions": [],
                    "updated": now_ms(), "expires": now_ms() + 120_000,
                });
                let p = path();
                if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, v.to_string()).is_ok() { let _ = std::fs::rename(&tmp, &p); self.shown = true; }
            }
            None => if self.shown {
                let _ = std::fs::remove_file(path());
                self.shown = false;
                self.last = None;
            },
        }
    }
}
