//! Client of the Cosmos Link service (Cosmos Share owns the phone connection and exposes it on
//! `\\.\pipe\GalaxyLink-<SID>`, newline-delimited JSON). Gives the notification panel the phone's
//! notifications, battery, calendars and connection state, and sends actions back.
//! The reader runs on an EcoQoS thread; while the pipe is absent it retries with a growing
//! back-off (up to a minute), which costs nothing measurable. All phone parts hide without it.

use std::io::{BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Action { #[serde(default)] pub id: String, #[serde(default)] pub title: String, #[serde(default)] pub reply: bool }

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct PhoneNotif {
    pub key: String,
    #[serde(default)] pub app: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub text: String,
    #[serde(default)] pub actions: Vec<Action>,
    /// Cosmos Link 1.4+: the app's icon (cached file, see `icon_path`) and accent colour.
    #[serde(default)] pub icon_key: Option<String>,
    #[serde(default)] pub color: Option<u32>,
}

/// Phone media as the Now Bar shows it.
#[derive(Clone, Debug, Default)]
pub struct PhoneMedia {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub app: String,
    pub label: String,
    pub icon_key: Option<String>,
    pub pos_ms: i64,
    pub dur_ms: i64,
    pub at: Option<std::time::Instant>,
    /// The player's own buttons: (action id, title).
    pub actions: Vec<(String, String)>,
    pub art: Option<std::sync::Arc<crate::art::Art>>,
}

/// %LOCALAPPDATA%\GalaxyStudio\Taskbar\phone-icons: app icons the phone sent (PNG, ≤ 5 MB).
fn icon_dir() -> std::path::PathBuf { crate::config::suite_dir().join("Taskbar").join("phone-icons") }

/// The cached icon file for a key (letters, digits and . _ - only in the file name).
pub fn icon_path(key: &str) -> std::path::PathBuf {
    let name: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    icon_dir().join(format!("{name}.png"))
}

/// Store an icon; the oldest ones go when the folder passes 5 MB.
fn store_icon(key: &str, png: &[u8]) {
    let d = icon_dir();
    let _ = std::fs::create_dir_all(&d);
    let p = icon_path(key);
    let tmp = p.with_extension("png.tmp");
    if std::fs::write(&tmp, png).and_then(|_| std::fs::rename(&tmp, &p)).is_err() { return; }
    let mut files: Vec<(std::time::SystemTime, u64, std::path::PathBuf)> = std::fs::read_dir(&d).into_iter().flatten().flatten()
        .filter_map(|e| { let m = e.metadata().ok()?; Some((m.modified().ok()?, m.len(), e.path())) }).collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= 5 << 20 { break; }
        if path != p { let _ = std::fs::remove_file(&path); total = total.saturating_sub(len); }
    }
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> { Some(match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, _ => return None } as u32) };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for c in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, b) in c.iter().enumerate() { n |= val(*b)? << (18 - 6 * i); }
        out.push((n >> 16) as u8);
        if c.len() > 2 { out.push((n >> 8) as u8); }
        if c.len() > 3 { out.push(n as u8); }
    }
    Some(out)
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Calendar {
    pub id: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub account: String,
    #[serde(default)] pub color: Option<i64>,
    #[serde(default)] pub writable: bool,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct Event {
    pub id: String,
    pub cal_id: String,
    #[serde(default)] pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default)] pub all_day: bool,
    #[serde(default)] pub location: String,
    #[serde(default)] pub notes: String,
}

#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
pub struct CalData {
    #[serde(default)] pub calendars: Vec<Calendar>,
    #[serde(default)] pub events: Vec<Event>,
}

#[derive(Default)]
pub struct State {
    pub pipe_up: bool,
    pub connected: bool,
    pub phone_name: String,
    /// The laptop is on the paired phone's hotspot (from Cosmos Share's `state`).
    pub hotspot: bool,
    pub battery: Option<(u8, bool)>,
    pub notifs: Vec<PhoneNotif>,
    pub cal: CalData,
    /// Keys of notifications that arrived since the UI last looked (for banners).
    pub fresh: Vec<String>,
    pub last_ack: Option<String>,
    pub media: Option<PhoneMedia>,
    /// Icon keys asked from the phone already (asked once per run).
    pub icons_asked: std::collections::HashSet<String>,
    /// Icon keys to ask the phone for (sent by the reader loop).
    pub icons_wanted: Vec<String>,
}

