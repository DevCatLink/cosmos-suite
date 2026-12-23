//! `%LOCALAPPDATA%\GalaxyStudio\Taskbar\unread_apps.json` for Cosmos Lock's lock screen, which has
//! no package identity and can't read notifications itself:
//! `{"updated":<unix ms>,"apps":[{"name":"WhatsApp","icon":"<png path>"|null}]}`.
//! Only app names and icon files: never a title or any message text. Written atomically
//! (temp file + rename) and only when the list changed.

use std::cell::RefCell;

thread_local! {
    static LAST: RefCell<Option<Vec<(String, Option<String>)>>> = const { RefCell::new(None) };
}

/// The apps with notifications in the notification center now (phone apps with their cached icon).
pub fn publish(apps: Vec<(String, Option<String>)>) {
    if LAST.with(|l| l.borrow().as_ref() == Some(&apps)) { return; }
    let dir = crate::config::suite_dir().join("Taskbar");
    let _ = std::fs::create_dir_all(&dir);
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let list: Vec<serde_json::Value> = apps.iter().map(|(n, i)| serde_json::json!({"name": n, "icon": i})).collect();
    let body = serde_json::json!({"updated": ms, "apps": list}).to_string();
    let (tmp, dst) = (dir.join("unread_apps.json.tmp"), dir.join("unread_apps.json"));
    if std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, &dst).is_ok() {
        LAST.with(|l| *l.borrow_mut() = Some(apps));
    }
}
