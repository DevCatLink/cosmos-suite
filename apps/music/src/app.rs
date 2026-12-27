//! Application state and what the user can do. Playing has three cases: here (the player in player.rs),
//! on another device (through the Web API), or nowhere yet.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HWND;

use crate::api::{Api, Ev, Found, Play, Src, Start};
use crate::model::*;
use crate::player::{Broken, Out, Player, Why};
use crate::{smtc, sys};

/// Window material, like Windows 11's own apps (suite-wide, in suite.json).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { #[default] Solid, Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.62, Backdrop::Acrylic => 0.5 } }
}

fn suite_path() -> PathBuf { sys::suite_dir().join("suite.json") }

/// Suite-wide look: `%LOCALAPPDATA%\GalaxyStudio\suite.json` = {"backdrop", "palette"}.
pub fn load_look() -> (Backdrop, usize) {
    let v: serde_json::Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let backdrop = v.get("backdrop").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
    let palette = v.get("palette").and_then(|p| p.as_str()).and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|x| *x == n)).unwrap_or(crate::ui::DEFAULT_PALETTE);
    (backdrop, palette)
}

pub fn save_look(b: Backdrop) {
    let mut v: serde_json::Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::json!({}));
    if !v.is_object() { v = serde_json::json!({}); }
    v["backdrop"] = serde_json::json!(b.name());
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = galaxy_window_state::write_atomic(&suite_path(), &b); }
}

/// %LOCALAPPDATA%\GalaxyStudio\Music\settings.json. The sign-in is not in here (auth.rs).
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings { pub client_id: String, pub volume: u8, pub keep_ready: bool, pub play_closed: bool,
    /// At the end of a list: go on with its last artist.
    pub go_on: bool,
    pub skip_explicit: bool }
impl Default for Settings { fn default() -> Self { Settings { client_id: String::new(), volume: 60, keep_ready: false, play_closed: true, go_on: true, skip_explicit: false } } }

impl Settings {
    fn path() -> PathBuf { sys::data_dir().join("settings.json") }
    pub fn load() -> Self { load_json(Self::path()).unwrap_or_default() }
    pub fn save(&self) { save_json(Self::path(), self); }
}

fn load_json<T: serde::de::DeserializeOwned>(p: PathBuf) -> Option<T> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() }
fn save_json<T: Serialize>(p: PathBuf, v: &T) {
    let _ = std::fs::create_dir_all(sys::data_dir());
    if let Ok(b) = serde_json::to_vec(v) { let _ = galaxy_window_state::write_atomic(&p, &b); }
}

/// The user's library as it was last time, so the first frame already shows it.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Library { pub me: String, pub name: String, pub playlists: Vec<Item>, pub albums: Vec<Item>, pub artists: Vec<Item>, pub top: Vec<Item>, pub recent: Vec<Track> }
fn library_path() -> PathBuf { sys::data_dir().join("library.json") }

