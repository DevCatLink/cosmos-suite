//! Spotify's Web API on background threads. The UI hands in jobs and gets events back; it never waits.
//! Loading runs on four threads. Player commands run on one thread of their own, so they stay in order.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::auth::{self, Fail, Tokens};
use crate::http;
use crate::model::*;

/// A list of songs that is loaded page by page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Src { Liked, Playlist(String), Album(String), ArtistSongs(String) }

impl Src {
    pub fn page_size(&self) -> usize { match self { Src::Playlist(_) => 100, Src::ArtistSongs(_) => 10, _ => 50 } }
}

#[derive(Clone, Debug, Default)]
pub struct Found { pub tracks: Vec<Track>, pub albums: Vec<Item>, pub artists: Vec<Item>, pub playlists: Vec<Item> }

pub enum Ev {
    SignedIn,
    SignInFailed(String),
    SignedOut(String),
    Me { id: String, name: String },
    Playlists(Vec<Item>),
    Albums(Vec<Item>),
    Artists(Vec<Item>),
    /// Playlists, albums or artists couldn't be loaded.
    LibraryFailed(String),
    TopArtists(Vec<Item>),
    Recent(Vec<Track>),
    Info(Result<Item, (Kind, String, String)>),
    ArtistAlbums { id: String, offset: usize, total: usize, items: Vec<Item> },
    Page { src: Src, offset: usize, result: Result<(usize, Vec<Option<Track>>), String> },
    Found { token: u64, more: bool, result: Result<Found, String> },
    /// `at`: when the request left; answers older than the last command are dropped.
    State { at: Instant, state: Option<Playback> },
    Devices(Vec<Device>),
    /// `after`: the song Spotify took for the playing one; a moment after a change it is still the old one.
    Queue { after: Option<String>, songs: Vec<Track> },
    /// The user added a song to the queue.
    Queued(Track),
    Saved(Vec<(String, bool)>),
    /// A command failed. `play`: it was the start of a song. `later`: it may well work in a moment.
    Failed { text: String, play: bool, later: bool },
    /// What plays on other devices couldn't be read.
    StateUnknown,
    /// The device on this PC isn't known to Spotify yet, or the device is gone. `play`: it was the start of a song.
    NoDevice { play: bool },
    Token(String),
    PlaylistChanged(String),
    Toast(String),
}

