//! Application state and user-level actions (shared by toolbar buttons, shortcuts and drag & drop).

use std::path::{Path, PathBuf};
use std::time::Instant;

use egui_dock::{DockState, NodeIndex};

use crate::anim::{self, Chan, Ease, KeyClip, Prop};
use crate::edit::{self, History};
use crate::export::{Codec, Settings};
use crate::media::{Library, MediaKind};
use crate::model::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab { Library, Viewer, Inspector, Timeline, Deliver }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool { Select, Trim, Blade }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LibTab { Media, Effects, Titles, Transitions }

/// Window material, like Windows 11's own apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    /// Opacity of panel backgrounds over the backdrop.
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.55, Backdrop::Acrylic => 0.42 } }
}

/// Small per-user settings file: %LOCALAPPDATA%\GalaxyStudio\Video\settings.json
#[derive(serde::Serialize, serde::Deserialize)]
pub struct UserSettings {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default)] pub palette: usize,
    /// Shortcut overrides: action id → bindings ("Ctrl+Shift+Z").
    #[serde(default)] pub keys: std::collections::BTreeMap<String, Vec<String>>,
    /// Build optimized media automatically for heavy files.
    #[serde(default = "yes")] pub auto_optimize: bool,
    /// Preview quality at startup.
    #[serde(default)] pub default_quality: u8,
    /// Style generation: bumped when a new default look ships (moves users to it once).
    #[serde(default)] pub style_v: u8,
    /// Viewer: snap while transforming in the preview, and which guides are on.
    #[serde(default = "yes")] pub viewer_snap: bool,
    #[serde(default)] pub guides: [bool; 3],
    /// Timeline: the viewer shows the frame under the mouse (hover skimming), and its audio.
    #[serde(default = "yes")] pub skim: bool,
    #[serde(default)] pub skim_audio: bool,
    /// The one-time "S splits at the mouse" hint was shown.
    #[serde(default)] pub hint_split: bool,
    /// Keep a copy of unsaved changes every minute (autosave.rs).
    #[serde(default = "yes")] pub autosave: bool,
}
fn yes() -> bool { true }

/// The defaults of a file with nothing in it, so a first start and an older file agree.
impl Default for UserSettings {
    fn default() -> Self { serde_json::from_str("{}").expect("every setting has a default") }
}

impl UserSettings {
    /// Everything the app keeps between runs, gathered from the live state.
    pub fn from_app(app: &App) -> Self {
        UserSettings { backdrop: app.backdrop, palette: app.palette, keys: app.keymap.overrides(), auto_optimize: app.auto_optimize,
            default_quality: match app.quality { Quality::Auto => 0, Quality::Full => 1, Quality::Half => 2, Quality::Quarter => 3 }, style_v: 1,
            viewer_snap: app.viewer_snap, guides: app.guides, skim: app.skim_on, skim_audio: app.skim_audio, hint_split: app.hint_split, autosave: app.autosave.on }
    }
    fn path() -> PathBuf {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("Video").join("settings.json")
    }
    /// One-time move of the old "Splice" data folder (settings, caches, packs) to GalaxyStudio\\Video.
    pub fn migrate() {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let (old, new) = (base.join("Splice"), base.join("GalaxyStudio").join("Video"));
        if old.exists() && !new.exists() {
            let _ = std::fs::create_dir_all(base.join("GalaxyStudio"));
            let _ = std::fs::rename(&old, &new);
        }
    }

    pub fn load() -> Self {
        let mut s: Self = std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // v1: the approved Windows 11 × One UI look becomes the default palette once
        if s.style_v < 1 { s.palette = 2; s.style_v = 1; s.save(); }
        // the suite's shared theme wins (set from any Cosmos Suite app)
        if let Ok(b) = std::fs::read(Self::suite_path())
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
                match v["backdrop"].as_str() { Some("Solid") => s.backdrop = Backdrop::Solid, Some("Mica") => s.backdrop = Backdrop::Mica, Some("Acrylic") => s.backdrop = Backdrop::Acrylic, _ => {} }
                match v["palette"].as_str() { Some("Orange") => s.palette = 0, Some("Windows 11 (black & blue)") => s.palette = 1, Some("Windows 11 × One UI") => s.palette = 2, _ => {} }
            }
        s
    }
    /// Suite-wide theme shared by every Cosmos Suite app.
    fn suite_path() -> PathBuf {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio").join("suite.json")
    }

    /// This app's own file. The shared theme is only written when it was changed here (`save_theme`).
    pub fn save(&self) {
        let p = Self::path();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = write_replace(&p, &b); }
    }

    /// The theme was changed here: tell the other apps, keeping whatever else they store in the file.
    pub fn save_theme(&self) {
        let p = Self::suite_path();
        let old = std::fs::read(&p).unwrap_or_default();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        if let Ok(b) = serde_json::to_vec_pretty(&with_theme(&old, self.backdrop, self.palette)) { let _ = write_replace(&p, &b); }
    }
}

