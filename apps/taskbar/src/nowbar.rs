//! Now Bar: what is happening right now, as live activities (SUITE.md "Now Bar").
//! Sources, all pushed (no polling):
//!  - Cosmos apps' live files in %LOCALAPPDATA%\GalaxyStudio\live\*.json (folder change handle in
//!    the main loop's wait; actions go back as `<App>.exe --live-action <id> <action>`),
//!  - Windows media sessions (GSMTC events on an MTA thread),
//!  - phone media and incoming calls from the Cosmos Link pipe.
//! Priority: calls > recording > transfers/exports (has progress) > media.

use std::sync::{Arc, Mutex};
use std::sync::mpsc::Sender;

use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// A Cosmos app's live file (app name, e.g. "Record").
    App(String),
    WinMedia,
    PhoneMedia,
    /// Cosmos Music while it plays on another device (no media session on this PC).
    Music,
    /// How busy the PC is (sysload.rs), when switched on.
    Load,
    /// Phone call notification key.
    PhoneCall(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub id: String,
    pub source: Source,
    pub icon: String,
    pub title: String,
    pub text: String,
    pub progress: Option<f32>,
    /// At work: without a `progress` that means a moving bar.
    pub busy: bool,
    pub accent: Option<[u8; 3]>,
    /// (action id, label)
    pub actions: Vec<(String, String)>,
    pub urgent: bool,
    /// For media: playing (pause button) or paused (play button).
    pub playing: bool,
    pub expires_ms: Option<i64>,
    pub low: bool,
    /// Music/video: cover, position, what the player supports.
    pub media: Option<MediaInfo>,
    /// Cosmos Record, or a call in Cosmos Lounge: its clock and the buttons shown right on the pill.
    pub rec: Option<RecInfo>,
    /// The performance item's numbers.
    pub load: Option<crate::sysload::Item>,
}

/// A running recording, live stream or call (the extra fields in the live files of Cosmos Record and
/// Cosmos Lounge).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct RecInfo {
    /// Recorded time (pauses excluded) at the Unix time `at_ms`; it runs on from there unless paused.
    pub clock_ms: i64,
    pub at_ms: i64,
    pub paused: bool,
    /// Streaming (alone or together with a recording).
    pub live: bool,
    /// A call, not a recording.
    pub call: bool,
    pub buttons: Vec<RecButton>,
    /// Drawing on the screen: the pen's colours and the one in use.
    pub pen: Option<(Vec<[u8; 3]>, usize)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecButton {
    pub id: String,
    pub label: String,
    pub icon: String,
    pub state: BtnState,
    /// Shown right on the pill (the others are only in the card).
    pub pill: bool,
}

/// How a button looks. A live file can say it (`state`), otherwise it follows from the button's id.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum BtnState {
    #[default] Usual,
    /// The microphone or the sound, while it is muted: crossed out on red.
    Muted,
    /// Crossed out, without the red (a call's camera).
    Off,
    /// Switched on now: its action is the one that switches it off.
    On,
    /// Hanging up.
    End,
}

impl BtnState {
    fn of(state: Option<&str>, id: &str) -> BtnState {
        match state {
            Some("muted") => BtnState::Muted,
            Some("off") => BtnState::Off,
            Some("on") => BtnState::On,
            Some("end") => BtnState::End,
            Some(_) => BtnState::Usual,
            None => match id {
                "mic_on" | "unmute" | "undeafen" => BtnState::Muted,
                "pen_off" | "cam_off" => BtnState::On,
                "hang_up" => BtnState::End,
                _ => BtnState::Usual,
            },
        }
    }
}

impl RecInfo {
    pub fn elapsed_ms(&self, now_ms: i64) -> i64 {
        (self.clock_ms + if self.paused { 0 } else { (now_ms - self.at_ms).max(0) }).max(0)
    }
    /// Milliseconds until the shown second changes.
    pub fn next_ms(&self, now_ms: i64) -> i64 { 1000 - self.elapsed_ms(now_ms).rem_euclid(1000) }
}

/// "3:07", "1:02:45".
pub fn clock_text(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn unix_ms() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) }

