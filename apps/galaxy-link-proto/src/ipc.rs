//! Local IPC between Cosmos Share (owner of the phone connection) and other Cosmos apps
//! (taskbar notification center, desktop widgets). Transport: the per-user named pipe
//! `\\.\pipe\GalaxyLink-<SID>`; this module only does the newline-delimited JSON.
//!
//! Client -> Share: `{"t":"sub","topics":["notif","battery","cal","media","state"]}`,
//! `{"t":"send_files","paths":[...]}`, and the protocol messages listed in [`allowed_from_client`].
//! Share -> client: protocol headers for subscribed topics (`notif` carries the icon as
//! `icon_b64`, since a line can't carry a binary payload) and `{"t":"state","connected":..,"phone_name":..}`.

use serde::{Deserialize, Serialize};

use crate::Msg;

/// Longest accepted line (a calendar sync can be large).
pub const MAX_LINE: usize = 16 << 20;

pub const TOPICS: [&str; 5] = ["notif", "battery", "cal", "media", "state"];

/// A command from a pipe client.
#[derive(Debug, Clone, PartialEq)]
pub enum IpcIn {
    Sub { topics: Vec<String> },
    SendFiles { paths: Vec<String> },
    Link(Msg),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Local {
    Sub { topics: Vec<String> },
    SendFiles { paths: Vec<String> },
}

/// Connection state pushed on the `state` topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct State {
    pub connected: bool,
    pub phone_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub charging: Option<bool>,
    /// The laptop is tethered to the paired phone's hotspot (link runs over the gateway address).
    #[serde(default)]
    pub hotspot: bool,
    /// The laptop's internet connection is metered ("Using phone data").
    #[serde(default)]
    pub metered: bool,
}

/// Which topic a phone message belongs to (None = not forwarded to pipe clients).
pub fn topic_of(m: &Msg) -> Option<&'static str> {
    match m {
        Msg::Notif { .. } | Msg::NotifDismiss { .. } => Some("notif"),
        Msg::Battery { .. } => Some("battery"),
        Msg::CalData { .. } | Msg::CalAck { .. } | Msg::CalChanged => Some("cal"),
        Msg::Media { .. } => Some("media"),
        // icons belong to notifications and to the media card alike
        Msg::AppIcon { .. } => Some("notif"),
        _ => None,
    }
}

/// Protocol messages a pipe client may ask Share to send to the phone.
pub fn allowed_from_client(m: &Msg) -> bool {
    matches!(m, Msg::NotifAction { .. } | Msg::NotifDismiss { .. } | Msg::CalCreate { .. } | Msg::CalUpdate { .. }
        | Msg::CalDelete { .. } | Msg::CalSync { .. } | Msg::MediaCmd { .. } | Msg::FindPhone { .. }
        | Msg::MediaAction { .. } | Msg::MediaSeek { .. } | Msg::AppIconReq { .. })
}

/// One line for an event. The binary payload (a `notif`/`app_icon` PNG, a `media` cover JPEG) is
/// attached as base64 in `icon_b64`.
pub fn event_line(m: &Msg, icon_png: Option<&[u8]>) -> Vec<u8> {
    let mut v = serde_json::to_value(m).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("len"); // no binary payload on the pipe
        if let Some(icon) = icon_png.filter(|i| !i.is_empty()) {
            o.insert("icon_b64".into(), serde_json::Value::String(base64(icon)));
        }
    }
    line(&v)
}

pub fn state_line(s: &State) -> Vec<u8> {
    let mut v = serde_json::to_value(s).unwrap_or_default();
    if let Some(o) = v.as_object_mut() { o.insert("t".into(), "state".into()); }
    line(&v)
}

/// Any serializable value as one JSON line (serde_json never emits raw newlines).
pub fn line<T: Serialize>(v: &T) -> Vec<u8> {
    let mut out = serde_json::to_vec(v).unwrap_or_default();
    out.push(b'\n');
    out
}

/// Parse one line from a client.
pub fn parse_in(line: &[u8]) -> Result<IpcIn, String> {
    let v: serde_json::Value = serde_json::from_slice(line).map_err(|e| e.to_string())?;
    match v.get("t").and_then(|t| t.as_str()) {
        Some("sub") | Some("send_files") => match serde_json::from_value::<Local>(v).map_err(|e| e.to_string())? {
            Local::Sub { topics } => Ok(IpcIn::Sub { topics }),
            Local::SendFiles { paths } => Ok(IpcIn::SendFiles { paths }),
        },
        Some(_) => serde_json::from_value::<Msg>(v).map(IpcIn::Link).map_err(|e| e.to_string()),
        None => Err("missing \"t\"".into()),
    }
}