/// What played last on this PC, to go on with it after a restart.
#[derive(Serialize, Deserialize, Clone)]
struct Last {
    track: Track, context: Option<String>, pos_ms: u32,
    /// For songs without a list of their own: all of them.
    #[serde(default)] songs: Vec<String>,
    /// Added to the queue by the user and not played yet.
    #[serde(default)] added: Vec<String>,
}
fn last_path() -> PathBuf { sys::data_dir().join("last.json") }

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page { Home, Search, Library, Liked, Item(Kind, String), Settings }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Shelf { #[default] Playlists, Albums, Artists }

/// Songs loaded so far. `rows` has the full length as soon as it is known; gaps are filled when they come into view.
#[derive(Default)]
pub struct List {
    pub total: Option<usize>,
    pub rows: Vec<Option<Track>>,
    asked: HashSet<usize>,
    pub have: HashSet<usize>,
    pub error: Option<String>,
    since: Option<Instant>,
}

pub struct Toast { pub text: String, pub at: Instant }

pub enum Target { Track { track: Track, /** The own playlist it is shown in. */ playlist: Option<String> }, Item(Item) }
pub struct Menu { pub at: egui::Pos2, pub target: Target, pub playlists: bool, pub opened: u64 }

/// Asking for a playlist's name; `uri`: a song that goes into it.
pub struct NewPlaylist { pub name: String, pub uri: Option<String>, pub fresh: bool }

enum Pending { Play { what: Play, pos_ms: u32, shuffle: Option<bool> }, Transfer }

/// When the music stops by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sleep { At(Instant, u32), EndOfSong }
/// The last seconds get quieter.
const FADE: f32 = 8.0;

pub struct App {
    pub upd: galaxy_update::ui::Updater,
    pub hwnd: HWND,
    pub s: Settings,
    pub api: Api,
    pub player: Player,
    smtc: Option<smtc::Smtc>,
    pub images: crate::images::Images,
    pub nowbar: crate::nowbar::NowBar,
    /// When the taskbar's card was opened last.
    card_at: Option<Instant>,
    pub backdrop: Backdrop,
    pub palette: usize,
    pub translucent_ok: bool,

    pub page: Page,
    pub history: Vec<Page>,
    pub lib: Library,
    /// Shelves Spotify has answered for since the start; an empty one is really empty.
    pub lib_known: Vec<Shelf>,
    pub lib_error: Option<String>,
    lib_dirty: bool,
    lib_at: Option<Instant>,
    pub shelf: Shelf,
    pub lists: HashMap<Src, List>,
    pub infos: HashMap<String, Item>,
    pub info_errors: HashMap<String, String>,
    pub artist_albums: HashMap<String, (usize, Vec<Item>)>,

    pub query: String,
    typed_at: Option<Instant>,
    token: u64,
    pub searching: bool,
    pub found: Option<Found>,
    pub found_for: String,
    pub more_songs: bool,
    pub search_error: Option<String>,

    pub now: Playback,
    now_at: Instant,
    /// The music comes out of this PC.
    pub here: bool,
    /// The other device that commands go to.
    pub on: Option<Device>,
    pending: Option<Pending>,
    pub starting: bool,
    started_at: Instant,
    last_command: Instant,
    poll_at: Option<Instant>,
    paused_at: Option<Instant>,
    care: Care,
    pub sleep: Option<Sleep>,
    faded: bool,
    /// The list has ended: go on unless something plays by then.
    ended: Option<(Instant, String)>,
    /// A song was asked for: the one before it, which the player may still report for a moment, and when.
    change: Option<(Option<String>, Instant)>,
    skipped: usize,
    /// The volume before it was muted.
    loud: u8,
    /// The list of songs without an address of its own that was started last (search, Liked Songs).
    songs: Vec<String>,
    /// Songs the user added to the queue that haven't been played yet.
    added: Vec<String>,
    /// Spotify still answered with the queue of the song before, so many times.
    queue_tries: u8,
    /// The token the player on this PC got last.
    player_token: Option<String>,
    /// When the music went from this PC to another device.
    left_at: Option<Instant>,
    /// Songs and albums whose place in the library is known.
    pub saved: HashMap<String, bool>,
    pub queue: Vec<Track>,
    pub devices: Vec<Device>,
    volume_at: Option<(Instant, u8)>,

    pub queue_open: bool,
    pub now_open: bool,
    /// The frame in which the choice of device was opened, 0 = closed.
    pub devices_open: u64,
    /// The same for the sleep timer.
    pub sleep_open: u64,
    pub menu: Option<Menu>,
    pub new_playlist: Option<NewPlaylist>,
    pub toast: Option<Toast>,
    pub sign_in_error: String,
    pub client_id_edit: String,
    pub focus_search: bool,
    pub scroll_top: bool,
    pub open_started: Option<Instant>,
    pub visible: bool,
    /// In front and not minimized: worth asking other devices what they play.
    pub active: bool,
    pub quit: bool,
    pub perf: Option<crate::perf::Perf>,
    pub hud: Option<(f32, f32)>,
    pub frame_no: u64,
}

/// Keeps the music on this PC going: what broke by itself is started again at the same place.
#[derive(Default)]
struct Care {
    /// Since when the player is being started again.
    since: Option<Instant>,
    /// Tries made for it, and how many there may be.
    tries: usize,
    limit: usize,
    /// Where the song was.
    pos_ms: u32,
    /// The next try.
    at: Option<Instant>,
    /// All tries lately, so that it can't go on like this forever.
    lately: Vec<Instant>,
    /// The player's token was refused, so it needs another one.
    refused: bool,
    /// The song was sent to the player: it has to play by then.
    due: Option<Instant>,
    /// Sound was heard since the player started; only then does silence mean anything.
    heard: bool,
    quiet: Option<Instant>,
    /// When the music last stopped without being asked to. The word that a song failed can come after that.
    stopped: Option<Instant>,
    /// A song failed: look a little later whether the player went on by itself.
    look: Option<Instant>,
    /// The song that was started again because of silence or an error: once is enough.
    song: Option<String>,
}

/// Before each try. The first one waits until the old player is closed.
const TRIES: [u64; 5] = [1, 3, 8, 20, 60];
/// The player may go on reporting the song before for so long.
const OLD_SONG: Duration = Duration::from_secs(8);
/// Silence in the middle of a song that is longer than most pauses in music.
const QUIET: Duration = Duration::from_secs(20);

/// Loading Spotify's player takes a few seconds; after this it won't come any more.
const START_LIMIT: Duration = Duration::from_secs(40);
const PLAYER_IDLE: Duration = Duration::from_secs(600);
const STALE: Duration = Duration::from_secs(300);

impl App {
    pub fn new(hwnd: HWND, wake: Arc<dyn Fn() + Send + Sync>, perf: Option<crate::perf::Perf>) -> App {
        let mut s = Settings::load();
        if s.client_id.is_empty() && let Some(id) = sys::taskbar_client_id() { s.client_id = id; }
        let (backdrop, palette) = load_look();
        let api = Api::new(wake.clone());
        let mut lib: Library = if api.signed_in() { load_json(library_path()).unwrap_or_default() } else { Library::default() };
        lib.note_fonts();
        let last: Option<Last> = if api.signed_in() { load_json(last_path()) } else { None };
        let (songs, added) = last.as_ref().map(|l| (l.songs.clone(), l.added.clone())).unwrap_or_default();
        let now = last.map(|l| Playback { track: Some(l.track), pos_ms: l.pos_ms, context: l.context, ..Default::default() }).unwrap_or_default();
        let t = Instant::now();
        let mut app = App {
            upd: galaxy_update::ui::Updater::new("Music", env!("CARGO_PKG_VERSION")),
            hwnd, client_id_edit: s.client_id.clone(), s, api, player: Player::default(), smtc: None, images: crate::images::Images::new(wake), nowbar: crate::nowbar::NowBar::new(), card_at: None, backdrop, palette, translucent_ok: false,
            page: Page::Home, history: Vec::new(), lib, lib_known: Vec::new(), lib_error: None, lib_dirty: false, lib_at: None, shelf: Shelf::default(), lists: HashMap::new(), infos: HashMap::new(), info_errors: HashMap::new(), artist_albums: HashMap::new(),
            query: String::new(), typed_at: None, token: 0, searching: false, found: None, found_for: String::new(), more_songs: false, search_error: None,
            now, now_at: t, here: false, on: None, pending: None, starting: false, started_at: t, last_command: t, poll_at: None, paused_at: None, care: Care::default(), sleep: None, faded: false, ended: None, change: None, skipped: 0, loud: 60, songs, added, queue_tries: 0, player_token: None, left_at: None, saved: HashMap::new(), queue: Vec::new(), devices: Vec::new(), volume_at: None,
            queue_open: false, now_open: false, devices_open: 0, sleep_open: 0, menu: None, new_playlist: None, toast: None, sign_in_error: String::new(), focus_search: false, scroll_top: false, open_started: None,
            visible: true, active: true, quit: false, perf, hud: None, frame_no: 0,
        };
        // after signing out the browser engine still had its files open, so they go now
        if app.api.signed_in() { app.signed_in(); } else { let _ = std::fs::remove_dir_all(sys::data_dir().join("WebView2")); }
        app
    }

    fn load_library(&mut self) {
        self.lib_at = Some(Instant::now());
        self.lib_error = None;
        self.api.library();
    }

    /// The network changed: try again what failed without it.
    pub fn network_changed(&mut self) {
        self.images.retry();
        if let Some(t) = &mut self.care.at { *t = Instant::now(); }
        if self.lib_error.is_some() && self.api.signed_in() { self.load_library(); }
    }

    fn shelf_loaded(&mut self, s: Shelf) {
        if !self.lib_known.contains(&s) { self.lib_known.push(s); }
        self.lib_dirty = true;
    }

    fn signed_in(&mut self) {
        self.load_library();
        self.api.state();
        if let Some(t) = self.now.track.clone() { self.api.check_saved(&t.uri); }
        if self.s.keep_ready { self.start_player(); }
    }

    pub fn toast(&mut self, text: impl Into<String>) { self.toast = Some(Toast { text: text.into(), at: Instant::now() }); }

    // ---------------------------------------------------------------- pages

    pub fn go(&mut self, p: Page) {
        self.now_open = false;
        self.menu = None;
        if p == self.page { self.scroll_top = true; return; }
        self.history.push(std::mem::replace(&mut self.page, p));
        if self.history.len() > 50 { self.history.remove(0); }
        self.enter();
    }
    pub fn go_back(&mut self) {
        if self.now_open { self.now_open = false; return; }
        if let Some(p) = self.history.pop() { self.page = p; self.enter(); }
    }
    pub fn open(&mut self, i: &Item) {
        // the details are at hand already: the page shows its title and cover at once
        self.infos.entry(i.uri()).or_insert_with(|| i.clone());
        self.go(Page::Item(i.kind, i.id.clone()));
    }
    pub fn open_link(&mut self, s: &str) -> bool {
        let Some((kind, id)) = parse_link(s) else { return false };
        match kind.as_str() {
            "album" => self.go(Page::Item(Kind::Album, id)),
            "artist" => self.go(Page::Item(Kind::Artist, id)),
            "playlist" => self.go(Page::Item(Kind::Playlist, id)),
            _ => self.play_songs(vec![format!("spotify:track:{id}")], 0, None),
        }
        true
    }

    fn enter(&mut self) {
        self.open_started = Some(Instant::now());
        // memory: only the lists visited lately
        if self.lists.len() > 24 { let keep = self.page_src(); self.lists.retain(|k, _| Some(k) == keep.as_ref()); }
        if self.infos.len() > 400 { self.infos.clear(); self.artist_albums.clear(); }
        match self.page.clone() {
            Page::Home => if self.lib_error.is_some() || self.lib_at.is_none_or(|t| t.elapsed() > STALE) { self.load_library(); } else { self.api.recent(); },
            Page::Library if self.lib_error.is_some() => self.load_library(),
            Page::Search => self.focus_search = true,
            Page::Item(kind, id) => {
                let uri = format!("spotify:{}:{id}", kind.word());
                self.info_errors.remove(&uri);
                self.api.info(kind, &id);
                if !self.saved.contains_key(&uri) { self.api.check_saved(&uri); }
                if kind == Kind::Artist && !self.artist_albums.contains_key(&id) { self.api.artist_albums(&id, 0); }
            }
            _ => {}
        }
        if let Some(src) = self.page_src()
            && let Some(l) = self.lists.get_mut(&src) {
                // read again, but keep showing the old rows meanwhile
                if l.error.is_some() || l.since.is_none_or(|t| t.elapsed() > STALE) { l.asked.clear(); l.error = None; l.since = Some(Instant::now()); }
            }
    }

    pub fn page_src(&self) -> Option<Src> {
        Some(match &self.page {
            Page::Liked => Src::Liked,
            Page::Item(Kind::Playlist, id) => Src::Playlist(id.clone()),
            Page::Item(Kind::Album, id) => Src::Album(id.clone()),
            Page::Item(Kind::Artist, id) => Src::ArtistSongs(id.clone()),
            _ => return None,
        })
    }

    /// The rows `range` are on screen: load the pages they are on.
    pub fn need(&mut self, src: &Src, range: std::ops::Range<usize>) {
        let (album, name) = match src {
            Src::Album(id) => match self.infos.get(&format!("spotify:album:{id}")) { Some(i) => (Some(i.clone()), String::new()), None => return },
            Src::ArtistSongs(id) => match self.infos.get(&format!("spotify:artist:{id}")) { Some(i) => (None, i.name.clone()), None => return },
            _ => (None, String::new()),
        };
        let n = src.page_size();
        let l = self.lists.entry(src.clone()).or_insert_with(|| List { since: Some(Instant::now()), ..Default::default() });
        if l.error.is_some() { return; }
        let end = l.total.unwrap_or(1).min(range.end.max(1));
        for page in range.start / n..end.div_ceil(n) {
            if l.asked.insert(page) { self.api.page(src, page * n, album.clone(), &name); }
        }
    }

    pub fn may_edit(&self, i: &Item) -> bool { i.kind == Kind::Playlist && (i.collaborative || (!self.lib.me.is_empty() && i.owner == self.lib.me)) }

    // ---------------------------------------------------------------- search

    pub fn typed(&mut self) { self.typed_at = Some(Instant::now()); }

    pub fn search_now(&mut self) {
        self.typed_at = None;
        let q = self.query.trim().to_string();
        if self.open_link(&q) { self.query.clear(); return; }
        // the same words again: keep what is shown or on its way
        if q == self.found_for && (self.found.is_some() || self.searching) { return; }
        self.token += 1;
        self.search_error = None;
        if q.is_empty() { self.found = None; self.found_for.clear(); self.searching = false; return; }
        self.searching = true;
        self.found_for = q.clone();
        self.api.search(self.token, &q, 0);
    }
    pub fn search_more(&mut self) {
        let Some(f) = &self.found else { return };
        if self.searching { return; }
        self.searching = true;
        self.api.search(self.token, &self.found_for, f.tracks.len().next_multiple_of(10));
    }

    // ---------------------------------------------------------------- playing

    pub fn position(&self) -> u32 {
        let p = self.now.pos_ms + if self.now.playing && !self.starting { self.now_at.elapsed().as_millis() as u32 } else { 0 };
        p.min(self.now.track.as_ref().map_or(0, |t| t.ms))
    }
    fn set_now(&mut self, p: Playback) {
        let old = self.now.track.as_ref().map(|t| t.uri.clone());
        self.now = p;
        self.now_at = Instant::now();
        self.paused_at = if self.now.playing { None } else { self.paused_at.or(Some(self.now_at)) };
        if old != self.now.track.as_ref().map(|t| t.uri.clone()) { self.song_changed(); }
    }
    /// Another song plays now, for certain.
    fn song_changed(&mut self) {
        if let Some(t) = &self.now.track {
            if !self.saved.contains_key(&t.uri) && !t.is_local() { let u = t.uri.clone(); self.api.check_saved(&u); }
            // it had its turn, and so had those before it
            if let Some(i) = self.added.iter().position(|u| *u == t.uri) { self.added.drain(..=i); }
            self.queue_tries = 0;
            if self.shows_queue() { self.api.queue(); }
            self.remember();
        }
    }
    /// Keep a guess of what the command will do until the answer comes.
    fn guess(&mut self, f: impl FnOnce(&mut Playback)) {
        self.now.pos_ms = self.position();
        self.now_at = Instant::now();
        f(&mut self.now);
        self.commanded();
        self.paused_at = if self.now.playing { None } else { Some(Instant::now()) };
        self.show_media();
    }
    fn commanded(&mut self) {
        self.last_command = Instant::now();
        if !self.here { self.poll_at = Some(self.last_command + Duration::from_millis(700)); }
    }
    fn show_media(&mut self) {
        if self.here && self.smtc.is_none() { self.smtc = smtc::Smtc::new(self.hwnd).inspect_err(|e| crate::log::write(&format!("media controls: {}", e.message()))).ok(); }
        let mut p = self.now.clone();
        p.pos_ms = self.position();
        if let Some(m) = &mut self.smtc { m.update(self.here.then_some(&p)); }
    }

    pub fn start_player(&mut self) { if !self.player.running() { self.player.start(volume_curve(self.s.volume)); } }

    /// What is shown now, to start it again at the same song.
    fn same_again(&self) -> Option<Play> {
        let t = self.now.track.as_ref()?;
        Some(match &self.now.context {
            Some(c) => Play::Context { uri: c.clone(), from: Start::Song(t.uri.clone()) },
            None => match self.songs.iter().position(|u| *u == t.uri) {
                Some(at) => Play::Songs { uris: self.songs.iter().skip(at).take(100).cloned().collect(), from: 0 },
                None => Play::Songs { uris: vec![t.uri.clone()], from: 0 },
            },
        })
    }

    /// The player on this PC broke. If music was playing (or about to), start it again at the same place;
    /// otherwise, or after too many tries, tell the user.
    fn rescue(&mut self, b: Broken) {
        let now = Instant::now();
        let going = self.care.since.is_some();
        let playing = self.here && self.now.playing && self.on.is_none();
        let starting = self.starting && matches!(b.why, Why::Refused | Why::Connect);
        if b.why == Why::Refused { self.care.refused = true; }
        // a song that should have ended long ago: the PC was asleep. Nobody wants music out of nowhere then.
        let slept = playing && !self.starting && self.now.track.as_ref().is_some_and(|t| self.now.pos_ms as u128 + self.now_at.elapsed().as_millis() > t.ms as u128 + 90_000);
        self.care.lately.retain(|t| now.duration_since(*t) < Duration::from_secs(600));
        if !going { self.care.tries = 0; self.care.limit = if playing { TRIES.len() } else { 1 }; self.care.pos_ms = self.position(); }
        let what = self.pending.take().or_else(|| self.same_again().map(|what| Pending::Play { what, pos_ms: self.care.pos_ms, shuffle: self.now.shuffle.then_some(true) }));
        let (Some(what), true) = (what, b.why != Why::Final && !slept && (going || playing || starting) && self.care.tries < self.care.limit && self.care.lately.len() < 8) else {
            crate::log::write(if slept { "player: not started again, the PC was asleep" } else { "player: not started again" });
            // paused, or after sleep: the next press of play starts it anyway
            let tell = !slept && (going || playing || self.starting);
            return self.give_up(tell.then_some(b.text));
        };
        let at = now + Duration::from_secs(TRIES[self.care.tries]);
        self.care.tries += 1;
        self.care.lately.push(now);
        crate::log::write(&format!("player: try {} to go on", self.care.tries));
        if self.care.tries > 1 { self.toast("Connecting to Spotify again…"); }
        self.now.pos_ms = if going { self.care.pos_ms } else { self.position() };
        self.now_at = now;
        self.now.playing = true;
        self.player.stop();
        self.pending = Some(what);
        self.starting = true;
        self.started_at = at;
        self.care = Care { since: self.care.since.or(Some(now)), at: Some(at), heard: false, quiet: None, due: None, look: None, ..std::mem::take(&mut self.care) };
        self.show_media();
    }

    /// No music here any more until somebody presses play.
    fn give_up(&mut self, text: Option<String>) {
        self.player.stop();
        self.now.pos_ms = if self.care.since.is_some() { self.care.pos_ms } else { self.position() };
        self.now_at = Instant::now();
        self.calm();
        self.pending = None;
        self.starting = false;
        self.here = false;
        self.now.playing = false;
        self.show_media();
        if let Some(t) = text { self.toast(t); }
    }

    /// Forget about starting anything again.
    fn calm(&mut self) {
        self.care = Care { lately: std::mem::take(&mut self.care.lately), song: self.care.song.take(), refused: self.care.refused, heard: self.care.heard, quiet: self.care.quiet, ..Default::default() };
    }

    /// The song on this PC stands still: once per song, start it again.
    fn stuck(&mut self, why: &str) {
        crate::log::write(&format!("player: {why}"));
        let song = self.now.track.as_ref().map(|t| t.uri.clone());
        self.care.song = song;
        self.now.playing = true;
        self.rescue(Broken { why: Why::Lost, text: "The music stopped. Press play to go on.".into() });
    }
    fn stuck_before(&self) -> bool { self.care.song.is_some() && self.care.song.as_ref() == self.now.track.as_ref().map(|t| &t.uri) }

    /// When silence is too long to be part of the music.
    fn quiet_at(&self) -> Option<Instant> {
        if !self.here || !self.now.playing || self.starting || !self.care.heard || self.s.volume == 0 || self.stuck_before() { return None; }
        self.care.quiet.map(|t| t + QUIET)
    }

    /// Timers of `care` that are due.
    fn look_after(&mut self, now: Instant) {
        if let Some(t) = self.care.at.filter(|t| now >= *t) {
            self.care.at = None;
            // the timer comes late after sleep
            if now > t + Duration::from_secs(60) { return self.give_up(None); }
            self.started_at = now;
            self.start_player();
        }
        if self.care.due.is_some_and(|t| now >= t) {
            self.care.due = None;
            if !self.here || self.now.playing { self.stuck("the song didn't start"); }
            else if self.care.since.is_some() { self.player.command("resume"); self.care.since = None; }
        }
        if self.quiet_at().is_some_and(|t| now >= t) {
            self.care.quiet = Some(now); // asks again later if there is no answer
            self.player.command("quiet");
        }
        if self.care.look.is_some_and(|t| now >= t) {
            self.care.look = None;
            if self.here && self.on.is_none() && !self.starting && (!self.now.playing || self.care.quiet.is_some()) {
                if self.stuck_before() {
                    self.toast("This song couldn't be played.");
                    self.player.command("next");
                } else { self.stuck("the song failed"); }
            }
        }
    }

    fn wait_for_player(&mut self, p: Pending) {
        self.calm();
        self.pending = Some(p);
        self.starting = true;
        self.started_at = Instant::now();
        self.start_player();
    }

    fn play(&mut self, what: Play, pos_ms: u32, track: Option<Track>, shuffle: Option<bool>) {
        self.songs = match &what { Play::Songs { uris, .. } => uris.clone(), Play::Liked { loaded, .. } => loaded.clone(), Play::Later { rest, .. } => rest.clone(), _ => Vec::new() };
        self.changing();
        self.ended = None;
        self.guess(|n| {
            n.next.clear();
            if track.is_some() { n.track = track; }
            n.pos_ms = pos_ms;
            n.playing = true;
            if let Some(s) = shuffle { n.shuffle = s; }
        });
        if let Some(t) = &self.now.track && !self.saved.contains_key(&t.uri) { self.api.check_saved(&t.uri); }
        if let Some(d) = self.on.clone() {
            self.api.play(Some(&d.id), what, pos_ms, false);
            if let Some(s) = shuffle { self.api.shuffle(s, Some(&d.id)); }
        } else if let Some(d) = self.player.device.clone() {
            self.calm();
            self.care.due = Some(Instant::now() + START_LIMIT);
            self.api.play(Some(&d), what, pos_ms, false);
            if let Some(s) = shuffle { self.api.shuffle(s, Some(&d)); }
        } else {
            self.wait_for_player(Pending::Play { what, pos_ms, shuffle });
        }
    }

    /// Row `i` of a list was tapped.
    pub fn play_row(&mut self, src: &Src, i: usize) {
        let Some(l) = self.lists.get(src) else { return };
        let Some(Some(t)) = l.rows.get(i).cloned() else { return };
        if self.now.track.as_ref().is_some_and(|n| n.uri == t.uri) && (self.here || self.on.is_some()) { return self.toggle(); }
        let loaded = || l.rows.iter().flatten().filter(|t| !t.is_local()).map(|t| t.uri.clone()).collect::<Vec<_>>();
        let what = match src {
            Src::Playlist(id) => Play::Context { uri: format!("spotify:playlist:{id}"), from: Start::At(i) },
            Src::Album(id) => Play::Context { uri: format!("spotify:album:{id}"), from: Start::At(i) },
            Src::Liked => Play::Liked { user: self.lib.me.clone(), from: Some(t.uri.clone()), loaded: loaded() },
            Src::ArtistSongs(_) => { let uris = loaded(); let from = uris.iter().position(|u| *u == t.uri).unwrap_or(0); Play::Songs { uris, from } }
        };
        self.play(what, 0, Some(t), None);
    }

    /// The big play button of a page or tile. `shuffle`: start at a random song.
    pub fn play_all(&mut self, src: &Src, shuffle: bool) {
        let l = self.lists.get(src);
        let total = l.and_then(|l| l.total).unwrap_or(0);
        let at = if shuffle && total > 1 { random_below(total) } else { 0 };
        let first = l.and_then(|l| l.rows.get(at).cloned().flatten());
        let sh = shuffle.then_some(true);
        match src {
            Src::Playlist(id) => self.play(Play::Context { uri: format!("spotify:playlist:{id}"), from: if shuffle { Start::At(at) } else { Start::Begin } }, 0, first, sh),
            Src::Album(id) => self.play(Play::Context { uri: format!("spotify:album:{id}"), from: if shuffle { Start::At(at) } else { Start::Begin } }, 0, first, sh),
            Src::ArtistSongs(id) => self.play(Play::Context { uri: format!("spotify:artist:{id}"), from: Start::Begin }, 0, None, sh),
            Src::Liked => {
                let loaded: Vec<String> = l.map(|l| l.rows.iter().flatten().filter(|t| !t.is_local()).map(|t| t.uri.clone()).collect()).unwrap_or_default();
                let from = if shuffle { first.as_ref().map(|t| t.uri.clone()).or_else(|| (!loaded.is_empty()).then(|| loaded[random_below(loaded.len())].clone())) } else { None };
                self.play(Play::Liked { user: self.lib.me.clone(), from, loaded }, 0, first, sh)
            }
        }
    }
    pub fn play_item(&mut self, i: &Item) { self.play(Play::Context { uri: i.uri(), from: Start::Begin }, 0, None, None); }
    /// A single song, followed by the rest of its album.
    pub fn play_in_album(&mut self, t: &Track) {
        self.play(Play::Context { uri: format!("spotify:album:{}", t.album.id), from: Start::Song(t.uri.clone()) }, 0, Some(t.clone()), None);
    }
    /// Song `i` of the queue, and what follows it.
    pub fn play_queue(&mut self, i: usize) {
        let Some(t) = self.queue.get(i).cloned() else { return };
        // close by: skip ahead, so the rest of the queue stays as it is (starting the list anew shuffles it again)
        if self.connected() && !self.starting && i < 5 && self.now.allows("skipping_next") {
            if self.here {
                for _ in 0..=i { self.player.command("next"); }
                self.changing();
            } else { for _ in 0..=i { self.api.next(); } }
            self.queue.drain(..=i);
            self.guess(|n| { n.next.clear(); n.track = Some(t); n.pos_ms = 0; n.playing = true; });
            return self.api.queue_soon();
        }
        let rest: Vec<String> = self.queue[i..].iter().filter(|t| !t.is_local()).map(|t| t.uri.clone()).collect();
        let what = match &self.now.context { Some(c) => Play::Later { context: c.clone(), rest }, None => Play::Songs { uris: rest, from: 0 } };
        self.play(what, 0, Some(t), None);
        self.api.queue_soon();
    }
    fn shows_queue(&self) -> bool { self.queue_open || self.now_open || self.card_at.is_some_and(|t| t.elapsed() < Duration::from_secs(120)) }
    /// The name of the list that is playing.
    pub fn context_name(&self) -> Option<String> {
        let c = self.now.context.as_deref()?;
        if c.ends_with(":collection") { return Some("Liked Songs".into()); }
        if let Some(i) = self.infos.get(c) { return Some(i.name.clone()); }
        let l = &self.lib;
        if let Some(i) = l.playlists.iter().chain(&l.albums).chain(&l.artists).chain(&l.top).find(|i| i.uri() == c) { return Some(i.name.clone()); }
        let t = self.now.track.as_ref()?;
        c.strip_prefix("spotify:album:").filter(|id| *id == t.album.id).map(|_| t.album.name.clone())
    }
    /// The taskbar's Now Bar (nowbar.rs). True = bring the window to the front.
    fn from_bar(&mut self, c: crate::nowbar::Cmd) -> bool {
        use crate::nowbar::Cmd;
        match c {
            Cmd::Open => { if self.now.track.is_some() { self.now_open = true; self.api.queue(); } return true; }
            Cmd::Like(on) => if let Some(t) = self.now.track.clone().filter(|t| !t.is_local()) && self.saved.get(&t.uri) != Some(&on) { self.set_saved(&t.uri, on); },
            Cmd::Shuffle(on) => if self.connected() && self.now.shuffle != on { self.toggle_shuffle(); },
            Cmd::Repeat(r) => if self.connected() && self.now.repeat != r { self.set_repeat(r); },
            Cmd::Volume(v) => if self.volume().is_some() { self.set_volume(v); },
            Cmd::Device(id) => if id == crate::nowbar::HERE { self.use_device(None) } else if let Some(d) = self.devices.iter().find(|d| d.id == id && !d.restricted).cloned() { self.use_device(Some(d)) },
            Cmd::Queue(uri) => if let Some(i) = self.queue.iter().position(|t| t.uri == uri) { self.play_queue(i); },
            Cmd::Toggle => self.toggle(),
            Cmd::Next => self.skip(true),
            Cmd::Prev => self.skip(false),
            Cmd::Seek(ms) => if self.now.track.as_ref().is_some_and(|t| ms <= t.ms) { self.seek(ms) },
            Cmd::Refresh => { self.card_at = Some(Instant::now()); self.api.queue(); self.api.devices(); }
        }
        false
    }
    pub fn play_songs(&mut self, uris: Vec<String>, from: usize, t: Option<Track>) { self.play(Play::Songs { uris, from }, 0, t, None); }
    /// Is this list the one that is playing?
    pub fn is_context(&self, uri: &str) -> bool { self.now.context.as_deref() == Some(uri) && (self.here || self.on.is_some()) }

    pub fn toggle(&mut self) {
        if self.starting {
            // it is being started again after an error: pause means leave it
            if self.care.since.is_some() { self.give_up(None); }
            return;
        }
        let playing = self.now.playing;
        self.care.due = None;
        self.care.look = None;
        self.care.quiet = self.care.quiet.map(|_| Instant::now());
        if self.here && self.player.device.is_some() {
            self.player.command(if playing { "pause" } else { "resume" });
            self.guess(|n| n.playing = !playing);
        } else if let Some(d) = self.on.clone() {
            if playing { self.api.pause(); } else { self.api.play(Some(&d.id), Play::Resume, 0, false); }
            self.guess(|n| n.playing = !playing);
        } else if let Some(t) = self.now.track.clone() {
            // go on with what played last
            let pos = self.position();
            if let Some(what) = self.same_again() { self.play(what, pos, Some(t), None); }
        }
    }
    pub fn skip(&mut self, forward: bool) {
        if self.here {
            self.player.command(if forward { "next" } else { "prev" });
            self.ended = None;
            self.changing();
            // show the next song at once; the player needs a moment to load it
            if forward && !self.now.next.is_empty() {
                let t = self.now.next.remove(0);
                self.guess(|n| { n.track = Some(t); n.pos_ms = 0; n.playing = true; });
                self.care.quiet = self.care.quiet.map(|_| Instant::now());
            } else { self.last_command = Instant::now(); }
        }
        else if self.on.is_some() { if forward { self.api.next() } else { self.api.prev() } self.commanded(); }
    }
    /// Another song was asked for.
    fn changing(&mut self) {
        // several in a row: the player still has the first one
        let old = match self.change.take() { Some((old, _)) => old, None => self.now.track.as_ref().map(|t| t.uri.clone()) };
        self.change = Some((old, Instant::now()));
    }
    /// A few seconds back or on.
    pub fn jump(&mut self, s: i32) {
        let Some(t) = &self.now.track else { return };
        if !self.connected() || self.starting || !self.now.allows("seeking") { return; }
        let ms = (self.position() as i64 + s as i64 * 1000).clamp(0, t.ms.saturating_sub(1000) as i64) as u32;
        self.seek(ms);
    }
    pub fn toggle_mute(&mut self) {
        let Some(v) = self.volume() else { return };
        if v > 0 { self.loud = v; self.set_volume(0); } else { let v = self.loud.max(5); self.set_volume(v); }
        self.s.save();
    }

    pub fn show_sleep(&mut self) { self.sleep_open = if self.sleep_open > 0 { 0 } else { self.frame_no }; }
    pub fn set_sleep(&mut self, s: Option<Sleep>) {
        self.sleep = s;
        if std::mem::take(&mut self.faded) { self.player.set_volume(volume_curve(self.s.volume)); }
    }
    fn sleep_timer(&mut self, now: Instant) {
        let Some(Sleep::At(t, _)) = self.sleep else { return };
        let left = t.saturating_duration_since(now).as_secs_f32();
        if left > 0.0 {
            if left <= FADE && self.here && self.now.playing { self.faded = true; self.player.set_volume(volume_curve(self.s.volume) * left / FADE); }
            return;
        }
        crate::log::write("sleep timer");
        if self.starting { self.give_up(None); } else if self.now.playing && self.connected() { self.toggle(); }
        self.set_sleep(None);
    }
    fn sleep_at(&self) -> Option<Instant> {
        let Some(Sleep::At(t, _)) = self.sleep else { return None };
        let now = Instant::now();
        let fade = t.checked_sub(Duration::from_secs_f32(FADE)).unwrap_or(now);
        Some(if !self.here || !self.now.playing { t } else if now < fade { fade } else { t.min(now + Duration::from_millis(150)) })
    }

    pub fn seek(&mut self, ms: u32) {
        if self.here { self.player.seek(ms) } else if self.on.is_some() { self.api.seek(ms) }
        self.guess(|n| n.pos_ms = ms);
    }
    pub fn volume(&self) -> Option<u8> { match &self.on { Some(d) => d.volume, None => Some(self.s.volume) } }
    pub fn set_volume(&mut self, v: u8) {
        if let Some(d) = &mut self.on {
            d.volume = Some(v);
            // dragging: one request when it settles
            self.volume_at = Some((Instant::now() + Duration::from_millis(250), v));
            self.last_command = Instant::now();
        } else { self.s.volume = v; self.care.quiet = self.care.quiet.map(|_| Instant::now()); self.player.set_volume(volume_curve(v)); }
    }
    pub fn toggle_shuffle(&mut self) {
        let on = !self.now.shuffle;
        self.api.shuffle(on, self.device_id().as_deref());
        self.guess(|n| n.shuffle = on);
        if self.shows_queue() { self.api.queue_soon(); }
    }
    pub fn cycle_repeat(&mut self) {
        self.set_repeat(self.now.repeat.next());
    }
    fn set_repeat(&mut self, r: Repeat) {
        self.api.repeat(r, self.device_id().as_deref());
        self.guess(|n| n.repeat = r);
    }
    pub fn device_id(&self) -> Option<String> { self.on.as_ref().map(|d| d.id.clone()).or_else(|| self.player.device.clone()) }
    /// With the window closed: is there still a reason to run? Music here, or on a device it was sent to.
    pub fn needed(&self) -> bool {
        self.here || self.starting || (self.on.is_some() && self.paused_at.is_none_or(|t| t.elapsed() < PLAYER_IDLE))
    }
    pub fn connected(&self) -> bool { self.here || self.on.is_some() }

    pub fn show_devices(&mut self) { self.devices_open = if self.devices_open > 0 { 0 } else { self.frame_no }; if self.devices_open > 0 { self.api.devices(); } }
    pub fn use_device(&mut self, d: Option<Device>) {
        self.devices_open = 0;
        let playing = self.now.playing;
        match d {
            Some(d) => {
                if self.on.as_ref().is_some_and(|o| o.id == d.id) { return; }
                // nothing to move yet: only remember where to play
                if self.now.track.is_some() && self.connected() { self.api.transfer(&d.id, playing); }
                self.leave_here();
                self.calm();
                self.pending = None;
                self.starting = false;
                self.on = Some(d);
                self.commanded();
                self.show_media();
            }
            None => {
                if self.on.is_none() { return; }
                self.on = None;
                self.left_at = None;
                self.poll_at = None;
                match self.player.device.clone() {
                    Some(id) => self.api.transfer(&id, true),
                    None => self.wait_for_player(Pending::Transfer),
                }
            }
        }
    }
    fn leave_here(&mut self) {
        self.here = false;
        self.left_at = Some(Instant::now());
    }

    pub fn set_saved(&mut self, uri: &str, on: bool) {
        self.saved.insert(uri.to_string(), on);
        let song = uri.starts_with("spotify:track");
        self.api.save(uri, on, match (song, on) { (true, true) => "Added to Liked Songs", (true, false) => "Removed from Liked Songs", (_, true) => "Added to your library", _ => "Removed from your library" });
    }

    fn remember(&self) {
        let Some(t) = &self.now.track else { return };
        if self.here { save_json(last_path(), &Last { track: t.clone(), context: self.now.context.clone(), pos_ms: self.position(), songs: self.songs.clone(), added: self.added.clone() }); }
    }

    pub fn sign_out(&mut self) {
        if self.here { self.player.command("pause"); }
        self.player.stop();
        self.here = false;
        self.show_media();
        self.api.sign_out();
        self.forget();
    }
    /// Everything that belongs to the account.
    fn forget(&mut self) {
        for p in [library_path(), last_path()] { let _ = std::fs::remove_file(p); }
        let _ = std::fs::remove_dir_all(sys::data_dir().join("WebView2"));
        crate::images::clear_files();
        self.lib = Library::default();
        self.lib_known.clear();
        self.lib_error = None;
        self.lib_dirty = false;
        self.now = Playback::default();
        self.on = None;
        self.pending = None;
        self.starting = false;
        self.care = Care::default();
        self.sleep = None;
        self.ended = None;
        self.change = None;
        self.songs.clear();
        self.added.clear();
        self.player_token = None;
        self.poll_at = None;
        self.queue_open = false;
        self.now_open = false;
        self.lists.clear();
        self.infos.clear();
        self.artist_albums.clear();
        self.saved.clear();
        self.queue.clear();
        self.found = None;
        self.found_for.clear();
        self.query.clear();
        self.history.clear();
        self.page = Page::Home;
    }

    pub fn close(&mut self) {
        self.nowbar.close();
        self.save();
    }
    pub fn save(&self) {
        self.remember();
        self.s.save();
        if self.lib_dirty { save_json(library_path(), &self.lib); }
    }
    pub fn drop_player(&mut self) { self.player.stop(); }

    // ---------------------------------------------------------------- events and timers

    pub fn handle_args(&mut self, args: &[String]) {
        for a in args {
            match a.as_str() {
                "--play-pause" => self.toggle(),
                "--next" => self.skip(true),
                "--previous" => self.skip(false),
                a if !a.starts_with("--") => { self.open_link(a); }
                _ => {}
            }
        }
    }

    /// Everything that arrived from other threads, and timers that are due.
    /// True = the taskbar asks for the window.
    pub fn pump(&mut self) -> bool {
        while let Ok(e) = self.api.rx.try_recv() { self.event(e); }
        for k in smtc::take_keys() {
            match k {
                smtc::Key::Play => if !self.now.playing { self.toggle() },
                smtc::Key::Pause => if self.now.playing { self.toggle() },
                smtc::Key::Next => self.skip(true),
                smtc::Key::Prev => self.skip(false),
                smtc::Key::Seek(ms) => self.seek(ms),
            }
        }
        let mut show = false;
        for c in crate::nowbar::take() { show |= self.from_bar(c); }
        for o in self.player.pump("Cosmos Music") { self.from_player(o); }
        let now = Instant::now();
        if self.typed_at.is_some_and(|t| now >= t + Duration::from_millis(250)) { self.search_now(); }
        if let Some((_, v)) = self.volume_at.filter(|(t, _)| now >= *t) { self.volume_at = None; self.api.volume(v); }
        if self.poll_at.is_some_and(|t| now >= t) { self.poll_at = None; self.api.state(); }
        if self.starting && now >= self.started_at + START_LIMIT { crate::log::write("player: no answer"); self.player.stop(); self.rescue(Broken { why: Why::Lost, text: "Spotify's player doesn't answer. Check the internet connection and try again.".into() }); }
        self.look_after(now);
        self.sleep_timer(now);
        if self.change.as_ref().is_some_and(|(_, t)| t.elapsed() >= OLD_SONG) && !self.starting && self.care.due.is_none() {
            // it never came: show what is really playing
            self.change = None;
            if self.here { self.player.command("state"); }
        }
        if let Some((_, artist)) = self.ended.take_if(|(t, _)| now >= *t) && self.here && !self.now.playing && !self.starting {
            crate::log::write("the list has ended, on with its last artist");
            self.play(Play::Context { uri: format!("spotify:artist:{artist}"), from: Start::Begin }, 0, None, None);
        }
        if self.player_idle_at().is_some_and(|t| now >= t) { if self.here { self.remember(); self.now.pos_ms = self.position(); self.now_at = now; self.here = false; } self.player.stop(); self.show_media(); }
        if self.toast.as_ref().is_some_and(|t| now >= t.at + TOAST) { self.toast = None; }
        crate::nowbar::update(self);
        show
    }

    /// The browser engine is closed after ten minutes without music.
    fn player_idle_at(&self) -> Option<Instant> {
        if self.s.keep_ready || !self.player.running() || self.starting || (self.here && self.now.playing) { return None; }
        // gone to another device: only a minute, in case it comes right back
        if let (true, Some(t)) = (self.on.is_some(), self.left_at) { return Some(t + Duration::from_secs(60)); }
        self.paused_at.map(|t| t + PLAYER_IDLE)
    }

    /// When `pump` has to run next without any input.
    pub fn next_timer(&self) -> Option<Instant> {
        [self.starting.then(|| self.started_at + START_LIMIT), self.typed_at.map(|t| t + Duration::from_millis(250)), self.volume_at.map(|v| v.0), self.poll_at, self.player_idle_at(), self.sleep_at(), self.ended.as_ref().map(|e| e.0), self.change.as_ref().filter(|_| !self.starting && self.care.due.is_none()).map(|c| c.1 + OLD_SONG), self.care.at, self.care.due, self.care.look, self.quiet_at(), self.toast.as_ref().map(|t| t.at + TOAST)].into_iter().flatten().min()
    }

    /// The window came to the front (or went back).
    pub fn set_active(&mut self, on: bool) {
        if self.active == on { return; }
        self.active = on;
        if !on { return; }
        if self.api.signed_in() && !self.here && !self.starting { self.api.state(); }
    }

    fn from_player(&mut self, o: Out) {
        match o {
            Out::NeedToken => { let refused = std::mem::take(&mut self.care.refused).then(|| self.player_token.take()).flatten(); self.api.token(refused); }
            Out::Ready(id) => {
                self.starting = false;
                self.paused_at = Some(Instant::now());
                match self.pending.take() {
                    Some(Pending::Play { what, pos_ms, shuffle }) => {
                        self.care.due = Some(Instant::now() + START_LIMIT);
                        self.api.play(Some(&id), what, pos_ms, true);
                        if let Some(s) = shuffle { self.api.shuffle(s, Some(&id)); }
                        self.api.requeue(self.added.clone());
                        self.now_at = Instant::now();
                    }
                    Some(Pending::Transfer) => self.api.transfer(&id, true),
                    None => {}
                }
            }
            // the player's last words after the music went to another device
            Out::State(Some(_)) if self.on.is_some() && self.last_command.elapsed() < Duration::from_secs(3) => {}
            // still the song before: showing it again would only flicker
            Out::State(Some(p)) if self.here && self.change.as_ref().is_some_and(|(old, t)| t.elapsed() < OLD_SONG && old.is_some() && *old == p.track.as_ref().map(|t| t.uri.clone()) && *old != self.now.track.as_ref().map(|t| t.uri.clone())) => {}
            Out::State(Some(p)) => {
                self.here = true;
                self.left_at = None;
                self.starting = false;
                self.on = None;
                self.poll_at = None;
                let (was, asked) = (self.now.playing, self.last_command.elapsed() < Duration::from_secs(3));
                let uri = p.track.as_ref().map(|t| t.uri.clone());
                let arrived = p.playing && self.change.is_some();
                if p.playing {
                    self.ended = None;
                    if let Some((_, t)) = self.change.take() { crate::log::write(&format!("song change: plays after {} ms", t.elapsed().as_millis())); }
                    self.care.due = None;
                    if !was { self.care.quiet = self.care.quiet.map(|_| Instant::now()); }
                    if let Some(t) = self.care.since.take() { crate::log::write(&format!("player: goes on after {} ms", t.elapsed().as_millis())); }
                }
                // for the question "why did it stop?"
                if was && !p.playing && !asked { self.care.stopped = Some(Instant::now()); crate::log::write(&format!("player: paused, not by this app, at {} of {} s", p.pos_ms / 1000, p.track.as_ref().map_or(0, |t| t.ms / 1000))); }
                let old = self.now.track.clone();
                let new = old.as_ref().map(|t| &t.uri) != uri.as_ref();
                let near_end = was && !asked && old.as_ref().is_some_and(|t| self.position() + 5000 >= t.ms);
                let (playing, start, explicit) = (p.playing, p.pos_ms < 1000, p.track.as_ref().is_some_and(|t| t.explicit));
                self.set_now(p);
                if arrived && !new { self.song_changed(); }
                self.show_media();
                if self.sleep == Some(Sleep::EndOfSong) && near_end && (new || !playing) {
                    crate::log::write("sleep timer: end of the song");
                    self.sleep = None;
                    if playing { self.toggle(); }
                } else if near_end && !playing && start {
                    // the player also pauses for a moment between two songs
                    if let Some(a) = old.and_then(|t| t.artists.into_iter().next()).filter(|a| self.s.go_on && !a.id.is_empty()) { self.ended = Some((Instant::now() + Duration::from_secs(3), a.id)); }
                } else if playing && explicit && self.s.skip_explicit {
                    self.skipped += 1;
                    if self.skipped > 20 { self.toggle(); self.toast("Only explicit songs here. You can allow them in Settings."); }
                    else { self.toast("Skipped an explicit song"); self.skip(true); }
                } else if playing { self.skipped = 0; }
            }
            Out::State(None) => if self.here && !self.starting {
                crate::log::write("player: the music isn't here any more");
                self.calm();
                self.leave_here();
                self.show_media();
                self.api.state();
            },
            Out::Failed(b) => self.rescue(b),
            Out::Sound(on) => { self.care.heard |= on; self.care.quiet = (!on).then(Instant::now); }
            Out::Stalled => if self.quiet_at().is_some() { self.stuck("it says it plays, but nothing is heard"); },
            Out::SongFailed => if self.here && self.now.playing || self.last_command.elapsed() < Duration::from_secs(10) || self.care.stopped.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) { self.care.look = Some(Instant::now() + Duration::from_secs(4)); },
            Out::Problem(e) => self.toast(e),
        }
    }

    fn event(&mut self, e: Ev) {
        // answers that were still on their way when the user signed out
        if !self.api.signed_in() && !matches!(e, Ev::SignInFailed(_) | Ev::SignedOut(_)) { return; }
        match e {
            Ev::SignedIn => { self.sign_in_error.clear(); self.s.client_id = self.client_id_edit.trim().into(); self.s.save(); self.signed_in(); }
            Ev::SignInFailed(e) => self.sign_in_error = e,
            Ev::SignedOut(e) => { self.player.stop(); self.here = false; self.show_media(); self.forget(); self.sign_in_error = e; }
            Ev::Me { id, name } => {
                // another account than last time: the old library must not stay
                if !self.lib.me.is_empty() && self.lib.me != id { self.lists.clear(); self.saved.clear(); }
                crate::fonts::note(&name);
                self.lib.me = id;
                self.lib.name = name;
                self.lib_dirty = true;
            }
            Ev::Playlists(v) => { self.lib.playlists = v; self.shelf_loaded(Shelf::Playlists); }
            Ev::Albums(v) => { for a in &v { self.saved.insert(a.uri(), true); } self.lib.albums = v; self.shelf_loaded(Shelf::Albums); }
            Ev::Artists(v) => { for a in &v { self.saved.insert(a.uri(), true); } self.lib.artists = v; self.shelf_loaded(Shelf::Artists); }
            Ev::LibraryFailed(e) => self.lib_error = Some(e),
            Ev::TopArtists(v) => { self.lib.top = v; self.lib_dirty = true; }
            Ev::Recent(v) => { self.lib.recent = v; self.lib_dirty = true; }
            Ev::Info(Ok(i)) => { self.infos.insert(i.uri(), i); }
            Ev::Info(Err((k, id, e))) => { self.info_errors.insert(format!("spotify:{}:{id}", k.word()), e); }
            Ev::ArtistAlbums { id, offset, total, items } => {
                let a = self.artist_albums.entry(id).or_default();
                a.0 = total;
                a.1.truncate(offset);
                a.1.extend(items);
            }
            Ev::Page { src, offset, result } => {
                let n = src.page_size();
                let Some(l) = self.lists.get_mut(&src) else { return };
                match result {
                    Ok((total, rows)) => {
                        if l.total.is_some_and(|t| t != total) { l.have.clear(); }
                        l.total = Some(total);
                        l.rows.resize(total, None);
                        for (i, r) in rows.into_iter().enumerate() { if let Some(x) = l.rows.get_mut(offset + i) { *x = r; } }
                        l.have.insert(offset / n);
                    }
                    Err(e) => { l.asked.remove(&(offset / n)); l.error = Some(e); }
                }
                if self.page_src().as_ref() == Some(&src)
                    && let (Some(t), Some(p)) = (self.open_started.take(), &mut self.perf) { p.opened(t.elapsed().as_secs_f32() * 1000.0); }
            }
            Ev::Found { token, more, result } => {
                if token != self.token { return; }
                self.searching = false;
                match result {
                    Ok(f) => {
                        self.more_songs = f.tracks.len() >= 10;
                        match (&mut self.found, more) { (Some(old), true) => old.tracks.extend(f.tracks), _ => self.found = Some(f) }
                    }
                    Err(e) if more => self.toast(e),
                    Err(e) => { self.search_error = Some(e); self.found = None; self.found_for.clear(); }
                }
            }
            Ev::State { at, state } => self.other_device(at, state),
            Ev::Devices(v) => self.devices = v,
            Ev::Queue { after, songs } => {
                let now = self.now.track.as_ref().map(|t| &t.uri);
                let first = self.now.next.first().map(|t| &t.uri);
                let old = after.is_some() && after.as_ref() != now || self.here && first.is_some() && first != songs.first().map(|t| &t.uri);
                if old && self.queue_tries < 4 { self.queue_tries += 1; self.api.queue_soon(); }
                else { self.queue = without_repeats(songs, now.filter(|_| self.now.repeat == Repeat::Off)); }
            }
            Ev::Queued(t) => { self.added.push(t.uri); self.remember(); self.queue_tries = 0; if self.shows_queue() { self.api.queue_soon(); } }
            Ev::Saved(v) => for (u, b) in v {
                self.saved.insert(u.clone(), b);
                if u.starts_with("spotify:track") && let Some(l) = self.lists.get_mut(&Src::Liked) { l.since = None; }
            },
            // the next try, or a song that was just started, and Spotify couldn't be reached
            Ev::Failed { text, play: true, later: true } if self.care.since.is_some() => self.rescue(Broken { why: Why::Lost, text }),
            Ev::Failed { text, play, .. } => {
                self.care.due = None;
                self.care.since = None;
                self.toast(text);
                // what is shown was a guess: ask what is really playing
                if self.here { self.player.command("state"); }
                else {
                    if play && self.on.is_none() { self.now.playing = false; }
                    self.api.state();
                }
            }
            Ev::StateUnknown => if self.on.is_some() && !self.here { self.poll_at = Some(Instant::now() + Duration::from_secs(30)); },
            // music plays here: a refused "shuffle" or "repeat" is no reason to stop it
            Ev::NoDevice { play: false } if self.here && self.on.is_none() => { self.toast("Spotify didn't take that. Try again."); self.player.command("state"); }
            // Spotify forgot this PC: a new player makes it known again
            Ev::NoDevice { play: true } if self.on.is_none() && (self.here || self.care.since.is_some()) => {
                crate::log::write("player: Spotify doesn't know this PC any more");
                self.now.playing = true;
                self.rescue(Broken { why: Why::Lost, text: "Spotify can't reach this PC. Try again.".into() });
            }
            Ev::NoDevice { .. } => {
                self.calm();
                if self.here || self.on.is_none() { self.player.stop(); self.here = false; }
                self.on = None;
                self.now.playing = false;
                self.show_media();
                self.toast("That device isn't reachable any more. Press play to listen here.");
            }
            Ev::Token(t) => { self.player.token(&t); self.player_token = Some(t); }
            Ev::PlaylistChanged(id) => {
                self.lists.remove(&Src::Playlist(id.clone()));
                if !id.is_empty() { self.api.info(Kind::Playlist, &id); }
                self.api.playlists();
            }
            Ev::Toast(t) => self.toast(t),
        }
    }

    /// What Spotify says about playing. Ignored while the music comes from here (the player knows better)
    /// and when it was asked before the last command.
    fn other_device(&mut self, at: Instant, state: Option<Playback>) {
        if self.here || self.starting || at < self.last_command { return; }
        let mine = self.player.device.as_deref();
        match state {
            Some(p) if p.device.as_ref().is_some_and(|d| d.active && Some(d.id.as_str()) != mine) => {
                self.on = p.device.clone();
                let left = p.track.as_ref().map_or(5000, |t| t.ms.saturating_sub(p.pos_ms) + 800);
                let playing = p.playing;
                self.set_now(p);
// In front, or the taskbar's card is in use: closely. Else once per song or half minute, so the
                // Now Bar stays right; paused: now and then, in case it goes on over there.
                let near = self.active || self.card_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60));
                let ms = match (playing, near) { (true, true) => left.min(5000) as u64, (true, false) => left.min(30_000) as u64, (false, true) => 20_000, (false, false) => 60_000 };
                self.poll_at = Some(Instant::now() + Duration::from_millis(ms));
            }
            _ => {
                // nothing plays anywhere: what was shown stays, paused
                if self.on.take().is_some() { self.now.pos_ms = self.position(); self.now.playing = false; self.now_at = Instant::now(); }
            }
        }
    }
}