struct Shared {
    /// Held only for a moment: the window asks every frame whether somebody is signed in.
    tokens: Mutex<Option<Tokens>>,
    /// Held while a new access token is fetched, so that only one thread does it.
    refresh: Mutex<()>,
    /// Spotify asked us to wait ("429"): no requests until then.
    quiet: Mutex<Option<Instant>>,
    /// The last request to Spotify. Windows closes connections that aren't used for a while.
    used: Mutex<Instant>,
    out: Sender<Ev>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Seconds that a token for the player on this PC has to last (Spotify's last an hour).
const PLAYER_TOKEN: i64 = 50 * 60;
/// Spotify's "wait" up to so many seconds is waited for, longer ones are reported.
const SHORT_BREAK: u64 = 3;

/// After so long without a request a new connection may be needed. On Wi-Fi that takes 0.1 to 5 seconds.
const COLD: Duration = Duration::from_secs(45);

type Job = Box<dyn FnOnce(&Client) + Send>;

#[derive(Clone)]
pub struct Client(Arc<Shared>);

pub struct Api { client: Client, load: Sender<Job>, command: Sender<Job>, pub rx: Receiver<Ev>, running: Arc<Mutex<HashSet<String>>>, signing_in: Arc<AtomicBool> }

#[derive(Debug)]
pub enum Error { SignedOut, Wait(u64), Status(u32, String), Net(String) }

impl Error {
    /// Not our fault and not for good: worth another try.
    fn passes(&self) -> bool { matches!(self, Error::Net(_) | Error::Wait(_)) || matches!(self, Error::Status(s, _) if *s >= 500) }
    pub fn text(&self) -> String {
        match self {
            Error::SignedOut => "You're signed out.".into(),
            Error::Wait(s) => format!("Spotify asks for a break. Try again in {s} s."),
            Error::Status(403, r) if r == "PREMIUM_REQUIRED" => "Playing needs Spotify Premium.".into(),
            Error::Status(403, r) if r.contains("Restriction") => "Spotify doesn't allow that right now.".into(),
            Error::Status(403, _) => "Spotify didn't allow that. Your Client ID needs Premium and your account on its user list.".into(),
            Error::Status(404, _) => "Spotify doesn't share this with other apps.".into(),
            Error::Status(s, _) if *s >= 500 => "Spotify has a problem right now. Try again.".into(),
            Error::Status(s, _) => format!("Spotify said no (HTTP {s})."),
            Error::Net(e) => format!("Can't reach Spotify: {e}."),
        }
    }
}

impl Client {
    fn send(&self, e: Ev) { let _ = self.0.out.send(e); (self.0.wake)(); }

    fn set_tokens(&self, t: Option<Tokens>) { *self.0.tokens.lock().unwrap() = t; }

    /// An access token that is still valid. `after`: the one that was just refused.
    fn access(&self, after: Option<&str>) -> Result<String, Error> { self.access_for(0, after) }

    /// An access token that is good for at least `secs` seconds.
    fn access_for(&self, secs: i64, after: Option<&str>) -> Result<String, Error> {
        let good = || -> Result<Option<String>, Error> {
            let g = self.0.tokens.lock().unwrap();
            let t = g.as_ref().ok_or(Error::SignedOut)?;
            Ok((t.lasts(secs) && after != Some(t.access.as_str())).then(|| t.access.clone()))
        };
        if let Some(a) = good()? { return Ok(a); }
        let _one = self.0.refresh.lock().unwrap();
        // another thread may have fetched it while this one waited
        if let Some(a) = good()? { return Ok(a); }
        let old = self.0.tokens.lock().unwrap().clone().ok_or(Error::SignedOut)?;
        let r = auth::refresh(&old);
        // signed out (or in again) in the meantime: the answer belongs to nobody any more
        let mut g = self.0.tokens.lock().unwrap();
        if g.as_ref().is_none_or(|t| !t.same_sign_in(&old)) { return Err(Error::SignedOut); }
        match r {
            Ok(n) => { auth::save(&n); let a = n.access.clone(); *g = Some(n); Ok(a) }
            Err(Fail::Denied(why)) => {
                *g = None;
                auth::forget();
                drop(g);
                self.send(Ev::SignedOut(why));
                Err(Error::SignedOut)
            }
            Err(Fail::Later(e)) => Err(Error::Net(e)),
        }
    }

    fn hand_over(&self, t: String) {
        let left = self.0.tokens.lock().unwrap().as_ref().map_or(0, |t| t.minutes_left());
        crate::log::write(&format!("player: got a key for {left} min"));
        self.send(Ev::Token(t));
    }

    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, Error> {
        if let Some(t) = *self.0.quiet.lock().unwrap() && t > Instant::now() { return Err(Error::Wait((t - Instant::now()).as_secs() + 1)); }
        let bytes = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
        let what = path.split('?').next().unwrap_or("");
        let (mut refused, mut waited) = (None, false);
        loop {
            let access = self.access(refused.as_deref())?;
            let mut h = format!("Authorization: Bearer {access}\r\n");
            if !bytes.is_empty() { h += "Content-Type: application/json\r\n"; }
            *self.0.used.lock().unwrap() = Instant::now();
            let r = http::request("api.spotify.com", method, &format!("/v1{path}"), &h, &bytes, 16 << 20).map_err(Error::Net)?;
            match r.status {
                // a short break: wait for it here, so that a command isn't lost
                429 if !waited && r.retry_after.is_some_and(|s| s <= SHORT_BREAK) => {
                    waited = true;
                    std::thread::sleep(Duration::from_secs(r.retry_after.unwrap_or(1).max(1)));
                }
                401 if refused.is_none() => refused = Some(access),
                429 => {
                    let s = r.retry_after.unwrap_or(30).max(1);
                    crate::log::write(&format!("api: asked to wait {s} s"));
                    *self.0.quiet.lock().unwrap() = Some(Instant::now() + Duration::from_secs(s));
                    return Err(Error::Wait(s));
                }
                200..=299 => return Ok(serde_json::from_slice(&r.body).unwrap_or(Value::Null)),
                s => {
                    let v: Value = serde_json::from_slice(&r.body).unwrap_or_default();
                    let reason = v["error"]["reason"].as_str().or(v["error"]["message"].as_str()).unwrap_or("").to_string();
                    crate::log::write(&format!("api: {method} {} -> HTTP {s} {reason}", without_ids(what)));
                    return Err(Error::Status(s, reason));
                }
            }
        }
    }

    fn get(&self, path: &str) -> Result<Value, Error> { self.call("GET", path, None) }

    /// Every page of a library list, at most `max` entries.
    fn all(&self, path: &str, max: usize) -> Result<Vec<Item>, Error> {
        let mut out = Vec::new();
        for offset in (0..max).step_by(50) {
            let v = self.get(&format!("{path}?limit=50&offset={offset}"))?;
            out.extend(items(&v));
            if v["next"].is_null() { break; }
        }
        Ok(out)
    }
}

/// "/playlists/37i9…/items" → "/playlists/*/items": the log says what failed, not what was played.
fn without_ids(p: &str) -> String { p.split('/').map(|s| if s.len() > 18 { "*" } else { s }).collect::<Vec<_>>().join("/") }

fn worker(name: &str, rx: Arc<Mutex<Receiver<Job>>>, c: Client) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(move || loop {
        let job = rx.lock().unwrap().recv();
        match job { Ok(j) => j(&c), Err(_) => return }
    });
}

impl Api {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Api {
        let (out, rx) = channel();
        let client = Client(Arc::new(Shared { tokens: Mutex::new(auth::load()), refresh: Mutex::new(()), quiet: Mutex::new(None), used: Mutex::new(Instant::now() - COLD), out, wake }));
        let (load, lrx) = channel::<Job>();
        let lrx = Arc::new(Mutex::new(lrx));
        for _ in 0..4 { worker("api load", lrx.clone(), client.clone()); }
        let (command, crx) = channel::<Job>();
        worker("api command", Arc::new(Mutex::new(crx)), client.clone());
        Api { client, load, command, rx, running: Default::default(), signing_in: Default::default() }
    }