/// What the media card needs beyond title/artist.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MediaInfo {
    /// Windows: which media session it is (see `watch_media`); commands go to that one.
    pub key: String,
    /// AUMID / exe (Windows) or package name (phone).
    pub app: String,
    /// "Spotify", "Chrome" … for the card's source line.
    pub app_name: String,
    /// Position (ms) at `at`; it advances while playing.
    pub pos_ms: i64,
    pub dur_ms: i64,
    pub at: Option<std::time::Instant>,
    pub caps: Caps,
    pub shuffle: Option<bool>,
    /// 0 off, 1 one track, 2 the list.
    pub repeat: Option<u8>,
    pub art: Option<Arc<crate::art::Art>>,
    /// Phone players' own buttons (Spotify's heart …): (action id, title).
    pub custom: Vec<(String, String)>,
    pub phone: bool,
    /// Cosmos Music: heart, playlist, next songs, devices, volume.
    pub music: Option<Arc<crate::musicbar::MusicInfo>>,
}

impl MediaInfo {
    /// Position now (ms).
    pub fn position(&self, playing: bool) -> i64 {
        let run = if playing { self.at.map_or(0, |t| t.elapsed().as_millis() as i64) } else { 0 };
        let p = self.pos_ms + run;
        if self.dur_ms > 0 { p.clamp(0, self.dur_ms) } else { p.max(0) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Caps { pub play_pause: bool, pub next: bool, pub prev: bool, pub shuffle: bool, pub repeat: bool, pub seek: bool }

/// A friendly player name from an AUMID / exe / package name.
pub fn app_name(app: &str) -> String {
    let l = app.to_lowercase();
    for (k, n) in [("spotify", "Spotify"), ("chrome", "Chrome"), ("msedge", "Edge"), ("firefox", "Firefox"), ("zunemusic", "Media Player"), ("zunevideo", "Films & TV"),
        ("vlc", "VLC"), ("youtube", "YouTube"), ("soundcloud", "SoundCloud"), ("deezer", "Deezer"), ("tidal", "TIDAL"), ("galaxyvideo", "Cosmos Studio"), ("galaxygallery", "Cosmos Gallery"),
        ("galaxystudio.gallery", "Cosmos Gallery"), ("galaxystudio.music", "Cosmos Music"), ("galaxymusic", "Cosmos Music")] {
        if l.contains(k) { return n.into(); }
    }
    let last = app.rsplit(['!', '\\', '/']).next().unwrap_or(app);
    let last = last.rsplit('.').find(|s| !s.eq_ignore_ascii_case("exe")).unwrap_or(last);
    last.to_string()
}

/// Spotify itself, or Cosmos Music (a Spotify client): their songs can have the heart.
pub fn plays_spotify(app: &str) -> bool { let l = app.to_lowercase(); l.contains("spotify") || crate::musicbar::is_music(app) }

impl Activity {
    pub fn call(&self) -> bool { self.rec.as_ref().is_some_and(|r| r.call) }
    /// Cosmos AI's agent (or its question, or that it has finished).
    pub fn agent(&self) -> bool { matches!(&self.source, Source::App(a) if a.eq_ignore_ascii_case("chat")) }
    /// The agent is working and can be stopped: that button is right on the pill, and the item can't
    /// be put away, because Cosmos AI doesn't show its own panel meanwhile.
    pub fn stoppable(&self) -> bool { self.agent() && self.actions.iter().any(|a| a.0 == "stop") }
    pub fn rank(&self) -> u8 {
        match &self.source {
            Source::PhoneCall(_) => 0,
            _ if self.urgent => 0,
            Source::Load => 7, // always there, so everything else goes first
            Source::App(a) if a.eq_ignore_ascii_case("record") => 1,
            _ if self.stoppable() || self.call() => 1,
            Source::App(_) if self.progress.is_some() => 2,
            Source::App(_) => 3,
            _ if self.low => 6,
            Source::WinMedia | Source::PhoneMedia | Source::Music => 4,
        }
    }
}

/// Tells the other apps whether the Now Bar can be seen: the event `Local\CosmosNowBarVisible` is set
/// as long as it can. Cosmos AI shows its own panel otherwise. It is gone when the taskbar is.
pub struct Visible { event: Option<windows::Win32::Foundation::HANDLE>, on: bool }

impl Visible {
    pub fn new() -> Self {
        Self { event: unsafe { windows::Win32::System::Threading::CreateEventW(None, true, false, windows::core::w!("Local\\CosmosNowBarVisible")).ok() }, on: false }
    }
    pub fn set(&mut self, on: bool) {
        use windows::Win32::System::Threading::{ResetEvent, SetEvent};
        if on == self.on { return; }
        self.on = on;
        if let Some(e) = self.event { unsafe { let _ = if on { SetEvent(e) } else { ResetEvent(e) }; } }
    }
}

pub fn live_dir() -> std::path::PathBuf { crate::config::suite_dir().join("live") }

#[derive(serde::Deserialize)]
struct LiveFile {
    id: String,
    #[serde(default)] app: String,
    #[serde(default)] icon: String,
    #[serde(default)] title: String,
    #[serde(default)] text: String,
    #[serde(default)] progress: Option<f32>,
    #[serde(default)] busy: bool,
    #[serde(default)] accent: Option<String>,
    #[serde(default)] actions: Vec<LiveAction>,
    #[serde(default)] expires: Option<i64>,
    #[serde(default)] urgent: bool,
    /// "low": shown only when nothing else is live (e.g. Cosmos Update downloading).
    #[serde(default)] priority: Option<String>,
    // Cosmos Record and Cosmos Lounge only
    #[serde(default)] clock_ms: Option<i64>,
    #[serde(default)] clock_at: Option<i64>,
    #[serde(default)] paused: bool,
    #[serde(default)] mode: String,
    #[serde(default)] pen: Option<LivePen>,
    // Cosmos Lounge only: "Server / Channel", and the buttons that are only in our card
    #[serde(default)] place: Option<String>,
    #[serde(default)] more: Vec<LiveAction>,
}
#[derive(serde::Deserialize)]
struct LivePen { #[serde(default)] colors: Vec<String>, #[serde(default)] color: usize }
#[derive(Clone, serde::Deserialize)]
struct LiveAction { id: String, #[serde(default)] label: String, #[serde(default)] icon: String, #[serde(default)] state: Option<String>, #[serde(default)] pill: Option<bool> }

/// The clock and buttons of a recorder or a call; None for other apps and without a clock.
fn rec_info(f: &LiveFile) -> Option<RecInfo> {
    let call = f.app.eq_ignore_ascii_case("lounge") && f.mode == "call";
    if !call && !f.app.eq_ignore_ascii_case("record") { return None; }
    let buttons = f.more.iter().filter(|_| call).chain(&f.actions).map(|a| {
        // (what is muted gets its line from us, over the plain symbol)
        let icon = if call && a.id == "unmute" { "\u{E720}".into() } else if call && a.id == "undeafen" { "\u{E7F6}".into() } else if a.icon.chars().count() == 1 { a.icon.clone() } else {
            match a.id.as_str() { "pause" => "\u{E769}", "resume" => "\u{E768}", "stop" => "\u{E71A}", "mic_off" | "mic_on" => "\u{E720}", "pen_on" | "pen_off" => "\u{E70F}", "cam_on" | "cam_off" => "\u{E960}", "replay" => "\u{E81C}", "mute" => "\u{E720}", "deafen" => "\u{E7F6}", "hang_up" => "\u{E778}", "open" => "\u{E8A7}", _ => "\u{E712}" }.into()
        };
        let pill = a.pill.unwrap_or(matches!(a.id.as_str(), "pause" | "resume" | "mic_on" | "mic_off" | "pen_on" | "pen_off" | "stop"
            | "mute" | "unmute" | "deafen" | "undeafen" | "hang_up"));
        RecButton { state: BtnState::of(a.state.as_deref(), &a.id), id: a.id.clone(), label: a.label.clone(), icon, pill }
    }).collect();
    Some(RecInfo { clock_ms: f.clock_ms?, at_ms: f.clock_at?, paused: f.paused, live: matches!(f.mode.as_str(), "streaming" | "both"), call, buttons,
        pen: f.pen.as_ref().map(|p| (p.colors.iter().filter_map(|c| hex(c)).collect(), p.color)) })
}

/// What stands under a call's title: where it is. Lounge 0.1.5 says only "Since 2:41 · Muted", and
/// our clock already shows the first part.
fn call_text(place: Option<String>, text: &str) -> String {
    place.unwrap_or_else(|| text.split_once(" \u{b7} ").map_or(String::new(), |t| t.1.to_string()))
}

fn hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 { return None; }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// Read every live file (called when the folder changes). Expired ones are skipped.
pub fn read_live(now_ms: i64) -> Vec<Activity> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(live_dir()) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") { continue; }
        let Some(f) = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<LiveFile>(&b).ok()) else { continue };
        if f.expires.is_some_and(|x| x <= now_ms) { continue; }
        let rec = rec_info(&f);
        let text = if rec.as_ref().is_some_and(|r| r.call) { call_text(f.place, &f.text) } else { f.text };
        // a png path can't be drawn as a glyph: fall back to a generic "live" dot
        let icon = if f.icon.chars().count() == 1 { f.icon } else { "\u{E7F4}".into() };
        out.push(Activity {
            id: f.id, source: Source::App(f.app), icon, title: f.title, text, progress: f.progress.map(|x| x.clamp(0.0, 1.0)),
            accent: f.accent.as_deref().and_then(hex), actions: f.actions.into_iter().map(|a| (a.id, a.label)).collect(),
            urgent: f.urgent, playing: false, expires_ms: f.expires, low: f.priority.as_deref() == Some("low"), media: None, rec, load: None, busy: f.busy,
        });
    }
    out
}

/// `--live-action <id> <action>` to the publishing app (`GalaxyRecord.exe` for app "Record").
pub fn send_action(app: &str, id: &str, action: &str) {
    // the small recorder usually runs inside the taskbar: no detour through its exe
    if app == "Record" && id.starts_with("record-") && crate::recordhost::args(&["--live-action", id, action]) { return; }
    let stem = if app.starts_with("Galaxy") { app.to_string() } else { format!("Galaxy{app}") };
    if let Some(exe) = crate::config::sibling_exe(&stem) {
        if let Ok(c) = std::process::Command::new(exe).args(["--live-action", id, action]).spawn() {
            // "Open" brings the app's window to the front
            unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(c.id()); }
        }
    }
}

// ---------------------------------------------------------------- Windows media (GSMTC)

#[derive(Default, Clone, PartialEq)]
pub struct WinMedia { pub title: String, pub artist: String, pub playing: bool, pub info: MediaInfo }

/// Commands for a Windows media session (sent to the watcher thread, which owns them).
#[derive(Clone, Copy, Debug)]
pub enum MediaCmd { Toggle, Next, Prev, Shuffle(bool), Repeat(u8), Seek(i64) }

enum Ev { Changed, /** Title, artist or cover. */ Song, /** A player came or went. */ Players, Cmd(String, MediaCmd) }

/// Between two songs some players have no song for a moment; the last one stays that long.
const GAP: std::time::Duration = std::time::Duration::from_millis(1200);

/// `shared`: every player with something to show, what plays first.
pub struct MediaWatch { pub shared: Arc<Mutex<Vec<WinMedia>>>, tx: Option<Sender<Ev>> }

impl MediaWatch {
    pub fn send(&self, key: &str, c: MediaCmd) { if let Some(t) = &self.tx { let _ = t.send(Ev::Cmd(key.into(), c)); } }
}

/// FILETIME-style 100 ns ticks since 1601 (WinRT DateTime) for now.
fn now_ticks() -> i64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (unix.as_nanos() / 100) as i64 + 116_444_736_000_000_000
}