/// The suite's shared settings (`old`: the file's bytes) with this theme in them.
fn with_theme(old: &[u8], backdrop: Backdrop, palette: usize) -> serde_json::Value {
    let mut v = serde_json::from_slice(old).ok().filter(|v: &serde_json::Value| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v["backdrop"] = format!("{backdrop:?}").into();
    v["palette"] = crate::ui::PALETTE_NAMES.get(palette).copied().unwrap_or("Windows 11 × One UI").into();
    v
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality { Auto, Full, Half, Quarter }

/// What is being dragged from the library onto the timeline / inspector.
#[derive(Clone, Debug)]
pub enum DragItem {
    GlTransition(String), ScreenFx(FxKind), Media(usize), Effect(FxKind), Title(TitleStyle), Transition(FadeKind) }

pub struct DeliverState {
    pub preset: usize,
    pub codec: Codec,
    pub width: u32,
    pub height: u32,
    /// Frame rate of the video, None = the project's.
    pub fps: Option<f64>,
    pub bitrate_mbps: f32,
    pub hardware: bool,
    pub name: String,
    pub folder: PathBuf,
    pub last_output: Option<PathBuf>,
    pub message: String,
    /// An older video had the wanted name, so this one got a number.
    pub kept_older: bool,
    /// Files on the timeline that can't be opened: asked about before rendering.
    pub missing: Vec<String>,
    /// The answer to "Render" is below the button: scroll it into view once.
    pub reveal: bool,
}

pub struct Preset { pub name: &'static str, pub detail: &'static str, pub codec: Codec, pub size: Option<(u32, u32)>, pub mbps: f32 }
pub static PRESETS: &[Preset] = &[
    Preset { name: "YouTube 1080p", detail: "H.264 · 1920×1080 · 16 Mbit/s", codec: Codec::H264, size: Some((1920, 1080)), mbps: 16.0 },
    Preset { name: "YouTube 4K", detail: "H.265 · 3840×2160 · 45 Mbit/s", codec: Codec::Hevc, size: Some((3840, 2160)), mbps: 45.0 },
    Preset { name: "Vertical – Shorts, Reels, TikTok", detail: "H.264 · 1080×1920 · 12 Mbit/s", codec: Codec::H264, size: Some((1080, 1920)), mbps: 12.0 },
    Preset { name: "Master quality", detail: "H.265 · project size · 50 Mbit/s", codec: Codec::Hevc, size: None, mbps: 50.0 },
    Preset { name: "Small file – share in chat", detail: "H.264 · 1280×720 · 5 Mbit/s", codec: Codec::H264, size: Some((1280, 720)), mbps: 5.0 },
];

/// Our One UI context menu for timeline keyframes (open at `pos`).
pub struct KeyMenu { pub pos: egui::Pos2, pub opened: Instant, pub clip: u32 }

/// Name, colour and removal of a marker, open at `pos`.
pub struct MarkerMenu {
    pub pos: egui::Pos2, pub opened: Instant,
    /// Where the marker is (its place in the list can change).
    pub t: f64,
    /// The first change made an undo step.
    pub changed: bool,
}

/// What was asked for while the project had unsaved changes; carried out once the user has answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Leave {
    Close,
    /// Open another project; `same_view` also brings back the timeline zoom and scroll ("Reopen").
    Open { path: PathBuf, same_view: bool },
}

pub struct App {
    pub proj: Project,
    /// The project as it was last saved or opened (file bytes). None: never saved.
    saved: Option<Vec<u8>>,
    /// The "Save changes?" question is on screen.
    pub leaving: Option<Leave>,
    /// Everything is saved and the question is only about the export that is running.
    pub leaving_export: bool,
    /// It just appeared: put the keyboard focus on Save.
    pub leaving_new: bool,
    pub hist: History,
    pub lib: Library,
    pub sel: Vec<u32>,
    pub playhead: f64,
    pub playing: bool,
    pub speed: f64,
    pub play_origin: (f64, Instant),
    pub tool: Tool,
    pub snapping: bool,
    pub linked: bool,
    pub px_per_sec: f32,
    pub scroll: f64,
    /// Timeline: vertical scroll of the track area (points).
    pub vscroll: f32,
    pub dock: DockState<Tab>,
    pub lib_tab: LibTab,
    pub fx_category: &'static str,
    pub search: String,
    pub quality: Quality,
    pub program_tex: Option<egui::TextureId>,
    pub viewer_px: (u32, u32),
    pub frame_dirty: bool,
    pub deliver: DeliverState,
    pub export_request: Option<Settings>,
    pub export_progress: Option<(f32, f64, f64)>,
    pub cancel_export: bool,
    pub status: String,
    pub project_path: Option<PathBuf>,
    pub mark: (Option<f64>, Option<f64>),
    pub pending_undo: Option<Project>,
    pub gpu_name: String,
    pub hw_decode: bool,
    pub fit_request: bool,
    /// A scrub/jump gesture is in progress: the viewer may show keyframes for speed.
    pub scrubbing: bool,
    /// Performance overlay (Ctrl+Shift+P): (ui fps, last render ms, decoders, working set MB)
    pub perf_hud: bool,
    /// Window material: solid, or Windows 11 Mica / Acrylic showing through the panels.
    pub backdrop: Backdrop,
    /// False when the GPU path can't do per-pixel alpha (then only Solid is offered).
    pub translucent_ok: bool,
    /// Index into ui::PALETTES.
    pub palette: usize,
    /// Preview: snap moved/scaled clips to the frame centre and edges.
    pub viewer_snap: bool,
    /// Current shortcuts (defaults + user overrides).
    pub keymap: crate::keymap::Keymap,
    /// Settings window.
    pub settings_open: bool,
    pub settings_page: u8,
    /// Shortcut editor: the action waiting for a key press.
    pub key_listen: Option<&'static str>,
    pub auto_optimize: bool,
    /// Short-lived message in the settings window.
    pub settings_msg: String,
    /// Close all decoders next frame (their files changed, e.g. optimized media deleted).
    pub dec_reset: bool,
    /// Library → Transitions: search text for GL Transitions.
    pub gl_search: String,
    /// Battery / AC state (status bar; background jobs back off when constrained).
    pub power: crate::power::Power,
    /// Preview guides: centre cross, rule-of-thirds grid, safe areas.
    pub guides: [bool; 3],
    pub perf: (f32, f32, usize, f32),
    /// Cosmos Update: "Update ready" chip, Updates settings card, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close the window at the end of this frame (restart to update / roll back).
    pub quit: bool,
    pub last_marker_color: u8,
    /// M was pressed.
    pub marker_wanted: bool,
    // ---- keyframes
    /// Value last touched in the Inspector: what K adds/removes a keyframe for.
    pub kf_prop: Option<Chan>,
    /// Selected keyframe diamonds on the timeline: (clip, clip-local frame).
    pub kf_sel: Vec<(u32, i32)>,
    pub kf_clipboard: Vec<KeyClip>,
    /// Timeline: show keyframe diamonds on every clip, not only the selected one.
    pub kf_show_all: bool,
    pub key_menu: Option<KeyMenu>,
    /// The clips' menu (right-click or long-press): where, and since when.
    pub clip_menu: Option<(egui::Pos2, Instant)>,
    pub marker_menu: Option<MarkerMenu>,
    /// Copied clips, for pasting them or their attributes.
    pub clipboard: Vec<Clip>,
    /// Ctrl+V pastes what was copied last: clips, or keyframes.
    pub clips_last: bool,
    /// The "Paste attributes" question is on screen; what is ticked there.
    pub paste_open: bool,
    pub attributes: edit::Attributes,
    pub autosave: crate::autosave::Autosave,
    // ---- hover skimming (Premiere / Final Cut Pro)
    /// Time under the mouse over the timeline's tracks while skimming is on (frame-snapped);
    /// None otherwise and always during playback. The viewer shows this frame instead of the playhead's.
    pub skim: Option<f64>,
    /// The skimmer moved this frame: decode fast (nearest keyframe) instead of the exact frame.
    pub skim_moving: bool,
    /// The timeline's skimmer for the next frame (ui::draw moves it into `skim`).
    pub skim_next: Option<f64>,
    pub skim_on: bool,
    pub skim_audio: bool,
    pub hint_split: bool,
    /// "Reopen last project" card on the empty start screen (never opened automatically).
    pub reopen_offer: Option<PathBuf>,
    /// Timeline zoom, scroll and vertical scroll saved with it (restored by "Reopen").
    pub reopen_view: (f32, f64, f32),
}

pub fn default_dock() -> DockState<Tab> {
    let mut d = DockState::new(vec![Tab::Viewer]);
    let s = d.main_surface_mut();
    // split_* returns [old, new]; the fraction is the share of the left/top pane
    let [top, _timeline] = s.split_below(NodeIndex::root(), 0.58, vec![Tab::Timeline]);
    let [viewer, _library] = s.split_left(top, 0.22, vec![Tab::Library]);
    let [_viewer, _inspector] = s.split_right(viewer, 0.72, vec![Tab::Inspector, Tab::Deliver]);
    d
}

impl App {
    pub fn new(gpu_name: String, hw_decode: bool) -> Self {
        // read settings.json + suite.json once (was five reads on the start path)
        let us = UserSettings::load();
        let videos = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Videos")).unwrap_or_else(|| PathBuf::from("."));
        App {
            proj: Project::default(), saved: None, leaving: None, leaving_export: false, leaving_new: false, hist: History::new(), lib: Library::new(), sel: Vec::new(),
            playhead: 0.0, playing: false, speed: 1.0, play_origin: (0.0, Instant::now()),
            tool: Tool::Select, snapping: true, linked: true, px_per_sec: 60.0, scroll: 0.0, vscroll: 0.0,
            dock: default_dock(), lib_tab: LibTab::Media, fx_category: "All", search: String::new(),
            quality: match us.default_quality { 1 => Quality::Full, 2 => Quality::Half, 3 => Quality::Quarter, _ => Quality::Auto }, program_tex: None, viewer_px: (960, 540), frame_dirty: true,
            deliver: DeliverState {
                preset: 0, codec: Codec::H264, width: 1920, height: 1080, fps: None, bitrate_mbps: 16.0, hardware: true,
                name: "Untitled Project".into(), folder: videos, last_output: None, message: String::new(), kept_older: false, missing: Vec::new(), reveal: false,
            },
            export_request: None, export_progress: None, cancel_export: false, status: String::new(),
            project_path: None, mark: (None, None), pending_undo: None, gpu_name, hw_decode, fit_request: false, scrubbing: false, perf_hud: false, backdrop: us.backdrop, translucent_ok: true, palette: us.palette, viewer_snap: us.viewer_snap,
            keymap: crate::keymap::Keymap::from_overrides(&us.keys), settings_open: false, settings_page: 0, key_listen: None,
            auto_optimize: us.auto_optimize, settings_msg: String::new(), dec_reset: false, gl_search: String::new(), power: Default::default(), guides: us.guides, perf: (0.0, 0.0, 0, 0.0),
            upd: galaxy_update::ui::Updater::new(crate::APP_ID, env!("CARGO_PKG_VERSION")), quit: false, last_marker_color: 0, marker_wanted: false,
            kf_prop: None, kf_sel: Vec::new(), kf_clipboard: Vec::new(), kf_show_all: false, key_menu: None, clip_menu: None, marker_menu: None, clipboard: Vec::new(), clips_last: false,
            paste_open: false, attributes: edit::Attributes { effects: true, transform: true, crop: true, opacity: true, volume: true }, autosave: crate::autosave::Autosave::new(us.autosave),
            skim: None, skim_moving: false, skim_next: None, skim_on: us.skim, skim_audio: us.skim_audio, hint_split: us.hint_split, reopen_offer: None, reopen_view: (60.0, 0.0, 0.0),
        }
    }

    /// Persist the viewer's snap/guides toggles (changed from the View menu or Settings).
    pub fn save_view_prefs(&self) { UserSettings::from_app(self).save(); }

    /// P / toolbar / View menu: hover skimming on or off (remembered).
    pub fn toggle_skim(&mut self) {
        self.skim_on = !self.skim_on;
        if !self.skim_on { self.skim_next = None; if self.skim.take().is_some() { self.frame_dirty = true; } }
        self.status = if self.skim_on { "Skimming on: the viewer shows the frame under the mouse.".into() } else { "Skimming off.".into() };
        self.save_view_prefs();
    }

    pub fn snapshot(&mut self) { self.hist.push(&self.proj); self.frame_dirty = true; }
    /// Something is open over the timeline that uses the keyboard itself.
    pub fn menu_open(&self) -> bool {
        self.key_menu.is_some() || self.clip_menu.is_some() || self.marker_menu.is_some() || self.paste_open || self.leaving.is_some() || !self.autosave.found.is_empty()
    }
    pub fn undo(&mut self) { if self.hist.undo(&mut self.proj) { self.sel.clear(); self.kf_sel.clear(); self.frame_dirty = true; } }
    pub fn redo(&mut self) { if self.hist.redo(&mut self.proj) { self.sel.clear(); self.kf_sel.clear(); self.frame_dirty = true; } }

    // ------------------------------------------------------------------ playback
    pub fn toggle_play(&mut self) { if self.playing { self.stop() } else { self.play(1.0) } }
    pub fn play(&mut self, speed: f64) {
        if self.playhead >= self.proj.end() - 1e-3 && speed > 0.0 { self.playhead = 0.0; }
        self.playing = true;
        self.speed = speed;
        self.play_origin = (self.playhead, Instant::now());
    }
    pub fn play_origin_key(&self) -> (f64, Instant) { self.play_origin }
    pub fn stop(&mut self) { self.playing = false; self.speed = 1.0; self.frame_dirty = true; }
    pub fn seek(&mut self, t: f64) {
        let t = self.proj.snap_frame(t.clamp(0.0, self.proj.end().max(0.0) + 3600.0));
        if (t - self.playhead).abs() > 1e-9 { self.playhead = t; self.frame_dirty = true; }
        if self.playing { self.play_origin = (self.playhead, Instant::now()); }
    }
    pub fn step_frames(&mut self, n: f64) { self.stop(); self.seek(self.playhead + n * self.proj.frame()); }
    pub fn jump_edit(&mut self, forward: bool) {
        let pts = edit::edit_points(&self.proj);
        let t = self.playhead;
        let target = if forward { pts.into_iter().find(|&p| p > t + 1e-6) } else { pts.into_iter().rev().find(|&p| p < t - 1e-6) };
        if let Some(p) = target { self.stop(); self.seek(p); }
    }

    // ------------------------------------------------------------------ editing actions
    pub fn import_paths(&mut self, paths: Vec<PathBuf>) {
        for p in paths { self.lib.import(p); }
        self.lib_tab = LibTab::Media;
    }

    /// Called when media finished probing: the first video sets the project format (like Resolve).
    pub fn on_media_ready(&mut self, idx: usize) {
        let m = &self.lib.items[idx];
        if self.proj.auto_format && m.kind == MediaKind::Video && self.proj.clips.is_empty() {
            let (w, h) = m.disp_size();
            if w > 0 && h > 0 {
                self.proj.width = (w & !1).max(2);
                self.proj.height = (h & !1).max(2);
                // some files give their clock (1000, 90000) as the frame rate
                self.proj.fps = if (1.0..=240.0).contains(&m.fps) { m.fps } else { 30.0 };
                self.proj.auto_format = false;
            }
        }
        self.frame_dirty = true;
    }

    /// The track something new goes on: the one asked for, else the first of its kind that isn't
    /// locked. None (with a message) if it is locked.
    fn target_track(&mut self, wanted: Option<usize>, audio: bool) -> Option<usize> {
        let p = &self.proj;
        let tr = wanted.filter(|&i| p.tracks[i].audio == audio)
            .or_else(|| (0..p.tracks.len()).find(|&i| p.tracks[i].audio == audio && !p.tracks[i].lock))
            .filter(|&i| !p.tracks[i].lock);
        if tr.is_none() { self.status = "That track is locked. Unlock it first.".into(); }
        tr
    }

    /// Place media on the timeline (video + linked audio), overwriting what's there.
    pub fn place_media(&mut self, mi: usize, t: f64, vtrack: Option<usize>, atrack: Option<usize>) -> Option<u32> {
        let m = self.lib.items.get(mi)?;
        if !m.ready { self.status = format!("{} is still importing…", m.name); return None; }
        let t = self.proj.snap_frame(t.max(0.0));
        let dur = if m.kind == MediaKind::Image { 5.0 } else { m.duration.max(self.proj.frame()) };
        let (kind, has_audio) = (m.kind, m.has_audio);
        let vt = if kind != MediaKind::Audio { Some(self.target_track(vtrack, false)?) } else { None };
        let at = if has_audio { Some(self.target_track(atrack, true)?) } else { None };
        let link = if kind == MediaKind::Video && has_audio { self.proj.alloc_link() } else { 0 };
        let mut first = None;
        if let Some(tr) = vt {
            edit::overwrite_region(&mut self.proj, tr, t, t + dur, &[]);
            let id = self.proj.alloc_id();
            let mut c = Clip::new(id, ClipKind::Video, tr, t, dur);
            c.media = Some(mi);
            c.link = link;
            self.proj.clips.push(c);
            first = Some(id);
        }
        if let Some(tr) = at {
            edit::overwrite_region(&mut self.proj, tr, t, t + dur, &[]);
            let id = self.proj.alloc_id();
            let mut c = Clip::new(id, ClipKind::Audio, tr, t, dur);
            c.media = Some(mi);
            c.link = link;
            self.proj.clips.push(c);
            first.get_or_insert(id);
        }
        self.frame_dirty = true;
        first
    }

    /// Append media to the end of the timeline (Samsung-style "tap to add").
    pub fn append_media(&mut self, mi: usize) {
        self.snapshot();
        let end = self.proj.end();
        if let Some(id) = self.place_media(mi, end, None, None) { self.sel = vec![id]; self.fit_request = true; } else { self.hist.cancel_last(); }
    }

    pub fn add_title(&mut self, style: TitleStyle, t: f64, track: Option<usize>) {
        self.snapshot();
        let t = self.proj.snap_frame(t.max(0.0));
        let tr = match track.filter(|&i| !self.proj.tracks[i].audio) {
            Some(i) => { let Some(i) = self.target_track(Some(i), false) else { self.hist.cancel_last(); return }; i }
            None => self.proj.free_video_track_above(t, t + 5.0),
        };
        edit::overwrite_region(&mut self.proj, tr, t, t + 5.0, &[]);
        let id = self.proj.alloc_id();
        let mut c = Clip::new(id, ClipKind::Title, tr, t, 5.0);
        c.title = Some(Title {
            text: match style { TitleStyle::LowerThird => "Name · Role".into(), TitleStyle::BigTitle => "BIG TITLE".into(), TitleStyle::Centered => "Your text".into() },
            size: 96.0, color: [1.0; 4], bg: [0.05, 0.05, 0.08, 0.78], bold: true, style,
        });
        c.fade_in = 0.3;
        c.fade_out = 0.3;
        self.proj.clips.push(c);
        self.sel = vec![id];
        self.frame_dirty = true;
    }

    pub fn add_effect(&mut self, ids: &[u32], kind: FxKind) {
        let ids: Vec<u32> = ids.iter().copied().filter(|id| self.proj.clip(*id).is_some_and(|c| c.kind != ClipKind::Audio)).collect();
        if ids.is_empty() { self.status = "Select a video clip or title first, or drop the effect onto one.".into(); return; }
        self.snapshot();
        for id in ids { if let Some(c) = self.proj.clip_mut(id) { c.fx.push(Effect::new(kind)); } }
    }

    pub fn add_transition(&mut self, id: u32, kind: FadeKind, at_start: Option<bool>) {
        self.snapshot();
        let ids = edit::with_links(&self.proj, &[id]);
        for cid in ids {
            if let Some(c) = self.proj.clip_mut(cid) {
                let base = if kind == FadeKind::Typewriter { 1.2 } else { 0.6 };
                let d = (c.dur as f32 * 0.4).min(base);
                // audio clips get a plain fade
                let k = if c.kind == ClipKind::Audio { FadeKind::Dissolve } else { kind };
                if at_start != Some(false) { c.fade_in = d; c.fade_in_kind = k; c.fade_in_gl = None; }
                if at_start != Some(true) { c.fade_out = d; c.fade_out_kind = k; c.fade_out_gl = None; }
            }
        }
    }

    /// Apply a GL Transition. On a clip's start it blends from the previous clip on the same track
    /// (which keeps playing underneath); on the end of a last clip it transitions to what's below.
    pub fn add_gl_transition(&mut self, id: u32, name: &str, at_start: Option<bool>) {
        if self.proj.clip(id).is_none_or(|c| c.kind == ClipKind::Audio) { return; }
        self.snapshot();
        // linked audio gets a plain crossfade of the same length
        let ids = edit::with_links(&self.proj, &[id]);
        for cid in ids {
            if let Some(c) = self.proj.clip_mut(cid) {
                let d = (c.dur as f32 * 0.4).min(1.0);
                let audio = c.kind == ClipKind::Audio;
                if at_start != Some(false) { c.fade_in = d; c.fade_in_kind = FadeKind::Dissolve; c.fade_in_gl = (!audio).then(|| name.to_string()); }
                if at_start == Some(false) { c.fade_out = d; c.fade_out_kind = FadeKind::Dissolve; c.fade_out_gl = (!audio).then(|| name.to_string()); }
            }
        }
    }

    /// Screen effect: a clip on its own track above everything at time `t` (default 3 s) whose
    /// effects apply to the whole picture below it. Dropping on an existing screen effect adds to it.
    pub fn add_screen_fx(&mut self, kind: FxKind, t: f64, onto: Option<u32>) {
        self.snapshot();
        if let Some(id) = onto.filter(|id| self.proj.clip(*id).is_some_and(|c| c.kind == ClipKind::Adjust)) {
            if let Some(c) = self.proj.clip_mut(id) { c.fx.push(Effect::new(kind)); }
            self.sel = vec![id];
            return;
        }
        let tr = self.proj.free_video_track_above(t, t + 3.0);
        let id = self.proj.alloc_id();
        let mut c = Clip::new(id, ClipKind::Adjust, tr, t, 3.0);
        c.fx.push(Effect::new(kind));
        self.proj.clips.push(c);
        self.sel = vec![id];
        self.frame_dirty = true;
    }

    /// Where S / Ctrl+B cut: the skimmer while the mouse is over the timeline, else the playhead.
    pub fn split_time(&self) -> f64 { self.skim.filter(|_| !self.playing).unwrap_or(self.playhead) }

    /// S / Ctrl+B: the selected clips crossing the cut, else every clip there on unlocked tracks
    /// (linked video + audio together). One undo step.
    pub fn split(&mut self) {
        let t = self.split_time();
        let ids = edit::split_targets(&self.proj, t, &self.sel, self.linked);
        if ids.is_empty() {
            self.status = if self.skim.is_some() { "Nothing under the mouse to split.".into() } else { "Nothing under the playhead to split.".into() };
            return;
        }
        self.snapshot(); // only now, so a split that cuts nothing keeps the redo history
        edit::split_at(&mut self.proj, t, Some(&ids));
    }

    pub fn delete_selected(&mut self, ripple: bool) {
        if self.sel.is_empty() { return; }
        let ids = if self.linked { edit::with_links(&self.proj, &self.sel) } else { self.sel.clone() };
        if ids.iter().all(|i| self.proj.clip(*i).is_none_or(|c| self.proj.tracks[c.track].lock)) { self.status = "That track is locked. Unlock it first.".into(); return; }
        self.snapshot();
        edit::delete(&mut self.proj, &ids, ripple);
        self.proj.compact_tracks();
        self.sel.clear();
    }

    /// Ctrl+C: the selected keyframes, else the selected clips (with their linked partners).
    pub fn copy(&mut self) {
        if !self.kf_sel.is_empty() { self.kf_copy(); return; }
        if self.sel.is_empty() { self.status = "Select a clip to copy.".into(); return; }
        let ids = if self.linked { edit::with_links(&self.proj, &self.sel) } else { self.sel.clone() };
        self.clipboard = self.proj.clips.iter().filter(|c| ids.contains(&c.id)).cloned().collect();
        self.clips_last = true;
        let n = self.clipboard.len();
        self.status = format!("Copied {n} clip{}. Ctrl+V pastes at the playhead, Alt+V pastes only the effects and settings.", if n == 1 { "" } else { "s" });
    }

    pub fn cut(&mut self) {
        if !self.kf_sel.is_empty() || self.sel.is_empty() { return; }
        self.copy();
        self.delete_selected(false);
    }

    /// Ctrl+V: at the playhead, over what is there.
    pub fn paste(&mut self) {
        if !self.clips_last { self.kf_paste(); return; }
        if self.clipboard.is_empty() { return; }
        self.snapshot();
        self.sel = edit::paste_clips(&mut self.proj, &self.clipboard, self.playhead);
        self.kf_sel.clear();
        let n = self.sel.len();
        self.status = format!("Pasted {n} clip{} at the playhead.", if n == 1 { "" } else { "s" });
    }

    /// Alt+V: ask what to take over from the copied clip.
    pub fn ask_attributes(&mut self) {
        if self.clipboard.is_empty() { self.status = "Copy a clip first (Ctrl+C), then select the clips that should get its effects and settings.".into(); }
        else if self.sel.is_empty() { self.status = "Select the clips that should get the effects and settings.".into(); }
        else { self.paste_open = true; }
    }

    pub fn paste_attributes(&mut self) {
        let ids = if self.linked { edit::with_links(&self.proj, &self.sel) } else { self.sel.clone() };
        self.snapshot();
        self.kf_sel.clear();
        let n = edit::paste_attributes(&mut self.proj, &self.clipboard, &ids, self.attributes);
        if n == 0 { self.hist.cancel_last(); self.status = "Nothing to paste there: the track is locked, or the copied clip has none of these settings.".into(); }
        else { self.status = format!("Pasted onto {n} clip{}.", if n == 1 { "" } else { "s" }); }
    }

    /// M: a marker at the playhead, or the menu of the one that is there already.
    pub fn marker(&mut self, at: egui::Pos2) {
        let t = self.proj.snap_frame(self.playhead);
        if self.proj.marker_at(t).is_some() { self.marker_menu = Some(MarkerMenu { pos: at, opened: Instant::now(), t, changed: false }); return; }
        self.snapshot();
        // the colour used last
        let color = self.last_marker_color;
        self.proj.markers.push(Marker { t, name: String::new(), color });
        self.proj.sort_markers();
        self.status = "Marker added. Press M again to name it, Shift+Up and Shift+Down jump between markers.".into();
    }

    pub fn jump_marker(&mut self, forward: bool) {
        let t = self.playhead;
        let half = self.proj.frame() * 0.5;
        let to = if forward { self.proj.markers.iter().find(|m| m.t > t + half) } else { self.proj.markers.iter().rev().find(|m| m.t < t - half) };
        match to.map(|m| (m.t, m.name.clone())) {
            Some((t, name)) => { self.stop(); self.seek(t); if !name.is_empty() { self.status = name; } }
            None => self.status = if self.proj.markers.is_empty() { "No markers yet. M adds one at the playhead.".into() } else { "No more markers that way.".into() },
        }
    }

    pub fn toggle_enable(&mut self) {
        if self.sel.is_empty() { return; }
        self.snapshot();
        let ids = self.sel.clone();
        for id in ids { if let Some(c) = self.proj.clip_mut(id) { c.enabled = !c.enabled; } }
    }

    // ------------------------------------------------------------------ keyframes
    /// The clip keyframe commands work on: the first selected clip.
    pub fn kf_clip(&self) -> Option<u32> { self.sel.first().copied().filter(|id| self.proj.clip(*id).is_some()) }

    /// Values that K adds/removes a keyframe for: the value last touched in the Inspector, else
    /// every animated value of the clip, else position (pictures), volume (audio) or mix (screen effects).
    pub fn kf_targets(&self) -> Vec<Chan> {
        let Some(c) = self.kf_clip().and_then(|id| self.proj.clip(id)) else { return vec![] };
        if let Some(ch) = self.kf_prop.filter(|ch| chan_fits(c, *ch)) { return vec![ch]; }
        let anim = c.anim_chans();
        if !anim.is_empty() { return anim; }
        match c.kind {
            ClipKind::Audio => vec![Chan::Clip(Prop::Volume)],
            ClipKind::Adjust => vec![Chan::Clip(Prop::Opacity)],
            _ => vec![Chan::Clip(Prop::PosX), Chan::Clip(Prop::PosY)],
        }
    }

    /// K: add a keyframe at the playhead for the target values, or remove the ones there.
    /// While playing it stops playback instead (Resolve's J/K/L habit).
    pub fn kf_toggle(&mut self) {
        if self.playing { self.stop(); return; }
        let chans = self.kf_targets();
        let Some(id) = self.kf_clip() else { self.status = "Select a clip to add keyframes.".into(); return };
        let (fps, t) = (self.proj.fps.max(1.0), self.playhead);
        let c = self.proj.clip(id).unwrap();
        if !c.active_at(t) { self.status = "Move the playhead over the clip to add a keyframe there.".into(); return; }
        let f = c.key_frame_at(t, fps);
        let has = chans.iter().any(|ch| c.keys(*ch).iter().any(|k| k.t == f));
        self.snapshot();
        let c = self.proj.clip_mut(id).unwrap();
        for ch in &chans {
            let here = c.keys(*ch).iter().any(|k| k.t == f);
            if here == has { c.toggle_key(*ch, f); }
        }
        let names: Vec<String> = chans.iter().map(|ch| chan_name(c, *ch)).collect();
        self.status = format!("{} keyframe: {}", if has { "Removed" } else { "Added" }, names.join(", "));
    }

    /// Shift+K / Alt+K: move the playhead to the next / previous keyframe of the selected clip.
    pub fn kf_jump(&mut self, forward: bool) {
        let Some(c) = self.kf_clip().and_then(|id| self.proj.clip(id)) else { return };
        let fps = self.proj.fps.max(1.0);
        let here = c.local_frame(self.playhead, fps) as i32;
        let times = c.key_times();
        let target = if forward { times.into_iter().find(|&t| t > here) } else { times.into_iter().rev().find(|&t| t < here) };
        if let Some(f) = target { let t = c.start + f as f64 / fps; self.stop(); self.seek(t); }
    }

    /// Selected diamonds of one clip (frames).
    pub fn kf_sel_times(&self, clip: u32) -> Vec<i32> { self.kf_sel.iter().filter(|s| s.0 == clip).map(|s| s.1).collect() }

    pub fn kf_delete_selected(&mut self) {
        if self.kf_sel.is_empty() { return; }
        self.snapshot();
        let sel = std::mem::take(&mut self.kf_sel);
        for id in sel.iter().map(|s| s.0).collect::<std::collections::BTreeSet<_>>() {
            let times: Vec<i32> = sel.iter().filter(|s| s.0 == id).map(|s| s.1).collect();
            if let Some(c) = self.proj.clip_mut(id) { c.delete_keys_at(&times); }
        }
        self.status = format!("Deleted {} keyframe{}.", sel.len(), if sel.len() == 1 { "" } else { "s" });
    }

    pub fn kf_set_ease(&mut self, e: Ease) {
        if self.kf_sel.is_empty() { return; }
        self.snapshot();
        for (id, t) in self.kf_sel.clone() { if let Some(c) = self.proj.clip_mut(id) { c.set_ease_at(&[t], e); } }
    }

    pub fn kf_copy(&mut self) {
        let Some(&(id, _)) = self.kf_sel.first() else { return };
        let times = self.kf_sel_times(id);
        if let Some(c) = self.proj.clip(id) { self.kf_clipboard = anim::copy_keys(c, &times); }
        self.clips_last = false;
        self.status = format!("Copied {} keyframe{}.", times.len(), if times.len() == 1 { "" } else { "s" });
    }

    /// Paste onto the selected clip, starting at the playhead.
    pub fn kf_paste(&mut self) {
        let Some(id) = self.kf_clip() else { self.status = "Select the clip to paste the keyframes onto.".into(); return };
        if self.kf_clipboard.is_empty() { return; }
        let fps = self.proj.fps.max(1.0);
        let at = self.proj.clip(id).map(|c| c.key_frame_at(self.playhead, fps)).unwrap_or(0);
        self.snapshot();
        let clip = self.kf_clipboard.clone();
        let n = self.proj.clip_mut(id).map_or(0, |c| anim::paste_keys(c, &clip, at));
        if n == 0 { self.hist.cancel_last(); self.status = "Those keyframes don't fit this clip.".into(); }
        else {
            let span: std::collections::BTreeSet<i32> = clip.iter().map(|k| at + k.dt).collect();
            self.kf_sel = span.into_iter().map(|t| (id, t)).collect();
            self.status = format!("Pasted {n} keyframe{}.", if n == 1 { "" } else { "s" });
        }
    }

    pub fn apply_preset(&mut self, i: usize) {
        let p = &PRESETS[i];
        self.deliver.preset = i;
        self.deliver.codec = p.codec;
        let (w, h) = p.size.unwrap_or((self.proj.width, self.proj.height));
        self.deliver.width = w;
        self.deliver.height = h;
        self.deliver.bitrate_mbps = p.mbps;
    }

    pub fn set_format(&mut self, w: u32, h: u32) {
        self.snapshot();
        self.proj.width = w;
        self.proj.height = h;
        self.proj.auto_format = false;
    }

    /// Change the project's frame rate (clips and keyframes stay where they are in time).
    pub fn set_fps(&mut self, fps: f64) {
        if (self.proj.fps - fps).abs() < 1e-6 { return; }
        self.snapshot();
        edit::set_fps(&mut self.proj, fps);
        self.clipboard.clear(); // its keyframes count the old frames
        self.proj.auto_format = false;
        self.kf_sel.clear();
        self.playhead = self.proj.snap_frame(self.playhead);
        self.frame_dirty = true;
    }

    /// Clips without smooth motion that would repeat pictures at `fps`.
    pub fn repeating(&self, fps: f64) -> Vec<u32> {
        self.proj.clips.iter().filter(|c| c.enabled && c.kind == ClipKind::Video && c.smooth == Smooth::Off && !self.proj.tracks[c.track].hide)
            .filter(|c| c.media.and_then(|m| self.lib.items.get(m)).is_some_and(|m| m.ready && m.kind == MediaKind::Video && c.lacks_frames(m.fps, fps)))
            .map(|c| c.id).collect()
    }

    /// Turn on smooth motion for `ids` (one undo step).
    pub fn smooth_clips(&mut self, ids: &[u32]) {
        self.snapshot();
        for id in ids { if let Some(c) = self.proj.clip_mut(*id) { c.smooth = Smooth::Fast; } }
    }

    /// Set the playback speed of a clip and what is linked to it.
    pub fn set_speed(&mut self, id: u32, speed: f64) {
        self.snapshot();
        let ids = if self.linked { edit::with_links(&self.proj, &[id]) } else { vec![id] };
        // a slower clip looks best with in-between pictures: switch them on once, by itself
        for i in &ids {
            if let Some(c) = self.proj.clip_mut(*i)
                && c.kind == ClipKind::Video && speed < 1.0 && c.rate() >= 1.0 && c.smooth == Smooth::Off { c.smooth = Smooth::Fast; }
        }
        edit::set_speed(&mut self.proj, &ids, speed);
        self.kf_sel.clear();
        self.stop();
        self.frame_dirty = true;
    }

    pub fn focus_tab(&mut self, tab: Tab) {
        if let Some(path) = self.dock.find_tab(&tab) {
            let _ = self.dock.set_active_tab(path);
        } else {
            self.dock.push_to_focused_leaf(tab);
        }
    }

    /// `anyway`: also when files on the timeline can't be opened (their clips are black or silent then).
    pub fn request_export(&mut self, anyway: bool) {
        self.deliver.reveal = true;
        self.deliver.missing.clear();
        self.deliver.message.clear();
        if self.proj.clips.is_empty() { self.deliver.message = "The timeline is empty: add some clips first.".into(); return; }
        let n = self.still_importing();
        if n > 0 {
            self.deliver.message = if n == 1 { "One file on the timeline is still being imported. Try again in a moment.".into() }
                else { format!("{n} files on the timeline are still being imported. Try again in a moment.") };
            return;
        }
        if !anyway {
            self.deliver.missing = self.used_media().filter(|m| m.error.is_some()).map(|m| m.name.clone()).collect();
            if !self.deliver.missing.is_empty() { return; }
        }
        let ext = "mp4";
        let mut name: String = self.deliver.name.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
        if name.trim().is_empty() { name = "Export".into(); }
        let _ = std::fs::create_dir_all(&self.deliver.folder);
        // Never write over a file we didn't just export ourselves, above all not over imported media
        // (a project named like its clip, exported into the clip's folder).
        let last = self.deliver.last_output.clone().filter(|p| !self.lib.items.iter().any(|m| same_path(&m.path, p)));
        let path = free_path(&self.deliver.folder, &name, ext, |p| p.exists() && !last.as_ref().is_some_and(|l| same_path(l, p)));
        self.deliver.kept_older = path.file_stem().is_some_and(|s| s.to_string_lossy() != name.as_str());
        let (w, h) = (self.deliver.width & !1, self.deliver.height & !1);
        self.export_request = Some(Settings {
            path, codec: self.deliver.codec, width: w.max(16), height: h.max(16), fps: self.deliver.fps.unwrap_or(self.proj.fps),
            bitrate_kbps: (self.deliver.bitrate_mbps * 1000.0) as u32, audio_kbps: 192, hardware: self.deliver.hardware,
        });
        self.stop();
    }

    /// The files on the timeline, each once.
    fn used_media(&self) -> impl Iterator<Item = &crate::media::Media> {
        let mut m: Vec<usize> = self.proj.clips.iter().filter(|c| c.enabled).filter_map(|c| c.media).collect();
        m.sort_unstable();
        m.dedup();
        m.into_iter().filter_map(|i| self.lib.items.get(i))
    }

    /// The user showed where a file is that couldn't be opened. Others with their name in the same
    /// folder come back with it: usually the whole folder was moved.
    pub fn found_media(&mut self, idx: usize, path: PathBuf) {
        let dir = path.parent().map(Path::to_path_buf);
        self.lib.found_at(idx, path);
        let mut n = 1;
        for i in 0..self.lib.items.len() {
            let m = &self.lib.items[i];
            if m.error.is_none() || m.path.exists() { continue; }
            if let (Some(d), Some(name)) = (&dir, m.path.file_name()) && d.join(name).is_file() { let p = d.join(name); self.lib.found_at(i, p); n += 1; }
        }
        self.dec_reset = true;
        self.frame_dirty = true;
        self.deliver.missing.clear();
        self.status = if n == 1 { "Found. Save the project to keep the new place.".into() } else { format!("Found {n} files there. Save the project to keep the new places.") };
    }

    /// How many files on the timeline are still being read. Exporting now would leave them black or silent.
    fn still_importing(&self) -> usize {
        self.used_media().filter(|m| m.importing()).count()
    }

    // ------------------------------------------------------------------ project files
    fn media_paths(&self) -> Vec<String> { self.lib.items.iter().map(|m| m.path.to_string_lossy().into_owned()).collect() }

    /// Would leaving this project lose work? Compares what a save would write with what was last
    /// saved, so undoing back to the saved state counts as saved. A new project counts once it has clips.
    /// Serializes the whole project: only call it when leaving, not every frame.
    pub fn unsaved(&self) -> bool { is_unsaved(&self.proj, self.media_paths(), self.saved.as_deref()) }

    /// Close the window, or open another project; asks first when that would lose work.
    pub fn leave(&mut self, to: Leave) {
        // the running export reads this project's media
        if matches!(to, Leave::Open { .. }) && self.export_progress.is_some() { self.status = "Wait for the export to finish, then open the project.".into(); return; }
        let unsaved = self.unsaved();
        self.leaving_export = !unsaved && self.export_progress.is_some();
        if unsaved || self.leaving_export { self.leaving = Some(to); self.leaving_new = true; } else { self.leave_now(to); }
    }

    /// Carry it out without asking (nothing to lose, or already answered).
    pub fn leave_now(&mut self, to: Leave) {
        self.leaving = None;
        match to {
            Leave::Close => { self.autosave.nothing_to_keep(); self.quit = true; }
            Leave::Open { path, same_view } => {
                self.open(path);
                if same_view {
                    // the same place on the timeline instead of zooming to fit
                    self.fit_request = false;
                    (self.px_per_sec, self.scroll, self.vscroll) = self.reopen_view;
                }
            }
        }
    }

    pub fn save(&mut self, path: PathBuf) {
        self.proj.media_paths = self.media_paths();
        match self.proj.to_json() {
            Ok(bytes) => match write_replace(&path, &bytes) {
                Ok(_) => { self.autosave.saved(&path); self.saved = Some(bytes); self.status = format!("Saved {}", path.display()); self.project_path = Some(path); }
                Err(e) => self.status = format!("Couldn't save: {e}"),
            },
            Err(e) => self.status = format!("Couldn't save: {e}"),
        }
    }

    /// A minute after something changed: keep a copy beside the project's own file (autosave.rs).
    pub fn autosave(&mut self, wait: bool) {
        let mut p = self.proj.clone();
        p.media_paths = self.media_paths();
        let same = |b: &Vec<u8>| self.saved.as_ref().map_or(p.clips.is_empty(), |s| s == b);
        let Ok(bytes) = p.clone().to_json() else { return };
        if same(&bytes) { self.autosave.nothing_to_keep(); return; }
        let project = self.project_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        self.autosave.keep(bytes, crate::autosave::Note { project, name: p.name, copy: PathBuf::new(), playhead: self.playhead }, wait);
    }

    /// Bring back what only a copy holds after a crash. It counts as unsaved until it's saved.
    pub fn restore(&mut self, note: &Path, n: &crate::autosave::Note) {
        // files handed over at the start (--import) stay
        let added = if self.project_path.is_none() { self.media_paths() } else { Vec::new() };
        self.open(n.copy.clone());
        if self.saved.is_some() || self.proj.clips.is_empty() { return; } // couldn't be read: the status line says why
        let own = PathBuf::from(&n.project);
        let changed = std::fs::metadata(&own).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
        self.autosave.restored(note, n);
        self.seek(n.playhead);
        self.status = "Your changes are back. Save to keep them.".into();
        // saved again somewhere else since then: don't write over that
        if !n.project.is_empty() && changed.is_none_or(|t| t <= crate::autosave::time_of(&n.copy)) { self.project_path = Some(own); }
        else if changed.is_some() { self.status = "Your changes are back. The project's file was changed since, so save under a new name.".into(); }
        self.import_paths(added.into_iter().map(PathBuf::from).collect());
    }

    pub fn open(&mut self, path: PathBuf) {
        // the running export reads this project's media
        if self.export_progress.is_some() { self.status = "Wait for the export to finish, then open the project.".into(); return; }
        let Ok(bytes) = std::fs::read(&path) else { self.status = "Couldn't read that project.".into(); return };
        let mut p = match serde_json::from_slice::<Project>(&bytes) {
            Ok(p) => p,
            Err(e) => {
                crate::media::log(&format!("can't open {}: {e}", path.display()));
                self.status = if serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|v| v["clips"].is_array()) { format!("This project has a mistake in it and can't be opened: {e}") }
                    else { "That file isn't a Cosmos Studio project.".into() };
                return;
            }
        };
        let newer = p.version > PROJECT_VERSION;
        let copy = crate::autosave::is_copy(&path);
        self.lib = Library::new();
        // a file listed twice is imported once: point its clips at that one
        let at: Vec<usize> = p.media_paths.iter().map(|mp| self.lib.import(beside_project(PathBuf::from(mp), &path))).collect();
        for c in &mut p.clips { c.media = c.media.and_then(|m| at.get(m).copied()); }
        p.sanitize(self.lib.items.len());
        self.proj = p;
        // a project still called "Untitled Project" takes its file's name
        if !copy && (self.proj.name.trim().is_empty() || self.proj.name == "Untitled Project")
            && let Some(stem) = path.file_stem() { self.proj.name = stem.to_string_lossy().into_owned(); }
        self.proj.media_paths = self.media_paths();
        // an automatic copy: saving asks for a place, and until then it counts as unsaved
        self.saved = if copy { None } else { self.proj.to_json().ok() };
        self.autosave.new_project();
        self.hist = History::new();
        self.sel.clear();
        self.kf_sel.clear();
        self.kf_prop = None;
        self.key_menu = None;
        self.clip_menu = None;
        self.marker_menu = None;
        self.paste_open = false;
        self.clipboard.clear(); // counts the old library's files
        self.pending_undo = None;
        self.mark = (None, None);
        self.stop();
        self.reopen_offer = None;
        if newer { self.status = "This project was saved by a newer Cosmos Studio: some settings may be missing. Update to edit it safely.".into(); }
        self.playhead = 0.0;
        self.deliver.name = self.proj.name.clone();
        self.project_path = (!copy).then_some(path);
        if copy { self.status = "This is an older copy. Save it to keep it.".into(); }
        self.frame_dirty = true;
        self.fit_request = true;
    }
}

