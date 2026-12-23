//! Project data model: tracks, clips, effects. Pure data + serialization, no UI or GPU code.

use serde::{Deserialize, Serialize};

use crate::anim::{Anim, Prop};

/// Project file format version. 0 = Splice / Cosmos Video 1.0 (no field), 1 = 1.1 (keyframes, anchor point).
/// Newer fields all have serde defaults, so every older file loads unchanged.
pub const PROJECT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    Video, Audio, Title,
    /// Screen effect: like an adjustment layer, its effects apply to everything below it.
    Adjust,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FxKind {
    ChromaKey, ColorCorrect, BlackWhite, Sepia, Blur, Sharpen, Vignette, Glow, Pixelate, Glitch, Grain, Invert, Mirror,
    // screen effects (work on any clip, made for Screen effect clips)
    Shake, Flash, ZoomPulse, Letterbox, LightLeak, Vhs,
}

pub struct ParamDef { pub name: &'static str, pub def: f32, pub min: f32, pub max: f32 }
pub struct FxDef { pub kind: FxKind, pub name: &'static str, pub category: &'static str, pub params: &'static [ParamDef], pub swatch: [u8; 3] }

const fn p(name: &'static str, def: f32, min: f32, max: f32) -> ParamDef { ParamDef { name, def, min, max } }

pub static FX_DEFS: &[FxDef] = &[
    FxDef { kind: FxKind::ChromaKey, name: "Chroma Key", category: "Keying", swatch: [47, 169, 90],
            params: &[p("Similarity", 0.12, 0.0, 0.5), p("Smoothness", 0.08, 0.0, 0.4), p("Spill removal", 0.6, 0.0, 1.0)] },
    FxDef { kind: FxKind::ColorCorrect, name: "Color Correct", category: "Color", swatch: [201, 122, 74],
            params: &[p("Exposure", 0.0, -3.0, 3.0), p("Contrast", 1.0, 0.0, 2.0), p("Saturation", 1.0, 0.0, 2.0), p("Temperature", 0.0, -1.0, 1.0)] },
    FxDef { kind: FxKind::BlackWhite, name: "Black & White", category: "Color", swatch: [122, 122, 128], params: &[p("Amount", 1.0, 0.0, 1.0)] },
    FxDef { kind: FxKind::Sepia, name: "Sepia", category: "Color", swatch: [154, 118, 80], params: &[p("Amount", 1.0, 0.0, 1.0)] },
    FxDef { kind: FxKind::Invert, name: "Invert", category: "Color", swatch: [90, 160, 200], params: &[p("Amount", 1.0, 0.0, 1.0)] },
    FxDef { kind: FxKind::Blur, name: "Gaussian Blur", category: "Blur", swatch: [77, 108, 140], params: &[p("Radius", 12.0, 0.0, 80.0)] },
    FxDef { kind: FxKind::Sharpen, name: "Sharpen", category: "Blur", swatch: [90, 127, 158], params: &[p("Amount", 0.8, 0.0, 3.0)] },
    FxDef { kind: FxKind::Vignette, name: "Vignette", category: "Stylize", swatch: [59, 59, 68], params: &[p("Amount", 0.6, 0.0, 1.0), p("Softness", 0.45, 0.05, 0.8)] },
    FxDef { kind: FxKind::Glow, name: "Glow", category: "Stylize", swatch: [217, 164, 65], params: &[p("Threshold", 0.6, 0.0, 1.0), p("Spread", 3.0, 1.0, 10.0), p("Intensity", 0.8, 0.0, 3.0)] },
    FxDef { kind: FxKind::Pixelate, name: "Pixelate", category: "Stylize", swatch: [94, 139, 90], params: &[p("Block size", 16.0, 1.0, 120.0)] },
    FxDef { kind: FxKind::Glitch, name: "Digital Glitch", category: "Stylize", swatch: [139, 79, 168], params: &[p("Offset", 6.0, 0.0, 40.0)] },
    FxDef { kind: FxKind::Grain, name: "Film Grain", category: "Stylize", swatch: [110, 100, 88], params: &[p("Amount", 0.12, 0.0, 0.6)] },
    FxDef { kind: FxKind::Mirror, name: "Mirror", category: "Distort", swatch: [70, 90, 120], params: &[p("Horizontal", 1.0, 0.0, 1.0), p("Vertical", 0.0, 0.0, 1.0)] },
    FxDef { kind: FxKind::Shake, name: "Camera Shake", category: "Screen", swatch: [96, 112, 140], params: &[p("Amount", 14.0, 0.0, 80.0), p("Speed", 9.0, 0.5, 30.0)] },
    FxDef { kind: FxKind::Flash, name: "Flash", category: "Screen", swatch: [230, 230, 236], params: &[p("Strength", 0.9, 0.0, 1.0), p("Flashes / s", 1.0, 0.1, 8.0)] },
    FxDef { kind: FxKind::ZoomPulse, name: "Zoom Pulse (beat)", category: "Screen", swatch: [75, 167, 255], params: &[p("Amount", 0.08, 0.0, 0.4), p("BPM", 120.0, 40.0, 200.0)] },
    FxDef { kind: FxKind::Letterbox, name: "Cinematic Bars", category: "Screen", swatch: [20, 20, 24], params: &[p("Aspect", 2.39, 1.0, 3.0)] },
    FxDef { kind: FxKind::LightLeak, name: "Light Leak", category: "Screen", swatch: [242, 150, 70], params: &[p("Strength", 0.6, 0.0, 1.5), p("Speed", 0.3, 0.0, 2.0)] },
    FxDef { kind: FxKind::Vhs, name: "VHS", category: "Screen", swatch: [120, 90, 150], params: &[p("Amount", 0.7, 0.0, 1.0)] },
];

pub fn fx_def(kind: FxKind) -> &'static FxDef { FX_DEFS.iter().find(|d| d.kind == kind).unwrap() }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Effect {
    pub kind: FxKind,
    pub enabled: bool,
    pub p: [f32; 4],
    /// Key colour for Chroma Key (linear 0..1 RGB).
    pub color: [f32; 3],
    /// Keyframes of numeric parameters (index into `p`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub anim: Vec<Anim<u8>>,
}

impl Effect {
    pub fn new(kind: FxKind) -> Self {
        let d = fx_def(kind);
        let mut p = [0.0; 4];
        for (i, pd) in d.params.iter().enumerate() { p[i] = pd.def; }
        Effect { kind, enabled: true, p, color: [0.0, 0.85, 0.2], anim: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TitleStyle { Centered, LowerThird, BigTitle }

/// Clip transitions (applied at the clip's start and/or end, over whatever is below it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FadeKind {
    Dissolve, DipToBlack, DipToWhite, SlideLeft, SlideRight, SlideUp, SlideDown,
    WipeLeft, WipeRight, Iris, Zoom, Blur, Typewriter, Pop,
}

impl FadeKind {
    pub const VIDEO: &'static [FadeKind] = &[
        FadeKind::Dissolve, FadeKind::DipToBlack, FadeKind::DipToWhite, FadeKind::SlideLeft, FadeKind::SlideRight,
        FadeKind::SlideUp, FadeKind::SlideDown, FadeKind::WipeLeft, FadeKind::WipeRight, FadeKind::Iris, FadeKind::Zoom, FadeKind::Blur,
    ];
    pub const TEXT: &'static [FadeKind] = &[
        FadeKind::Typewriter, FadeKind::Pop, FadeKind::SlideUp, FadeKind::Dissolve, FadeKind::Zoom, FadeKind::Blur, FadeKind::WipeRight,
    ];
    pub const ALL: &'static [FadeKind] = &[
        FadeKind::Dissolve, FadeKind::DipToBlack, FadeKind::DipToWhite, FadeKind::SlideLeft, FadeKind::SlideRight, FadeKind::SlideUp,
        FadeKind::SlideDown, FadeKind::WipeLeft, FadeKind::WipeRight, FadeKind::Iris, FadeKind::Zoom, FadeKind::Blur,
        FadeKind::Typewriter, FadeKind::Pop,
    ];
    pub fn name(self) -> &'static str {
        match self {
            FadeKind::Dissolve => "Cross Dissolve", FadeKind::DipToBlack => "Dip to Black", FadeKind::DipToWhite => "Dip to White",
            FadeKind::SlideLeft => "Slide Left", FadeKind::SlideRight => "Slide Right", FadeKind::SlideUp => "Slide Up",
            FadeKind::SlideDown => "Slide Down", FadeKind::WipeLeft => "Wipe Left", FadeKind::WipeRight => "Wipe Right",
            FadeKind::Iris => "Iris", FadeKind::Zoom => "Zoom", FadeKind::Blur => "Blur Dissolve",
            FadeKind::Typewriter => "Typewriter", FadeKind::Pop => "Pop",
        }
    }
    /// Index used by the compositor shader.
    pub fn shader_id(self) -> f32 { FadeKind::ALL.iter().position(|k| *k == self).unwrap_or(0) as f32 }
    pub fn text_only(self) -> bool { self == FadeKind::Typewriter }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Title {
    pub text: String,
    pub size: f32,
    pub color: [f32; 4],
    pub bg: [f32; 4],
    pub bold: bool,
    pub style: TitleStyle,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub kind: ClipKind,
    pub media: Option<usize>,
    pub track: usize,
    /// Timeline position, source in-point and duration, in seconds.
    pub start: f64,
    pub src_in: f64,
    pub dur: f64,
    /// Clips with the same non-zero link (video + its audio) move and trim together.
    pub link: u32,
    pub enabled: bool,
    // Transform (Resolve conventions: position in project pixels, +Y up, rotation CCW degrees)
    pub zoom: f32,
    pub pos: [f32; 2],
    pub rot: f32,
    pub opacity: f32,
    pub flip: [bool; 2],
    pub crop: [f32; 4], // left, top, right, bottom (0..1)
    pub fade_in: f32,
    pub fade_out: f32,
    pub fade_in_kind: FadeKind,
    pub fade_out_kind: FadeKind,
    /// GL Transition (by name) used instead of the built-in kind, if set.
    #[serde(default)] pub fade_in_gl: Option<String>,
    #[serde(default)] pub fade_out_gl: Option<String>,
    pub fx: Vec<Effect>,
    pub title: Option<Title>,
    pub volume: f32,
    /// Anchor point (project pixels from the picture centre, +Y up): position places this point,
    /// zoom and rotation pivot around it.
    #[serde(default)] pub anchor: [f32; 2],
    /// Keyframes of clip values (see anim.rs); empty = not animated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub anim: Vec<Anim<Prop>>,
    /// Playback speed: source seconds per timeline second (0.5 = half speed).
    #[serde(default = "normal_speed")] pub speed: f64,
    /// In-between pictures for slow motion and for clips with fewer frames than the project.
    #[serde(default)] pub smooth: Smooth,
}

fn normal_speed() -> f64 { 1.0 }
pub const SPEED_MIN: f64 = 0.05;
pub const SPEED_MAX: f64 = 8.0;

/// Smooth motion of a clip (render/interp.rs).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Smooth { #[default] Off, Fast, Best }

impl Clip {
    pub fn new(id: u32, kind: ClipKind, track: usize, start: f64, dur: f64) -> Self {
        Clip {
            id, kind, media: None, track, start, src_in: 0.0, dur, link: 0, enabled: true,
            zoom: 1.0, pos: [0.0, 0.0], rot: 0.0, opacity: 1.0, flip: [false, false], crop: [0.0; 4],
            fade_in: 0.0, fade_out: 0.0, fade_in_kind: FadeKind::Dissolve, fade_out_kind: FadeKind::Dissolve, fade_in_gl: None, fade_out_gl: None,
            fx: Vec::new(), title: None, volume: 1.0, anchor: [0.0; 2], anim: Vec::new(), speed: 1.0, smooth: Smooth::Off,
        }
    }
    pub fn end(&self) -> f64 { self.start + self.dur }
    /// Speed for calculations (a damaged file can't divide by zero).
    pub fn rate(&self) -> f64 { if self.speed.is_finite() { self.speed.clamp(SPEED_MIN, SPEED_MAX) } else { 1.0 } }
    /// Does the source have fewer frames than the project shows here (slowed down or a lower rate)?
    pub fn lacks_frames(&self, source_fps: f64, project_fps: f64) -> bool { source_fps * self.rate() < project_fps * 0.99 }
    /// Source time shown at timeline time `t`.
    pub fn src_at(&self, t: f64) -> f64 { self.src_in + (t - self.start) * self.rate() }
    pub fn active_at(&self, t: f64) -> bool { self.enabled && t >= self.start && t < self.end() }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Track {
    pub name: String,
    pub audio: bool,
    pub mute: bool,
    pub lock: bool,
    pub hide: bool,
    /// Added explicitly by the user: stays visible even when empty.
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    /// File format version (PROJECT_VERSION when written by this build).
    #[serde(default)] pub version: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// True until the user picks a format; the first imported video then sets size and frame rate.
    pub auto_format: bool,
    pub tracks: Vec<Track>,
    pub clips: Vec<Clip>,
    pub media_paths: Vec<String>,
    pub next_id: u32,
    pub next_link: u32,
    /// Named points on the timeline, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub markers: Vec<Marker>,
}

/// A named point on the timeline's ruler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub t: f64,
    #[serde(default)] pub name: String,
    /// Index into MARKER_COLORS.
    #[serde(default)] pub color: u8,
}

pub const MARKER_COLORS: [(&str, [u8; 3]); 8] = [("Blue", [75, 167, 255]), ("Cyan", [64, 207, 216]), ("Green", [84, 200, 120]), ("Yellow", [242, 201, 76]),
    ("Orange", [245, 146, 62]), ("Red", [240, 88, 88]), ("Pink", [240, 120, 190]), ("Purple", [160, 124, 240])];

impl Default for Project {
    fn default() -> Self {
        let tr = |n: &str, a: bool| Track { name: n.into(), audio: a, mute: false, lock: false, hide: false, pinned: false };
        Project {
            version: PROJECT_VERSION,
            name: "Untitled Project".into(), width: 1920, height: 1080, fps: 30.0, auto_format: true,
            tracks: vec![tr("Video 1", false), tr("Audio 1", true)],
            clips: Vec::new(), media_paths: Vec::new(), next_id: 1, next_link: 1, markers: Vec::new(),
        }
    }
}

impl Project {
    /// Repair what a damaged or hand-edited file can contain, so nothing later divides by zero, looks
    /// up a track or media file that isn't there, or finds keyframes out of order.
    /// `media`: number of files in the project's media list. Sound projects stay as they are.
    pub fn sanitize(&mut self, media: usize) {
        self.width = self.width.clamp(2, 16384);
        self.height = self.height.clamp(2, 16384);
        if !(1.0..=240.0).contains(&self.fps) { self.fps = 30.0; }
        for audio in [false, true] { if !self.tracks.iter().any(|t| t.audio == audio) { self.add_track(audio, false); } }
        let base = [self.video_tracks().next().unwrap_or(0), self.audio_tracks().next().unwrap_or(0)];
        self.clips.retain(|c| c.start.is_finite() && c.dur.is_finite() && c.dur > 0.0);
        const LONGEST: f64 = 1e6; // seconds, 11 days
        const HIGHEST: u32 = u32::MAX / 2; // room for new numbers
        fn fix(v: &mut f32, or: f32) { if !v.is_finite() { *v = or; } }
        let mut ids = std::collections::HashSet::new();
        let mut free = self.clips.iter().map(|c| c.id).filter(|i| *i < HIGHEST).max().unwrap_or(0) + 1;
        for c in &mut self.clips {
            if c.id >= HIGHEST || !ids.insert(c.id) { c.id = free; ids.insert(free); free += 1; }
            if c.link >= HIGHEST { c.link = 0; }
            if c.track >= self.tracks.len() { c.track = base[(c.kind == ClipKind::Audio) as usize]; }
            if c.media.is_some_and(|m| m >= media) { c.media = None; }
            c.start = c.start.clamp(0.0, LONGEST);
            c.dur = c.dur.min(LONGEST);
            c.src_in = if c.src_in.is_finite() { c.src_in.max(0.0) } else { 0.0 };
            fix(&mut c.zoom, 1.0);
            fix(&mut c.opacity, 1.0);
            fix(&mut c.volume, 1.0);
            for v in c.pos.iter_mut().chain(&mut c.anchor).chain(&mut c.crop).chain([&mut c.rot, &mut c.fade_in, &mut c.fade_out]) { fix(v, 0.0); }
            if let Some(t) = &mut c.title {
                fix(&mut t.size, 96.0);
                t.size = t.size.clamp(1.0, 2000.0);
                for v in t.color.iter_mut().chain(&mut t.bg) { fix(v, 1.0); }
            }
            for e in &mut c.fx {
                let d = fx_def(e.kind);
                for (i, v) in e.p.iter_mut().enumerate() { fix(v, d.params.get(i).map_or(0.0, |p| p.def)); }
                for v in &mut e.color { fix(v, 0.0); }
                e.anim.retain(|a| (a.p as usize) < d.params.len());
            }
            c.for_each_keys(|keys| {
                keys.retain(|k| k.v.is_finite() && k.t.unsigned_abs() < 100_000_000);
                keys.sort_by_key(|k| k.t);
                keys.dedup_by_key(|k| k.t);
                for k in keys { for i in &mut k.inf { *i = if i.is_finite() { i.clamp(0.0, 1.0) } else { crate::anim::DEFAULT_INFLUENCE }; } }
            });
        }
        self.markers.retain(|m| m.t.is_finite() && (0.0..=LONGEST).contains(&m.t));
        for m in &mut self.markers { m.color %= MARKER_COLORS.len() as u8; }
        self.sort_markers();
        self.next_id = self.next_id.clamp(free, HIGHEST.max(free));
        let link = self.clips.iter().map(|c| c.link).max().unwrap_or(0) + 1;
        self.next_link = self.next_link.clamp(link, HIGHEST.max(link));
    }
    /// Project file bytes (stamped with the current format version).
    pub fn to_json(&mut self) -> serde_json::Result<Vec<u8>> {
        self.version = PROJECT_VERSION;
        serde_json::to_vec_pretty(self)
    }
    pub fn end(&self) -> f64 { self.clips.iter().map(|c| c.end()).fold(0.0, f64::max) }
    pub fn frame(&self) -> f64 { 1.0 / self.fps.max(1.0) }
    pub fn snap_frame(&self, t: f64) -> f64 { (t * self.fps).round() / self.fps }
    pub fn clip(&self, id: u32) -> Option<&Clip> { self.clips.iter().find(|c| c.id == id) }
    pub fn clip_mut(&mut self, id: u32) -> Option<&mut Clip> { self.clips.iter_mut().find(|c| c.id == id) }
    /// Markers in order, one per frame.
    pub fn sort_markers(&mut self) {
        let fps = self.fps.max(1.0);
        self.markers.sort_by(|a, b| a.t.total_cmp(&b.t));
        self.markers.dedup_by_key(|m| (m.t * fps).round() as i64);
    }
    pub fn marker_at(&self, t: f64) -> Option<usize> { self.markers.iter().position(|m| ((m.t - t) * self.fps).round() == 0.0) }
    pub fn alloc_id(&mut self) -> u32 { let i = self.next_id; self.next_id += 1; i }
    pub fn alloc_link(&mut self) -> u32 { let i = self.next_link; self.next_link += 1; i }
    pub fn video_tracks(&self) -> impl Iterator<Item = usize> + '_ { (0..self.tracks.len()).filter(|&i| !self.tracks[i].audio) }
    pub fn audio_tracks(&self) -> impl Iterator<Item = usize> + '_ { (0..self.tracks.len()).filter(|&i| self.tracks[i].audio) }
    pub fn track_used(&self, i: usize) -> bool { self.clips.iter().any(|c| c.track == i) }
    /// A track is shown if it holds a clip, was added by the user, or is the base V1 / A1 track.
    pub fn track_visible(&self, i: usize) -> bool {
        let t = &self.tracks[i];
        t.pinned || self.track_used(i)
            || Some(i) == if t.audio { self.audio_tracks().next() } else { self.video_tracks().next() }
    }
    /// New video tracks stack on top, new audio tracks go below.
    pub fn add_track(&mut self, audio: bool, pinned: bool) -> usize {
        let n = if audio { self.audio_tracks().count() } else { self.video_tracks().count() } + 1;
        self.tracks.push(Track { name: format!("{} {n}", if audio { "Audio" } else { "Video" }), audio, mute: false, lock: false, hide: false, pinned });
        self.tracks.len() - 1
    }
    /// Remove empty, non-pinned tracks (keeping one video and one audio base track) and renumber.
    pub fn compact_tracks(&mut self) {
        let first_v = self.video_tracks().next();
        let first_a = self.audio_tracks().next();
        let keep: Vec<bool> = (0..self.tracks.len())
            .map(|i| self.tracks[i].pinned || self.track_used(i) || Some(i) == first_v || Some(i) == first_a).collect();
        if keep.iter().all(|k| *k) { return; }
        let mut map = vec![0usize; self.tracks.len()];
        let mut n = 0;
        for i in 0..self.tracks.len() { map[i] = n; if keep[i] { n += 1; } }
        let mut i = 0;
        self.tracks.retain(|_| { let k = keep[i]; i += 1; k });
        for c in &mut self.clips { c.track = map[c.track]; }
        // keep names in order: Video 1, Video 2, … / Audio 1, …
        let (mut v, mut a) = (0, 0);
        for t in &mut self.tracks {
            if t.name.starts_with("Video ") || t.name.starts_with("Audio ") {
                if t.audio { a += 1; t.name = format!("Audio {a}"); } else { v += 1; t.name = format!("Video {v}"); }
            }
        }
    }

