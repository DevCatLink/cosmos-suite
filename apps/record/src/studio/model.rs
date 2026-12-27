//! What the big window edits and the engine draws: scenes, their sources, the sound faders and the
//! output settings. Saved as %LOCALAPPDATA%\GalaxyStudio\Record\studio.json. The stream key is not
//! part of it (`secret`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::config::{Codec, Hotkey};
use crate::rec::file_sink::{Encoding, Rate, Tuning};

/// How a source is cut out.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Shape { #[default] Full, Rounded, Circle }

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Kind {
    /// A whole display, by its Windows name (`\\.\DISPLAY1`).
    Display { device: String },
    /// One window. `hwnd` is only valid while that window lives; after that it is found again by
    /// program, window class and title.
    Window { hwnd: i64, exe: String, class: String, title: String },
    /// Symbolic link; None = the first camera.
    Camera { link: Option<String>, mirror: bool },
    Image { path: PathBuf },
    /// A film. `volume`: slider position of its own sound, which only the recording and stream hear.
    Video { path: PathBuf, looped: bool, volume: f32 },
    /// The pictures of a folder, one after the other.
    Slides { folder: PathBuf, secs: u32, shuffle: bool },
    /// `size`: line height as a fraction of the canvas height.
    Text { text: String, size: f32, color: [u8; 3], bold: bool, plate: bool, #[serde(default)] tick: Tick },
    Color { color: [u8; 3] },
}

/// Makes one colour of a picture transparent (green screen).
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct GreenScreen {
    pub color: [u8; 3],
    /// How far a colour may be from `color` and still go (0..1).
    pub strength: f32,
    /// Width of the soft edge (0..1).
    pub soft: f32,
}
impl Default for GreenScreen { fn default() -> Self { GreenScreen { color: [0, 177, 64], strength: 0.5, soft: 0.25 } } }

/// A part of a text that changes by itself.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, Default)]
pub enum Tick {
    #[default] None,
    Clock { secs: bool },
    /// `end`: when it is over, in seconds since 1970; None = not started, the full time stands.
    Countdown { mins: u32, end: Option<i64> },
    /// How long the stream runs, or the recording when there is none.
    Running,
}

/// What the changing part of a text needs to know.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Moment { pub clock: (u16, u16, u16), pub unix: i64, pub running: i64 }

impl Tick {
    pub fn value(self, m: &Moment) -> Option<String> {
        let span = |s: i64| { let s = s.max(0); if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) } };
        Some(match self {
            Tick::None => return None,
            Tick::Clock { secs } => { let (h, min, s) = m.clock; if secs { format!("{h:02}:{min:02}:{s:02}") } else { format!("{h:02}:{min:02}") } }
            Tick::Countdown { mins, end } => span(end.map_or(mins as i64 * 60, |e| e - m.unix)),
            Tick::Running => span(m.running),
        })
    }
    /// The whole text: the value stands where the # is, or behind it.
    pub fn text(self, text: &str, m: &Moment) -> String {
        match self.value(m) {
            None => text.into(),
            Some(v) if text.contains('#') => text.replacen('#', &v, 1),
            Some(v) if text.trim().is_empty() => v,
            Some(v) => format!("{}{}{v}", text.trim_end(), if text.ends_with('\n') { '\n' } else { ' ' }),
        }
    }
}

/// What is changed about a source's picture. Everything happens on the graphics chip.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    /// Cut away, as fractions of the picture: left, top, right, bottom.
    pub crop: [f32; 4],
    /// -1..1, 0 = as it is.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// 0..1
    pub sharpen: f32,
    pub flip_x: bool,
    pub flip_y: bool,
}
impl Default for Adjust { fn default() -> Self { Adjust { crop: [0.0; 4], brightness: 0.0, contrast: 0.0, saturation: 0.0, sharpen: 0.0, flip_x: false, flip_y: false } } }

/// Something is always left of a picture (both sides together).
const MAX_CROP: f32 = 0.95;

impl Adjust {
    pub fn colours(&self) -> Option<[f32; 4]> {
        let v = [self.brightness, self.contrast, self.saturation, self.sharpen];
        v.iter().any(|x| x.abs() > 0.001).then_some(v)
    }
    fn repair(&mut self) {
        for v in self.crop.iter_mut().chain([&mut self.brightness, &mut self.contrast, &mut self.saturation, &mut self.sharpen]) { if !v.is_finite() { *v = 0.0; } }
        for v in self.crop.iter_mut() { *v = v.clamp(0.0, MAX_CROP); }
        for (a, b) in [(0, 2), (1, 3)] { if self.crop[a] + self.crop[b] > MAX_CROP { self.crop[b] = MAX_CROP - self.crop[a]; } }
    }
    /// Size of the part that is left.
    fn left(&self, px: (u32, u32)) -> (f32, f32) {
        let c = self.crop;
        ((px.0.max(1) as f32 * (1.0 - c[0] - c[2])).max(1.0), (px.1.max(1) as f32 * (1.0 - c[1] - c[3])).max(1.0))
    }
}

/// When a recording goes on in a new file.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Split { #[default] Off, Time, Size }

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: u64,
    pub name: String,
    pub kind: Kind,
    #[serde(default = "yes")] pub visible: bool,
    #[serde(default)] pub locked: bool,
    /// Box on the canvas in fractions of it: x, y, width, height. The picture is fitted inside.
    pub rect: [f32; 4],
    #[serde(default)] pub shape: Shape,
    #[serde(default = "one")] pub opacity: f32,
    #[serde(default)] pub key: Option<GreenScreen>,
    #[serde(default)] pub adjust: Adjust,
    /// The box was fitted to the picture's real size once (that is only known when it runs).
    #[serde(default)] pub placed: bool,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, Default)]
