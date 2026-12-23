//! Now Bar live activity (SUITE.md "Now Bar / live activities"): while a tablet is connected,
//! %LOCALAPPDATA%\GalaxyStudio\live\Display.json says so (with the delay while streaming) and
//! offers Connect / Disconnect. Cosmos Taskbar watches the folder and runs
//! `GalaxyDisplay.exe --live-action <id> <action>`. Written at most once a second, only on change.

use std::path::PathBuf;
use std::sync::Mutex;

const ID: &str = "display-tablet";
static LAST: Mutex<String> = Mutex::new(String::new());

fn path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio").join("live").join("Display.json")
}

/// Re-publish from the current state (call on connect/disconnect and from the 1 s stats tick).
pub fn update() {
    let (tablet, streaming, lat) = {
        let s = crate::state::lock();
        (s.tablet.as_ref().map(|t| (t.name.clone(), t.link.label())), s.streaming.is_some(), s.stats.lat_ms)
    };
    let Some((name, link)) = tablet else { clear(); return };
    let (title, text, action) = if streaming {
        (format!("Showing on {name}"), format!("{link} · {:.0} ms delay", lat.round()), serde_json::json!({ "id": "disconnect", "label": "Disconnect", "icon": "\u{E711}" }))
    } else {
        (format!("{name} connected"), format!("{link} · ready"), serde_json::json!({ "id": "connect", "label": "Connect", "icon": "\u{E768}" }))
    };
    let v = serde_json::json!({
        "id": ID, "app": "Display", "icon": "\u{E70A}", "title": title, "text": text, "progress": null,
        "actions": [action], "updated": crate::state::now_ms(), "expires": null,
    });
    // skip the write when only the timestamp would change
    let key = format!("{title}|{text}");
    { let mut l = LAST.lock().unwrap(); if *l == key { return; } *l = key; }
    let _ = crate::settings::write_atomic(&path(), &serde_json::to_vec(&v).unwrap_or_default());
}

pub fn clear() {
    let mut l = LAST.lock().unwrap();
    if !l.is_empty() || path().exists() { let _ = std::fs::remove_file(path()); }
    l.clear();
}

/// `--live-action <id> <action>` from the Now Bar.
pub fn action(id: &str, action: &str) {
    if id != ID { return; }
    match action {
        "connect" => { if !crate::stream::is_running() { super::tray::toggle_async(); } }
        "disconnect" => { if crate::stream::is_running() { super::tray::toggle_async(); } }
        _ => {}
    }
}
