//! Export progress as a Now Bar live activity (SUITE.md "Now Bar / live activities"):
//! `%LOCALAPPDATA%\GalaxyStudio\live\Video.json`, written atomically (temp + rename) at most once a
//! second while rendering, deleted when the export ends, fails or is cancelled (and at exit).
//! Cosmos Taskbar runs `GalaxyVideo.exe --live-action <id> cancel`, which `instance` forwards here.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn file() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
        .join("GalaxyStudio").join("live").join("Video.json")
}

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

#[derive(Default)]
pub struct Live {
    /// Id of the activity on show (None = no file).
    pub id: Option<String>,
    last: Option<Instant>,
}

impl Live {
    /// Remove a file left by a crashed run.
    pub fn clear_stale() { let _ = std::fs::remove_file(file()); }

    /// Called every export frame; writes at most once a second.
    pub fn update(&mut self, progress: f32, eta_secs: f64, out: &Path) {
        if self.last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) { return; }
        self.last = Some(Instant::now());
        let id = self.id.get_or_insert_with(|| format!("video-export-{}-{}", std::process::id(), now_ms())).clone();
        let name = out.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Video".into());
        let pct = (progress * 100.0).clamp(0.0, 100.0);
        let text = if eta_secs.is_finite() && eta_secs > 0.0 {
            let s = eta_secs.round() as u64;
            format!("{name} · {pct:.0} % · {}:{:02} left", s / 60, s % 60)
        } else { format!("{name} · {pct:.0} %") };
        let v = serde_json::json!({
            "id": id, "app": "Video", "icon": "\u{E896}", "title": "Exporting video", "text": text,
            "progress": (progress as f64).clamp(0.0, 1.0), "accent": "#8C6CFF",
            "actions": [{ "id": "cancel", "label": "Cancel", "icon": "\u{E711}" }],
            "updated": now_ms(), "expires": null,
        });
        let p = file();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = p.with_extension("json.tmp");
        if let Ok(b) = serde_json::to_vec(&v)
            && std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, &p).is_err() { let _ = std::fs::remove_file(&tmp); }
    }

    /// The export is over (done, failed, cancelled): take the activity down.
    pub fn finish(&mut self) {
        if self.id.take().is_some() { let _ = std::fs::remove_file(file()); }
        self.last = None;
    }
}