pub struct Link { pub state: Arc<Mutex<State>> }

/// The calendar cache Cosmos Share keeps, so the panel shows events offline.
fn cache_path() -> std::path::PathBuf { crate::config::suite_dir().join("Share").join("calendar.json") }

impl Link {
    pub fn start(notify: HWND, msg: u32) -> Self {
        let mut st = State::default();
        if let Some(c) = std::fs::read(cache_path()).ok().and_then(|b| serde_json::from_slice::<CalData>(&b).ok()) { st.cal = c; }
        let state = Arc::new(Mutex::new(st));
        let (s2, target) = (state.clone(), notify.0 as isize);
        std::thread::Builder::new().name("galaxy-link".into()).spawn(move || {
            crate::power::eco_thread();
            // WIC decodes the phone's cover pictures on this thread
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let post = || unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); };
            let pipe = crate::launcher::user_pipe("GalaxyLink");
            let mut wait = 2u64;
            loop {
                let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&pipe) else {
                    std::thread::sleep(Duration::from_secs(wait));
                    wait = (wait * 2).min(60);
                    continue;
                };
                wait = 2;
                let _ = (&f).write_all(b"{\"t\":\"sub\",\"topics\":[\"notif\",\"battery\",\"cal\",\"media\",\"state\"]}\n{\"t\":\"cal_sync\"}\n");
                s2.lock().unwrap().pipe_up = true;
                post();
                for line in BufReader::new(f).lines() {
                    let Ok(line) = line else { break };
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    apply(&mut s2.lock().unwrap(), &v);
                    let want = std::mem::take(&mut s2.lock().unwrap().icons_wanted);
                    if !want.is_empty() {
                        // a second short-lived connection (this handle is blocked reading)
                        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&pipe) {
                            let _ = f.write_all(format!("{}\n", serde_json::json!({"t": "app_icon_req", "keys": want})).as_bytes());
                        }
                    }
                    post();
                }
                { let mut s = s2.lock().unwrap(); s.pipe_up = false; s.connected = false; s.notifs.clear(); }
                post();
            }
        }).ok();
        Link { state }
    }

    /// Send one message to the phone on a short-lived second connection (a synchronous pipe
    /// handle can't write while the reader thread is blocked reading it). Off the UI thread.
    pub fn send(&self, v: Value) {
        if !self.state.lock().unwrap().pipe_up { return; }
        std::thread::spawn(move || {
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(crate::launcher::user_pipe("GalaxyLink")) {
                let _ = f.write_all(format!("{v}\n").as_bytes());
            }
        });
    }

    pub fn action(&self, key: &str, action: &str, reply: Option<&str>) {
        let mut v = serde_json::json!({"t": "notif_action", "key": key, "action": action});
        if let Some(r) = reply { v["reply_text"] = Value::from(r); }
        self.send(v);
    }

    pub fn dismiss(&self, key: &str) {
        self.send(serde_json::json!({"t": "notif_dismiss", "key": key}));
        self.state.lock().unwrap().notifs.retain(|n| n.key != key);
    }
}