pub struct Scene {
    pub id: u64,
    pub name: String,
    /// Front to back, as the list shows them.
    pub sources: Vec<Source>,
    /// Goes to this scene from any program.
    #[serde(default)] pub hotkey: Option<Hotkey>,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Fader { pub pos: f32, pub muted: bool }

impl Fader {
    /// Slider position (0..1) to a linear gain; cubic, so the slider feels even to the ear.
    pub fn gain(self) -> f32 { if self.muted { 0.0 } else { self.pos.clamp(0.0, 1.0).powi(3) } }
    pub fn label(self) -> String {
        if self.pos <= 0.001 { "-∞ dB".into() } else { format!("{:.1} dB", 60.0 * self.pos.log10()) }
    }
}

/// The sound of one program, next to or instead of everything the PC plays.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct AppSound {
    /// File name of the program, such as `discord.exe`.
    pub exe: String,
    /// Its place in the mix (0 to `APPS` - 1), which stays when others go.
    pub slot: usize,
    pub fader: Fader,
}
/// So many programs can have a slider of their own.
pub const APPS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Size { P720, P1080, P1440 }

impl Size {
    pub const ALL: [(Size, &'static str); 3] = [(Size::P720, "720p"), (Size::P1080, "1080p"), (Size::P1440, "1440p")];
    pub fn px(self) -> (u32, u32) { match self { Size::P720 => (1280, 720), Size::P1080 => (1920, 1080), Size::P1440 => (2560, 1440) } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Quality { Small, Balanced, High }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Transition { Cut, #[default] Fade, Slide, Swipe, Black }

impl Transition {
    pub const ALL: [(Transition, &'static str); 5] = [(Transition::Cut, "Cut"), (Transition::Fade, "Fade"), (Transition::Slide, "Slide"), (Transition::Swipe, "Swipe"), (Transition::Black, "Black")];
}

/// Shortcuts that work in every program, also in games.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    /// Only taken while instant replay is on.
    pub replay: Option<Hotkey>,
    pub mic: Option<Hotkey>,
    pub shot: Option<Hotkey>,
    /// Studio mode: put the prepared scene on air.
    pub take: Option<Hotkey>,
    /// One key that is held, without Ctrl and the like.
    pub talk: Option<u32>,
}
impl Default for Keys { fn default() -> Self { Keys { replay: Some(Hotkey::REPLAY), mic: None, shot: None, take: None, talk: None } } }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Service { #[default] Twitch, YouTube, Custom }

impl Service {
    pub const ALL: [(Service, &'static str); 3] = [(Service::Twitch, "Twitch"), (Service::YouTube, "YouTube"), (Service::Custom, "Own server")];
    pub fn name(self) -> &'static str { Service::ALL.iter().find(|s| s.0 == self).map(|s| s.1).unwrap_or("") }
    /// Both services are reached encrypted, so the stream key never crosses the network readable.
    pub fn server(self) -> &'static str {
        match self {
            Service::Twitch => "rtmps://ingest.global-contribute.live-video.net:443/app",
            Service::YouTube => "rtmps://a.rtmps.youtube.com:443/live2",
            Service::Custom => "",
        }
    }
    /// Highest video bitrate the service takes (kbit/s).
    pub fn max_kbps(self) -> u32 { match self { Service::Twitch => 6_000, _ => 50_000 } }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct StreamQuality { pub size: Size, pub fps: u32, pub kbps: u32 }

/// The Advanced section. Streams are always H.264 (every service takes it) and take their bitrate
/// from `StreamQuality`.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Adv {
    pub codec: Codec,
    pub rate: Rate,
    pub kbps: u32,
    pub max_kbps: u32,
    pub quality: u32,
    pub keyframe_secs: u32,
    pub b_frames: u32,
    pub effort: u32,
    pub audio_kbps: u32,
}

impl Adv {
    /// Recording: HEVC on the graphics card (its H.264 is weaker per bit), H.264 on the laptop
    /// chip, where it costs least and every app plays it.
    pub fn recording(tier: Tier) -> Adv {
        if tier == Tier::Middle { return Adv { codec: Codec::Hevc, kbps: 25_000, max_kbps: 40_000, ..Adv::recording(Tier::Light) }; }
        let strong = tier == Tier::Strong;
        Adv { codec: if strong { Codec::Hevc } else { Codec::H264 }, rate: Rate::Variable, kbps: if strong { 40_000 } else { 12_000 },
              max_kbps: if strong { 60_000 } else { 18_000 }, quality: 75, keyframe_secs: 2, b_frames: 0, effort: if strong { 100 } else { 33 }, audio_kbps: 192 }
    }
    /// Live: the constant rate and 2 s keyframes the services ask for. B-frames only on the graphics
    /// card: AMD encodes H.264 with them since the RX 6000 series; on the laptop they cost memory.
    pub fn live(tier: Tier) -> Adv {
        let strong = tier == Tier::Strong;
        Adv { codec: Codec::H264, rate: Rate::Constant, kbps: 6_000, max_kbps: 6_000, quality: 70, keyframe_secs: 2,
              b_frames: if strong { 2 } else { 0 }, effort: if strong { 100 } else { 33 }, audio_kbps: 160 }
    }
    fn encoding(&self, kbps: u32) -> Encoding {
        Encoding { codec: self.codec, kbps, audio_kbps: self.audio_kbps, tuned: Some(Tuning {
            rate: self.rate, max_kbps: self.max_kbps, quality: self.quality, keyframe_secs: self.keyframe_secs, b_frames: self.b_frames, effort: self.effort,
        }) }
    }
    fn repair(&mut self) {
        self.kbps = self.kbps.clamp(1_000, 150_000);
        self.max_kbps = self.max_kbps.clamp(self.kbps, 200_000);
        self.quality = self.quality.clamp(1, 100);
        self.keyframe_secs = self.keyframe_secs.clamp(1, 10);
        self.b_frames = self.b_frames.min(3);
        self.effort = self.effort.min(100);
        if !crate::rec::file_sink::AAC_KBPS.contains(&self.audio_kbps) { self.audio_kbps = 160; }
    }
}

/// What the graphics chip is good for; decides the defaults on the first start.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Tier {
    /// A graphics card with its own memory (the desktop PC's RX 7900 GRE).
    Strong,
    /// A laptop chip with a fast encoder (Snapdragon X): 60 fps and HEVC, but no extra effort.
    Middle,
    /// A chip that shares memory and battery with the rest (the Galaxy Book S' Adreno 680).
    #[default] Light,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Studio {
    pub scenes: Vec<Scene>,
    pub current: usize,
    pub next_id: u64,
    pub size: Size,
    pub fps: u32,
    pub quality: Quality,
    /// Use `rec_adv` and `live_adv` instead of what suits this PC's graphics chip.
    #[serde(default)] pub advanced: bool,
    pub rec_adv: Adv,
    pub live_adv: Adv,
    pub sound: Fader,
    pub mic: Fader,
    #[serde(default)] pub apps: Vec<AppSound>,
    #[serde(default)] pub mic_device: Option<String>,
    #[serde(default = "yes")] pub gate: bool,
    #[serde(default)] pub denoise: bool,
    #[serde(default)] pub mic_track: bool,
    /// Extra loudness for a quiet microphone (1..4).
    #[serde(default = "one")] pub mic_boost: f32,
    /// Quiet and loud words closer together.
    #[serde(default)] pub level: bool,
    /// The PC's sound gets quieter while the microphone hears something.
    #[serde(default)] pub duck: bool,
    /// The microphone is only heard while `keys.talk` is held.
    #[serde(default)] pub push_to_talk: bool,
    /// So voice and picture fit together (ms).
    #[serde(default)] pub mic_delay: u32,
    #[serde(default)] pub sound_delay: u32,
    #[serde(default)] pub transition: Transition,
    #[serde(default = "transition_ms")] pub transition_ms: u32,
    /// Studio mode: scenes are prepared on the left and go on air with a button.
    #[serde(default)] pub prepare: bool,
    /// What is on air in studio mode, as it was when it went there.
    #[serde(skip)] pub air: Option<Scene>,
    /// Counts what went on air; a new number means: with a transition.
    #[serde(skip)] pub takes: u32,
    #[serde(default)] pub keys: Keys,
    #[serde(default = "replay_secs")] pub replay_secs: u32,
    #[serde(default = "yes")] pub cursor: bool,
    /// Keep this window out of recordings (else a captured display shows itself inside itself).
    #[serde(default = "yes")] pub hide_window: bool,
    #[serde(default)] pub service: Service,
    #[serde(default)] pub own_server: String,
    pub twitch: StreamQuality,
    pub youtube: StreamQuality,
    pub own: StreamQuality,
    /// Going live also starts a recording.
    #[serde(default)] pub record_live: bool,
    #[serde(default)] pub split: Split,
    #[serde(default = "split_min")] pub split_min: u32,
    #[serde(default = "split_mb")] pub split_mb: u32,
    /// The graphics chip whose defaults these settings started from.
    #[serde(default)] pub made_for: Option<Tier>,
}
fn yes() -> bool { true }
fn one() -> f32 { 1.0 }
fn transition_ms() -> u32 { 300 }
fn replay_secs() -> u32 { 30 }
/// Longest delay of a sound (ms).
pub const MAX_DELAY: u32 = 1_000;
fn split_min() -> u32 { 30 }
fn split_mb() -> u32 { 4_000 }

impl Studio {
    pub fn new(tier: Tier, display: Option<String>, tall: bool) -> Studio {
        let strong = tier == Tier::Strong;
        let fast = tier != Tier::Light;
        let q = |size, kbps| StreamQuality { size, fps: if fast { 60 } else { 30 }, kbps };
        let mut s = Studio {
            scenes: Vec::new(), current: 0, next_id: 1,
            size: if fast && tall { Size::P1440 } else { Size::P1080 },
            fps: if fast { 60 } else { 30 },
            quality: if strong { Quality::High } else { Quality::Balanced },
            advanced: false, rec_adv: Adv::recording(tier), live_adv: Adv::live(tier),
            sound: Fader { pos: 1.0, muted: false }, mic: Fader { pos: 1.0, muted: true },
            apps: Vec::new(), mic_device: None, gate: true, denoise: false, mic_track: false, mic_boost: 1.0, level: false, duck: false, push_to_talk: false, mic_delay: 0, sound_delay: 0,
            transition: Transition::Fade, transition_ms: transition_ms(), prepare: false, air: None, takes: 0, keys: Keys::default(), replay_secs: replay_secs(), cursor: true, hide_window: true,
            service: Service::Twitch, own_server: String::new(),
            twitch: q(Size::P1080, if fast { 6_000 } else { 4_500 }),
            youtube: q(if fast && tall { Size::P1440 } else { Size::P1080 }, if fast { if tall { 24_000 } else { 12_000 } } else { 6_000 }),
            own: q(Size::P1080, 6_000), record_live: false, split: Split::Off, split_min: split_min(), split_mb: split_mb(), made_for: Some(tier),
        };
        s.add_scene("Screen");
        if let Some(device) = display { s.add_source("Display".into(), Kind::Display { device }); }
        s
    }

    /// Settings that came along from a weaker laptop: what is still at that one's defaults gets the
    /// ones for this chip, once. Everything chosen by hand stays, and a graphics card's settings
    /// are never touched.
    pub fn moved_to(mut self, tier: Tier, tall: bool) -> Studio {
        if tier != Tier::Middle || !matches!(self.made_for, None | Some(Tier::Light)) { return self; }
        let (old, new) = (Studio::new(Tier::Light, None, tall), Studio::new(tier, None, tall));
        fn lift<T: PartialEq>(v: &mut T, old: T, new: T) { if *v == old { *v = new; } }
        if (self.size, self.fps) == (old.size, old.fps) { (self.size, self.fps) = (new.size, new.fps); }
        lift(&mut self.rec_adv, old.rec_adv, new.rec_adv);
        lift(&mut self.live_adv, old.live_adv, new.live_adv);
        lift(&mut self.twitch, old.twitch, new.twitch);
        lift(&mut self.youtube, old.youtube, new.youtube);
        lift(&mut self.own, old.own, new.own);
        self.made_for = Some(tier);
        self
    }

    pub fn id(&mut self) -> u64 { let i = self.next_id; self.next_id += 1; i }

    pub fn add_scene(&mut self, name: &str) {
        let id = self.id();
        self.scenes.push(Scene { id, name: name.into(), sources: Vec::new(), hotkey: None });
        self.current = self.scenes.len() - 1;
    }

    pub fn scene(&self) -> &Scene { &self.scenes[self.current] }
    pub fn scene_mut(&mut self) -> &mut Scene { &mut self.scenes[self.current] }

    /// Add a source in front of the others; returns its id.
    pub fn add_source(&mut self, name: String, kind: Kind) -> u64 {
        let id = self.id();
        let placed = matches!(kind, Kind::Color { .. } | Kind::Slides { .. });
        self.scene_mut().sources.insert(0, Source { id, name, kind, visible: true, locked: false, rect: [0.0, 0.0, 1.0, 1.0], shape: Shape::Full, opacity: 1.0, key: None, adjust: Adjust::default(), placed });
        id
    }

    /// Put a copy of `s` in front of the others; returns its id.
    pub fn paste(&mut self, s: &Source) -> u64 {
        let id = self.id();
        let mut n = Source { id, locked: false, visible: true, ..s.clone() };
        // not exactly on top of the one it was made from
        if self.scene().sources.iter().any(|x| x.rect == n.rect) && n.rect[2] < 0.98 { n.rect[0] += 0.02; n.rect[1] += 0.02; }
        self.scene_mut().sources.insert(0, n);
        id
    }

    /// What is recorded and streamed.
    pub fn program(&self) -> &Scene { self.air.as_ref().filter(|_| self.prepare).unwrap_or(self.scene()) }

    /// Studio mode on or off. What is on air stays on air.
    pub fn set_prepare(&mut self, on: bool) {
        if on == self.prepare { return; }
        self.prepare = on;
        if on { self.air = Some(self.scene().clone()); return; }
        if let Some(i) = self.air.take().and_then(|a| self.scenes.iter().position(|s| s.id == a.id)) { self.current = i; }
    }

    /// Studio mode: the prepared scene goes on air.
    pub fn take(&mut self) {
        if !self.prepare || self.air.as_ref() == Some(self.scene()) { return; }
        self.air = Some(self.scene().clone());
        self.takes += 1;
    }

    pub fn source(&self, id: u64) -> Option<&Source> { self.scene().sources.iter().find(|s| s.id == id) }
    pub fn source_mut(&mut self, id: u64) -> Option<&mut Source> { self.scene_mut().sources.iter_mut().find(|s| s.id == id) }

    /// Give a program its own slider. With the first one, the sound of the whole PC goes off: it has the
    /// program in it too, and nothing should be heard twice.
    pub fn add_app(&mut self, exe: &str) {
        if self.apps.iter().any(|a| a.exe.eq_ignore_ascii_case(exe)) { return; }
        let Some(slot) = (0..APPS).find(|i| !self.apps.iter().any(|a| a.slot == *i)) else { return };
        if self.apps.is_empty() { self.sound.muted = true; }
        self.apps.push(AppSound { exe: exe.into(), slot, fader: Fader { pos: 1.0, muted: false } });
    }

    pub fn stream(&self) -> StreamQuality { match self.service { Service::Twitch => self.twitch, Service::YouTube => self.youtube, Service::Custom => self.own } }
    pub fn stream_mut(&mut self) -> &mut StreamQuality {
        match self.service { Service::Twitch => &mut self.twitch, Service::YouTube => &mut self.youtube, Service::Custom => &mut self.own }
    }
    pub fn server(&self) -> String { if self.service == Service::Custom { self.own_server.trim().to_string() } else { self.service.server().to_string() } }

    /// Recording bitrate (kbit/s) for the chosen size, frame rate and quality.
    pub fn record_kbps(&self, codec: Codec) -> u32 {
        let base = match self.quality { Quality::Small => 8_000.0, Quality::Balanced => 16_000.0, Quality::High => 32_000.0 };
        let (w, h) = self.size.px();
        // bigger pictures and higher rates need less than proportionally more
        let px = (w * h) as f64 / (1920.0 * 1080.0);
        let k = base * px.powf(0.75) * (self.fps as f64 / 60.0).powf(0.6) * if codec == Codec::H264 { 1.0 } else { 0.75 };
        (k / 500.0).round() as u32 * 500
    }

    pub fn recording(&self, tier: Tier) -> Encoding {
        if self.advanced { return self.rec_adv.encoding(self.rec_adv.kbps); }
        let a = Adv::recording(tier);
        let kbps = self.record_kbps(a.codec);
        Adv { max_kbps: kbps * 3 / 2, ..a }.encoding(kbps)
    }

    /// Instant replay: H.264, which costs least and every program plays.
    pub fn replay(&self, tier: Tier) -> Encoding {
        let kbps = self.record_kbps(Codec::H264);
        Adv { codec: Codec::H264, rate: Rate::Variable, max_kbps: kbps * 5 / 4, b_frames: 0, ..Adv::recording(tier) }.encoding(kbps)
    }

    /// Is it time for the next file, `secs` and `bytes` into this one? By size it is a little early,
    /// because the encoder still sends what it has.
    pub fn split_due(&self, secs: f64, bytes: u64, kbps: u32) -> bool {
        match self.split {
            Split::Off => false,
            Split::Time => secs >= self.split_min as f64 * 60.0,
            Split::Size => secs >= 5.0 && bytes + kbps as u64 * 250 >= self.split_mb as u64 * 1_000_000,
        }
    }

    pub fn live(&self, tier: Tier) -> Encoding {
        let a = if self.advanced { self.live_adv } else { Adv::live(tier) };
        let kbps = self.stream().kbps.min(self.service.max_kbps());
        Adv { codec: Codec::H264, max_kbps: a.max_kbps.clamp(kbps, self.service.max_kbps().max(kbps)), ..a }.encoding(kbps)
    }

    /// Keep a hand-edited or older file usable.
    fn repair(mut self) -> Studio {
        if self.scenes.is_empty() { self.add_scene("Scene"); }
        self.current = self.current.min(self.scenes.len() - 1);
        let top = self.scenes.iter().flat_map(|s| s.sources.iter().map(|x| x.id).chain([s.id])).max().unwrap_or(0);
        self.next_id = self.next_id.max(top + 1);
        if !matches!(self.fps, 30 | 60) { self.fps = 30; }
        for q in [&mut self.twitch, &mut self.youtube, &mut self.own] {
            if !matches!(q.fps, 30 | 60) { q.fps = 30; }
            q.kbps = q.kbps.clamp(1_000, 50_000);
        }
        if self.prepare { self.air = Some(self.scene().clone()); }
        let mut slots = [false; APPS];
        self.apps.retain(|a| !a.exe.is_empty() && a.slot < APPS && !std::mem::replace(&mut slots[a.slot], true));
        self.transition_ms = self.transition_ms.clamp(50, 3_000);
        self.replay_secs = self.replay_secs.clamp(10, 300);
        (self.mic_delay, self.sound_delay) = (self.mic_delay.min(MAX_DELAY), self.sound_delay.min(MAX_DELAY));
        self.split_min = self.split_min.clamp(1, 600);
        self.split_mb = self.split_mb.clamp(100, 1_000_000);
        self.rec_adv.repair();
        self.live_adv.repair();
        self.twitch.kbps = self.twitch.kbps.min(Service::Twitch.max_kbps());
        for x in self.scenes.iter_mut().flat_map(|s| s.sources.iter_mut()) {
            x.adjust.repair();
            match &mut x.kind {
                Kind::Video { volume, .. } => *volume = if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 1.0 },
                Kind::Slides { secs, .. } => *secs = (*secs).clamp(1, 3_600),
                _ => {}
            }
            if !x.rect.iter().all(|v| v.is_finite()) || x.rect[2] < 0.005 || x.rect[3] < 0.005 { x.rect = [0.0, 0.0, 1.0, 1.0]; }
        }
        self
    }

    pub fn load() -> Option<Studio> {
        let file = crate::config::dir().join(FILE);
        let bytes = std::fs::read(&file).ok()?;
        match serde_json::from_slice::<Studio>(&bytes) {
            Ok(s) => Some(s.repair()),
            // never lose someone's scenes: keep the unreadable file next to the new one
            Err(_) => { let _ = std::fs::rename(&file, file.with_extension("unreadable.json")); None }
        }
    }

    pub fn save(&self) { if let Ok(b) = serde_json::to_vec_pretty(self) { crate::config::write_atomic(&crate::config::dir(), FILE, &b); } }
}

const FILE: &str = "studio.json";

// ---------- geometry (canvas fractions; `aspect` = canvas width / height) ----------

/// Where the picture of size `px` lands inside its box: fitted and centred, or the box itself.
pub fn content_rect(s: &Source, px: Option<(u32, u32)>, aspect: f32) -> [f32; 4] {
    let [x, y, w, h] = s.rect;
    if matches!(s.kind, Kind::Color { .. }) { return s.rect; }
    let Some(px) = px else { return s.rect };
    let (pw, ph) = s.adjust.left(px);
    let pa = if s.shape == Shape::Circle { 1.0 } else { pw / ph };
    let ba = w * aspect / h;
    let (cw, ch) = if ba > pa { (h * pa / aspect, h) } else { (w, w * aspect / pa) };
    [x + (w - cw) / 2.0, y + (h - ch) / 2.0, cw, ch]
}

/// The box that is shown and dragged. A slideshow's pictures have different shapes, so there it is the
/// whole box and not the picture inside.
pub fn frame_rect(s: &Source, px: Option<(u32, u32)>, aspect: f32) -> [f32; 4] {
    if matches!(s.kind, Kind::Slides { .. }) { s.rect } else { content_rect(s, px, aspect) }
}

/// The part of the picture a source shows (uv). A circle shows the middle square of it.
pub fn content_uv(s: &Source, px: (u32, u32)) -> [f32; 4] {
    let c = s.adjust.crop;
    let uv = [c[0], c[1], 1.0 - c[2], 1.0 - c[3]];
    if s.shape != Shape::Circle { return uv; }
    let (w, h) = s.adjust.left(px);
    let m = w.min(h);
    let (u, v) = (m / w / 2.0 * (uv[2] - uv[0]), m / h / 2.0 * (uv[3] - uv[1]));
    let (cu, cv) = ((uv[0] + uv[2]) / 2.0, (uv[1] + uv[3]) / 2.0);
    [cu - u, cv - v, cu + u, cv + v]
}

/// Is the picture shown the other way round: sideways, upside down?
pub fn flipped(s: &Source) -> (bool, bool) { (s.adjust.flip_x != matches!(s.kind, Kind::Camera { mirror: true, .. }), s.adjust.flip_y) }

/// Cut `crop` off. What stays visible keeps its place and size on the canvas.
pub fn set_crop(s: &mut Source, px: (u32, u32), aspect: f32, crop: [f32; 4]) {
    let old = s.adjust.crop;
    let r = content_rect(s, Some(px), aspect);
    s.adjust.crop = crop;
    s.adjust.repair();
    if s.shape == Shape::Circle || matches!(s.kind, Kind::Color { .. } | Kind::Slides { .. }) { return; }
    let new = s.adjust.crop;
    let (fx, fy) = flipped(s);
    let axis = |at: f32, len: f32, a: usize, b: usize, flip: bool| {
        let whole = len / (1.0 - old[a] - old[b]).max(0.01);
        // which side of the picture is left (or above) on the canvas
        let (a, b) = if flip { (b, a) } else { (a, b) };
        (at + (new[a] - old[a]) * whole, whole * (1.0 - new[a] - new[b]))
    };
    let ((x, w), (y, h)) = (axis(r[0], r[2], 0, 2, fx), axis(r[1], r[3], 1, 3, fy));
    s.rect = [x, y, w, h];
}

/// Drag an edge or corner with Alt: cut that side off. `s` as it was when the drag began.
pub fn crop_drag(s: &mut Source, px: (u32, u32), aspect: f32, h: (i32, i32), delta: (f32, f32)) {
    let r = content_rect(s, Some(px), aspect);
    let mut c = s.adjust.crop;
    let flip = flipped(s);
    for (side, d, len, flip, a, b) in [(h.0, delta.0, r[2], flip.0, 0, 2), (h.1, delta.1, r[3], flip.1, 1, 3)] {
        if side == 0 { continue; }
        let whole = len / (1.0 - c[a] - c[b]).max(0.01);
        let (i, other) = if (side < 0) != flip { (a, b) } else { (b, a) };
        c[i] = (c[i] - side as f32 * d / whole.max(0.001)).clamp(0.0, MAX_CROP - c[other]);
    }
    set_crop(s, px, aspect, c);
}

/// First box of a new source, once its size is known: big things fill the canvas, a camera sits in
/// the lower right corner, pictures and text come in at their own size, centred.
pub fn first_rect(kind: &Kind, px: (u32, u32), canvas: (u32, u32)) -> [f32; 4] {
    let (cw, ch) = (canvas.0 as f32, canvas.1 as f32);
    let (pw, ph) = (px.0.max(1) as f32, px.1.max(1) as f32);
    let fit = (cw / pw).min(ch / ph);
    let k = match kind {
        Kind::Display { .. } | Kind::Window { .. } | Kind::Video { .. } => fit,
        Kind::Slides { .. } => return [0.0, 0.0, 1.0, 1.0],
        Kind::Camera { .. } => (cw * 0.26 / pw).min(ch * 0.4 / ph),
        _ => fit.min(1.0),
    };
    let (w, h) = (pw * k / cw, ph * k / ch);
    if matches!(kind, Kind::Camera { .. }) { let m = 0.025; return [1.0 - w - m * ch / cw, 1.0 - h - m, w, h]; }
    [(1.0 - w) / 2.0, (1.0 - h) / 2.0, w, h]
}

/// Move `rect` so that its edges or centre meet those of the canvas or of `others` when closer
/// than `d`. Returns the guide lines that caught (x, y).
pub fn snap(rect: &mut [f32; 4], others: &[[f32; 4]], d: (f32, f32)) -> (Option<f32>, Option<f32>) {
    let axis = |i: usize, p: &mut f32, len: f32, d: f32| -> Option<f32> {
        let mut c = vec![(0.0, *p), (1.0, *p + len), (0.5, *p + len / 2.0)];
        for o in others {
            let (a, b) = (o[i], o[i] + o[i + 2]);
            c.extend([(a, *p), (b, *p + len), (a, *p + len), (b, *p), ((a + b) / 2.0, *p + len / 2.0)]);
        }
        let (line, at) = c.into_iter().min_by(|a, b| (a.0 - a.1).abs().total_cmp(&(b.0 - b.1).abs()))?;
        if (line - at).abs() > d { return None; }
        *p += line - at;
        Some(line)
    };
    let (w, h) = (rect[2], rect[3]);
    let gx = axis(0, &mut rect[0], w, d.0);
    let gy = axis(1, &mut rect[1], h, d.1);
    (gx, gy)
}

/// Drag a corner or edge. `h`: which sides move (-1 left/top, 0 none, 1 right/bottom). A corner
/// keeps the proportions unless `free`.
pub fn resize(r0: [f32; 4], h: (i32, i32), delta: (f32, f32), free: bool) -> [f32; 4] {
    const MIN: f32 = 0.02;
    let [x, y, w, hh] = r0;
    let mut nw = (w + delta.0 * h.0 as f32).max(MIN);
    let mut nh = (hh + delta.1 * h.1 as f32).max(MIN);
    if h.0 != 0 && h.1 != 0 && !free {
        let k = (nw / w).max(nh / hh).max(MIN / w).max(MIN / hh);
        nw = w * k;
        nh = hh * k;
    }
    let nx = if h.0 < 0 { x + w - nw } else { x };
    let ny = if h.1 < 0 { y + hh - nh } else { y };
    [nx, ny, nw, nh]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 4], b: [f32; 4]) { for i in 0..4 { assert!((a[i] - b[i]).abs() < 1e-3, "{a:?} {b:?}"); } }
    fn src(kind: Kind, rect: [f32; 4], shape: Shape) -> Source { Source { id: 1, name: "s".into(), kind, visible: true, locked: false, rect, shape, opacity: 1.0, key: None, adjust: Adjust::default(), placed: true } }

    #[test]
    fn picture_keeps_its_proportions() {
        let a = 16.0 / 9.0;
        let s = src(Kind::Display { device: String::new() }, [0.0, 0.0, 1.0, 1.0], Shape::Full);
        near(content_rect(&s, Some((3840, 2160)), a), [0.0, 0.0, 1.0, 1.0]);
        // the Book S display is 16:9; a 4:3 picture gets bars left and right
        near(content_rect(&s, Some((1024, 768)), a), [0.125, 0.0, 0.75, 1.0]);
        let c = src(Kind::Camera { link: None, mirror: false }, [0.0, 0.0, 1.0, 1.0], Shape::Circle);
        near(content_rect(&c, Some((1280, 720)), a), [0.21875, 0.0, 0.5625, 1.0]);
        near(content_uv(&c, (1280, 720)), [0.21875, 0.0, 0.78125, 1.0]);
    }

    #[test]
    fn corner_drag_keeps_the_opposite_corner() {
        let r = resize([0.2, 0.2, 0.4, 0.4], (-1, -1), (0.1, 0.1), false);
        near(r, [0.3, 0.3, 0.3, 0.3]);
        near(resize([0.2, 0.2, 0.4, 0.4], (1, 0), (0.1, 0.5), false), [0.2, 0.2, 0.5, 0.4]);
        let tiny = resize([0.2, 0.2, 0.4, 0.4], (1, 1), (-2.0, -2.0), false);
        assert!(tiny[2] >= 0.0199 && tiny[3] >= 0.0199);
    }

    #[test]
    fn snaps_to_edges_and_centre() {
        let mut r = [0.004, 0.3, 0.5, 0.41];
        let g = snap(&mut r, &[], (0.01, 0.01));
        assert_eq!((g.0, r[0]), (Some(0.0), 0.0));
        assert_eq!(g.1, Some(0.5));
        assert!((r[1] - 0.295).abs() < 1e-5);
        // and to another source: right edge against its left one
        let mut r = [0.105, 0.6, 0.2, 0.2];
        assert_eq!(snap(&mut r, &[[0.3, 0.1, 0.4, 0.3]], (0.01, 0.01)).0, Some(0.3));
        assert!((r[0] - 0.1).abs() < 1e-5);
    }

    /// Cropping never moves or scales what stays visible.
    #[test]
    fn crop_leaves_the_rest_in_place() {
        let (a, px) = (16.0 / 9.0, (1920, 1080));
        for mirror in [false, true] {
            // a quarter of the canvas wide, in its middle
            let start = src(Kind::Camera { link: None, mirror }, [0.25, 0.25, 0.5, 0.5], Shape::Full);
            // drag the left edge a quarter of the picture to the right
            let mut s = start.clone();
            crop_drag(&mut s, px, a, (-1, 0), (0.125, 0.3));
            near(content_rect(&s, Some(px), a), [0.375, 0.25, 0.375, 0.5]);
            near(content_uv(&s, px), if mirror { [0.0, 0.0, 0.75, 1.0] } else { [0.25, 0.0, 1.0, 1.0] });
            // and back again, further than it was
            crop_drag(&mut s, px, a, (-1, 0), (-0.4, 0.0));
            near(content_rect(&s, Some(px), a), [0.25, 0.25, 0.5, 0.5]);
            assert_eq!(s.adjust.crop, [0.0; 4]);
            // a corner, much too far
            crop_drag(&mut s, px, a, (1, 1), (-3.0, -3.0));
            let c = s.adjust.crop;
            assert!(c[0] + c[2] <= MAX_CROP + 1e-4 && c[1] + c[3] <= MAX_CROP + 1e-4 && s.rect[2] > 0.0);
            near([s.rect[0], s.rect[1], 0.0, 0.0], [0.25, 0.25, 0.0, 0.0]);
        }
        let mut c = src(Kind::Camera { link: None, mirror: false }, [0.0, 0.0, 1.0, 1.0], Shape::Circle);
        set_crop(&mut c, px, a, [0.5, 0.0, 0.0, 0.0]);
        near(content_rect(&c, Some(px), a), [0.21875, 0.0, 0.5625, 1.0]);
        near(content_uv(&c, px), [0.5, 0.05555, 1.0, 0.94444]);
    }

    #[test]
    fn texts_that_change() {
        let m = Moment { clock: (9, 5, 7), unix: 1_000, running: 3_725 };
        assert_eq!(Tick::Clock { secs: true }.text("", &m), "09:05:07");
        assert_eq!(Tick::Countdown { mins: 5, end: None }.text("Starting in", &m), "Starting in 05:00");
        assert_eq!(Tick::Countdown { mins: 5, end: Some(1_059) }.text("In # we go", &m), "In 00:59 we go");
        assert_eq!(Tick::Countdown { mins: 5, end: Some(900) }.text("", &m), "00:00");
        assert_eq!(Tick::Running.text("Live\n", &m), "Live\n1:02:05");
        assert_eq!(Tick::None.text("Nr. #1", &m), "Nr. #1");
    }

    #[test]
    fn studio_mode() {
        let mut s = Studio::new(Tier::Strong, None, false);
        let a = s.scene().id;
        s.set_prepare(true);
        s.add_scene("B");
        let id = s.add_source("c".into(), Kind::Color { color: [1; 3] });
        assert_eq!((s.program().id, s.takes), (a, 0));
        s.take();
        s.take(); // nothing new
        assert_eq!((s.program().sources.len(), s.takes), (1, 1));
        // work on the scene that is on air: seen only after the next take
        s.source_mut(id).unwrap().opacity = 0.5;
        assert_eq!(s.program().sources[0].opacity, 1.0);
        s.take();
        assert_eq!((s.program().sources[0].opacity, s.takes), (0.5, 2));
        s.current = 0;
        s.set_prepare(false);
        assert_eq!((s.current, s.program().id), (1, s.scenes[1].id));
    }

    #[test]
    fn sounds_of_programs() {
        let mut s = Studio::new(Tier::Strong, None, false);
        assert!(!s.sound.muted);
        for i in 0..8 { s.add_app(&format!("{i}.exe")); }
        s.add_app("3.EXE");
        assert_eq!((s.apps.len(), s.sound.muted), (APPS, true));
        // the others keep their place
        s.apps.remove(2);
        s.sound.muted = false;
        s.add_app("new.exe");
        assert_eq!((s.apps[5].slot, s.apps[4].slot, s.sound.muted), (2, 5, false));
        s.apps[0].slot = 99;
        s.apps[1].slot = 4;
        assert_eq!(s.repair().apps.iter().map(|a| a.slot).collect::<Vec<_>>(), [4, 3, 5, 2]);
    }

    #[test]
    fn settings_survive_saving_and_repair() {
        let mut s = Studio::new(Tier::Strong, Some(r"\\.\DISPLAY1".into()), true);
        assert_eq!((s.size, s.fps, s.recording(Tier::Strong).codec, s.recording(Tier::Strong).kbps), (Size::P1440, 60, Codec::Hevc, 37_000));
        let t: Studio = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(s, t);
        s.next_id = 0;
        s.current = 9;
        s.twitch.kbps = 90_000;
        s.rec_adv.b_frames = 50;
        s.scenes[0].sources[0].adjust.crop = [0.9, f32::NAN, 0.9, -1.0];
        let r = s.repair();
        assert_eq!((r.current, r.twitch.kbps), (0, 6_000));
        assert!(r.next_id > 2);
        let c = r.scenes[0].sources[0].adjust.crop;
        assert!(c[0] + c[2] <= MAX_CROP + 1e-4 && c[1] == 0.0 && c[3] == 0.0);
        let mut l = Studio::new(Tier::Light, None, false);
        assert!(!l.split_due(1e6, u64::MAX / 2, 10_000));
        l.split = Split::Time;
        assert!(!l.split_due(1799.9, 0, 10_000) && l.split_due(1800.0, 0, 10_000));
        l.split = Split::Size;
        assert!(!l.split_due(60.0, 3_990_000_000, 10_000) && l.split_due(60.0, 3_998_000_000, 10_000) && !l.split_due(2.0, 5_000_000_000, 10_000));
        l.split = Split::Off;
        let e = l.recording(Tier::Light);
        assert_eq!((l.size, l.fps, e.codec, e.kbps, e.b_frames()), (Size::P1080, 30, Codec::H264, 10_500, 0));
        // the same settings on a Snapdragon X: 60 fps and HEVC, but nothing chosen by hand changes
        let m = l.clone().moved_to(Tier::Middle, true);
        assert_eq!((m.size, m.fps, m.recording(Tier::Middle).codec, m.youtube.kbps, m.made_for), (Size::P1440, 60, Codec::Hevc, 24_000, Some(Tier::Middle)));
        let mine = Studio { size: Size::P720, made_for: None, ..l.clone() }.moved_to(Tier::Middle, true);
        assert_eq!((mine.size, mine.fps, mine.twitch.fps), (Size::P720, 30, 60));
        let back = Studio { fps: 30, ..m }.moved_to(Tier::Middle, true);
        assert_eq!(back.fps, 30);
        assert_eq!(l.clone().moved_to(Tier::Strong, true), l);
        assert_eq!((l.live(Tier::Light).kbps, l.live(Tier::Strong).b_frames()), (4_500, 2));
    }
}
