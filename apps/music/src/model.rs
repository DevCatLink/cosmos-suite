//! What Spotify's Web API and player send, reduced to what the app shows. Every parser accepts missing
//! fields: the API dropped and renamed several in 2026 (playlist "tracks" became "items", "track" became "item").

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Named { pub id: String, pub name: String }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub uri: String,
    pub name: String,
    pub artists: Vec<Named>,
    pub album: Named,
    pub ms: u32,
    pub explicit: bool,
    pub covers: Covers,
    pub playable: bool,
}

/// Cover addresses by width, largest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Covers(pub Vec<(u32, String)>);

impl Covers {
    pub fn parse(v: &Value) -> Covers {
        let mut c: Vec<(u32, String)> = v.as_array().into_iter().flatten()
            .filter_map(|i| Some((i["width"].as_u64().unwrap_or(300) as u32, i["url"].as_str().filter(|u| u.starts_with("https://"))?.to_string()))).collect();
        c.sort_by(|a, b| b.0.cmp(&a.0));
        Covers(c)
    }
    /// The smallest picture that is at least `px` wide, or the largest there is.
    pub fn pick(&self, px: f32) -> Option<&str> {
        self.0.iter().rev().find(|c| c.0 as f32 >= px * 0.9).or(self.0.first()).map(|c| c.1.as_str())
    }
}

impl Track {
    /// Files from the user's own computer have no page on Spotify and can't be started through the API.
    pub fn is_local(&self) -> bool { self.uri.starts_with("spotify:local") }
    pub fn artist_line(&self) -> String { join_names(&self.artists) }

    /// A track or podcast episode from the Web API. `album`: for album pages, whose tracks don't repeat it.
    pub fn parse(v: &Value, album: Option<&Item>) -> Option<Track> {
        let uri = v["uri"].as_str()?.to_string();
        let show = &v["show"];
        let (al, covers) = match album {
            Some(a) => (Named { id: a.id.clone(), name: a.name.clone() }, a.covers.clone()),
            None if v["album"].is_object() => (named(&v["album"]), Covers::parse(&v["album"]["images"])),
            None => (named(show), Covers::parse(if v["images"].is_array() { &v["images"] } else { &show["images"] })),
        };
        let mut artists = artists(&v["artists"]);
        if artists.is_empty() && let Some(n) = show["name"].as_str() { artists.push(Named { id: String::new(), name: n.into() }); }
        Some(Track {
            uri, name: text(&v["name"]), artists, album: al, covers,
            ms: v["duration_ms"].as_u64().unwrap_or(0) as u32,
            explicit: v["explicit"].as_bool().unwrap_or(false),
            playable: v["is_playable"].as_bool().unwrap_or(true) && v["restrictions"].is_null(),
        })
    }
}

pub fn join_names(a: &[Named]) -> String { a.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ") }

fn named(v: &Value) -> Named {
    let id = v["id"].as_str().or_else(|| v["uri"].as_str().and_then(|u| u.rsplit(':').next())).unwrap_or("").to_string();
    Named { id, name: text(&v["name"]) }
}
fn artists(v: &Value) -> Vec<Named> { v.as_array().into_iter().flatten().map(named).filter(|a| !a.name.is_empty()).collect() }

/// A name to show; also notes scripts that need another font (fonts.rs).
fn text(v: &Value) -> String { let s = v.as_str().unwrap_or("").to_string(); crate::fonts::note(&s); s }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind { Playlist, Album, Artist }

impl Kind {
    pub fn word(self) -> &'static str { match self { Kind::Playlist => "playlist", Kind::Album => "album", Kind::Artist => "artist" } }
}

/// A playlist, album or artist: something with a cover and a page of its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub sub: String,
    pub covers: Covers,
    /// Playlist: owner's user id. Decides whether songs can be added or removed.
    pub owner: String,
    pub collaborative: bool,
    pub artists: Vec<Named>,
    pub total: Option<u32>,
}

impl Item {
    pub fn uri(&self) -> String { format!("spotify:{}:{}", self.kind.word(), self.id) }
    pub fn parse(v: &Value) -> Option<Item> {
        let kind = match v["type"].as_str()? { "playlist" => Kind::Playlist, "album" => Kind::Album, "artist" => Kind::Artist, _ => return None };
        let artists = if kind == Kind::Album { artists(&v["artists"]) } else { Vec::new() };
        let total = v["items"]["total"].as_u64().or(v["tracks"]["total"].as_u64()).or(v["total_tracks"].as_u64()).map(|n| n as u32);
        let sub = match kind {
            Kind::Playlist => { let o = text(&v["owner"]["display_name"]); if o.is_empty() { "Playlist".into() } else { o } }
            Kind::Album => {
                let year = v["release_date"].as_str().and_then(|d| d.get(..4)).unwrap_or("");
                let who = join_names(&artists);
                if year.is_empty() { who } else if who.is_empty() { year.into() } else { format!("{who} · {year}") }
            }
            Kind::Artist => "Artist".into(),
        };
        Some(Item {
            kind, id: v["id"].as_str()?.to_string(), name: text(&v["name"]), sub, covers: Covers::parse(&v["images"]),
            owner: v["owner"]["id"].as_str().unwrap_or("").into(), collaborative: v["collaborative"].as_bool().unwrap_or(false), artists, total,
        })
    }
}