/// The result of a WinRT call, or None if it takes too long: one player that hangs must not stop
/// the others from showing.
macro_rules! soon {
    ($op:expr) => {{
        let op = $op.ok()?;
        let t = std::time::Instant::now();
        while op.Status().ok()?.0 == 0 { // (AsyncStatus::Started)
            if t.elapsed().as_millis() > 1500 { let _ = op.Cancel(); return None; }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        op.GetResults().ok()?
    }};
}

/// The cover as premultiplied RGBA, at most 320 px (WinRT BitmapDecoder; runs on the watcher thread).
fn cover(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Graphics::Imaging::*;
    let stream = soon!(props.Thumbnail().ok()?.OpenReadAsync());
    let dec = soon!(BitmapDecoder::CreateAsync(&stream));
    let (w, h) = (dec.PixelWidth().ok()?.max(1), dec.PixelHeight().ok()?.max(1));
    let k = (320.0 / w.max(h) as f32).min(1.0);
    let (tw, th) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
    let t = BitmapTransform::new().ok()?;
    t.SetScaledWidth(tw).ok()?;
    t.SetScaledHeight(th).ok()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).ok()?;
    let px = soon!(dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Premultiplied, &t, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage))
        .DetachPixelData().ok()?;
    (px.len() == (tw * th * 4) as usize).then(|| (tw, th, px.to_vec()))
}