pub const TOAST: Duration = Duration::from_secs(4);

impl Library {
    fn note_fonts(&mut self) {
        for i in self.playlists.iter().chain(&self.albums).chain(&self.artists).chain(&self.top) { crate::fonts::note(&i.name); crate::fonts::note(&i.sub); }
        for t in &self.recent { crate::fonts::note(&t.name); crate::fonts::note(&t.album.name); for a in &t.artists { crate::fonts::note(&a.name); } }
        crate::fonts::note(&self.name);
    }
}

/// Behind the end of a list Spotify's answer starts again with the playing song, up to 20 entries.
fn without_repeats(mut v: Vec<Track>, now: Option<&String>) -> Vec<Track> {
    if let Some(i) = now.and_then(|n| v.iter().position(|t| t.uri == *n)) { v.truncate(i); }
    v
}

/// The slider follows hearing: half way sounds about half as loud.
fn volume_curve(v: u8) -> f32 { let x = v.min(100) as f32 / 100.0; x * x }

fn random_below(n: usize) -> usize { let mut b = [0u8; 8]; let _ = getrandom::fill(&mut b); (u64::from_le_bytes(b) % n.max(1) as u64) as usize }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn queue_ends_with_the_list() {
        let t = |u: &str| Track { uri: u.into(), ..Default::default() };
        let v = || vec![t("b"), t("c"), t("a"), t("b")];
        assert_eq!(without_repeats(v(), Some(&"a".into())).len(), 2);
        assert_eq!(without_repeats(v(), None).len(), 4);
        assert!(without_repeats(vec![t("a"), t("a")], Some(&"a".into())).is_empty());
    }
    #[test] fn older_last_song_still_loads() {
        let l: Last = serde_json::from_value(serde_json::json!({"track": Track::default(), "context": null, "pos_ms": 5})).unwrap();
        assert!(l.songs.is_empty() && l.added.is_empty());
    }
}
