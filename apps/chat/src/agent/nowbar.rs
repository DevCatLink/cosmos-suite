//! What the agent is doing, in Cosmos Taskbar's Now Bar.
//!
//! `%LOCALAPPDATA%\GalaxyStudio\live\Chat.json` holds the status; its buttons come back as
//! `GalaxyChat.exe --live-action chat-agent open|stop`. The file runs out by itself, so a crash can't leave it standing.
//! While the Now Bar can really be seen, the taskbar keeps the event `VISIBLE` signalled; otherwise `panel.rs` shows the
//! status, so that Stop is always within reach. Questions stay in the panel, where they can be read in full.
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject};
use windows::core::{PCWSTR, w};

use super::panel::Show;

pub const ID: &str = "chat-agent";
const VISIBLE: PCWSTR = w!("Local\\CosmosNowBarVisible");
const LASTS: Duration = Duration::from_secs(30);
const RENEW: Duration = Duration::from_secs(10);
/// How long the Now Bar may be away before the panel takes over.
const AWAY: Duration = Duration::from_secs(1);

fn file() -> PathBuf { crate::util::suite_dir().join("live").join("Chat.json") }

/// Is the Now Bar on the screen? False without our taskbar, in full screen, or with an older taskbar.
fn on_screen() -> bool {
    unsafe {
        let Ok(e) = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, VISIBLE) else { return false };
        let on = WaitForSingleObject(e, 0) == WAIT_OBJECT_0;
        let _ = CloseHandle(e);
        on
    }
}

/// The part of the live file that says what is going on. Never an answer or what is in a file: it lies on the disk.
fn describe(s: &Show) -> Value {
    let (title, text, urgent, stop) = match s {
        Show::Step { text, .. } => ("Cosmos AI is working", text.chars().take(120).collect(), false, true),
        Show::Ask { .. } => ("Cosmos AI has a question", "Open it to answer".to_string(), true, false),
        Show::Done { text } if text == super::run::STOPPED => ("Cosmos AI has stopped", String::new(), false, false),
        Show::Done { .. } => ("Cosmos AI is finished", "Open it to read the answer".into(), false, false),
    };
    let mut actions = vec![json!({ "id": "open", "label": "Open" })];
    if stop { actions.push(json!({ "id": "stop", "label": "Stop" })); }
    let mut v = json!({ "id": ID, "app": "Chat", "icon": "\u{E945}", "title": title, "text": text, "accent": "#3E91FF", "urgent": urgent, "actions": actions });
    if let Show::Step { progress, .. } = s {
        // a number only where it is known; `busy` alone is a moving bar
        v["busy"] = json!(true);
        if let Some(p) = progress { v["progress"] = json!((p.clamp(0.0, 1.0) * 100.0).round() as f64 / 100.0); }
    }
    v
}

#[derive(Default)]
pub struct NowBar {
    /// What the file says now, and since when.
    said: Option<(Value, Instant)>,
    seen: Option<Instant>,
}

impl NowBar {
    /// Writes the status, at most once a second (the next call catches up).
    pub fn say(&mut self, s: &Show) {
        let v = describe(s);
        if let Some((old, at)) = &self.said {
            let wait = if *old == v { RENEW } else if old["title"] == v["title"] { Duration::from_secs(1) } else { Duration::ZERO };
            if at.elapsed() < wait { return; }
        }
        if write(&v).is_ok() { self.said = Some((v, Instant::now())); }
    }

    pub fn clear(&mut self) {
        self.seen = None;
        // if the taskbar is reading it just now, the next call tries again
        if self.said.is_some() && (remove() || !file().exists()) { self.said = None; }
    }

    /// Does the user see the status there? A short absence doesn't count, so nothing flickers.
    pub fn shows_it(&mut self) -> bool {
        if on_screen() { self.seen = Some(Instant::now()); }
        self.said.is_some() && self.seen.is_some_and(|t| t.elapsed() <= AWAY + Duration::from_millis(500))
    }
}

impl Drop for NowBar { fn drop(&mut self) { self.clear(); } }

/// Takes the status away; also for a button pressed after Cosmos AI has gone.
pub fn remove() -> bool { std::fs::remove_file(file()).is_ok() }

fn write(v: &Value) -> std::io::Result<()> {
    let (path, mut v) = (file(), v.clone());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    v["updated"] = json!(now.as_millis() as u64);
    v["expires"] = json!((now + LASTS).as_millis() as u64);
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, v.to_string())?;
    std::fs::rename(&tmp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_work_can_be_stopped_and_answers_stay_out() {
        let ids = |v: &Value| v["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let v = describe(&Show::Step { text: "Thinking…".into(), progress: None });
        assert!(v["busy"] == true && v["progress"].is_null());
        assert_eq!(describe(&Show::Step { text: String::new(), progress: Some(0.256) })["progress"], 0.26);
        assert_eq!((v["text"].as_str().unwrap(), ids(&v)), ("Thinking…", vec!["open".to_string(), "stop".into()]));
        let v = describe(&Show::Ask { id: 1, title: "Send the secret mail?".into(), detail: "secret".into() });
        assert!(v["urgent"] == true && ids(&v) == ["open"] && !v.to_string().contains("secret"));
        let v = describe(&Show::Done { text: "The secret is 42".into() });
        assert!(ids(&v) == ["open"] && !v.to_string().contains("secret"));
    }
}