/// What the watcher remembers about a player.
#[derive(Default)]
struct Seen {
    /// The cover is decoded only when the track changes (title/artist/album).
    art_for: Option<(String, String, String)>,
    art: Option<Arc<crate::art::Art>>,
    /// It has nothing to show: when to believe it.
    gone: Option<std::time::Instant>,
}

/// What a media session shows now. None: nothing (no title).
fn read_session(key: &str, s: &Session, seen: &mut Seen, song: bool) -> Option<WinMedia> {
    let props = soon!(s.TryGetMediaPropertiesAsync());
    let info = s.GetPlaybackInfo().ok();
    let playing = info.as_ref().and_then(|i| i.PlaybackStatus().ok()).is_some_and(|st| st == Status::Playing);
    let app = s.SourceAppUserModelId().map(|t| t.to_string_lossy()).unwrap_or_default();
    let mut title = props.Title().map(|t| t.to_string_lossy()).unwrap_or_default();
    // (it plays but doesn't say what)
    if title.is_empty() && playing { title = app_name(&app); }
    if title.is_empty() { return None; }
    let artist = props.Artist().map(|t| t.to_string_lossy()).unwrap_or_default();
    let album = props.AlbumTitle().map(|t| t.to_string_lossy()).unwrap_or_default();
    let track = (title.clone(), artist.clone(), album);
    // (`song`: players often send the title first and the new cover a moment later)
    let new = seen.art_for.as_ref() != Some(&track);
    if new || song || seen.art.is_none() {
        let a = cover(&props).map(|(w, h, px)| crate::art::prepare(w, h, px));
        if new || a.is_some() { seen.art = a; }
        seen.art_for = Some(track);
    }
    let mut caps = Caps::default();
    let (mut shuffle, mut repeat) = (None, None);
    if let Some(i) = &info {
        if let Ok(c) = i.Controls() {
            caps = Caps {
                play_pause: c.IsPlayPauseToggleEnabled().unwrap_or(false) || c.IsPlayEnabled().unwrap_or(false) || c.IsPauseEnabled().unwrap_or(false),
                next: c.IsNextEnabled().unwrap_or(false), prev: c.IsPreviousEnabled().unwrap_or(false),
                shuffle: c.IsShuffleEnabled().unwrap_or(false), repeat: c.IsRepeatEnabled().unwrap_or(false),
                seek: c.IsPlaybackPositionEnabled().unwrap_or(false),
            };
        }
        shuffle = i.IsShuffleActive().and_then(|v| v.Value()).ok();
        repeat = i.AutoRepeatMode().and_then(|v| v.Value()).ok().map(|r| match r { windows::Media::MediaPlaybackAutoRepeatMode::Track => 1, windows::Media::MediaPlaybackAutoRepeatMode::List => 2, _ => 0 });
    }
    let (mut pos_ms, mut dur_ms) = (0, 0);
    if let Ok(t) = s.GetTimelineProperties() {
        let span = |r: windows::core::Result<windows::Foundation::TimeSpan>| r.map(|v| v.duration / 10_000).unwrap_or(0);
        let (start, end) = (span(t.StartTime()), span(t.EndTime()));
        pos_ms = span(t.Position()) - start;
        dur_ms = (end - start).max(0);
        // the player reported the position at LastUpdatedTime: advance it to now
        if playing && let Ok(u) = t.LastUpdatedTime() {
            let age = (now_ticks() - u.universal_time) / 10_000;
            if (0..6 * 3_600_000).contains(&age) { pos_ms += age; }
        }
    }
    Some(WinMedia { title, artist, playing, info: MediaInfo {
        key: key.into(), app_name: app_name(&app), app, pos_ms, dur_ms, at: Some(std::time::Instant::now()), caps, shuffle, repeat, art: seen.art.clone(), custom: Vec::new(), phone: false, music: None,
    } })
}