    pub fn signed_in(&self) -> bool { self.client.0.tokens.lock().unwrap().is_some() }
    pub fn signing_in(&self) -> bool { self.signing_in.load(Ordering::Relaxed) }

    pub fn sign_in(&self, client_id: String) {
        let (c, flag) = (self.client.clone(), self.signing_in.clone());
        flag.store(true, Ordering::Relaxed);
        let _ = std::thread::Builder::new().name("sign-in".into()).spawn(move || {
            let r = auth::sign_in(&client_id);
            // Ok(None): cancelled, or a newer attempt took over and owns the flag now
            if !matches!(r, Ok(None)) { flag.store(false, Ordering::Relaxed); }
            match r {
                Ok(Some(t)) => { c.set_tokens(Some(t)); c.send(Ev::SignedIn); }
                Ok(None) => {}
                Err(e) => { crate::log::write(&format!("sign-in: {e}")); c.send(Ev::SignInFailed(e)); }
            }
        });
    }
    pub fn cancel_sign_in(&self) { auth::cancel(); self.signing_in.store(false, Ordering::Relaxed); }
    pub fn sign_out(&self) { self.client.set_tokens(None); auth::forget(); }

    /// Run a loading job once: the same `key` isn't started again while it's running.
    fn once(&self, key: String, f: impl FnOnce(&Client) + Send + 'static) {
        if !self.running.lock().unwrap().insert(key.clone()) { return; }
        let running = self.running.clone();
        let _ = self.load.send(Box::new(move |c| { f(c); running.lock().unwrap().remove(&key); }));
    }

    /// Somebody is at the window and may tap a song next: have a connection and a key ready, so that the
    /// tap doesn't wait for them. The request carries no sign-in, Spotify only answers "401".
    pub fn warm(&self) {
        if !self.signed_in() { return; }
        {
            let mut used = self.client.0.used.lock().unwrap();
            if used.elapsed() < COLD { return; }
            *used = Instant::now();
        }
        self.once("warm".into(), |c| {
            let _ = http::request("api.spotify.com", "GET", "/v1/me", "", &[], 1 << 16);
            let _ = c.access_for(120, None);
        });
    }

