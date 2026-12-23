//! Live activity for Cosmos Taskbar's Now Bar (SUITE.md "Now Bar / live activities"): while the
//! worker indexes it publishes `%LOCALAPPDATA%\GalaxyStudio\live\Index.json` ("Getting photos ready ·
//! 120 / 1 340", progress, a Pause button) and deletes it when the pass ends. The taskbar runs
//! `GalaxyIndex.exe --live-action <id> pause`, which signals the worker.

use std::sync::Mutex;
use std::time::Instant;

use serde_json::json;

/// Named event the worker's watchdog listens to.
pub const PAUSE_EVENT: &str = "GalaxyIndex-Pause";

fn file() -> std::path::PathBuf { crate::paths::suite_dir().join("live").join("Index.json") }

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// Publish/refresh the activity (at most once per second; `force` for the first and last state).
pub fn publish(id: &str, title: &str, done: usize, total: usize, force: bool) {
    {
        let mut last = LAST.lock().unwrap();
        if !force && last.is_some_and(|t| t.elapsed().as_millis() < 1000) { return; }
        *last = Some(Instant::now());
    }
    let v = json!({
        "id": id, "app": "Index", "icon": "\u{E721}", "title": title,
        "text": format!("{} / {}", group(done), group(total)),
        "progress": if total > 0 { json!((done as f64 / total as f64).min(1.0)) } else { json!(null) },
        "priority": "low",
        "actions": [{ "id": "pause", "label": "Pause", "icon": "\u{E769}" }],
        "updated": now_ms(), "expires": null,
    });
    let p = file();
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let tmp = p.with_extension("json.tmp");
    if std::fs::write(&tmp, v.to_string()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
}

pub fn clear() {
    *LAST.lock().unwrap() = None;
    let _ = std::fs::remove_file(file());
}

/// "1340" → "1 340" (thin grouping, readable on a small pill).
pub fn group(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { o.push('\u{202F}'); }
        o.push(c);
    }
    o
}

/// `--live-action <id> <action>` from the taskbar.
pub fn action(_id: &str, action: &str) {
    if action == "pause" {
        crate::sys::signal(PAUSE_EVENT);
        clear();
    }
}