/// The same but for the running position: players report it every second or so and the UI runs on
/// by itself, so only a jump (seek) counts.
fn same_media(a: &WinMedia, b: &WinMedia) -> bool {
    a.title == b.title && a.artist == b.artist && a.playing == b.playing && (a.info.position(a.playing) - b.info.position(b.playing)).abs() <= 1500
        && MediaInfo { pos_ms: 0, at: None, ..a.info.clone() } == MediaInfo { pos_ms: 0, at: None, ..b.info.clone() }
}

/// The order on the Now Bar: what plays comes first, among equals Windows' current one. A song
/// that two sessions report (an app and the web view inside it) is shown once, Cosmos Music's own
/// before others.
fn arrange(mut v: Vec<WinMedia>, current: Option<&str>) -> Vec<WinMedia> {
    let music = |m: &WinMedia| crate::musicbar::is_music(&m.info.app);
    v.sort_by_key(|m| (!m.playing, Some(m.info.key.as_str()) != current));
    let all: Vec<(String, String, bool)> = v.iter().map(|m| (m.title.clone(), m.artist.clone(), music(m))).collect();
    let mut i = 0;
    v.retain(|m| {
        let me = i;
        i += 1;
        let twin = |o: &(usize, &(String, String, bool))| o.0 != me && o.1.0 == m.title && o.1.1 == m.artist;
        !all.iter().enumerate().filter(twin).any(|(j, o)| (o.2 && !music(m)) || (o.2 == music(m) && j < me))
    });
    v
}