    /// Everything the home page and the side bar show.
    pub fn library(&self) {
        self.once("me".into(), |c| if let Ok(v) = c.get("/me") { c.send(Ev::Me { id: v["id"].as_str().unwrap_or("").into(), name: v["display_name"].as_str().unwrap_or("").into() }); });
        self.playlists();
        self.once("albums".into(), |c| c.send(match c.all("/me/albums", 1000) { Ok(v) => Ev::Albums(v), Err(e) => Ev::LibraryFailed(e.text()) }));
        self.once("top".into(), |c| if let Ok(v) = c.get("/me/top/artists?limit=20&time_range=short_term") { c.send(Ev::TopArtists(items(&v))); });
        self.once("artists".into(), |c| {
            let (mut out, mut after) = (Vec::new(), String::new());
            for _ in 0..20 {
                let v = match c.get(&format!("/me/following?type=artist&limit=50{after}")) { Ok(v) => v, Err(e) => return c.send(Ev::LibraryFailed(e.text())) };
                out.extend(items(&v["artists"]));
                match v["artists"]["cursors"]["after"].as_str() { Some(a) => after = format!("&after={}", http::encode(a)), None => break }
            }
            c.send(Ev::Artists(out));
        });
        self.recent();
    }
    pub fn playlists(&self) { self.once("playlists".into(), |c| match c.all("/me/playlists", 2000) { Ok(v) => c.send(Ev::Playlists(v)), Err(e) => { c.send(Ev::Toast(e.text())); c.send(Ev::LibraryFailed(e.text())); } }); }
    pub fn recent(&self) { self.once("recent".into(), |c| if let Ok(v) = c.get("/me/player/recently-played?limit=50") { c.send(Ev::Recent(recent_tracks(&v))); }); }

    pub fn info(&self, kind: Kind, id: &str) {
        let id = id.to_string();
        self.once(format!("info {id}"), move |c| {
            // a playlist's songs come page by page; only its details are needed here
            let fields = if kind == Kind::Playlist { "?fields=type,id,name,images,owner(id,display_name),collaborative,items(total),tracks(total)" } else { "" };
            let r = c.get(&format!("/{}s/{id}{fields}", kind.word())).map_err(|e| e.text()).and_then(|v| Item::parse(&v).ok_or_else(|| "Spotify sent an answer this version doesn't understand.".into()));
            c.send(Ev::Info(r.map_err(|e| (kind, id, e))));
        });
    }

    pub fn artist_albums(&self, id: &str, offset: usize) {
        let id = id.to_string();
        self.once(format!("albums {id} {offset}"), move |c| {
            if let Ok(v) = c.get(&format!("/artists/{id}/albums?include_groups=album,single&limit=10&offset={offset}")) {
                c.send(Ev::ArtistAlbums { id, offset, total: v["total"].as_u64().unwrap_or(0) as usize, items: items(&v) });
            }
        });
    }

    /// `name`: the artist's name for ArtistSongs, whose songs come from the search.
    pub fn page(&self, src: &Src, offset: usize, album: Option<Item>, name: &str) {
        let n = src.page_size();
        let path = match src {
            Src::Liked => format!("/me/tracks?limit={n}&offset={offset}"),
            Src::Playlist(id) => format!("/playlists/{id}/items?limit={n}&offset={offset}&additional_types=track,episode"),
            Src::Album(id) => format!("/albums/{id}/tracks?limit={n}&offset={offset}"),
            Src::ArtistSongs(_) => format!("/search?type=track&limit={n}&offset={offset}&q={}", http::encode(&format!("artist:\"{name}\""))),
        };
        let src = src.clone();
        self.once(format!("{src:?} {offset}"), move |c| {
            let result = c.get(&path).map(|v| match &src {
                Src::ArtistSongs(id) => {
                    let (_, mut rows) = track_page(&v["tracks"], None);
                    // the search also finds artists with a similar name
                    rows.retain(|t| t.as_ref().is_some_and(|t| t.artists.iter().any(|a| a.id == *id)));
                    (rows.len(), rows)
                }
                _ => track_page(&v, album.as_ref()),
            }).map_err(|e| e.text());
            c.send(Ev::Page { src, offset, result });
        });
    }

    pub fn search(&self, token: u64, q: &str, offset: usize) {
        let more = offset > 0;
        let path = format!("/search?type={}&limit=10&offset={offset}&q={}", if more { "track" } else { "track,album,artist,playlist" }, http::encode(q));
        self.once(format!("search {token} {offset}"), move |c| {
            let result = c.get(&path).map(|v| Found {
                tracks: track_page(&v["tracks"], None).1.into_iter().flatten().collect(),
                albums: items(&v["albums"]), artists: items(&v["artists"]), playlists: items(&v["playlists"]),
            }).map_err(|e| e.text());
            c.send(Ev::Found { token, more, result });
        });
    }

