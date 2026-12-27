//! Cosmos Music on the Now Bar: what Windows' media session doesn't have (heart, playlist, next
//! songs, devices, volume). Cosmos Music writes it to `Music\nowbar.json` and takes commands
//! through WM_COPYDATA on a hidden window; no Spotify sign-in data goes through either.

use std::sync::{Arc, Mutex, OnceLock, mpsc::Sender};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song { pub uri: String, pub title: String, pub artist: String, /** A small picture on this PC. */ pub cover: Option<String> }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device { pub id: String, pub name: String, pub kind: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MusicInfo {
    /// Not Cosmos Music but a browser (its exe, see web.rs): no heart, no queue, skipping instead.
    pub browser: String,
    /// The song all this belongs to; the media session can be a moment ahead or behind.
    pub title: String,
    pub liked: Option<bool>,
    pub shuffle: bool,
    /// 0 off, 1 one track, 2 the list.
    pub repeat: u8,
    /// 0–100; None: the playing device has no volume to set.
    pub volume: Option<u8>,
    pub device: String,
    pub devices: Vec<Device>,
    /// The playlist or album that plays.
    pub context: String,
    pub queue: Vec<Song>,
    /// The song itself, for when it plays on another device: then there is no media session here.
    pub artist: String,
    pub playing: bool,
    /// Position (ms) at `at`; it runs on from there while playing.
    pub pos_ms: i64,
    pub at: Option<Instant>,
    pub dur_ms: i64,
    pub cover: Option<String>,
    pub pid: u32,
}

/// Cosmos Music's own id for the PC it runs on.
const HERE: &str = "here";

impl MusicInfo {
    /// The music plays on a phone, a speaker or another PC.
    pub fn elsewhere(&self) -> bool { !self.device.is_empty() && self.device != HERE && !self.title.is_empty() }
    fn position(&self) -> i64 { self.pos_ms + if self.playing { self.at.map_or(0, |t| t.elapsed().as_millis() as i64) } else { 0 } }
    pub fn device_name(&self) -> &str { self.devices.iter().find(|d| d.id == self.device).map_or("", |d| d.name.as_str()) }
}

/// Is this media session Cosmos Music's?
pub fn is_music(app: &str) -> bool { let l = app.to_lowercase(); l.contains("galaxystudio.music") || l.contains("galaxymusic") }

fn dir() -> std::path::PathBuf { crate::config::suite_dir().join("Music") }

struct Cache { alive: Option<Instant>, looked: Option<Instant>, stamp: Option<SystemTime>, info: Option<Arc<MusicInfo>>, /** A press is shown at once; what the file said before doesn't undo it. */ pressed: Option<Instant> }
static CACHE: Mutex<Cache> = Mutex::new(Cache { alive: None, looked: None, stamp: None, info: None, pressed: None });

/// What Cosmos Music last wrote. Called on every frame that shows it: looks at the file at most
/// five times a second and reads it only when it changed.
pub fn info() -> Option<Arc<MusicInfo>> {
    let mut c = CACHE.lock().unwrap();
    if c.looked.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
        c.looked = Some(Instant::now());
        let f = dir().join("nowbar.json");
        let stamp = std::fs::metadata(&f).and_then(|m| m.modified()).ok();
        // a press that Cosmos Music never confirmed (offline, refused) goes back after 5 s
        let lapsed = c.pressed.is_some_and(|t| t.elapsed() >= Duration::from_secs(5));
        if stamp != c.stamp || lapsed {
            c.pressed = None;
            c.stamp = stamp;
            c.info = stamp.and_then(|_| std::fs::read(&f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).map(|v| Arc::new(parse(&v)));
            c.alive = None;
        }
        // the file outlives a Cosmos Music that crashed or was ended
        if c.alive.is_none_or(|t| t.elapsed() >= Duration::from_secs(3)) && let Some(i) = &c.info {
            let alive = i.pid == 0 || crate::tasks::process_path(i.pid).is_some_and(|p| p.to_lowercase().ends_with(r"\galaxymusic.exe"));
            c.alive = Some(Instant::now());
            if !alive { c.info = None; }
        }
    }
    c.info.clone()
}

/// Cosmos Music's folder changed: has nowbar.json? (Its log and settings live there too.)
pub fn changed() -> bool {
    let mut c = CACHE.lock().unwrap();
    c.looked = None;
    std::fs::metadata(dir().join("nowbar.json")).and_then(|m| m.modified()).ok() != c.stamp
}

/// The folder to watch, if Cosmos Music is or was here.
pub fn watch_dir() -> Option<std::path::PathBuf> {
    let d = dir();
    if !d.is_dir() && crate::config::sibling_exe("GalaxyMusic").is_some() { let _ = std::fs::create_dir_all(&d); }
    d.is_dir().then_some(d)
}

/// The song on the Now Bar while it plays on another device.
pub fn activity(i: &Arc<MusicInfo>, bar: windows::Win32::Foundation::HWND, msg: u32, actions: Vec<(String, String)>) -> crate::nowbar::Activity {
    use crate::nowbar::{Activity, Caps, MediaInfo, Source};
    Activity { id: format!("music:{}", i.title), source: Source::Music, icon: "\u{E8D6}".into(), title: i.title.clone(), text: i.artist.clone(),
        progress: None, busy: false, accent: None, actions, urgent: false, playing: i.playing, expires_ms: None, low: false, rec: None, load: None,
        media: Some(MediaInfo { app: "GalaxyStudio.Music".into(), app_name: "Cosmos Music".into(), pos_ms: i.pos_ms, dur_ms: i.dur_ms, at: i.at,
            caps: Caps { play_pause: true, next: true, prev: true, shuffle: true, repeat: true, seek: i.dur_ms > 0 },
            art: i.cover.as_deref().and_then(|c| art(c, bar, msg)), music: Some(i.clone()), ..Default::default() }) }
}

/// The cover, read and prepared on a thread of its own; `msg` tells the bar when it's there.
fn art(path: &str, bar: windows::Win32::Foundation::HWND, msg: u32) -> Option<Arc<crate::art::Art>> {
    static ART: Mutex<(String, Option<Arc<crate::art::Art>>)> = Mutex::new((String::new(), None));
    let mut a = ART.lock().unwrap();
    if a.0 == path { return a.1.clone(); }
    *a = (path.into(), None);
    let (path, bar) = (path.to_string(), bar.0 as isize);
    std::thread::spawn(move || unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let Some((w, h, px)) = crate::icons::decode_file(&path, 256) else { return };
        let art = crate::art::prepare(w, h, px);
        let mut a = ART.lock().unwrap();
        if a.0 != path { return; } // the next song's cover is on its way
        a.1 = Some(art);
        drop(a);
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(bar as _)), msg, Default::default(), Default::default());
    });
    None
}