/// Splits a byte stream into lines.
#[derive(Default)]
pub struct LineDecoder { buf: Vec<u8> }

impl LineDecoder {
    pub fn push(&mut self, data: &[u8]) { self.buf.extend_from_slice(data); }

    /// Next complete line without the newline (CRLF tolerated). Err when a line is too long.
    pub fn next_line(&mut self) -> Result<Option<Vec<u8>>, String> {
        loop {
            match self.buf.iter().position(|&b| b == b'\n') {
                Some(i) => {
                    let mut l: Vec<u8> = self.buf.drain(..=i).collect();
                    l.pop();
                    if l.last() == Some(&b'\r') { l.pop(); }
                    if l.iter().all(|b| b.is_ascii_whitespace()) { continue; } // blank keep-alive lines
                    return Ok(Some(l));
                }
                None if self.buf.len() > MAX_LINE => return Err("line too long".into()),
                None => return Ok(None),
            }
        }
    }
}

/// Standard base64 with padding (kept here to avoid a dependency for one call site).
pub fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, MediaCmd};

    #[test]
    fn lines_split_across_pushes() {
        let mut d = LineDecoder::default();
        d.push(b"{\"t\":\"sub\",\"topics\":[\"notif\"]}\r\n\n{\"t\":\"find");
        assert_eq!(parse_in(&d.next_line().unwrap().unwrap()).unwrap(), IpcIn::Sub { topics: vec!["notif".into()] });
        assert!(d.next_line().unwrap().is_none());
        d.push(b"_phone\"}\n");
        assert_eq!(parse_in(&d.next_line().unwrap().unwrap()).unwrap(), IpcIn::Link(Msg::FindPhone { stop: false }));
        assert!(d.next_line().unwrap().is_none());
    }

    #[test]
    fn too_long_line_errors() {
        let mut d = LineDecoder::default();
        d.push(&vec![b'a'; MAX_LINE + 1]);
        assert!(d.next_line().is_err());
    }

    #[test]
    fn client_commands() {
        assert_eq!(parse_in(br#"{"t":"send_files","paths":["C:\\a.jpg"]}"#).unwrap(), IpcIn::SendFiles { paths: vec!["C:\\a.jpg".into()] });
        let m = parse_in(br#"{"t":"media_cmd","cmd":"pause"}"#).unwrap();
        assert_eq!(m, IpcIn::Link(Msg::MediaCmd { cmd: MediaCmd::Pause }));
        if let IpcIn::Link(m) = m { assert!(allowed_from_client(&m)); }
        let c = parse_in(br#"{"t":"cal_create","req":"1","event":{"cal_id":"3","title":"x","start_ms":1,"end_ms":2}}"#).unwrap();
        assert!(matches!(c, IpcIn::Link(Msg::CalCreate { .. })));
        // clients can't make Share send arbitrary messages (e.g. files or pairing) to the phone
        assert!(!allowed_from_client(&Msg::Unpair));
        assert!(!allowed_from_client(&Msg::Url { href: "x".into() }));
        assert!(parse_in(b"{}").is_err());
        assert!(parse_in(b"not json").is_err());
    }

    #[test]
    fn event_lines() {
        let n = Msg::Notif { key: "k".into(), app: "WhatsApp".into(), title: "Mia".into(), text: "Hi".into(), len: Some(3), actions: vec![], when_ms: None, category: Some("msg".into()), pkg: None, icon_key: None, color: None };
        let l = event_line(&n, Some(&[1, 2, 3]));
        assert_eq!(*l.last().unwrap(), b'\n');
        assert_eq!(l.iter().filter(|&&b| b == b'\n').count(), 1);
        let v: serde_json::Value = serde_json::from_slice(&l).unwrap();
        assert_eq!(v["t"], "notif");
        assert_eq!(v["icon_b64"], "AQID");
        assert!(v.get("len").is_none());
        let cal = Msg::CalData { calendars: vec![], events: vec![Event { cal_id: "1".into(), title: "a\nb".into(), ..Default::default() }], deleted: vec![] };
        let l = event_line(&cal, None);
        assert_eq!(l.iter().filter(|&&b| b == b'\n').count(), 1, "newlines inside strings are escaped");
        assert_eq!(topic_of(&cal), Some("cal"));
        let s: serde_json::Value = serde_json::from_slice(&state_line(&State { connected: true, phone_name: "Z Fold".into(), ..Default::default() })).unwrap();
        assert_eq!(s["t"], "state");
        assert_eq!(s["connected"], true);
    }

    #[test]
    fn base64_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