    pub fn state(&self) {
        self.once("state".into(), |c| { let at = Instant::now(); match c.get("/me/player?additional_types=track,episode") {
            Ok(v) => c.send(Ev::State { at, state: v.is_object().then(|| Playback::from_api(&v)) }),
            Err(_) => c.send(Ev::StateUnknown),
        } });
    }
    pub fn devices(&self) { self.once("devices".into(), |c| if let Ok(v) = c.get("/me/player/devices") { c.send(Ev::Devices(v["devices"].as_array().into_iter().flatten().filter_map(Device::parse).collect())); }); }
    pub fn queue(&self) {
        self.once("queue".into(), fetch_queue);
    }
    /// The queue once Spotify has worked through a command that changes it.
    pub fn queue_soon(&self) {
        let api = self.client.clone();
        self.once("queue soon".into(), move |_| {
            std::thread::sleep(Duration::from_millis(900));
            fetch_queue(&api);
        });
    }
    pub fn check_saved(&self, uri: &str) {
        let uri = uri.to_string();
        self.once(format!("saved {uri}"), move |c| if let Ok(v) = c.get(&format!("/me/library/contains?uris={}", http::encode(&uri)))
            && let Some(b) = v[0].as_bool() { c.send(Ev::Saved(vec![(uri, b)])); });
    }
    /// For the player on this PC. It asks when it connects and shortly before its token runs out, and it stops
    /// playing when it gets one that doesn't last: so it always gets a new one. `refused`: what it couldn't use.
    pub fn token(&self, refused: Option<String>) {
        let _ = self.load.send(Box::new(move |c| {
            for wait in [1, 2, 4, 8, 15, 0] {
                match c.access_for(PLAYER_TOKEN, refused.as_deref()) {
                    Ok(t) => return c.hand_over(t),
                    Err(Error::SignedOut) => return,
                    Err(e) if wait == 0 => {
                        crate::log::write(&format!("player: no new key for it: {}", e.text()));
                        // the old one is better than none
                        if let Ok(t) = c.access(refused.as_deref()) { c.hand_over(t); }
                    }
                    Err(_) => std::thread::sleep(Duration::from_secs(wait)),
                }
            }
        }));
    }

    // ---------------------------------------------------------------- commands (in order)