fn apply(s: &mut State, v: &Value) {
    match v["t"].as_str().unwrap_or("") {
        "state" => {
            s.connected = v["connected"].as_bool().unwrap_or(false);
            s.phone_name = v["phone_name"].as_str().unwrap_or("").to_string();
            s.hotspot = v["hotspot"].as_bool().unwrap_or(false);
        }
        "battery" => s.battery = v["percent"].as_u64().map(|p| (p.min(100) as u8, v["charging"].as_bool().unwrap_or(false))),
        "notif" => {
            if let Ok(mut n) = serde_json::from_value::<PhoneNotif>(v.clone()) {
                // the app icon comes with the first notification of an app per connection: keep it
                // (1.3 phones have no icon key: keyed by the app's name then)
                if let Some(png) = v["icon_b64"].as_str().and_then(b64_decode) {
                    let k = n.icon_key.clone().unwrap_or_else(|| format!("app-{}", n.app));
                    store_icon(&k, &png);
                    n.icon_key = Some(k);
                } else if n.icon_key.is_none() && icon_path(&format!("app-{}", n.app)).is_file() {
                    n.icon_key = Some(format!("app-{}", n.app));
                }
                if let Some(k) = &n.icon_key { want_icon(s, k); }
                s.notifs.retain(|x| x.key != n.key);
                s.fresh.push(n.key.clone());
                s.notifs.insert(0, n);
            }
        }
        "notif_dismiss" => { let k = v["key"].as_str().unwrap_or(""); s.notifs.retain(|n| n.key != k); }
        "cal_data" => {
            if let Ok(c) = serde_json::from_value::<CalData>(v.clone()) {
                // incremental: replace changed events, drop deleted ones
                if !c.calendars.is_empty() { s.cal.calendars = c.calendars; }
                for e in c.events { s.cal.events.retain(|x| x.id != e.id); s.cal.events.push(e); }
                if let Some(d) = v["deleted"].as_array() {
                    for id in d.iter().filter_map(|x| x.as_str()) { s.cal.events.retain(|e| e.id != id); }
                }
            }
        }
        "media" => {
            let t = v["title"].as_str().unwrap_or("").to_string();
            if t.is_empty() { s.media = None; return; }
            let st = |k: &str| v[k].as_str().unwrap_or("").to_string();
            // the cover comes only when it changed (1.4+): keep the previous one otherwise
            let art = v["icon_b64"].as_str().and_then(b64_decode).and_then(|b| crate::icons::decode_image(&b, 256))
                .map(|(w, h, px)| crate::art::prepare(w, h, px))
                .or_else(|| s.media.as_ref().filter(|m| v["art_id"].is_string() || m.title == t).and_then(|m| m.art.clone()));
            let icon_key = v["icon_key"].as_str().map(str::to_string);
            if let Some(k) = &icon_key { want_icon(s, k); }
            s.media = Some(PhoneMedia {
                artist: st("artist"), playing: v["playing"].as_bool().unwrap_or(false), app: st("app"), label: st("label"), icon_key,
                pos_ms: v["pos_ms"].as_i64().unwrap_or(0), dur_ms: v["dur_ms"].as_i64().unwrap_or(0),
                at: v["pos_ms"].as_i64().map(|_| std::time::Instant::now()),
                actions: v["actions"].as_array().map(|a| a.iter().filter_map(|x| Some((x["id"].as_str()?.to_string(), x["title"].as_str().unwrap_or("").to_string()))).collect()).unwrap_or_default(),
                art, title: t,
            });
        }
        "app_icon" => {
            if let (Some(k), Some(png)) = (v["key"].as_str(), v["icon_b64"].as_str().and_then(b64_decode)) { store_icon(k, &png); }
        }
        "cal_ack" => s.last_ack = Some(if v["ok"].as_bool().unwrap_or(false) { "Saved to your phone's calendar".into() } else { format!("Phone refused: {}", v["error"].as_str().unwrap_or("unknown error")) }),
        _ => {}
    }
}

/// Ask the phone for an icon we don't have on disk (once per run).
fn want_icon(s: &mut State, key: &str) {
    if icon_path(key).is_file() || !s.icons_asked.insert(key.to_string()) { return; }
    s.icons_wanted.push(key.to_string());
}

/// Is this phone notification an incoming call (Now Bar: urgent)?
pub fn is_call(n: &PhoneNotif) -> bool {
    let a = n.app.to_lowercase();
    (a.contains("phone") || a.contains("telefon") || a.contains("dialer") || a.contains("call"))
        && n.actions.iter().any(|x| { let t = x.title.to_lowercase(); t.contains("answer") || t.contains("annehmen") || t.contains("decline") || t.contains("ablehnen") })
}
