//! Now Bar live activity while updates download (SUITE.md "Now Bar / live activities").
//! Low priority: the taskbar may show it only when nothing else (media, recording…) is active.

use serde_json::json;

use crate::paths::{self, Paths};

pub struct Live { p: Paths, last: Option<std::time::Instant> }

impl Live {
    pub fn new(p: &Paths) -> Live { Live { p: p.clone(), last: None } }

    /// At most once a second (SUITE.md), except the first call.
    pub fn progress(&mut self, text: &str, fraction: f32) {
        if self.last.is_some_and(|t| t.elapsed().as_millis() < 1000) { return; }
        self.last = Some(std::time::Instant::now());
        let now = paths::now_ms();
        let v = json!({
            "id": "galaxy-update-download", "app": "Update", "icon": "\u{E896}", "title": "Downloading updates",
            "text": text, "progress": fraction.clamp(0.0, 1.0), "priority": "low", "actions": [],
            "updated": now, "expires": now + 10 * 60 * 1000,
        });
        let _ = paths::write_json(&self.p.live(), &v);
    }
}

impl Drop for Live {
    fn drop(&mut self) { let _ = std::fs::remove_file(self.p.live()); }
}