    fn command(&self, f: impl FnOnce(&Client) + Send + 'static) { let _ = self.command.send(Box::new(f)); }

    fn player(&self, method: &'static str, path: String, body: Option<Value>) {
        self.command(move |c| match c.call(method, &path, body) {
            Ok(_) => {}
            Err(Error::Status(404, _)) => c.send(Ev::NoDevice { play: false }),
            Err(e) => c.send(Ev::Failed { text: e.text(), play: false, later: false }),
        });
    }

    /// `fresh`: the device on this PC has only just signed in, so Spotify may need a moment to know it.
    pub fn play(&self, device: Option<&str>, what: Play, pos_ms: u32, fresh: bool) {
        let path = with_device("/me/player/play", device);
        let (mut body, mut fallback) = (what.body(), what.fallback());
        if let (Some(b), true) = (&mut body, pos_ms > 0) { b["position_ms"] = json!(pos_ms); }
        self.command(move |c| {
            let start = Instant::now();
            for wait in [400, 800, 1600, 0] {
                let mut r = c.call("PUT", &path, body.clone());
                // refused because of what should be played, not because of the device
                if matches!(&r, Err(Error::Status(400 | 404, why)) if !why.to_lowercase().contains("device"))
                    && let Some(f) = fallback.take() { body = Some(f); r = c.call("PUT", &path, body.clone()); }
                match r {
                    Ok(_) => return crate::log::write(&format!("song change: Spotify took the order after {} ms", start.elapsed().as_millis())),
                    Err(Error::Status(404, _)) if fresh && wait > 0 => std::thread::sleep(Duration::from_millis(wait)),
                    Err(Error::Status(404, _)) => return c.send(Ev::NoDevice { play: true }),
                    Err(e) => return c.send(Ev::Failed { text: e.text(), play: true, later: e.passes() }),
                }
            }
        });
    }
    pub fn pause(&self) { self.player("PUT", "/me/player/pause".into(), None); }
    pub fn next(&self) { self.player("POST", "/me/player/next".into(), None); }
    pub fn prev(&self) { self.player("POST", "/me/player/previous".into(), None); }
    pub fn seek(&self, ms: u32) { self.player("PUT", format!("/me/player/seek?position_ms={ms}"), None); }
    pub fn volume(&self, pct: u8) { self.player("PUT", format!("/me/player/volume?volume_percent={pct}"), None); }
    pub fn shuffle(&self, on: bool, device: Option<&str>) { self.player("PUT", with_device(&format!("/me/player/shuffle?state={on}"), device), None); }
    pub fn repeat(&self, r: Repeat, device: Option<&str>) { self.player("PUT", with_device(&format!("/me/player/repeat?state={}", r.api()), device), None); }
    pub fn transfer(&self, id: &str, play: bool) { self.player("PUT", "/me/player".into(), Some(json!({"device_ids": [id], "play": play}))); }

    pub fn enqueue(&self, t: &Track) {
        let t = t.clone();
        self.command(move |c| match c.call("POST", &format!("/me/player/queue?uri={}", http::encode(&t.uri)), None) {
            Ok(_) => { c.send(Ev::Toast(format!("“{}” is in the queue", t.name))); c.send(Ev::Queued(t)); }
            Err(Error::Status(404, _)) => c.send(Ev::Toast("Play something first, then add to the queue.".into())),
            Err(e) => c.send(Ev::Toast(e.text())),
        });
    }

    /// After the player was started anew: put back the songs the user had added, if Spotify forgot them.
    pub fn requeue(&self, uris: Vec<String>) {
        if uris.is_empty() { return; }
        // not on the command thread: a song tapped meanwhile must not wait
        self.once("requeue".into(), move |c| {
            std::thread::sleep(Duration::from_millis(2500));
            let Ok(v) = c.get("/me/player/queue") else { return };
            let there = queue_songs(&v);
            for u in uris.iter().filter(|u| !there.iter().any(|t| t.uri == **u)) {
                if c.call("POST", &format!("/me/player/queue?uri={}", http::encode(u)), None).is_err() { return; }
            }
            fetch_queue(c);
        });
    }

    /// Save to or remove from the library (songs, albums, artists, playlists).
    pub fn save(&self, uri: &str, on: bool, done: &'static str) {
        let uri = uri.to_string();
        self.command(move |c| match c.call(if on { "PUT" } else { "DELETE" }, &format!("/me/library?uris={}", http::encode(&uri)), None) {
            Ok(_) => { c.send(Ev::Saved(vec![(uri, on)])); c.send(Ev::Toast(done.into())); }
            Err(e) => { c.send(Ev::Saved(vec![(uri, !on)])); c.send(Ev::Toast(e.text())); }
        });
    }

    pub fn add_to_playlist(&self, id: &str, name: &str, uri: &str) {
        let (id, name, uri) = (id.to_string(), name.to_string(), uri.to_string());
        self.command(move |c| match c.call("POST", &format!("/playlists/{id}/items"), Some(json!({"uris": [uri]}))) {
            Ok(_) => { c.send(Ev::Toast(format!("Added to {name}"))); c.send(Ev::PlaylistChanged(id)); }
            Err(e) => c.send(Ev::Toast(e.text())),
        });
    }
    pub fn remove_from_playlist(&self, id: &str, uri: &str) {
        let (id, uri) = (id.to_string(), uri.to_string());
        self.command(move |c| match c.call("DELETE", &format!("/playlists/{id}/items"), Some(json!({"items": [{"uri": uri}]}))) {
            Ok(_) => { c.send(Ev::Toast("Removed from the playlist".into())); c.send(Ev::PlaylistChanged(id)); }
            Err(e) => c.send(Ev::Toast(e.text())),
        });
    }
    /// A new private playlist, with one song in it if `uri` is given.
    pub fn create_playlist(&self, name: &str, uri: Option<String>) {
        let name = name.to_string();
        self.command(move |c| {
            let r = c.call("POST", "/me/playlists", Some(json!({"name": name, "public": false}))).and_then(|v| match (&uri, v["id"].as_str()) {
                (Some(u), Some(id)) => c.call("POST", &format!("/playlists/{id}/items"), Some(json!({"uris": [u]}))),
                _ => Ok(v),
            });
            match r { Ok(_) => { c.send(Ev::Toast(format!("Created {name}"))); c.send(Ev::PlaylistChanged(String::new())); } Err(e) => c.send(Ev::Toast(e.text())) }
        });
    }
}

fn queue_songs(v: &Value) -> Vec<Track> { v["queue"].as_array().into_iter().flatten().filter_map(|t| Track::parse(t, None)).collect() }

fn fetch_queue(c: &Client) {
    let Ok(v) = c.get("/me/player/queue") else { return };
    c.send(Ev::Queue { after: v["currently_playing"]["uri"].as_str().map(str::to_string), songs: queue_songs(&v) });
}

fn with_device(path: &str, device: Option<&str>) -> String {
    match device { Some(d) => format!("{path}{}device_id={}", if path.contains('?') { '&' } else { '?' }, http::encode(d)), None => path.into() }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Start { Begin, At(usize), Song(String) }

/// What to start.
#[derive(Clone, Debug, PartialEq)]
pub enum Play {
    Resume,
    /// A playlist, album or artist, from a certain place on.
    Context { uri: String, from: Start },
    /// Songs without a list of their own (search).
    Songs { uris: Vec<String>, from: usize },
    /// Liked Songs. Spotify plays them as a list under an address it doesn't document; if that is refused,
    /// the songs that are loaded are played instead.
    Liked { user: String, from: Option<String>, loaded: Vec<String> },
    /// On to a song that comes later in the queue: stay in its list, or play the rest of the queue if the
    /// song isn't in that list.
    Later { context: String, rest: Vec<String> },
}

impl Play {
    fn body(&self) -> Option<Value> {
        match self {
            Play::Resume => None,
            Play::Context { uri, from: Start::Song(t) } => Some(json!({"context_uri": uri, "offset": {"uri": t}})),
            Play::Context { uri, from: Start::At(n) } => Some(json!({"context_uri": uri, "offset": {"position": n}})),
            Play::Context { uri, from: Start::Begin } => Some(json!({"context_uri": uri})),
            Play::Songs { uris, from } => Some(json!({"uris": uris, "offset": {"position": from}})),
            Play::Later { context, rest } => Some(json!({"context_uri": context, "offset": {"uri": rest.first()}})),
            Play::Liked { user, from, .. } => Play::Context { uri: format!("spotify:user:{user}:collection"), from: from.clone().map_or(Start::Begin, Start::Song) }.body(),
        }
    }

    fn fallback(&self) -> Option<Value> {
        if let Play::Later { rest, .. } = self { return Some(json!({ "uris": rest })); }
        // an artist, for example, can't be started at a certain song
        if let Play::Context { from: Start::Song(t), .. } = self { return Some(json!({ "uris": [t] })); }
        let Play::Liked { from, loaded, .. } = self else { return None };
        let at = from.as_ref().and_then(|f| loaded.iter().position(|u| u == f)).unwrap_or(0);
        let uris: Vec<String> = loaded.iter().skip(at).take(100).cloned().collect();
        (!uris.is_empty()).then(|| json!({ "uris": uris }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn liked_falls_back_to_loaded_songs() {
        let p = Play::Liked { user: "u".into(), from: Some("b".into()), loaded: vec!["a".into(), "b".into(), "c".into()] };
        assert_eq!(p.body(), Some(json!({"context_uri":"spotify:user:u:collection","offset":{"uri":"b"}})));
        assert_eq!(p.fallback(), Some(json!({"uris":["b","c"]})));
    }
    #[test] fn later_songs() {
        let p = Play::Later { context: "c".into(), rest: vec!["a".into(), "b".into()] };
        assert_eq!(p.body(), Some(json!({"context_uri":"c","offset":{"uri":"a"}})));
        assert_eq!(p.fallback(), Some(json!({"uris":["a","b"]})));
    }
    #[test] fn log_has_no_ids() { assert_eq!(without_ids("/playlists/37i9dQZF1DXcBWIGoYBM5M/items"), "/playlists/*/items"); }
    #[test] fn device_paths() {
        assert_eq!(with_device("/a", Some("x")), "/a?device_id=x");
        assert_eq!(with_device("/a?b=1", Some("x")), "/a?b=1&device_id=x");
    }
    #[test] fn play_bodies() {
        assert_eq!(Play::Resume.body(), None);
        assert_eq!(Play::Context { uri: "c".into(), from: Start::Song("t".into()) }.body(), Some(json!({"context_uri":"c","offset":{"uri":"t"}})));
    }
}