/// See `App::unsaved`. `media`: the library's files now (the project's own list is only filled on saving).
fn is_unsaved(proj: &Project, media: Vec<String>, saved: Option<&[u8]>) -> bool {
    let Some(saved) = saved else { return !proj.clips.is_empty() };
    let mut p = proj.clone();
    p.media_paths = media;
    p.to_json().map_or(true, |now| now != saved)
}

/// Same file as far as Windows is concerned (names ignore upper/lower case).
fn same_path(a: &Path, b: &Path) -> bool { a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() }

/// Where a project's file is: if it is gone, a file of that name next to the project (the folder was
/// moved or copied to another PC).
fn beside_project(media: PathBuf, project: &Path) -> PathBuf {
    if media.exists() { return media; }
    match (project.parent(), media.file_name()) { (Some(d), Some(n)) if d.join(n).is_file() => d.join(n), _ => media }
}

/// `folder\name.ext`, or "name (2).ext", "name (3).ext"… while `taken`.
fn free_path(folder: &Path, name: &str, ext: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let mut p = folder.join(format!("{name}.{ext}"));
    let mut n = 2;
    while taken(&p) { p = folder.join(format!("{name} ({n}).{ext}")); n += 1; }
    p
}

/// Write next to `path`, then swap it in, so a crash or a full disk can't leave half a project.
pub fn write_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let r = std::fs::File::create(&tmp)
        .and_then(|mut f| { std::io::Write::write_all(&mut f, bytes)?; f.sync_all() })
        .and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