fn parse(v: &serde_json::Value) -> MusicInfo {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or_default().trim().to_string();
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let own = dir();
    // only pictures from Cosmos Music's own folder are opened
    let cover = |v: &serde_json::Value| Some(s(v)).filter(|c| !c.is_empty() && std::path::Path::new(c).starts_with(&own) && !c.contains(".."));
    let n = |k: &str| v[k].as_i64().unwrap_or(0).max(0);
    let ago = (crate::nowbar::unix_ms() - n("pos_at")).clamp(0, 86_400_000) as u64;
    MusicInfo {
        browser: String::new(),
        artist: s(&v["artist"]), playing: v["playing"].as_bool().unwrap_or(false), pos_ms: n("pos_ms"), dur_ms: n("dur_ms"), pid: n("pid") as u32,
        at: Instant::now().checked_sub(Duration::from_millis(ago)), cover: cover(&v["cover"]),
        title: s(&v["title"]), liked: v["liked"].as_bool(), shuffle: v["shuffle"].as_bool().unwrap_or(false),
        repeat: match v["repeat"].as_str() { Some("track") => 1, Some("context") => 2, _ => 0 },
        volume: v["volume"].as_u64().map(|n| n.min(100) as u8), device: s(&v["device"]), context: s(&v["context"]),
        devices: list("devices").iter().map(|d| Device { id: s(&d["id"]), name: s(&d["name"]), kind: s(&d["type"]) }).filter(|d| !d.id.is_empty() && !d.name.is_empty()).take(6).collect(),
        queue: list("queue").iter().map(|q| Song { uri: s(&q["uri"]), title: s(&q["title"]), artist: s(&q["artist"]),
            cover: cover(&q["cover"]) }).filter(|q| !q.uri.is_empty() && !q.title.is_empty()).take(5).collect(),
    }
}