    /// First unlocked video track above V1 that is free during [t0, t1), creating one if needed.
    pub fn free_video_track_above(&mut self, t0: f64, t1: f64) -> usize {
        let vids: Vec<usize> = self.video_tracks().skip(1).collect();
        for tr in vids {
            if !self.tracks[tr].lock && !self.clips.iter().any(|c| c.track == tr && c.start < t1 && c.end() > t0) { return tr; }
        }
        self.add_track(false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Key;

    #[test]
    fn a_damaged_project_is_repaired() {
        let mut p = Project { width: 0, height: 0, fps: 0.0, next_id: 0, next_link: 0, ..Default::default() };
        p.tracks.clear();
        for id in [3, 3, u32::MAX] {
            let mut c = Clip::new(id, ClipKind::Audio, 9, -5.0, 1.0);
            (c.media, c.link, c.zoom, c.src_in) = (Some(7), 4, f32::INFINITY, -1.0);
            c.anim = vec![Anim { p: Prop::PosX, keys: vec![Key::new(5, 1.0), Key::new(-3, 2.0), Key::new(5, 3.0), Key::new(i32::MIN, 0.0), Key::new(8, f32::INFINITY)] }];
            p.clips.push(c);
        }
        p.clips.push(Clip::new(8, ClipKind::Video, 0, 0.0, -1.0));
        p.sanitize(2);
        assert_eq!((p.width, p.height, p.fps, p.tracks.len(), p.clips.len()), (2, 2, 30.0, 2, 3));
        let mut ids: Vec<u32> = p.clips.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert!(ids.len() == 3 && p.next_id > ids[2] && p.next_link > 4);
        for c in &mut p.clips {
            assert!(p.tracks[c.track].audio && c.media.is_none() && c.start == 0.0 && c.src_in == 0.0 && c.zoom == 1.0);
            assert_eq!(c.anim[0].keys.iter().map(|k| k.t).collect::<Vec<_>>(), [-3, 5]);
            c.shift_keys(4, 30.0);
        }
    }

    #[test]
    fn a_sound_project_stays_as_it_is() {
        let mut p = Project { fps: 24000.0 / 1001.0, ..Default::default() };
        let (id, link) = (p.alloc_id(), p.alloc_link());
        let mut c = Clip::new(id, ClipKind::Video, 0, 1.5, 2.0);
        (c.media, c.link) = (Some(0), link);
        c.fx.push(Effect::new(FxKind::ChromaKey));
        p.clips.push(c);
        let before = p.to_json().unwrap();
        p.sanitize(1);
        assert_eq!(before, p.to_json().unwrap());
    }
}
