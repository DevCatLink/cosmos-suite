//! Protocol messages. Each is one JSON header object tagged by `"t"`.
//! Messages with a binary payload carry its size in `len` (see [`Msg::payload_len`]).
//! Unknown types decode to [`Msg::Unknown`] so older apps ignore newer messages instead of failing.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    // ---- pairing (first message on a connection from an unpaired phone)
    PairReq { id: String, name: String, #[serde(default)] model: String, proof: String },
    PairOk { id: String, name: String, proof: String },
    PairFail { reason: String },
    /// The sender removed the trust; the receiver should forget it too.
    Unpair,

    // ---- session
    Hello {
        name: String,
        #[serde(default)] model: String,
        #[serde(default, skip_serializing_if = "Option::is_none")] battery: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")] charging: Option<bool>,
        #[serde(default)] app_v: String,
    },
    Ping,
    Pong,
    Error { msg: String },

    // ---- clipboard (opt-in on each side)
    Clip { text: String },
    ClipImg { mime: String, len: u64 },

    // ---- files
    FileOffer { id: String, name: String, size: u64, #[serde(default)] mime: String },
    FileAccept { id: String, offset: u64 },
    FileReject { id: String, #[serde(default, skip_serializing_if = "Option::is_none")] reason: Option<String> },
    FileData { id: String, offset: u64, len: u64 },
    FileDone { id: String, sha256: String },
    FileOk { id: String },
    FileCancel { id: String },

    // ---- links
    Url { href: String },

    // ---- notifications (phone -> laptop; actions back)
    Notif {
        key: String,
        app: String,
        title: String,
        #[serde(default)] text: String,
        /// Size of the PNG icon payload that follows the header, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")] len: Option<u64>,
        #[serde(default)] actions: Vec<NotifActionDef>,
        #[serde(default, skip_serializing_if = "Option::is_none")] when_ms: Option<i64>,
        /// Android Notification.category, e.g. "call" (shown as a live activity), "msg", "alarm".
        #[serde(default, skip_serializing_if = "Option::is_none")] category: Option<String>,
        /// Cosmos Link 1.4+: the app's package, its icon (sent once as `app_icon`, see there) and
        /// the notification's accent colour (0xAARRGGBB, Notification.color) for the chip tint.
        #[serde(default, skip_serializing_if = "Option::is_none")] pkg: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] icon_key: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] color: Option<u32>,
    },
    NotifAction { key: String, action: String, #[serde(default, skip_serializing_if = "Option::is_none")] reply_text: Option<String> },
    NotifDismiss { key: String },

    // ---- phone status
    Battery { percent: u8, charging: bool },
    /// Ring the phone; `stop: true` silences it again (laptop's Now Bar "Stop").
    FindPhone { #[serde(default, skip_serializing_if = "std::ops::Not::not")] stop: bool },
    Media {
        #[serde(default)] title: String,
        #[serde(default)] artist: String,
        playing: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")] app: Option<String>,
        // ---- Cosmos Link 1.4+ (older apps send/ignore none of these)
        #[serde(default, skip_serializing_if = "String::is_empty")] album: String,
        /// Position when sent and the track length (ms); the laptop advances it while playing.
        #[serde(default, skip_serializing_if = "Option::is_none")] pos_ms: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")] dur_ms: Option<i64>,
        /// The player's own buttons from its media session (Spotify's heart, "Start radio" …);
        /// pressed with `media_action`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")] actions: Vec<NotifActionDef>,
        /// The cover (JPEG, at most 256 px) follows as a payload of `len` bytes, only when it
        /// changed; `art_id` names the cover in effect (unchanged id = keep the one you have).
        #[serde(default, skip_serializing_if = "Option::is_none")] len: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")] art_id: Option<String>,
        /// The player's app label ("Spotify") and its icon key (see `app_icon`).
        #[serde(default, skip_serializing_if = "Option::is_none")] label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")] icon_key: Option<String>,
    },
    MediaCmd { cmd: MediaCmd },
    /// Laptop -> phone (1.4+): press one of the player's own buttons (`media.actions[].id`).
    MediaAction { action: String },
    /// Laptop -> phone (1.4+): seek to a position (ms).
    MediaSeek { pos_ms: i64 },
    /// Phone -> laptop (1.4+): an app's launcher icon as a 96×96 PNG payload of `len` bytes, sent
    /// once per `key` (package + version + hash); notifications and media refer to it by key.
    AppIcon { key: String, pkg: String, #[serde(default)] label: String, len: u64 },
    /// Laptop -> phone (1.4+): send these icons (keys the laptop has no cached copy of).
    AppIconReq { keys: Vec<String> },

    // ---- laptop folders shared to the phone (read-only)
    Browse { path: String },
    Listing { path: String, entries: Vec<Entry> },
    /// Ask for a file; the answer is a normal `file_offer`.
    Get { path: String },

    // ---- calendar (the phone's synced calendars: Samsung account, Google, Exchange …)
    CalSync { #[serde(default, skip_serializing_if = "Option::is_none")] since_ms: Option<i64> },
    CalData { calendars: Vec<Calendar>, events: Vec<Event>, #[serde(default)] deleted: Vec<String> },
    CalChanged,
    CalCreate { req: String, event: Event },
    CalUpdate { req: String, event: Event },
    CalDelete { req: String, id: String },
    CalAck { req: String, #[serde(default)] id: String, ok: bool, #[serde(default, skip_serializing_if = "Option::is_none")] error: Option<String> },

    // ---- Cosmos Relay: relay-server store-and-forward (galaxy_relay crate). Keys only; the files
    // themselves go through the relay server, end-to-end encrypted. Older apps ignore these.
    /// Laptop -> phone: the relay server is set up; here is how to reach it and the laptop's relay key.
    RelayOffer {
        /// Laptop's relay device id (32 hex).
        laptop_id: String,
        /// Laptop's X25519 public key (base64url).
        laptop_pk: String,
        #[serde(default)] laptop_name: String,
        /// Public base URL ("https://relay.example.org").
        #[serde(default)] url: String,
        /// LAN listener "ip:port" and its certificate's SHA-256 (pinned).
        #[serde(default)] lan: String,
        #[serde(default)] lan_fp: String,
    },
    /// Phone -> laptop: the phone's relay identity. The token itself stays on the phone; the
    /// laptop registers only its SHA-256 on the server (over SSH).
    RelayKeys { id: String, pk: String, token_sha256: String },
    /// Laptop -> phone: result of registering the phone (sent after `relay_keys`).
    RelayReady { ok: bool, #[serde(default, skip_serializing_if = "Option::is_none")] error: Option<String> },
    /// Laptop -> phone: the relay server was turned off on the laptop; forget the relay settings.
    RelayOff,

    /// Any message type this build doesn't know.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifActionDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub reply: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaCmd { Play, Pause, Next, Prev }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub mtime_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calendar {
    pub id: String,
    pub name: String,
    #[serde(default)] pub account: String,
    #[serde(default)] pub account_type: String,
    /// 0xAARRGGBB as Android reports it.
    #[serde(default)] pub color: u32,
    #[serde(default)] pub writable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Event {
    /// Empty in `cal_create` (the phone assigns it and returns it in `cal_ack`).
    #[serde(default)] pub id: String,
    pub cal_id: String,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    #[serde(default)] pub all_day: bool,
    #[serde(default)] pub location: String,
    #[serde(default)] pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub rrule: Option<String>,
    #[serde(default)] pub reminders_min: Vec<i32>,
    #[serde(default)] pub updated_ms: i64,
}

impl Msg {
    /// Size of the binary payload that follows this header (0 = none).
    pub fn payload_len(&self) -> u64 {
        match self {
            Msg::ClipImg { len, .. } | Msg::FileData { len, .. } => *len,
            Msg::Notif { len, .. } | Msg::Media { len, .. } => len.unwrap_or(0),
            Msg::AppIcon { len, .. } => *len,
            _ => 0,
        }
    }

    /// The `t` tag, for logs and IPC topic routing.
    pub fn kind(&self) -> &'static str {
        match self {
            Msg::PairReq { .. } => "pair_req", Msg::PairOk { .. } => "pair_ok", Msg::PairFail { .. } => "pair_fail",
            Msg::Unpair => "unpair", Msg::Hello { .. } => "hello", Msg::Ping => "ping", Msg::Pong => "pong",
            Msg::Error { .. } => "error", Msg::Clip { .. } => "clip", Msg::ClipImg { .. } => "clip_img",
            Msg::FileOffer { .. } => "file_offer", Msg::FileAccept { .. } => "file_accept", Msg::FileReject { .. } => "file_reject",
            Msg::FileData { .. } => "file_data", Msg::FileDone { .. } => "file_done", Msg::FileOk { .. } => "file_ok",
            Msg::FileCancel { .. } => "file_cancel", Msg::Url { .. } => "url", Msg::Notif { .. } => "notif",
            Msg::NotifAction { .. } => "notif_action", Msg::NotifDismiss { .. } => "notif_dismiss",
            Msg::Battery { .. } => "battery", Msg::FindPhone { .. } => "find_phone", Msg::Media { .. } => "media",
            Msg::MediaCmd { .. } => "media_cmd", Msg::MediaAction { .. } => "media_action", Msg::MediaSeek { .. } => "media_seek",
            Msg::AppIcon { .. } => "app_icon", Msg::AppIconReq { .. } => "app_icon_req", Msg::Browse { .. } => "browse", Msg::Listing { .. } => "listing",
            Msg::Get { .. } => "get", Msg::CalSync { .. } => "cal_sync", Msg::CalData { .. } => "cal_data",
            Msg::CalChanged => "cal_changed", Msg::CalCreate { .. } => "cal_create", Msg::CalUpdate { .. } => "cal_update",
            Msg::CalDelete { .. } => "cal_delete", Msg::CalAck { .. } => "cal_ack",
            Msg::RelayOffer { .. } => "relay_offer", Msg::RelayKeys { .. } => "relay_keys", Msg::RelayReady { .. } => "relay_ready",
            Msg::RelayOff => "relay_off", Msg::Unknown => "unknown",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(m: &Msg) -> Msg { serde_json::from_str(&serde_json::to_string(m).unwrap()).unwrap() }

    #[test]
    fn tags_are_snake_case() {
        let j = serde_json::to_string(&Msg::FileAccept { id: "a".into(), offset: 5 }).unwrap();
        assert_eq!(j, r#"{"t":"file_accept","id":"a","offset":5}"#);
        assert_eq!(serde_json::to_string(&Msg::FindPhone { stop: false }).unwrap(), r#"{"t":"find_phone"}"#);
        assert_eq!(serde_json::from_str::<Msg>(r#"{"t":"find_phone"}"#).unwrap(), Msg::FindPhone { stop: false });
        assert_eq!(serde_json::to_string(&Msg::FindPhone { stop: true }).unwrap(), r#"{"t":"find_phone","stop":true}"#);
        let m: Msg = serde_json::from_str(r#"{"t":"media_cmd","cmd":"next"}"#).unwrap();
        assert_eq!(m, Msg::MediaCmd { cmd: MediaCmd::Next });
    }

    #[test]
    fn media_1_4_is_backward_compatible() {
        // a 1.3 phone's media message still parses, with the new fields empty
        let old: Msg = serde_json::from_str(r#"{"t":"media","title":"T","artist":"A","playing":false}"#).unwrap();
        match old { Msg::Media { actions, len, pos_ms, .. } => { assert!(actions.is_empty()); assert_eq!(len, None); assert_eq!(pos_ms, None); } _ => panic!() }
        // and a 1.4 message without the new fields serializes exactly like 1.3
        let m = Msg::Media { title: "T".into(), artist: "A".into(), playing: true, app: None, album: String::new(), pos_ms: None, dur_ms: None, actions: vec![], len: None, art_id: None, label: None, icon_key: None };
        assert_eq!(serde_json::to_string(&m).unwrap(), r#"{"t":"media","title":"T","artist":"A","playing":true}"#);
        let a = Msg::MediaAction { action: "com.spotify.music.ADD_TO_LIBRARY".into() };
        assert_eq!(roundtrip(&a), a);
        assert_eq!(serde_json::to_string(&Msg::MediaSeek { pos_ms: 33_000 }).unwrap(), r#"{"t":"media_seek","pos_ms":33000}"#);
        let r: Msg = serde_json::from_str(r#"{"t":"app_icon_req","keys":["com.whatsapp:1:ab"]}"#).unwrap();
        assert_eq!(r.kind(), "app_icon_req");
    }

    #[test]
    fn unknown_types_are_tolerated() {
        let m: Msg = serde_json::from_str(r#"{"t":"hologram","x":1}"#).unwrap();
        assert_eq!(m, Msg::Unknown);
    }

    #[test]
    fn cal_messages_roundtrip() {
        let ev = Event {
            id: "42".into(), cal_id: "3".into(), title: "Schicht MediaMarkt".into(),
            start_ms: 1_766_300_000_000, end_ms: 1_766_330_000_000, all_day: false,
            location: "Bad Dürrheim".into(), notes: String::new(), rrule: Some("FREQ=WEEKLY;BYDAY=MO".into()),
            reminders_min: vec![10, 60], updated_ms: 1_766_000_000_000,
        };
        let data = Msg::CalData {
            calendars: vec![Calendar { id: "3".into(), name: "My calendar".into(), account: "x@samsung.com".into(),
                account_type: "com.osp.app.signin".into(), color: 0xFF3E91FF, writable: true }],
            events: vec![ev.clone()],
            deleted: vec!["7".into()],
        };
        assert_eq!(roundtrip(&data), data);
        let c = Msg::CalCreate { req: "r1".into(), event: Event { id: String::new(), ..ev.clone() } };
        assert_eq!(roundtrip(&c), c);
        assert_eq!(roundtrip(&Msg::CalDelete { req: "r2".into(), id: "42".into() }), Msg::CalDelete { req: "r2".into(), id: "42".into() });
        let ack: Msg = serde_json::from_str(r#"{"t":"cal_ack","req":"r1","id":"99","ok":true}"#).unwrap();
        assert_eq!(ack, Msg::CalAck { req: "r1".into(), id: "99".into(), ok: true, error: None });
        // the phone may omit optional fields
        let minimal: Msg = serde_json::from_str(r#"{"t":"cal_data","calendars":[{"id":"1","name":"A"}],
            "events":[{"cal_id":"1","title":"T","start_ms":0,"end_ms":1}]}"#).unwrap();
        match minimal { Msg::CalData { events, deleted, .. } => { assert!(deleted.is_empty()); assert!(!events[0].all_day); } _ => panic!() }
        assert_eq!(serde_json::to_string(&Msg::CalSync { since_ms: None }).unwrap(), r#"{"t":"cal_sync"}"#);
    }

    #[test]
    fn relay_messages() {
        let o = Msg::RelayOffer { laptop_id: "ab".repeat(16), laptop_pk: "pk".into(), laptop_name: "Galaxy Book S".into(),
            url: "https://relay.example.org".into(), lan: "192.168.1.10:47851".into(), lan_fp: "00".repeat(32) };
        assert_eq!(roundtrip(&o), o);
        let k: Msg = serde_json::from_str(r#"{"t":"relay_keys","id":"x","pk":"y","token_sha256":"z"}"#).unwrap();
        assert_eq!(k, Msg::RelayKeys { id: "x".into(), pk: "y".into(), token_sha256: "z".into() });
        assert_eq!(serde_json::to_string(&Msg::RelayReady { ok: true, error: None }).unwrap(), r#"{"t":"relay_ready","ok":true}"#);
        assert_eq!(serde_json::to_string(&Msg::RelayOff).unwrap(), r#"{"t":"relay_off"}"#);
        assert_eq!(Msg::RelayOff.kind(), "relay_off");
    }

    #[test]
    fn payload_lengths() {
        assert_eq!(Msg::FileData { id: "f".into(), offset: 0, len: 9 }.payload_len(), 9);
        assert_eq!(Msg::Notif { key: "k".into(), app: "a".into(), title: "t".into(), text: String::new(), len: None, actions: vec![], when_ms: None, category: None, pkg: None, icon_key: None, color: None }.payload_len(), 0);
        assert_eq!(Msg::AppIcon { key: "k".into(), pkg: "p".into(), label: String::new(), len: 7 }.payload_len(), 7);
        let m: Msg = serde_json::from_str(r#"{"t":"media","title":"T","playing":true,"len":5,"art_id":"a1"}"#).unwrap();
        assert_eq!(m.payload_len(), 5);
        assert_eq!(Msg::Ping.payload_len(), 0);
    }
}
