//! For the Now Bar in Cosmos Taskbar: what Windows' media session (smtc.rs) can't carry.
//!
//! Music -> taskbar: `Music\nowbar.json`, replaced whenever something in it changes and removed on quit.
//! Taskbar -> Music: WM_COPYDATA to a hidden window of class `GalaxyStudio.Music.Now`, UTF-8 text such as "like"
//! or "volume:40". Any program of the same user can send these, so every value is checked. The file holds no
//! sign-in and no account name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use serde_json::{Value, json};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::app::App;
use crate::model::{Repeat, Track};

/// "GMNB"
const COPYDATA_ID: usize = 0x474D_4E42;
/// This PC in the list of devices; the others have Spotify's ids.
pub const HERE: &str = "here";
const QUEUE: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd { Open, Like(bool), Shuffle(bool), Repeat(Repeat), Volume(u8), Device(String), Queue(String), Refresh, Toggle, Next, Prev, Seek(u32) }

fn parse(s: &str) -> Option<Cmd> {
    let (name, v) = s.split_once(':').unwrap_or((s, ""));
    Some(match (name, v) {
        ("open", "") => Cmd::Open,
        ("like", "") => Cmd::Like(true),
        ("unlike", "") => Cmd::Like(false),
        ("shuffle", "on") => Cmd::Shuffle(true),
        ("shuffle", "off") => Cmd::Shuffle(false),
        ("repeat", "off") => Cmd::Repeat(Repeat::Off),
        ("repeat", "context") => Cmd::Repeat(Repeat::All),
        ("repeat", "track") => Cmd::Repeat(Repeat::One),
        ("volume", v) => Cmd::Volume(v.parse().ok().filter(|v| *v <= 100)?),
        // both are only used if they are in the lists the app has
        ("device", v) if !v.is_empty() => Cmd::Device(v.into()),
        ("queue", v) if !v.is_empty() => Cmd::Queue(v.into()),
        ("refresh", "") => Cmd::Refresh,
        ("toggle", "") => Cmd::Toggle,
        ("next", "") => Cmd::Next,
        ("prev", "") => Cmd::Prev,
        ("seek", v) => Cmd::Seek(v.parse().ok()?),
        _ => return None,
    })
}

/// Test build: the graphics device counts as lost at the next question ...
#[cfg(feature = "selftest")]
pub static TEST_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// ... and so many tries to make a new one fail.
#[cfg(feature = "selftest")]
pub static TEST_FAIL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The longest command, in bytes. The test build also gets whole player states.
const MAX: u32 = if cfg!(feature = "selftest") { 8192 } else { 512 };

static COMMANDS: Mutex<Vec<Cmd>> = Mutex::new(Vec::new());
pub fn take() -> Vec<Cmd> { std::mem::take(&mut *COMMANDS.lock().unwrap()) }

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if msg != WM_COPYDATA { return DefWindowProcW(h, msg, wp, lp); }
        let c = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
        if c.dwData != COPYDATA_ID || c.lpData.is_null() || c.cbData > MAX { return LRESULT(0); }
        let bytes = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
        // test build: "lost:<n>" = the graphics device is gone, and the next n tries to make a new one fail
        #[cfg(feature = "selftest")]
        if let Some(n) = std::str::from_utf8(bytes).ok().and_then(|s| s.trim_end_matches('\0').strip_prefix("lost:")?.parse().ok()) {
            TEST_FAIL.store(n, std::sync::atomic::Ordering::Relaxed);
            TEST_LOST.store(true, std::sync::atomic::Ordering::Relaxed);
            crate::notify::wake();
            return LRESULT(1);
        }
        // test build: "sdk:<json>" = a message from Spotify's player
        #[cfg(feature = "selftest")]
        if let Some(v) = std::str::from_utf8(bytes).ok().and_then(|s| serde_json::from_str(s.trim_end_matches('\0').strip_prefix("sdk:")?).ok()) {
            crate::player::test_event(v);
            return LRESULT(1);
        }
        let Some(cmd) = std::str::from_utf8(bytes).ok().and_then(|s| parse(s.trim_end_matches('\0'))) else { return LRESULT(0) };
        let mut q = COMMANDS.lock().unwrap();
        if q.len() < 64 { q.push(cmd); }
        drop(q);
        crate::notify::wake();
        LRESULT(1)
    }
}

fn path() -> PathBuf { crate::sys::data_dir().join("nowbar.json") }

/// Where the song was at a certain time (Unix, ms). The taskbar counts on from there by itself.
#[derive(Clone, PartialEq)]
struct Clock { uri: String, playing: bool, pos_ms: i64, at: i64 }

impl Clock {
    fn pos(&self, now: i64) -> i64 { self.pos_ms + if self.playing { now - self.at } else { 0 } }
}

pub struct NowBar { last: Value, files: HashMap<String, Option<String>>, clock: Option<Clock>, tx: Option<Sender<Value>>, writer: Option<JoinHandle<()>> }