pub fn timecode(t: f64, fps: f64) -> String {
    let fps_i = fps.round().max(1.0) as i64;
    let total = (t * fps).round() as i64;
    let f = total % fps_i;
    let s = total / fps_i;
    format!("{:02}:{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60, f)
}

/// Can this clip have channel `ch`? (Volume only on audio, picture values only on pictures.)
pub fn chan_fits(c: &Clip, ch: Chan) -> bool {
    match ch {
        Chan::Clip(Prop::Volume) => c.kind == ClipKind::Audio,
        Chan::Clip(Prop::Opacity) => c.kind != ClipKind::Audio,
        Chan::Clip(_) => !matches!(c.kind, ClipKind::Audio | ClipKind::Adjust),
        Chan::Fx(i, p) => c.fx.get(i as usize).is_some_and(|e| (p as usize) < fx_def(e.kind).params.len()),
    }
}

/// Plain-words name of a channel ("Zoom", "Gaussian Blur · Radius").
pub fn chan_name(c: &Clip, ch: Chan) -> String {
    match ch {
        Chan::Clip(Prop::Opacity) if c.kind == ClipKind::Adjust => "Mix".into(),
        Chan::Clip(p) => p.name().into(),
        Chan::Fx(i, p) => c.fx.get(i as usize).map(|e| { let d = fx_def(e.kind); format!("{} · {}", d.name, d.params.get(p as usize).map_or("?", |x| x.name)) }).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_project_finds_its_files() {
        let d = std::env::temp_dir().join(format!("studio-moved-{}", std::process::id()));
        std::fs::create_dir_all(d.join("old")).unwrap();
        for f in ["here.mp4", "old/there.mp4", "there.mp4"] { std::fs::write(d.join(f), b"x").unwrap(); }
        let p = d.join("a.galaxyvideo");
        assert_eq!(beside_project(d.join("gone/here.mp4"), &p), d.join("here.mp4"));
        assert_eq!(beside_project(d.join("old/there.mp4"), &p), d.join("old/there.mp4"));
        assert_eq!(beside_project(d.join("gone/lost.mp4"), &p), d.join("gone/lost.mp4"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn export_name_steps_aside_for_existing_files() {
        let d = Path::new("v");
        assert_eq!(free_path(d, "Trip", "mp4", |_| false), d.join("Trip.mp4"));
        let taken = [d.join("Trip.mp4"), d.join("Trip (2).mp4")];
        assert_eq!(free_path(d, "Trip", "mp4", |p| taken.iter().any(|t| t == p)), d.join("Trip (3).mp4"));
        assert!(same_path(Path::new("C:/V/Trip.MP4"), Path::new("c:/v/trip.mp4")));
    }

    #[test]
    fn the_theme_keeps_other_shared_settings() {
        let v = with_theme(br#"{"remember_windows":false,"palette":"Orange"}"#, Backdrop::Mica, 2);
        assert_eq!(v, serde_json::json!({ "remember_windows": false, "backdrop": "Mica", "palette": "Windows 11 × One UI" }));
        assert_eq!(with_theme(b"broken", Backdrop::Solid, 0), serde_json::json!({ "backdrop": "Solid", "palette": "Orange" }));
    }

    #[test]
    fn first_start_has_the_documented_defaults() {
        let s = UserSettings::default();
        assert!(s.auto_optimize && s.viewer_snap && s.skim && !s.skim_audio);
    }

    #[test]
    fn unsaved_only_when_work_would_be_lost() {
        let mut p = Project::default();
        assert!(!is_unsaved(&p, vec!["a.mp4".into()], None)); // nothing on the timeline yet
        let id = p.alloc_id();
        p.clips.push(Clip::new(id, ClipKind::Video, 0, 0.1, 1.0 / 3.0));
        assert!(is_unsaved(&p, vec![], None));
        // saved, written and read back (as after opening the file): clean
        let media = vec!["a.mp4".to_string()];
        p.media_paths = media.clone();
        let saved = p.to_json().unwrap();
        assert!(!is_unsaved(&p, media.clone(), Some(&saved)));
        let mut opened: Project = serde_json::from_slice(&saved).unwrap();
        assert!(!is_unsaved(&opened, media.clone(), Some(&saved)));
        // an edit, a new media file, and undoing the edit
        opened.clips[0].opacity = 0.5;
        assert!(is_unsaved(&opened, media.clone(), Some(&saved)));
        opened.clips[0].opacity = 1.0;
        assert!(!is_unsaved(&opened, media, Some(&saved)));
        assert!(is_unsaved(&opened, vec!["a.mp4".into(), "b.mp4".into()], Some(&saved)));
    }

    #[test]
    fn save_replaces_and_leaves_no_temp_file() {
        let p = std::env::temp_dir().join(format!("gv-save-{}.galaxyvideo", std::process::id()));
        write_replace(&p, b"one").unwrap();
        write_replace(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert!(!PathBuf::from(format!("{}.tmp", p.display())).exists());
        std::fs::remove_file(&p).unwrap();
    }
}