/// Watches all of Windows' media sessions through their change events and runs commands on them.
/// (Only looking at the "current" one hid a browser while a music app was the current one.)
pub fn watch_media(notify: HWND, msg: u32) -> MediaWatch {
    let shared = Arc::new(Mutex::new(Vec::<WinMedia>::new()));
    let (sh, target) = (shared.clone(), notify.0 as isize);
    let (tx, rx) = std::sync::mpsc::channel::<Ev>();
    let tx2 = tx.clone();
    let ok = std::thread::Builder::new().name("now-media".into()).spawn(move || {
        crate::power::eco_thread();
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        let Ok(mgr) = Manager::RequestAsync().and_then(|op| op.join()) else { crate::modules::log("now bar: Windows' media sessions are not available"); return };
        let (t1, t2) = (tx.clone(), tx.clone());
        let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| { let _ = t1.send(Ev::Changed); Ok(()) }));
        let _ = mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| { let _ = t2.send(Ev::Players); Ok(()) }));
        let _ = tx.send(Ev::Players);
        // the sessions our handlers sit on; they work as long as we keep these
        let mut hooked: Vec<Session> = Vec::new();
        let mut seen: std::collections::HashMap<String, Seen> = Default::default();
        let mut logged: Vec<String> = Vec::new();
        loop {
            use std::sync::mpsc::RecvTimeoutError as E;
            let ev = match seen.values().filter_map(|s| s.gone).min() {
                None => rx.recv().ok(),
                Some(t) => match rx.recv_timeout(t.saturating_duration_since(std::time::Instant::now())) { Ok(e) => Some(e), Err(E::Timeout) => Some(Ev::Changed), Err(E::Disconnected) => None },
            };
            let Some(ev) = ev else { break };
            // changes come in bursts and count once; commands all count (Next pressed twice)
            let (mut cmds, mut news, mut song, mut players) = (Vec::new(), false, false, false);
            for e in std::iter::once(ev).chain(rx.try_iter()) {
                match e { Ev::Cmd(k, c) => cmds.push((k, c)), Ev::Changed => news = true, Ev::Song => { news = true; song = true } Ev::Players => { news = true; players = true } }
            }
            // each session with its key: the app's id, and a number when an app has several
            let list: Vec<Session> = mgr.GetSessions().map(|v| v.into_iter().collect()).unwrap_or_default();
            let mut sessions: Vec<(String, Session)> = Vec::new();
            for s in list {
                let app = s.SourceAppUserModelId().map(|t| t.to_string_lossy()).unwrap_or_default();
                let n = sessions.iter().filter(|o| o.0.rsplit_once('#').is_some_and(|k| k.0 == app)).count();
                sessions.push((format!("{app}#{n}"), s));
            }
            for (k, c) in cmds {
                let Some((_, s)) = sessions.iter().find(|s| s.0 == k) else { continue };
                use windows::Media::MediaPlaybackAutoRepeatMode as R;
                let _ = match c {
                    MediaCmd::Toggle => s.TryTogglePlayPauseAsync().map(|_| ()),
                    MediaCmd::Next => s.TrySkipNextAsync().map(|_| ()),
                    MediaCmd::Prev => s.TrySkipPreviousAsync().map(|_| ()),
                    MediaCmd::Shuffle(on) => s.TryChangeShuffleActiveAsync(on).map(|_| ()),
                    MediaCmd::Repeat(m) => s.TryChangeAutoRepeatModeAsync(match m { 1 => R::Track, 2 => R::List, _ => R::None }).map(|_| ()),
                    MediaCmd::Seek(ms) => s.TryChangePlaybackPositionAsync(ms * 10_000).map(|_| ()),
                };
            }
            if !news { continue; } // the session's own change events report the result of a command
            if players || hooked.len() != sessions.len() {
                // hook all of them again: a browser that ends its session and starts a new one
                // keeps its id, but the old session's events are silent
                hooked.clear();
                for (_, s) in &sessions {
                    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
                    let _ = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = a.send(Ev::Song); Ok(()) }));
                    let _ = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| { let _ = b.send(Ev::Changed); Ok(()) }));
                    let _ = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| { let _ = c.send(Ev::Changed); Ok(()) }));
                    hooked.push(s.clone());
                }
                // which players there are (never what they play)
                let mut names: Vec<String> = sessions.iter().map(|s| s.0.clone()).collect();
                names.sort();
                if names != logged { crate::modules::log(&format!("now bar: players: {}", if names.is_empty() { "none".into() } else { names.join(", ") })); logged = names; }
            }
            let mut now: Vec<WinMedia> = sessions.iter().filter_map(|(k, s)| read_session(k, s, seen.entry(k.clone()).or_default(), song)).collect();
            for m in &now { if let Some(s) = seen.get_mut(&m.info.key) { s.gone = None; } }
            // one that has just lost its song keeps it for a moment
            let old = sh.lock().unwrap().clone();
            for (k, s) in &mut seen { if !old.iter().any(|o| o.info.key == *k) { s.gone = None; } }
            for o in old {
                if now.iter().any(|m| m.info.key == o.info.key) { continue; }
                let Some(s) = seen.get_mut(&o.info.key) else { continue };
                if std::time::Instant::now() < *s.gone.get_or_insert_with(|| std::time::Instant::now() + GAP) { now.push(o); } else { s.gone = None; }
            }
            seen.retain(|k, _| now.iter().any(|m| m.info.key == *k) || sessions.iter().any(|s| s.0 == *k));
            let current = mgr.GetCurrentSession().and_then(|s| s.SourceAppUserModelId()).map(|t| format!("{}#0", t.to_string_lossy())).ok();
            let now = arrange(now, current.as_deref());
            let changed = {
                let mut g = sh.lock().unwrap();
                let c = g.len() != now.len() || g.iter().zip(&now).any(|(a, b)| a.info.key != b.info.key || !same_media(a, b));
                if c { *g = now; }
                c
            };
            if changed { unsafe { let _ = PostMessageW(Some(HWND(target as _)), msg, WPARAM(0), LPARAM(0)); } }
        }
    }).is_ok();
    MediaWatch { shared, tx: ok.then_some(tx2) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(app: &str, title: &str, playing: bool) -> WinMedia {
        WinMedia { title: title.into(), artist: "A".into(), playing, info: MediaInfo { key: format!("{app}#0"), app: app.into(), ..Default::default() } }
    }

    #[test]
    fn every_player_is_shown_and_what_plays_comes_first() {
        let keys = |v: Vec<WinMedia>| v.into_iter().map(|m| m.info.app).collect::<Vec<_>>();
        // music is paused but still Windows' current session, the browser plays
        let v = vec![media("GalaxyStudio.Music", "Song", false), media("Chrome", "Video", true), media("Spotify.exe", "Other", false)];
        assert_eq!(keys(arrange(v, Some("GalaxyStudio.Music#0"))), ["Chrome", "GalaxyStudio.Music", "Spotify.exe"]);
        // the web view inside Cosmos Music reports the same song
        let v = vec![media("msedgewebview2.exe", "Song", true), media("GalaxyStudio.Music", "Song", true), media("Chrome", "Song 2", false)];
        assert_eq!(keys(arrange(v, Some("msedgewebview2.exe#0"))), ["GalaxyStudio.Music", "Chrome"]);
        let v = vec![media("Chrome", "Same", true), media("MSEdge", "Same", true)];
        assert_eq!(keys(arrange(v, None)), ["Chrome"]);
    }

    fn rec(json: &str) -> Option<RecInfo> { rec_info(&serde_json::from_str::<LiveFile>(json).unwrap()) }

    #[test]
    fn recorder_clock_runs_and_stops() {
        let r = rec(r#"{"id":"record-1","app":"Record","mode":"both","clock_ms":61500,"clock_at":1000,"actions":[{"id":"pause"},{"id":"mic_on","label":"Unmute"},{"id":"stop"}]}"#).unwrap();
        assert!(r.live);
        assert_eq!(clock_text(r.elapsed_ms(3000)), "1:03");
        assert_eq!(r.next_ms(3000), 500);
        assert_eq!(r.elapsed_ms(0), 61500); // a clock set back never makes the time jump back
        assert_eq!(r.buttons.iter().map(|b| b.state == BtnState::Muted).collect::<Vec<_>>(), [false, true, false]);
        assert!(r.buttons.iter().all(|b| b.icon.chars().count() == 1));
        assert!(r.pen.is_none());
        let p = RecInfo { paused: true, ..r };
        assert_eq!(p.elapsed_ms(9_999_999), 61500);
        assert_eq!(clock_text(3_765_000), "1:02:45");
    }

    #[test]
    fn the_pen_and_what_goes_on_the_pill() {
        let r = rec(r##"{"id":"record-1","app":"Record","clock_ms":0,"clock_at":0,"pen":{"colors":["#FF453A","#FFFFFF"],"color":1},
            "actions":[{"id":"pause"},{"id":"mic_off"},{"id":"pen_off"},{"id":"cam_on"},{"id":"replay"},{"id":"stop"}]}"##).unwrap();
        assert_eq!(r.pen, Some((vec![[255, 69, 58], [255, 255, 255]], 1)));
        assert_eq!(r.buttons.iter().filter(|b| b.pill).map(|b| b.id.as_str()).collect::<Vec<_>>(), ["pause", "mic_off", "pen_off", "stop"]);
        assert_eq!(r.buttons.iter().filter(|b| b.state == BtnState::On).count(), 1);
    }

    #[test]
    fn the_agent_goes_first_while_it_can_be_stopped() {
        let a = |app: &str, urgent: bool, progress: Option<f32>, acts: &[&str]| Activity { id: "chat-agent".into(), source: Source::App(app.into()), icon: "x".into(), title: "t".into(), text: "s".into(), progress,
            accent: None, actions: acts.iter().map(|a| (a.to_string(), a.to_string())).collect(), urgent, playing: false, expires_ms: None, low: false, media: None, rec: None, load: None, busy: false };
        let working = a("Chat", false, None, &["open", "stop"]);
        assert!(working.stoppable() && working.rank() < a("Share", false, Some(0.5), &["cancel"]).rank());
        let done = a("Chat", false, None, &["open"]);
        assert!(done.agent() && !done.stoppable() && done.rank() == 3);
        assert_eq!(a("Chat", true, None, &["open"]).rank(), 0);
        assert!(!a("Display", false, None, &["stop"]).stoppable());
    }

    #[test]
    fn a_call_has_its_clock_and_buttons() {
        let r = rec(r##"{"id":"lounge-call","app":"Lounge","mode":"call","clock_ms":0,"clock_at":5000,"title":"Discord call","text":"Since 2:41 \u00b7 Muted",
            "actions":[{"id":"unmute","label":"Unmute","icon":"\uF781"},{"id":"deafen","label":"Deafen","icon":"\uE7F6"},{"id":"hang_up","label":"Hang up","icon":"\uE778"},{"id":"open","label":"Open","icon":"\uE8A7"}]}"##).unwrap();
        assert!(r.call && !r.live && clock_text(r.elapsed_ms(66_000)) == "1:01");
        assert_eq!(r.buttons.iter().filter(|b| b.pill).map(|b| (b.id.as_str(), b.state)).collect::<Vec<_>>(), [("unmute", BtnState::Muted), ("deafen", BtnState::Usual), ("hang_up", BtnState::End)]);
        assert_eq!(call_text(None, "Since 2:41 \u{b7} Muted"), "Muted");
        assert_eq!(call_text(None, "Since 2:41"), "");
        assert!(rec(r#"{"id":"x","app":"Lounge","clock_ms":1,"clock_at":1}"#).is_none());
    }

    #[test]
    fn a_call_says_which_buttons_are_only_in_the_card() {
        let r = rec(r##"{"id":"lounge-call","app":"Lounge","mode":"call","clock_ms":0,"clock_at":5000,"title":"Voice Connected","text":"Muted \u00b7 General / Friends \u00b7 since 2:41","place":"General / Friends",
            "actions":[{"id":"unmute","icon":"\uE720","state":"muted","pill":true},{"id":"deafen","icon":"\uE7F6","state":"","pill":true},{"id":"hang_up","icon":"\uE778","state":"end","pill":true},{"id":"open","icon":"\uE8A7","state":"","pill":false}],
            "more":[{"id":"camera_on","icon":"\uE714","state":"off","pill":false},{"id":"screen_off","icon":"\uE7F4","state":"on","pill":false}]}"##).unwrap();
        assert_eq!(r.buttons.iter().map(|b| (b.id.as_str(), b.state, b.pill)).collect::<Vec<_>>(), [("camera_on", BtnState::Off, false), ("screen_off", BtnState::On, false),
            ("unmute", BtnState::Muted, true), ("deafen", BtnState::Usual, true), ("hang_up", BtnState::End, true), ("open", BtnState::Usual, false)]);
        assert_eq!(call_text(Some("General / Friends".into()), "Muted \u{b7} General / Friends"), "General / Friends");
    }

    #[test]
    fn only_a_recorder_with_a_clock_gets_buttons() {
        assert!(rec(r#"{"id":"x","app":"Video","clock_ms":1,"clock_at":1}"#).is_none());
        assert!(rec(r#"{"id":"record-1","app":"Record","text":"0:05"}"#).is_none());
    }
}