impl NowBar {
    pub fn new() -> NowBar {
        let _ = std::fs::remove_file(path()); // left over from a crash
        unsafe {
            let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
            let class = w!("GalaxyStudio.Music.Now");
            let c = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
            RegisterClassW(&c);
            // never shown, but a normal top-level window, so FindWindow finds it
            if CreateWindowExW(WS_EX_TOOLWINDOW, class, PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None).is_err() { crate::log::write("now bar: no window for commands"); }
        }
        let (tx, rx) = channel::<Value>();
        let writer = std::thread::Builder::new().name("now bar".into()).spawn(move || {
            while let Ok(mut v) = rx.recv() {
                // dragging the volume: only the newest counts
                while let Ok(n) = rx.try_recv() { v = n; }
                if v.is_null() { let _ = std::fs::remove_file(path()); } else { let _ = galaxy_window_state::write_atomic(&path(), v.to_string().as_bytes()); }
            }
            let _ = std::fs::remove_file(path());
        }).ok();
        NowBar { last: Value::Null, files: HashMap::new(), clock: None, tx: Some(tx), writer }
    }

    fn publish(&mut self, v: Value) {
        if v == self.last { return; }
        if let Some(tx) = &self.tx { let _ = tx.send(v.clone()); }
        self.last = v;
    }

    /// Quitting: the file is gone when this returns.
    pub fn close(&mut self) {
        self.tx = None;
        if let Some(w) = self.writer.take() { let _ = w.join(); }
    }
}

fn kind(k: &str) -> &'static str {
    match k.to_ascii_lowercase().as_str() { "computer" => "computer", "smartphone" | "tablet" => "phone", "speaker" | "avr" | "stb" | "audiodongle" | "castaudio" => "speaker", "tv" | "castvideo" => "tv", _ => "other" }
}

/// Called after everything that may have changed something. Writes only if it did.
pub fn update(app: &mut App) {
    let v = if app.connected() && app.now.track.is_some() { state(app) } else { Value::Null };
    app.nowbar.publish(v);
}

fn state(app: &mut App) -> Value {
    let Some(t) = app.now.track.clone() else { return Value::Null };
    let mine = app.player.device.clone();
    let mut devices = vec![json!({"id": HERE, "name": "This PC", "type": "computer"})];
    let others = app.devices.iter().filter(|d| !d.id.is_empty() && !d.restricted && Some(&d.id) != mine.as_ref());
    devices.extend(others.map(|d| json!({"id": d.id, "name": d.name, "type": kind(&d.kind)})));
    if let Some(o) = &app.on && !app.devices.iter().any(|d| d.id == o.id) { devices.push(json!({"id": o.id, "name": o.name, "type": kind(&o.kind)})); }
    let next: Vec<Track> = app.queue.iter().take(QUEUE).cloned().collect();
    let queue: Vec<Value> = next.iter().map(|t| {
        let mut v = json!({"uri": t.uri, "title": t.name, "artist": t.artist_line()});
        if let Some(f) = cover(app, t) { v["cover"] = f.into(); }
        v
    }).collect();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let c = Clock { uri: t.uri.clone(), playing: app.now.playing && !app.starting, pos_ms: app.position() as i64, at: now };
    // the same song going on as expected changes nothing; jumps, pauses and new songs do
    let same = app.nowbar.clock.as_ref().is_some_and(|o| o.uri == c.uri && o.playing == c.playing && (o.pos(now) - c.pos_ms).abs() < 1500);
    if !same { app.nowbar.clock = Some(c); }
    let (playing, pos_ms, pos_at) = app.nowbar.clock.as_ref().map_or((false, 0, now), |c| (c.playing, c.pos_ms, c.at));
    let mut v = json!({
        "v": 1, "pid": std::process::id(), "title": t.name, "artist": t.artist_line(),
        "playing": playing, "pos_ms": pos_ms, "pos_at": pos_at, "dur_ms": t.ms,
        "liked": app.saved.get(&t.uri), "shuffle": app.now.shuffle,
        "repeat": app.now.repeat.api(), "volume": app.volume(),
        "device": app.on.as_ref().map_or(HERE, |d| d.id.as_str()), "devices": devices,
        "context": app.context_name(), "queue": queue,
    });
    if let Some(f) = cover(app, &t) { v["cover"] = f.into(); }
    v
}

/// The cover as a file, once it's there. Asks for it the first time.
fn cover(app: &mut App, t: &Track) -> Option<String> {
    let url = t.covers.pick(96.0)?;
    if let Some(Some(f)) = app.nowbar.files.get(url) { return Some(f.clone()); }
    let f = crate::images::file(url);
    let found = f.is_file().then(|| f.display().to_string());
    if app.nowbar.files.len() > 200 { app.nowbar.files.clear(); }
    let asked = app.nowbar.files.insert(url.to_string(), found.clone()).is_some();
    if found.is_none() && !asked { app.images.fetch(url); }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn commands_are_checked() {
        assert_eq!(parse("volume:40"), Some(Cmd::Volume(40)));
        assert_eq!(parse("repeat:context"), Some(Cmd::Repeat(Repeat::All)));
        assert_eq!(parse("queue:spotify:track:abc"), Some(Cmd::Queue("spotify:track:abc".into())));
        for bad in ["volume:101", "volume:-1", "volume:", "shuffle", "shuffle:maybe", "device:", "seek:-5", "seek:x", "like:x", "", "quit"] { assert_eq!(parse(bad), None, "{bad}"); }
    }
}
