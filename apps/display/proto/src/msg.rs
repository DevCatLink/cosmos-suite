//! Control messages: one JSON object tagged by `"t"`. Messages with a binary payload carry its
//! size in `len`. Unknown types decode to [`Msg::Unknown`] so an older app ignores newer messages.
//!
//! Coordinates of input events are normalized to the streamed picture (0..1 from the top-left),
//! so the tablet never needs to know where the picture sits on the laptop's desktop.

use serde::{Deserialize, Serialize};

/// What the tablet shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A real second monitor (virtual display driver installed).
    Extend,
    /// A copy of the laptop's own screen.
    Mirror,
    /// One window, captured on its own.
    Window,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport { Tcp, Udp }

/// How the tablet is connected (shown in both apps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Link { Usb, Wifi, Hotspot, Unknown }

impl Link {
    pub fn label(self) -> &'static str {
        match self { Link::Usb => "USB", Link::Wifi => "Wi-Fi", Link::Hotspot => "Phone hotspot", Link::Unknown => "Network" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TouchPt {
    /// Android pointer id (stable while the finger is down).
    pub id: u32,
    pub x: f32,
    pub y: f32,
    /// false = this finger was lifted in this event (sent once, then dropped from the list).
    pub down: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    // ---- pairing (first message from an unpaired tablet; see galaxy_link_proto::pair)
    PairReq { id: String, name: String, #[serde(default)] model: String, proof: String },
    PairOk { id: String, name: String, proof: String },
    PairFail { reason: String },
    Unpair,

    // ---- session
    /// tablet -> laptop after TLS (and pairing). `w`/`h` = the tablet's screen in pixels in its
    /// current orientation.
    Hello {
        id: String,
        name: String,
        #[serde(default)] model: String,
        #[serde(default)] app_v: String,
        #[serde(default)] proto: u32,
        w: u32,
        h: u32,
        #[serde(default)] dpi: u32,
        /// How the tablet reached the laptop (it knows: 127.0.0.1 = adb, rndis/usb interface = USB).
        #[serde(default = "unknown_link")] link: Link,
        /// The tablet can receive UDP video (it opened a UDP socket).
        #[serde(default)] udp: bool,
        /// Decoder supports KEY_LOW_LATENCY.
        #[serde(default)] low_latency: bool,
    },
    /// laptop -> tablet: laptop name, shown in the tablet's status.
    Welcome { name: String, #[serde(default)] app_v: String },
    /// laptop -> tablet: a (new) video stream starts; reconfigure the decoder. `sid` increases.
    Stream {
        sid: u32,
        w: u32,
        h: u32,
        fps: u32,
        kbps: u32,
        mode: Mode,
        transport: Transport,
        /// UDP mode: where the tablet sends its `udp_hello` (laptop's UDP port).
        #[serde(default)] udp_port: u16,
        /// e.g. the window title in Window mode, or "Second screen".
        #[serde(default)] title: String,
        /// Draw a timestamp-check overlay (--latency-test on the laptop).
        #[serde(default)] latency_test: bool,
    },
    /// laptop -> tablet: streaming stopped (the tablet keeps the last picture dimmed).
    StreamStop { #[serde(default)] reason: String },
    /// One encoded access unit on the TLS channel (TCP mode). `ts` = capture time, laptop clock (µs).
    Video { sid: u32, id: u32, ts: i64, key: bool, len: u64 },
    /// Cursor position in stream pixels (hotspot already applied by the tablet when drawing).
    Cursor { x: i32, y: i32, visible: bool },
    /// Cursor image, straight (non-premultiplied) RGBA8, `w*h*4 == len`.
    CursorShape { w: u32, h: u32, hx: i32, hy: i32, len: u64 },
    /// tablet -> laptop: frame `id` is on screen. `lat_ms` = capture -> display, clock-corrected.
    Ack { sid: u32, id: u32, #[serde(default)] dec_ms: f32, #[serde(default)] lat_ms: f32 },
    /// tablet -> laptop: lost or undecodable data, send an IDR frame.
    KeyReq,

    // ---- input (tablet -> laptop)
    /// S Pen. `p` pressure 0..1; tilt in degrees (-90..90, Windows convention); `rot` 0..359.
    /// `range` = within hover range; `contact` = touching the glass.
    Pen { x: f32, y: f32, p: f32, #[serde(default)] tx: f32, #[serde(default)] ty: f32, #[serde(default)] rot: f32,
          contact: bool, range: bool, #[serde(default)] barrel: bool, #[serde(default)] eraser: bool },
    /// All fingers currently down (plus the ones lifted in this event, `down=false`).
    Touch { pts: Vec<TouchPt> },
    /// Touchpad mode: relative pointer motion in tablet pixels (the laptop applies its speed).
    PadMove { dx: f32, dy: f32 },
    /// Touchpad mode: 0 = left, 1 = right, 2 = middle.
    PadButton { button: u8, down: bool },
    /// Scroll in "notches" (120 = one wheel step), +dy = scroll up.
    Wheel { dx: i32, dy: i32 },
    /// Android key code (KEYCODE_*), with modifier state.
    Key { code: u32, down: bool, #[serde(default)] shift: bool, #[serde(default)] ctrl: bool, #[serde(default)] alt: bool, #[serde(default)] meta: bool },
    /// Text from the soft keyboard (characters without a key code).
    Text { s: String },
    /// The tablet turned (or the user tapped rotate): portrait = taller than wide.
    Rotate { portrait: bool, w: u32, h: u32 },

    // ---- health / measurements
    Ping { ts: i64 },
    /// `ts` echoed, `peer` = the answering side's clock (µs) -> clock offset + RTT.
    Pong { ts: i64, peer: i64 },
    /// tablet -> laptop, once a second while streaming (goes to the laptop's perf.jsonl).
    Stats { fps: f32, dec_ms: f32, dropped: u32, lat_ms: f32, #[serde(default)] repaired: u32, #[serde(default)] lost: u32 },
    /// laptop -> tablet: values for the tablet's status line.
    Info { #[serde(default)] fps: f32, #[serde(default)] kbps: u32, #[serde(default)] enc_ms: f32, #[serde(default)] preset: String },
    Bye,

    #[serde(other)]
    Unknown,
}

fn unknown_link() -> Link { Link::Unknown }

impl Msg {
    /// Size of the binary payload that follows this header.
    pub fn payload_len(&self) -> u64 {
        match self {
            Msg::Video { len, .. } | Msg::CursorShape { len, .. } => *len,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_and_unknown() {
        let s = serde_json::to_string(&Msg::KeyReq).unwrap();
        assert_eq!(s, r#"{"t":"key_req"}"#);
        let m: Msg = serde_json::from_str(r#"{"t":"something_new","x":1}"#).unwrap();
        assert_eq!(m, Msg::Unknown);
        let h: Msg = serde_json::from_str(r#"{"t":"hello","id":"a","name":"Tab","w":2000,"h":1200}"#).unwrap();
        assert!(matches!(h, Msg::Hello { link: Link::Unknown, udp: false, .. }));
        let p = Msg::Pen { x: 0.5, y: 0.25, p: 0.3, tx: 0.0, ty: 0.0, rot: 0.0, contact: true, range: true, barrel: false, eraser: false };
        let back: Msg = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }
}