/// `{"items":[…]}` → playlists, albums or artists. Saved albums are wrapped in `{"album":{…}}`.
pub fn items(v: &Value) -> Vec<Item> {
    v["items"].as_array().into_iter().flatten().filter_map(|i| Item::parse(if i["album"].is_object() && i["type"].is_null() { &i["album"] } else { i })).collect()
}

/// One page of songs. Entries that are gone from Spotify stay as None, so positions keep matching.
pub fn track_page(v: &Value, album: Option<&Item>) -> (usize, Vec<Option<Track>>) {
    let rows = v["items"].as_array().into_iter().flatten().map(|i| {
        let t = if i["item"].is_object() { &i["item"] } else if i["track"].is_object() { &i["track"] } else { i };
        Track::parse(t, album)
    }).collect::<Vec<_>>();
    (v["total"].as_u64().unwrap_or(rows.len() as u64) as usize, rows)
}

/// The albums and playlists played last, without repeats (from the songs' albums, newest first).
pub fn recent_tracks(v: &Value) -> Vec<Track> {
    let mut out: Vec<Track> = Vec::new();
    for i in v["items"].as_array().into_iter().flatten() {
        if let Some(t) = Track::parse(&i["track"], None) && !out.iter().any(|o| o.uri == t.uri) { out.push(t); }
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device { pub id: String, pub name: String, pub kind: String, pub active: bool, pub volume: Option<u8>, pub restricted: bool }

impl Device {
    pub fn parse(v: &Value) -> Option<Device> {
        Some(Device {
            id: v["id"].as_str().unwrap_or("").into(), name: v["name"].as_str()?.into(), kind: v["type"].as_str().unwrap_or("").into(),
            active: v["is_active"].as_bool().unwrap_or(false),
            volume: v["volume_percent"].as_u64().filter(|_| v["supports_volume"].as_bool().unwrap_or(true)).map(|n| n.min(100) as u8),
            restricted: v["is_restricted"].as_bool().unwrap_or(false),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat { #[default] Off, All, One }

impl Repeat {
    pub fn next(self) -> Repeat { match self { Repeat::Off => Repeat::All, Repeat::All => Repeat::One, Repeat::One => Repeat::Off } }
    pub fn api(self) -> &'static str { match self { Repeat::Off => "off", Repeat::All => "context", Repeat::One => "track" } }
}

/// What is playing, from the Web API (another device) or from the player on this PC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    pub track: Option<Track>,
    pub playing: bool,
    pub pos_ms: u32,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub context: Option<String>,
    pub device: Option<Device>,
    /// Actions Spotify doesn't allow right now ("skipping_prev", "seeking", …).
    pub blocked: Vec<String>,
    /// What comes after this song, as far as the player on this PC knows.
    pub next: Vec<Track>,
}

impl Playback {
    pub fn allows(&self, action: &str) -> bool { !self.blocked.iter().any(|b| b == action) }

    /// GET /me/player
    pub fn from_api(v: &Value) -> Playback {
        Playback {
            track: Track::parse(&v["item"], None),
            playing: v["is_playing"].as_bool().unwrap_or(false),
            pos_ms: v["progress_ms"].as_u64().unwrap_or(0) as u32,
            shuffle: v["shuffle_state"].as_bool().unwrap_or(false),
            repeat: match v["repeat_state"].as_str() { Some("context") => Repeat::All, Some("track") => Repeat::One, _ => Repeat::Off },
            context: v["context"]["uri"].as_str().map(str::to_string),
            device: Device::parse(&v["device"]),
            blocked: blocked(&v["actions"]["disallows"]),
            next: Vec::new(),
        }
    }

    /// `player_state_changed` of the Web Playback SDK. None = playback moved to another device.
    pub fn from_sdk(v: &Value) -> Option<Playback> {
        let t = &v["track_window"]["current_track"];
        if !v.is_object() || !t.is_object() { return None; }
        let mut track = Track::parse(t, None)?;
        if track.ms == 0 { track.ms = v["duration"].as_u64().unwrap_or(0) as u32; }
        track.playable = true;
        Some(Playback {
            track: Some(track),
            playing: !v["paused"].as_bool().unwrap_or(true),
            pos_ms: v["position"].as_f64().unwrap_or(0.0).max(0.0) as u32,
            shuffle: v["shuffle"].as_bool().unwrap_or(false),
            repeat: match v["repeat_mode"].as_u64() { Some(1) => Repeat::All, Some(2) => Repeat::One, _ => Repeat::Off },
            context: v["context"]["uri"].as_str().map(str::to_string),
            device: None,
            blocked: blocked(&v["disallows"]),
            next: v["track_window"]["next_tracks"].as_array().into_iter().flatten().filter_map(|t| Track::parse(t, None)).collect(),
        })
    }
}

fn blocked(v: &Value) -> Vec<String> { v.as_object().into_iter().flatten().filter(|(_, b)| b.as_bool() == Some(true)).map(|(k, _)| k.clone()).collect() }

/// "https://open.spotify.com/intl-de/album/ID?si=…" or "spotify:album:ID" → ("album", "ID").
pub fn parse_link(s: &str) -> Option<(String, String)> {
    let s = s.trim();
    let parts: Vec<&str> = if let Some(r) = s.strip_prefix("https://open.spotify.com/") {
        r.split(['?', '#']).next()?.split('/').filter(|p| !p.is_empty() && !p.starts_with("intl-")).collect()
    } else { s.strip_prefix("spotify:")?.split(':').collect() };
    let [kind, id] = parts[..] else { return None };
    (matches!(kind, "album" | "playlist" | "artist" | "track") && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| (kind.into(), id.into()))
}

/// spotify:album:ID → https://open.spotify.com/album/ID
pub fn web_link(uri: &str) -> String { format!("https://open.spotify.com/{}", uri.trim_start_matches("spotify:").replace(':', "/")) }

pub fn clock(ms: u32) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test] fn links() {
        assert_eq!(parse_link("https://open.spotify.com/intl-de/album/4aawyAB9vmqN3uQ7FjRGTy?si=x"), Some(("album".into(), "4aawyAB9vmqN3uQ7FjRGTy".into())));
        assert_eq!(parse_link("spotify:playlist:37i9"), Some(("playlist".into(), "37i9".into())));
        assert_eq!(parse_link("spotify:track:a/../b"), None);
        assert_eq!(parse_link("hello"), None);
        assert_eq!(web_link("spotify:album:abc"), "https://open.spotify.com/album/abc");
    }
    #[test] fn playlist_rows_in_both_shapes() {
        let t = json!({"uri":"spotify:track:1","name":"A","duration_ms":1000,"artists":[{"id":"x","name":"X"}],"album":{"id":"al","name":"Al","images":[{"url":"https://i/64","width":64},{"url":"https://i/640","width":640}]}});
        for key in ["item", "track"] {
            let (total, rows) = track_page(&json!({"total":3,"items":[{key: t}, {key: null}]}), None);
            assert_eq!((total, rows.len()), (3, 2));
            let a = rows[0].as_ref().unwrap();
            assert_eq!((a.artist_line().as_str(), a.album.id.as_str()), ("X", "al"));
            assert_eq!(a.covers.pick(50.0), Some("https://i/64"));
            assert_eq!(a.covers.pick(200.0), Some("https://i/640"));
            assert!(rows[1].is_none());
        }
    }
    #[test] fn playlist_total_old_and_new() {
        assert_eq!(Item::parse(&json!({"type":"playlist","id":"p","name":"P","items":{"total":7}})).unwrap().total, Some(7));
        assert_eq!(Item::parse(&json!({"type":"playlist","id":"p","name":"P","tracks":{"total":8}})).unwrap().total, Some(8));
    }
    #[test] fn sdk_state() {
        let s = json!({"paused":false,"position":1234.6,"duration":5000,"shuffle":true,"repeat_mode":2,"context":{"uri":"spotify:album:a"},"disallows":{"skipping_prev":true,"seeking":false},
            "track_window":{"current_track":{"uri":"spotify:track:t","name":"T","artists":[{"name":"N","uri":"spotify:artist:nn"}],"album":{"name":"L","uri":"spotify:album:a","images":[]}}}});
        let p = Playback::from_sdk(&s).unwrap();
        assert!(p.playing && p.shuffle && p.repeat == Repeat::One && !p.allows("skipping_prev") && p.allows("seeking"));
        let t = p.track.unwrap();
        assert_eq!((t.ms, t.artists[0].id.as_str(), t.album.id.as_str()), (5000, "nn", "a"));
        assert_eq!(Playback::from_sdk(&Value::Null), None);
    }
    #[test] fn wrapped_albums() {
        let v = json!({"items":[{"added_at":"x","album":{"type":"album","id":"1","name":"N","release_date":"2020-01-01","artists":[{"id":"a","name":"A"}]}}]});
        assert_eq!(items(&v)[0].sub, "A · 2020");
    }
    #[test] fn times() { assert_eq!(clock(61_000), "1:01"); assert_eq!(clock(3_661_000), "1:01:01"); }
}