/// How `info` looks once `cmd` is done.
fn apply(i: &mut MusicInfo, cmd: &str) {
    let (k, a) = cmd.split_once(':').unwrap_or((cmd, ""));
    match k {
        "like" => i.liked = Some(true),
        "unlike" => i.liked = Some(false),
        "shuffle" => i.shuffle = a == "on",
        "repeat" => i.repeat = match a { "track" => 1, "context" => 2, _ => 0 },
        "volume" => i.volume = a.parse().ok(),
        "device" => i.device = a.into(),
        "toggle" => { i.pos_ms = i.position(); i.at = Some(Instant::now()); i.playing = !i.playing; }
        "seek" => if let Ok(ms) = a.parse() { i.pos_ms = ms; i.at = Some(Instant::now()); },
        _ => {}
    }
}

/// Send a command to Cosmos Music and show its result right away.
pub fn send(cmd: &str) {
    {
        let mut c = CACHE.lock().unwrap();
        if let Some(i) = &c.info {
            let mut n = (**i).clone();
            apply(&mut n, cmd);
            if n != **i { c.info = Some(Arc::new(n)); c.pressed = Some(Instant::now()); }
        }
    }
    // one thread keeps the order; a busy Cosmos Music never holds up the bar
    static TX: OnceLock<Sender<String>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || while let Ok(mut c) = rx.recv() {
            // of several volumes only the last one matters
            while c.starts_with("volume:") { match rx.try_recv() { Ok(n) if n.starts_with("volume:") => c = n, Ok(n) => { post(&c); c = n; } Err(_) => break } }
            post(&c);
        });
        tx
    });
    let _ = tx.send(cmd.into());
}

const MAGIC: usize = 0x474D_4E42; // "GMNB"

fn post(cmd: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let h = FindWindowExW(Some(HWND_MESSAGE), None, windows::core::w!("GalaxyStudio.Music.Now"), None).or_else(|_| FindWindowW(windows::core::w!("GalaxyStudio.Music.Now"), None));
        let Ok(h) = h else {
            // an older one, or it is just closing: opening it is all that can be done
            if cmd == "open" && let Some(e) = crate::config::sibling_exe("GalaxyMusic") { crate::shell::run(&e.to_string_lossy(), ""); }
            return;
        };
        if cmd == "open" {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
        }
        let cds = COPYDATASTRUCT { dwData: MAGIC, cbData: cmd.len() as u32, lpData: cmd.as_ptr() as *mut _ };
        let r = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 1000, None);
        if r.0 == 0 { crate::modules::log(&format!("music: '{}' was not taken", cmd.split(':').next().unwrap_or_default())); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_presses() {
        let v = serde_json::json!({"v":1,"title":"Song","liked":null,"shuffle":true,"repeat":"context","volume":250,"device":"b","devices":[{"id":"a","name":"Laptop","type":"computer"},{"id":"b","name":"Kitchen"},{"id":"","name":"x"}],
            "queue":[{"uri":"u1","title":"Next","artist":"A","cover":"C:\\Windows\\x.png"},{"uri":"","title":"bad"}]});
        let mut i = parse(&v);
        assert_eq!((i.liked, i.shuffle, i.repeat, i.volume, i.device_name(), i.devices.len(), i.queue.len()), (None, true, 2, Some(100), "Kitchen", 2, 1));
        assert_eq!(i.queue[0].cover, None);
        for c in ["like", "shuffle:off", "repeat:track", "volume:30", "device:a", "queue:u1"] { apply(&mut i, c); }
        assert_eq!((i.liked, i.shuffle, i.repeat, i.volume, i.device_name()), (Some(true), false, 1, Some(30), "Laptop"));
        let none = parse(&serde_json::json!(3));
        assert!(none.title.is_empty() && none.queue.is_empty() && !none.elsewhere());
        // on another device: the clock runs on, a pause stops it
        let mut i = parse(&serde_json::json!({"title":"Song","artist":"A","device":"b","playing":true,"pos_ms":5000,"pos_at":crate::nowbar::unix_ms() - 2000,"dur_ms":60000}));
        assert!(i.elsewhere() && (6900..7500).contains(&i.position()), "{}", i.position());
        apply(&mut i, "toggle");
        assert!(!i.playing && (6900..7500).contains(&i.pos_ms));
        apply(&mut i, "seek:30000");
        assert_eq!(i.position(), 30000);
        apply(&mut i, "device:here");
        assert!(!i.elsewhere());
    }

    #[test]
    fn only_galaxy_music() {
        assert!(is_music("GalaxyStudio.Music") && !is_music("Spotify.exe") && !is_music("GalaxyStudio.Video"));
    }
}
