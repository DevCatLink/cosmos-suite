//! Live activities for Cosmos Taskbar's Now Bar (SUITE.md "Now Bar / live activities"):
//! `%LOCALAPPDATA%\GalaxyStudio\live\Share.json`, written atomically, at most once a second,
//! deleted when nothing is going on. One file per app, so the most important activity wins:
//! this laptop ringing (Find laptop) > incoming phone call > Find my phone ringing > request waiting for Accept > transfer progress.
//! Actions come back as `GalaxyShare.exe --live-action <id> <action>`.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::hub::{self, Status, TId};
use crate::ui::ic;

static POKE: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();

fn sig() -> &'static (Mutex<bool>, Condvar) { POKE.get_or_init(|| (Mutex::new(false), Condvar::new())) }

/// Something changed: refresh the activity (cheap; never blocks, never locks the hub).
pub fn poke() {
    let (m, c) = sig();
    *m.lock().unwrap() = true;
    c.notify_one();
}

fn path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio").join("live").join("Share.json")
}

/// The activity to show now, or None.
fn current() -> Option<serde_json::Value> {
    let s = hub::lock();
    let now = hub::now_ms();
    if crate::sys::ring::ringing() {
        return Some(json!({"id": "ring", "app": "Share", "icon": ic::RING, "title": "Your phone is looking for this laptop",
            "text": "Ringing", "progress": null, "accent": "#E5484D", "urgent": true,
            "actions": [{"id": "stop", "label": "Stop", "icon": ""}], "updated": now, "expires": now + 30_000}));
    }
    if let Some(n) = s.phone.notifs.iter().find(|n| n.category.as_deref() == Some("call")) {
        let actions: Vec<_> = n.actions.iter().filter(|a| !a.reply).map(|a| json!({"id": a.id, "label": a.title, "icon": ""})).collect();
        return Some(json!({"id": format!("call-{}", n.key), "app": "Share", "icon": ic::PHONE, "title": n.title,
            "text": if n.text.is_empty() { "Incoming call".to_string() } else { n.text.clone() }, "progress": null, "accent": "#3E91FF",
            "actions": actions, "updated": now, "expires": now + 60_000}));
    }
    if let Some(until) = s.phone.ringing_until.filter(|u| *u > Instant::now()) {
        let left = until.duration_since(Instant::now()).as_millis() as i64;
        return Some(json!({"id": "find", "app": "Share", "icon": ic::RING, "title": "Ringing your phone",
            "text": s.phone.name, "progress": null, "actions": [{"id": "stop", "label": "Stop", "icon": ""}], "updated": now, "expires": now + left}));
    }
    if let Some(t) = s.transfers.iter().rev().find(|t| t.status == Status::Consent) {
        return Some(json!({"id": format!("transfer-{}", t.id), "app": "Share", "icon": ic::DOWNLOAD,
            "title": format!("{} wants to share", t.peer), "text": t.title(), "progress": null,
            "actions": [{"id": "accept", "label": "Accept", "icon": ""}, {"id": "decline", "label": "Decline", "icon": ""}],
            "updated": now, "expires": null}));
    }
    let active: Vec<_> = s.transfers.iter().filter(|t| matches!(t.status, Status::Transferring | Status::Connecting | Status::WaitingPeer)).collect();
    let t = active.first()?;
    let (total, bytes, rate) = active.iter().fold((0u64, 0u64, 0f64), |a, t| (a.0 + t.total, a.1 + t.bytes, a.2 + t.rate));
    let p = if total > 0 { bytes as f64 / total as f64 } else { 0.0 };
    let text = match t.status {
        Status::Connecting => "Connecting…".to_string(),
        Status::WaitingPeer => "Waiting for the phone to accept".to_string(),
        _ => format!("{:.0} % · {:.1} MB/s", p * 100.0, rate / 1048576.0),
    };
    Some(json!({"id": format!("transfer-{}", t.id), "app": "Share", "icon": if t.incoming { ic::DOWNLOAD } else { ic::UPLOAD },
        "title": if t.incoming { format!("Receiving from {}", t.peer) } else { format!("Sending to {}", t.peer) },
        "text": text, "progress": if t.status == Status::Transferring { json!(p) } else { json!(null) },
        "actions": [{"id": "cancel", "label": "Cancel", "icon": ""}], "updated": now, "expires": null}))
}

fn write(v: &Option<serde_json::Value>) {
    let p = path();
    match v {
        Some(v) => { let _ = crate::settings::write_volatile(&p, &serde_json::to_vec(v).unwrap_or_default()); }
        None => { let _ = std::fs::remove_file(&p); }
    }
}

/// Publisher thread: sleeps until poked; while something is live it refreshes at most 1×/s.
pub fn start() {
    let _ = std::thread::Builder::new().name("live".into()).stack_size(128 * 1024).spawn(|| {
        crate::power::background_thread();
        write(&None); // a stale file from a crash
        let (m, c) = sig();
        let mut last: Option<serde_json::Value> = None;
        loop {
            {
                let mut g = m.lock().unwrap();
                // nothing live: wait for a change; live: tick once a second (progress, countdowns)
                if last.is_none() { while !*g { g = c.wait(g).unwrap(); } }
                else { let (g2, _) = c.wait_timeout(g, Duration::from_secs(1)).unwrap(); g = g2; }
                *g = false;
            }
            let now = current();
            let strip = |v: &Option<serde_json::Value>| v.as_ref().map(|v| { let mut v = v.clone(); v["updated"] = json!(0); v["expires"] = json!(0); v });
            if strip(&now) != strip(&last) { write(&now); }
            last = now;
            std::thread::sleep(Duration::from_millis(1000)); // ≤ 1 update per second
        }
    });
}

/// Remove the Now Bar entry (Cosmos Share stopping).
pub fn clear() { write(&None); }

/// `--live-action <id> <action>` from the Now Bar.
pub fn action(id: &str, action: &str) {
    if let Some(tid) = id.strip_prefix("transfer-").and_then(|x| x.parse::<TId>().ok()) {
        match action {
            "accept" => crate::ui::main_view::respond(tid, true),
            "decline" => crate::ui::main_view::respond(tid, false),
            "cancel" => {
                let via = hub::lock().transfers.iter().find(|t| t.id == tid).map(|t| t.via);
                if let Some(via) = via { crate::ui::main_view::cancel(tid, via); }
            }
            _ => {}
        }
    } else if id == "ring" {
        crate::sys::ring::stop();
    } else if id == "find" {
        crate::link::stop_find_phone();
    } else if let Some(key) = id.strip_prefix("call-") {
        if action == "dismiss" { crate::link::notif_dismiss(key); } else { crate::link::notif_action(key, action, None); }
    }
    poke();
}
