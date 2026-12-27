//! Application state and user-level actions (shared by buttons, shortcuts, drag & drop).
//! Undo is automatic: the runtime commits a snapshot whenever the project changed and no
//! gesture (pointer drag, text entry) is in progress, so edits never need explicit bookkeeping.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use egui_dock::{DockState, NodeIndex};

use crate::export::Format;
use crate::media::Media;
use crate::model::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab { Project, Viewer, Effects, Controls, Timeline, RenderQueue }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool { Select, Hand, Anchor, Shape, Pen, Text }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Res { Auto, Full, Half, Quarter }

impl Res {
    pub const ALL: [Res; 4] = [Res::Auto, Res::Full, Res::Half, Res::Quarter];
    pub fn name(self) -> &'static str { match self { Res::Auto => "Auto", Res::Full => "Full", Res::Half => "Half", Res::Quarter => "Quarter" } }
}

/// Window material, like Windows 11's own apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    /// Opacity of panel backgrounds over the backdrop.
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.62, Backdrop::Acrylic => 0.5 } }
}

fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}

/// %LOCALAPPDATA%\GalaxyStudio\Motion
pub fn data_dir() -> PathBuf {
    let d = suite_dir().join("Motion");
    let _ = std::fs::create_dir_all(&d);
    d
}

#[derive(serde::Deserialize)]
struct SuiteTheme { #[serde(default)] backdrop: Backdrop, #[serde(default)] palette: String }

/// Shared Cosmos Suite look (%LOCALAPPDATA%\GalaxyStudio\suite.json): every app follows it.
pub fn suite_theme() -> Option<(Backdrop, usize)> {
    let b = std::fs::read(suite_dir().join("suite.json")).ok()?;
    let t: SuiteTheme = serde_json::from_slice(&b).ok()?;
    let p = crate::ui::PALETTE_NAMES.iter().position(|n| *n == t.palette).unwrap_or(0);
    Some((t.backdrop, p))
}

pub fn write_suite_theme(backdrop: Backdrop, palette: usize) {
    let _ = std::fs::create_dir_all(suite_dir());
    let path = suite_dir().join("suite.json");
    // other apps keep their own entries in this file: change only ours
    let old = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return, // in use right now: writing would drop the others' entries
    };
    let mut v = serde_json::from_slice::<serde_json::Value>(&old).ok().filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v["backdrop"] = serde_json::json!(backdrop);
    v["palette"] = serde_json::json!(crate::ui::PALETTE_NAMES.get(palette).unwrap_or(&crate::ui::PALETTE_NAMES[0]));
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = write_atomic(&path, &b); }
}

/// Write beside the target, then swap it in: a crash or a full disk never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".motion.tmp");
    let tmp = PathBuf::from(tmp);
    let r = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(bytes)?; f.sync_all() }).and_then(|_| std::fs::rename(&tmp, path));
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// `<dir>/<stem><ext>`, or `<stem> (2)<ext>`, `(3)`… when that exists, so nothing is overwritten.
pub fn free_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}{ext}"));
    if !first.exists() { return first; }
    (2u32..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// %LOCALAPPDATA%\GalaxyStudio\Motion\settings.json (the look itself comes from suite.json).
#[derive(serde::Serialize, serde::Deserialize)]
pub struct UserSettings {
    #[serde(default)] pub backdrop: Backdrop,
    #[serde(default)] pub palette: usize,
    #[serde(default)] pub keys: std::collections::BTreeMap<String, Vec<String>>,
    /// RAM preview budget in MB.
    #[serde(default = "cache_default")] pub cache_mb: u32,
    #[serde(default)] pub show_paths: Option<bool>,
    #[serde(default = "yes")] pub autosave: bool,
}
fn yes() -> bool { true }
fn cache_default() -> u32 { 1024 }

impl UserSettings {
    fn path() -> PathBuf { data_dir().join("settings.json") }
    pub fn load() -> Self {
        std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(UserSettings { backdrop: Backdrop::default(), palette: 0, keys: Default::default(), cache_mb: cache_default(), show_paths: None, autosave: true })
    }
    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = write_atomic(&Self::path(), &b); }
    }
}

/// A selected keyframe.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct KeySel { pub layer: u64, pub prop: PropRef, pub key: u32 }

pub enum Clipboard {
    Empty,
    /// Keyframes with times relative to the earliest copied key.
    Keys(Vec<(PropRef, Vec<Key>)>),
    Layers(Vec<Layer>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum RqStatus { Queued, Rendering, Done(PathBuf), Failed(String) }

#[derive(Clone, Debug)]
pub struct RqItem {
    pub comp: u64,
    pub format: Format,
    /// 1.0 = full, 0.5 = half resolution.
    pub scale: f32,
    pub work_area: bool,
    pub folder: PathBuf,
    pub name: String,
    pub mbps: f32,
    pub send_to_video: bool,
    pub status: RqStatus,
}

pub struct ViewState {
    /// Viewer magnification (1 = 100 %); None = fit.
    pub zoom: Option<f32>,
    pub pan: egui::Vec2,
    pub res: Res,
    pub checker: bool,
    pub roi: Option<[f32; 4]>,
    pub roi_edit: bool,
    pub guides: bool,
    pub show_paths: bool,
}

pub struct TimelineState {
    pub px_per_sec: f32,
    pub scroll_t: f64,
    pub graph: bool,
    pub speed_graph: bool,
    pub snapping: bool,
    /// The time readout shows frame numbers instead of timecode (click it to switch).
    pub show_frames: bool,
}

#[derive(Clone, Debug)]
pub enum Dialog {
    /// New (None) or existing composition settings.
    Comp { id: Option<u64>, name: String, w: u32, h: u32, fps: f64, dur: f64, bg: [f32; 4], shutter: f32 },
    Solid { name: String, color: [f32; 4] },
    About,
    /// The project has unsaved changes (or a render is running) and the user asked to leave it.
    Unsaved(AfterSave),
    /// Safety copies to go back to; `crash`: offered at the start because the last session crashed.
    Copies { crash: bool, items: Vec<crate::autosave::Copy>, pick: usize },
}

/// What to do once the current project is saved or discarded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AfterSave { New, Open, Quit, Update }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ram { Off, Caching, Playing }

/// Snapshot undo with automatic commits (see module docs).
pub struct History { pub committed: Project, undo: Vec<Project>, redo: Vec<Project> }

impl History {
    pub fn new(p: &Project) -> Self { History { committed: p.clone(), undo: Vec::new(), redo: Vec::new() } }
    /// Record the current state if it differs from the last committed one.
    pub fn commit(&mut self, p: &Project) -> bool {
        if *p == self.committed { return false; }
        self.undo.push(std::mem::replace(&mut self.committed, p.clone()));
        if self.undo.len() > 150 { self.undo.remove(0); }
        self.redo.clear();
        true
    }
    pub fn undo(&mut self, p: &mut Project) -> bool {
        self.commit(p);
        let Some(prev) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.committed, prev.clone()));
        *p = prev;
        true
    }
    pub fn redo(&mut self, p: &mut Project) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.committed, next.clone()));
        *p = next;
        true
    }
    /// A change that isn't an edit of the person's (a clip's size arrived, the project got its file's
    /// name): part of the current state, not an undo step of its own.
    pub fn amend(&mut self, p: &mut Project, change: impl FnOnce(&mut Project)) {
        let clean = *p == self.committed;
        change(p);
        if clean { self.committed = p.clone(); }
    }
    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
}

pub struct App {
    pub proj: Project,
    pub hist: History,
    pub media: Media,
    /// Footage imported in this session whose size isn't known yet: its layers still need fitting.
    pub unfitted: HashSet<u64>,
    /// Composition shown in the viewer and timeline; `nav` is the precomp breadcrumb trail.
    pub comp_id: u64,
    pub nav: Vec<u64>,
    pub time: f64,
    pub playing: bool,
    pub play_origin: (f64, Instant),
    pub ram: Ram,
    pub sel: Vec<u64>,
    pub keysel: HashSet<KeySel>,
    /// Properties picked for the graph editor (layer, property).
    pub sel_props: Vec<(u64, PropRef)>,
    /// Twirled-open groups: (layer id, group id). Group 0 = the layer itself.
    pub expanded: HashSet<(u64, u32)>,
    /// P/S/R/T/A/U/M/E: only these properties are listed for a layer.
    pub reveal: HashMap<u64, Vec<PropRef>>,
    pub tool: Tool,
    pub shape_kind: ShapeKind,
    /// Shape tool draws masks on the selected layer instead of new shape layers.
    pub shape_mask: bool,
    pub view: ViewState,
    pub tl: TimelineState,
    pub dock: DockState<Tab>,
    pub clipboard: Clipboard,
    pub rq: Vec<RqItem>,
    /// Render queue is running.
    pub rq_active: bool,
    pub rq_cancel: bool,
    pub rq_progress: Option<(f32, f64, f64)>,
    pub status: String,
    pub project_path: Option<PathBuf>,
    pub frame_dirty: bool,
    pub scrubbing: bool,
    pub viewer_tex: Option<egui::TextureId>,
    /// Frames of the current composition held in the RAM preview cache.
    pub cached: HashSet<i64>,
    pub cache_mb: u32,
    pub cache_used_mb: f32,
    pub text_bounds: HashMap<u64, [f32; 4]>,
    pub fonts: Vec<String>,
    pub backdrop: Backdrop,
    pub palette: usize,
    pub translucent_ok: bool,
    pub keymap: crate::keymap::Keymap,
    pub settings_open: bool,
    pub settings_page: u8,
    pub key_listen: Option<&'static str>,
    pub settings_msg: String,
    pub dialog: Option<Dialog>,
    pub picker: Option<galaxy_picker::Picker>,
    pub perf_hud: bool,
    /// (ui fps, last render ms, working set MB)
    pub perf: (f32, f32, f32),
    pub gpu_name: String,
    pub hw_decode: bool,
    /// Battery saver / low battery: half resolution and a smaller RAM preview.
    pub power_save: bool,
    /// Text being edited in the viewer (layer id).
    pub text_edit: Option<u64>,
    /// Pen tool: vertices of the mask being drawn (layer space) and its layer.
    pub pen: Option<(u64, Vec<Vtx>)>,
    pub viewer_rect: egui::Rect,
    /// Effects & Presets search.
    pub fx_search: String,
    /// The project as last saved/opened/created (unsaved changes = it differs from `proj`).
    pub saved_proj: Project,
    /// Cosmos Update: "Update ready" chip, Updates card, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close the window at the end of this frame.
    pub quit: bool,
    /// Bumped on every save/open/new (the runtime re-checks "unsaved changes" only then and after edits).
    pub saves: u64,
    /// Project to open once the current one is saved or discarded (dropped or imported file).
    pub pending_open: Option<PathBuf>,
    /// `pending_open` is a safety copy.
    pub pending_copy: bool,
    /// Keep safety copies of unsaved work (Settings → Preview).
    pub autosave: bool,
    /// Copy the project right away (it was just restored from a copy).
    pub copy_now: bool,
}

pub fn default_dock() -> DockState<Tab> {
    // mockup layout: effect controls | viewer | effects & presets, timeline below
    let mut d = DockState::new(vec![Tab::Viewer]);
    let s = d.main_surface_mut();
    let [top, _tl] = s.split_below(NodeIndex::root(), 0.56, vec![Tab::Timeline]);
    let [viewer, _left] = s.split_left(top, 0.2, vec![Tab::Controls]);
    let [_viewer, _right] = s.split_right(viewer, 0.78, vec![Tab::Effects, Tab::Project]);
    d
}

impl App {
    pub fn new(media: Media, gpu_name: String, hw_decode: bool) -> Self {
        let s = UserSettings::load();
        let proj = Project::new();
        let comp_id = proj.open_comp;
        let saved = proj.clone();
        App {
            hist: History::new(&proj), proj, media, unfitted: HashSet::new(), comp_id, nav: Vec::new(), time: 0.0, playing: false, play_origin: (0.0, Instant::now()), ram: Ram::Off,
            sel: Vec::new(), keysel: HashSet::new(), sel_props: Vec::new(), expanded: HashSet::new(), reveal: HashMap::new(),
            tool: Tool::Select, shape_kind: ShapeKind::Rect, shape_mask: false,
            view: ViewState { zoom: None, pan: egui::Vec2::ZERO, res: Res::Auto, checker: false, roi: None, roi_edit: false, guides: false, show_paths: s.show_paths.unwrap_or(true) },
            tl: TimelineState { px_per_sec: 120.0, scroll_t: 0.0, graph: false, speed_graph: false, snapping: true, show_frames: false },
            dock: default_dock(), clipboard: Clipboard::Empty, rq: Vec::new(), rq_active: false, rq_cancel: false, rq_progress: None,
            status: String::new(), project_path: None, frame_dirty: true, scrubbing: false, viewer_tex: None, cached: HashSet::new(),
            cache_mb: s.cache_mb, cache_used_mb: 0.0, text_bounds: HashMap::new(), fonts: Vec::new(),
            backdrop: s.backdrop, palette: s.palette, translucent_ok: true, keymap: crate::keymap::Keymap::from_overrides(&s.keys),
            settings_open: false, settings_page: 0, key_listen: None, settings_msg: String::new(), dialog: None, picker: None,
            perf_hud: false, perf: (0.0, 0.0, 0.0), gpu_name, hw_decode, power_save: false, text_edit: None, pen: None,
            viewer_rect: egui::Rect::NOTHING, fx_search: String::new(),
            saved_proj: saved, upd: galaxy_update::ui::Updater::new("Motion", env!("CARGO_PKG_VERSION")), quit: false, saves: 0, pending_open: None, pending_copy: false,
            autosave: s.autosave, copy_now: false,
        }
    }

    pub fn save_settings(&self) {
        UserSettings { backdrop: self.backdrop, palette: self.palette, keys: self.keymap.overrides(), cache_mb: self.cache_mb, show_paths: Some(self.view.show_paths), autosave: self.autosave }.save();
        write_suite_theme(self.backdrop, self.palette);
    }

    // ------------------------------------------------------------------ accessors
    pub fn comp(&self) -> &Comp {
        self.proj.comp(self.comp_id).or_else(|| self.proj.comps.first()).expect("a project always has a composition")
    }
    pub fn comp_mut(&mut self) -> &mut Comp {
        let id = self.comp_id;
        if self.proj.comp(id).is_none() { self.comp_id = self.proj.comps[0].id; }
        let id = self.comp_id;
        self.proj.comp_mut(id).unwrap()
    }
    pub fn layer(&self, id: u64) -> Option<&Layer> { self.comp().layer(id) }
    pub fn layer_mut(&mut self, id: u64) -> Option<&mut Layer> { self.comp_mut().layer_mut(id) }
    pub fn frame(&self) -> f64 { self.comp().frame() }

    /// Layer-space bounds used by the viewer's handles.
    pub fn layer_bounds(&self, l: &Layer) -> Option<[f32; 4]> {
        let lt = self.time - l.start;
        match &l.kind {
            LayerKind::Solid { w, h, .. } | LayerKind::Adjustment { w, h } => Some([0.0, 0.0, *w as f32, *h as f32]),
            LayerKind::Footage { id } => self.media.get(*id).filter(|f| f.ready && f.kind != crate::media::Kind::Sound).map(|f| [0.0, 0.0, f.w as f32, f.h as f32]),
            LayerKind::Precomp { comp } => self.proj.comp(*comp).map(|c| [0.0, 0.0, c.w as f32, c.h as f32]),
            LayerKind::Shape(s) => { let sz = s.size.at2(lt); Some([-sz[0].abs() * 0.5, -sz[1].abs() * 0.5, sz[0].abs() * 0.5, sz[1].abs() * 0.5]) }
            LayerKind::Text(t) => Some(self.text_bounds.get(&l.id).copied().unwrap_or_else(|| {
                let s = t.size.at1(lt);
                let w = t.text.chars().count() as f32 * s * 0.55;
                [-w * 0.5, -s * 0.8, w * 0.5, s * 0.25]
            })),
            LayerKind::Null => Some([-50.0, -50.0, 50.0, 50.0]),
        }
    }

    // ------------------------------------------------------------------ time
    pub fn seek(&mut self, t: f64) {
        let c = self.comp();
        let t = c.snap(t.clamp(0.0, (c.duration - c.frame()).max(0.0)));
        if (t - self.time).abs() > 1e-9 { self.time = t; self.frame_dirty = true; }
        if self.playing { self.play_origin = (self.time, Instant::now()); }
    }
    pub fn step(&mut self, frames: f64) { self.stop(); let t = self.time + frames * self.frame(); self.seek(t); }
    pub fn toggle_play(&mut self) { if self.playing || self.ram != Ram::Off { self.stop() } else { self.play() } }
    pub fn play(&mut self) {
        let c = self.comp();
        let (w0, w1) = (c.work[0], c.work[1]);
        if self.time >= w1 - c.frame() || self.time < w0 { self.time = w0; }
        self.playing = true;
        self.ram = Ram::Off;
        self.play_origin = (self.time, Instant::now());
        self.frame_dirty = true;
    }
    pub fn ram_preview(&mut self) {
        if self.ram != Ram::Off { self.stop(); return; }
        self.playing = false;
        self.ram = Ram::Caching;
        self.frame_dirty = true;
        self.status = "RAM preview: rendering the work area…".into();
    }
    pub fn ram_caching(&self) -> bool { self.ram == Ram::Caching }
    pub fn stop(&mut self) { self.playing = false; self.ram = Ram::Off; self.frame_dirty = true; }

    /// Times (composition) of all keyframes of the listed layers' properties.
    pub fn key_times(&self, layers: &[u64]) -> Vec<f64> {
        let c = self.comp();
        let mut v = Vec::new();
        for l in c.layers.iter().filter(|l| layers.is_empty() || layers.contains(&l.id)) {
            for r in l.all_props() {
                if let Some(p) = l.prop(r) { v.extend(p.keys.iter().map(|k| l.start + k.t)); }
            }
        }
        v.sort_by(|a, b| a.total_cmp(b)); // NaN-safe (panic = abort would kill the app)
        v
    }
    pub fn jump_key(&mut self, forward: bool) {
        let ts = self.key_times(&self.sel.clone());
        let t = self.time;
        let eps = self.frame() * 0.5;
        let target = if forward { ts.into_iter().find(|&k| k > t + eps) } else { ts.into_iter().rev().find(|&k| k < t - eps) };
        if let Some(k) = target { self.stop(); self.seek(k); }
    }

    /// The composition shown was removed or got shorter (undo, redo, settings): move to one that exists.
    fn stay_inside(&mut self) {
        let proj = &self.proj;
        self.nav.retain(|c| proj.comp(*c).is_some());
        if proj.comp(self.comp_id).is_none() {
            self.comp_id = proj.comps[0].id;
            self.nav.clear();
        }
        let c = self.comp();
        self.time = self.time.min(c.duration - c.frame()).max(0.0);
    }

    pub fn undo(&mut self) { self.step_history(History::undo); }
    pub fn redo(&mut self) { self.step_history(History::redo); }
    fn step_history(&mut self, step: fn(&mut History, &mut Project) -> bool) {
        let (name, open) = (self.proj.name.clone(), self.proj.open_comp);
        if step(&mut self.hist, &mut self.proj) {
            // the project's name and the composition it opens with aren't edits
            self.hist.amend(&mut self.proj, |p| { p.name = name; p.open_comp = open; });
        }
        self.stay_inside();
        self.frame_dirty = true;
    }

    // ------------------------------------------------------------------ layers
    fn insert_layer(&mut self, mut l: Layer) -> u64 {
        let id = l.id;
        let at = self.sel.first().and_then(|s| self.comp().index(*s)).unwrap_or(0);
        // never between a layer and the track matte above it
        let at = if self.comp().matte_source(at).is_some() { at - 1 } else { at };
        if l.name.is_empty() { l.name = format!("{} {}", l.kind.label(), id); }
        self.comp_mut().layers.insert(at, l);
        self.sel = vec![id];
        self.keysel.clear();
        self.frame_dirty = true;
        id
    }

    pub fn new_layer(&mut self, kind: LayerKind, name: &str) -> u64 {
        let id = self.proj.alloc_id();
        let l = Layer::new(id, name.to_string(), kind, self.comp());
        self.insert_layer(l)
    }

    pub fn new_solid(&mut self, name: &str, color: V4) -> u64 {
        let (w, h) = (self.comp().w, self.comp().h);
        self.new_layer(LayerKind::Solid { color: Prop::new(color), w, h }, name)
    }
    pub fn new_null(&mut self) -> u64 { self.new_layer(LayerKind::Null, "Null") }
    pub fn new_adjustment(&mut self) -> u64 {
        let (w, h) = (self.comp().w, self.comp().h);
        self.new_layer(LayerKind::Adjustment { w, h }, "Adjustment Layer")
    }
    pub fn new_text(&mut self, at: Option<[f32; 2]>, text: &str) -> u64 {
        let id = self.new_layer(LayerKind::Text(default_text(text)), text);
        if let (Some(p), Some(l)) = (at, self.layer_mut(id)) { l.tf.pos.v = [p[0], p[1], 0.0, 0.0]; }
        id
    }
    /// Shape layer from a dragged rectangle (composition pixels).
    pub fn new_shape(&mut self, kind: ShapeKind, r: [f32; 4]) -> u64 {
        let (w, h) = ((r[2] - r[0]).abs().max(4.0), (r[3] - r[1]).abs().max(4.0));
        let id = self.new_layer(LayerKind::Shape(default_shape(kind, w, h)), kind.name());
        if let Some(l) = self.layer_mut(id) { l.tf.pos.v = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5, 0.0, 0.0]; }
        id
    }

    pub fn add_footage_layer(&mut self, fid: u64) -> Option<u64> {
        let name = self.media.get(fid).map(|f| f.name.clone()).unwrap_or_else(|| "Footage".into());
        let id = self.new_layer(LayerKind::Footage { id: fid }, &name);
        if let Some(f) = self.media.get(fid).filter(|f| f.ready) {
            let (fw, fh, dur, still) = (f.w, f.h, f.duration, f.kind == crate::media::Kind::Image);
            let size = (self.comp().w, self.comp().h, self.comp().duration);
            if let Some(l) = self.layer_mut(id) { fit_footage(l, size, fw, fh, dur, still); }
        }
        let t = self.time;
        if let Some(l) = self.layer_mut(id) { let d = l.out_pt - l.in_pt; l.start = t; l.in_pt = t; l.out_pt = t + d; }
        Some(id)
    }

    /// Footage finished importing: fix up layers that were created before its size was known.
    pub fn on_footage_ready(&mut self, fid: u64) {
        let Some(f) = self.media.get(fid) else { return };
        let (fw, fh, dur, still) = (f.w, f.h, f.duration, f.kind == crate::media::Kind::Image);
        self.frame_dirty = true;
        // layers of an opened project were fitted when they were made: leave them as they were saved
        if !self.unfitted.remove(&fid) { return; }
        self.hist.amend(&mut self.proj, |p| for c in &mut p.comps {
            let size = (c.w, c.h, c.duration);
            for l in &mut c.layers {
                if matches!(l.kind, LayerKind::Footage { id } if id == fid) && l.tf.anchor.v[0] == 0.0 && l.tf.anchor.v[1] == 0.0 && !l.tf.anchor.animated() {
                    fit_footage(l, size, fw, fh, dur, still);
                }
            }
        });
    }

    pub fn add_precomp_layer(&mut self, cid: u64) -> Option<u64> {
        if self.proj.uses_comp(cid, self.comp_id) { self.status = "A composition can't contain itself.".into(); return None; }
        let inner = self.proj.comp(cid)?;
        let (w, h, name, dur) = (inner.w, inner.h, inner.name.clone(), inner.duration);
        let id = self.new_layer(LayerKind::Precomp { comp: cid }, &name);
        let t = self.time;
        if let Some(l) = self.layer_mut(id) { l.tf.anchor.v = [w as f32 * 0.5, h as f32 * 0.5, 0.0, 0.0]; l.start = t; l.in_pt = t; l.out_pt = t + dur; }
        Some(id)
    }

    pub fn import(&mut self, paths: Vec<PathBuf>, add_to_comp: bool) {
        let mut n = 0;
        for p in paths {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(crate::assoc::EXT_NAME)) { self.request_open(p); return; }
            let id = self.proj.alloc_id();
            if self.media.import(id, p.clone()) {
                self.unfitted.insert(id);
                self.proj.footage.push(FootageRef { id, path: p.to_string_lossy().into_owned() });
                if add_to_comp { self.add_footage_layer(id); }
                n += 1;
            }
        }
        self.status = if n == 0 { "Nothing to import: pick images, videos or sound files.".into() } else { format!("Importing {n} file{}…", if n == 1 { "" } else { "s" }) };
    }

    /// The user showed where a file is that couldn't be opened. Others with their name in the same
    /// folder come back with it: usually the whole folder was moved.
    pub fn found_footage(&mut self, id: u64, path: PathBuf) {
        let dir = path.parent().map(Path::to_path_buf);
        let mut found = vec![(id, path)];
        for f in self.media.items.iter().filter(|f| f.id != id && f.error.is_some() && !f.path.exists()) {
            if let (Some(d), Some(name)) = (&dir, f.path.file_name()) && d.join(name).is_file() { found.push((f.id, d.join(name))); }
        }
        found.retain(|(id, p)| self.media.found_at(*id, p.clone()));
        // also in the steps to undo: Ctrl+Z must not lose the file again
        self.hist.amend(&mut self.proj, |p| for f in &mut p.footage {
            if let Some((_, path)) = found.iter().find(|x| x.0 == f.id) { f.path = path.to_string_lossy().into_owned(); }
        });
        self.frame_dirty = true;
        self.status = match found.len() { 0 => "Cosmos Motion can't use that file.".into(), 1 => "Found. Save the project to keep the new place.".into(), n => format!("Found {n} files there. Save the project to keep the new places.") };
    }

    /// Files a render of this composition needs and that can't be opened (by name).
    pub fn missing_in(&self, comp: u64) -> Vec<String> {
        let (mut todo, mut seen, mut out) = (vec![comp], HashSet::new(), Vec::new());
        while let Some(c) = todo.pop() {
            if !seen.insert(c) { continue; }
            let Some(c) = self.proj.comp(c) else { continue };
            for l in &c.layers {
                match l.kind {
                    LayerKind::Precomp { comp } => todo.push(comp),
                    LayerKind::Footage { id } => {
                        use crate::media::Kind;
                        let needed = |k| match k { Kind::Image => l.visible, Kind::Video => l.visible || l.audio, Kind::Sound => l.audio };
                        if let Some(f) = self.media.get(id).filter(|f| f.error.is_some() && needed(f.kind)) && !out.contains(&f.name) { out.push(f.name.clone()); }
                    }
                    _ => {}
                }
            }
        }
        out
    }

    pub fn duplicate(&mut self) {
        if self.sel.is_empty() { return; }
        let ids = self.comp().without_mattes(&self.sel);
        let mut new_sel = Vec::new();
        for id in ids {
            let Some(i) = self.comp().index(id) else { continue };
            let mut l = self.comp().layers[i].clone();
            l.id = self.proj.alloc_id();
            l.name = format!("{} copy", l.name);
            new_sel.push(l.id);
            let mid = self.proj.alloc_id();
            self.comp_mut().insert_copy(i, l, mid);
        }
        self.sel = new_sel;
        self.frame_dirty = true;
    }

    /// Ctrl+Shift+D: the selected layers end at the playhead, a copy continues from it.
    pub fn split(&mut self) {
        let t = self.time;
        let ids: Vec<u64> = if self.sel.is_empty() { self.comp().layers.iter().filter(|l| l.active(t)).map(|l| l.id).collect() } else { self.sel.clone() };
        let ids = self.comp().without_mattes(&ids);
        let mut new_sel = Vec::new();
        for id in ids {
            let Some(i) = self.comp().index(id) else { continue };
            let l = &self.comp().layers[i];
            if t <= l.in_pt + 1e-6 || t >= l.out_pt - 1e-6 { continue; }
            let mut b = l.clone();
            b.id = self.proj.alloc_id();
            b.in_pt = t;
            b.transition = None; // it plays at the first half's in point, not again at the cut
            self.comp_mut().layers[i].out_pt = t;
            new_sel.push(b.id);
            let mid = self.proj.alloc_id();
            self.comp_mut().insert_copy(i, b, mid);
        }
        if new_sel.is_empty() { self.status = "Nothing under the playhead to split.".into(); } else { self.sel = new_sel; }
        self.frame_dirty = true;
    }

    pub fn delete(&mut self) {
        if !self.keysel.is_empty() {
            let ks: Vec<KeySel> = self.keysel.drain().collect();
            for k in ks {
                if let Some(p) = self.comp_mut().layer_mut(k.layer).and_then(|l| l.prop_mut(k.prop)) {
                    p.keys.retain(|x| x.id != k.key);
                    if p.keys.len() == 1 { p.v = p.keys[0].v; }
                }
            }
            self.frame_dirty = true;
            return;
        }
        if self.sel.is_empty() { return; }
        let ids = self.sel.clone();
        let c = self.comp_mut();
        c.layers.retain(|l| !ids.contains(&l.id));
        for l in &mut c.layers { if l.parent.is_some_and(|p| ids.contains(&p)) { l.parent = None; } }
        self.sel.clear();
        self.frame_dirty = true;
    }

    pub fn trim(&mut self, start: bool, move_layer: bool) {
        let t = self.time;
        for id in self.sel.clone() {
            let Some(l) = self.layer_mut(id) else { continue };
            match (start, move_layer) {
                (true, false) => if t < l.out_pt { l.in_pt = t },
                (false, false) => if t > l.in_pt { l.out_pt = t },
                (true, true) => { let d = t - l.in_pt; l.shift_time(d); }
                (false, true) => { let d = t - l.out_pt; l.shift_time(d); }
            }
        }
        self.frame_dirty = true;
    }

    pub fn set_parent(&mut self, child: u64, parent: Option<u64>) {
        let t = self.time;
        let c = self.comp();
        if let Some(p) = parent { if p == child || c.parent_loop(child, p) { self.status = "That would make a parenting loop.".into(); return; } }
        // keep the child where it is on screen (AE behaviour) when it isn't animated
        let world = c.world(child, t);
        let pw = parent.map(|p| c.world(p, t)).unwrap_or(Affine::ID);
        let Some(l) = self.layer_mut(child) else { return };
        l.parent = parent;
        if !(l.tf.pos.animated() || l.tf.rot.animated() || l.tf.scale.animated()) {
            let a = l.tf.anchor.v;
            let local = pw.inverse().mul(&world).mul(&Affine::translate(a[0], a[1]));
            let (p, r, sx, sy) = local.decompose();
            l.tf.pos.v = [p[0], p[1], 0.0, 0.0];
            l.tf.rot.v[0] = r;
            l.tf.scale.v = [sx * 100.0, sy * 100.0, 0.0, 0.0];
        }
        self.frame_dirty = true;
    }

    /// Move the selected layers into a new composition used as one layer here.
    pub fn precompose(&mut self) {
        if self.sel.is_empty() { self.status = "Select the layers to pre-compose.".into(); return; }
        let ids = self.sel.clone();
        let outer = self.comp().clone();
        let id = self.proj.alloc_id();
        let n = self.proj.comps.len() + 1;
        let mut inner = Comp::new(id, format!("Pre-comp {n}"), outer.w, outer.h, outer.fps, outer.duration);
        inner.bg = [0.0; 4];
        let at = outer.layers.iter().position(|l| ids.contains(&l.id)).unwrap_or(0);
        for l in outer.layers.iter().filter(|l| ids.contains(&l.id)) {
            let mut l = l.clone();
            if l.parent.is_some_and(|p| !ids.contains(&p)) { l.parent = None; }
            inner.layers.push(l);
        }
        self.proj.comps.push(inner);
        let lid = self.proj.alloc_id();
        let c = self.comp_mut();
        c.layers.retain(|l| !ids.contains(&l.id));
        for l in &mut c.layers { if l.parent.is_some_and(|p| ids.contains(&p)) { l.parent = None; } }
        let mut pl = Layer::new(lid, format!("Pre-comp {n}"), LayerKind::Precomp { comp: id }, c);
        pl.tf.anchor.v = [c.w as f32 * 0.5, c.h as f32 * 0.5, 0.0, 0.0];
        c.layers.insert(at.min(c.layers.len()), pl);
        self.sel = vec![lid];
        self.keysel.clear();
        self.frame_dirty = true;
    }

    pub fn open_comp(&mut self, id: u64, nested: bool) {
        if self.proj.comp(id).is_none() { return; }
        if nested { self.nav.push(self.comp_id); } else { self.nav.clear(); }
        self.comp_id = id;
        self.sel.clear();
        self.keysel.clear();
        self.stop();
        self.time = self.time.min(self.comp().duration - self.comp().frame()).max(0.0);
        self.frame_dirty = true;
    }

    pub fn nudge(&mut self, dx: f32, dy: f32) {
        let t = self.time;
        let tol = self.frame() * 0.5;
        for id in self.sel.clone() {
            let Some(l) = self.layer_mut(id) else { continue };
            if l.locked { continue; }
            let lt = t - l.start;
            let p = l.tf.pos.at(lt);
            l.tf.pos.set(lt, [p[0] + dx, p[1] + dy, p[2], p[3]], tol);
        }
        self.frame_dirty = true;
    }

    // ------------------------------------------------------------------ keyframes
    pub fn for_selected_keys(&mut self, mut f: impl FnMut(&mut Key)) {
        let ks: Vec<KeySel> = self.keysel.iter().copied().collect();
        for k in ks {
            if let Some(p) = self.comp_mut().layer_mut(k.layer).and_then(|l| l.prop_mut(k.prop)) {
                if let Some(key) = p.keys.iter_mut().find(|x| x.id == k.key) { f(key); }
            }
        }
        self.frame_dirty = true;
    }

    pub fn ease(&mut self, side_in: bool, side_out: bool) {
        if self.keysel.is_empty() { self.status = "Select keyframes first (click a diamond, or drag a box around several).".into(); return; }
        self.for_selected_keys(|k| k.easy_ease(side_in, side_out));
    }

    pub fn set_interp(&mut self, i: Interp) { self.for_selected_keys(|k| k.set_interp(i)); }

    pub fn toggle_hold(&mut self) {
        let any_hold = self.keysel.iter().any(|k| self.comp().layer(k.layer).and_then(|l| l.prop(k.prop)).and_then(|p| p.keys.iter().find(|x| x.id == k.key)).is_some_and(|x| x.i_out == Interp::Hold));
        self.set_interp(if any_hold { Interp::Linear } else { Interp::Hold });
    }

    /// Add or update a key on `prop` of `layer` at the playhead with value `v`.
    pub fn set_prop(&mut self, layer: u64, prop: PropRef, v: V4) {
        if v.iter().any(|x| !x.is_finite()) { return; } // "inf" or "nan" typed into a value field
        let t = self.time;
        let tol = self.frame() * 0.5;
        if let Some(l) = self.layer_mut(layer) {
            let lt = t - l.start;
            if let Some(p) = l.prop_mut(prop) { p.set(lt, v, tol); }
        }
        self.frame_dirty = true;
    }

    pub fn toggle_stopwatch(&mut self, layer: u64, prop: PropRef) {
        let t = self.time;
        if let Some(l) = self.layer_mut(layer) {
            let lt = t - l.start;
            if let Some(p) = l.prop_mut(prop) { p.toggle_stopwatch(lt); }
        }
        self.keysel.retain(|k| !(k.layer == layer && k.prop == prop));
        self.frame_dirty = true;
    }

    /// Diamond button in a property row: add a key here, or remove the one under the playhead.
    pub fn toggle_key_here(&mut self, layer: u64, prop: PropRef) {
        let t = self.time;
        let tol = self.frame() * 0.5;
        if let Some(l) = self.layer_mut(layer) {
            let lt = t - l.start;
            if let Some(p) = l.prop_mut(prop) {
                match p.key_at(lt, tol) {
                    Some(i) => { p.keys.remove(i); if p.keys.len() == 1 { p.v = p.keys[0].v; } }
                    None => { let v = p.at(lt); if p.keys.is_empty() { p.v = v; } p.add_key(lt, v); }
                }
            }
        }
        self.frame_dirty = true;
    }

    pub fn copy(&mut self) {
        if !self.keysel.is_empty() {
            let mut by: Vec<(PropRef, Vec<Key>)> = Vec::new();
            let mut t0 = f64::MAX;
            let c = self.comp();
            for k in &self.keysel {
                let Some(l) = c.layer(k.layer) else { continue };
                let Some(key) = l.prop(k.prop).and_then(|p| p.keys.iter().find(|x| x.id == k.key)) else { continue };
                t0 = t0.min(key.t + l.start);
                let mut key = key.clone();
                key.t += l.start;
                match by.iter_mut().find(|(r, _)| *r == k.prop) { Some((_, v)) => v.push(key), None => by.push((k.prop, vec![key])) }
            }
            for (_, v) in &mut by { for k in v.iter_mut() { k.t -= t0; } }
            let n: usize = by.iter().map(|x| x.1.len()).sum();
            self.clipboard = Clipboard::Keys(by);
            self.status = format!("Copied {n} keyframe{}.", if n == 1 { "" } else { "s" });
        } else if !self.sel.is_empty() {
            let ls = self.comp().copy_layers(&self.sel);
            self.status = format!("Copied {} layer{}.", self.sel.len(), if self.sel.len() == 1 { "" } else { "s" });
            self.clipboard = Clipboard::Layers(ls);
        }
    }

    pub fn paste(&mut self) {
        let t = self.time;
        match &self.clipboard {
            Clipboard::Keys(by) => {
                let by = by.clone();
                let targets = self.sel.clone();
                if targets.is_empty() { self.status = "Select the layer to paste the keyframes into.".into(); return; }
                self.keysel.clear();
                for lid in targets {
                    let Some(l) = self.layer_mut(lid) else { continue };
                    let start = l.start;
                    let mut added = Vec::new();
                    for (r, keys) in &by {
                        let Some(p) = l.prop_mut(*r) else { continue };
                        for k in keys {
                            let lt = t + k.t - start;
                            if let Some(i) = p.key_at(lt, 1e-4) { p.keys.remove(i); }
                            let mut nk = k.clone();
                            nk.id = anim::new_key_id();
                            nk.t = lt;
                            added.push(KeySel { layer: lid, prop: *r, key: nk.id });
                            p.keys.push(nk);
                        }
                        p.sort();
                    }
                    self.keysel.extend(added);
                }
            }
            Clipboard::Layers(ls) => {
                let ls = ls.clone();
                let mut new_sel = Vec::new();
                let t0 = ls.iter().map(|l| l.in_pt).fold(f64::MAX, f64::min);
                for mut l in ls.into_iter().rev() {
                    if !self.proj.can_hold(self.comp_id, &l.kind) {
                        self.status = format!("\"{}\" can't be pasted into itself.", l.name);
                        continue;
                    }
                    l.id = self.proj.alloc_id();
                    l.shift_time(t - t0);
                    l.parent = None;
                    new_sel.push(l.id);
                    self.comp_mut().layers.insert(0, l);
                }
                self.sel = new_sel;
            }
            Clipboard::Empty => {}
        }
        self.frame_dirty = true;
    }

    pub fn select_all(&mut self) {
        // with keys selected, select every key of those layers; otherwise every layer
        if !self.keysel.is_empty() {
            let layers: HashSet<u64> = self.keysel.iter().map(|k| k.layer).collect();
            let mut all = Vec::new();
            for l in self.comp().layers.iter().filter(|l| layers.contains(&l.id)) {
                for r in l.all_props() {
                    if let Some(p) = l.prop(r) { for k in &p.keys { all.push(KeySel { layer: l.id, prop: r, key: k.id }); } }
                }
            }
            self.keysel.extend(all);
        } else {
            self.sel = self.comp().layers.iter().map(|l| l.id).collect();
        }
    }

    /// P/S/R/T/A/U/M/E: list only these properties for the selected layers (press again to hide).
    pub fn reveal_props(&mut self, which: &str) {
        let ids: Vec<u64> = if self.sel.is_empty() { self.comp().layers.iter().map(|l| l.id).collect() } else { self.sel.clone() };
        for id in ids {
            let Some(l) = self.layer(id) else { continue };
            let props: Vec<PropRef> = match which {
                "pos" => vec![PropRef::Position], "scale" => vec![PropRef::Scale], "rot" => vec![PropRef::Rotation],
                "opacity" => vec![PropRef::Opacity], "anchor" => vec![PropRef::Anchor],
                "masks" => (0..l.masks.len()).flat_map(|i| (0..3).map(move |j| PropRef::Mask(i as u16, j))).collect(),
                "fx" => l.fx.iter().enumerate().flat_map(|(i, e)| (0..e.p.len()).map(move |j| PropRef::Fx(i as u16, j as u8))).collect(),
                _ => l.all_props().into_iter().filter(|r| l.prop(*r).is_some_and(|p| p.animated())).collect(),
            };
            if self.reveal.get(&id) == Some(&props) || props.is_empty() {
                self.reveal.remove(&id);
                self.expanded.remove(&(id, 0));
            } else {
                self.reveal.insert(id, props);
                self.expanded.insert((id, 0));
            }
        }
    }

    // ------------------------------------------------------------------ compositions
    pub fn create_comp(&mut self, name: String, w: u32, h: u32, fps: f64, dur: f64, bg: [f32; 4]) -> u64 {
        let id = self.proj.alloc_id();
        let mut c = Comp::new(id, name, w.clamp(16, 8192), h.clamp(16, 8192), fps.clamp(1.0, 240.0), dur.max(0.1));
        c.bg = bg;
        self.proj.comps.push(c);
        self.open_comp(id, false);
        id
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_comp_settings(&mut self, id: u64, name: String, w: u32, h: u32, fps: f64, dur: f64, bg: [f32; 4], shutter: f32) {
        if let Some(c) = self.proj.comp_mut(id) {
            c.name = name;
            c.bg = bg;
            c.shutter = shutter.clamp(0.0, MAX_SHUTTER);
            c.w = w.clamp(16, 8192);
            c.h = h.clamp(16, 8192);
            c.fps = fps.clamp(1.0, 240.0);
            let old = c.duration;
            c.duration = dur.max(0.1);
            if c.work[1] >= old - 1e-6 || c.work[1] > c.duration { c.work[1] = c.duration; }
            c.work[0] = c.work[0].min(c.work[1]);
        }
        self.stay_inside();
        self.frame_dirty = true;
    }

    /// Motion blur of one layer. The first layer that gets it also switches it on in the composition.
    pub fn toggle_motion_blur(&mut self, layer: u64) {
        let c = self.comp_mut();
        let first = !c.layers.iter().any(|l| l.motion_blur);
        let Some(l) = c.layer_mut(layer) else { return };
        l.motion_blur = !l.motion_blur;
        c.motion_blur |= first;
        self.frame_dirty = true;
    }

    pub fn delete_comp(&mut self, id: u64) {
        if self.proj.comps.len() <= 1 { self.status = "A project needs at least one composition.".into(); return; }
        if self.proj.comps.iter().any(|c| c.layers.iter().any(|l| matches!(l.kind, LayerKind::Precomp { comp } if comp == id))) {
            self.status = "That composition is used as a layer somewhere; delete that layer first.".into();
            return;
        }
        self.proj.comps.retain(|c| c.id != id);
        self.nav.retain(|c| *c != id);
        if self.comp_id == id { let first = self.proj.comps[0].id; self.open_comp(first, false); }
    }

    // ------------------------------------------------------------------ render queue
    pub fn add_to_queue(&mut self, send_to_video: bool) {
        let c = self.comp();
        let videos = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Videos")).unwrap_or_else(|| PathBuf::from("."));
        self.rq.push(RqItem {
            comp: c.id, format: Format::H264, scale: 1.0, work_area: true, folder: videos, name: c.name.clone(), mbps: 20.0,
            send_to_video, status: RqStatus::Queued,
        });
        self.focus_tab(Tab::RenderQueue);
    }

    /// "Render → Cosmos Studio": queue the current composition as MP4 and open it in the editor when done.
    pub fn render_to_video(&mut self) {
        self.add_to_queue(crate::assoc::has(crate::assoc::VIDEO));
        self.rq_active = true;
    }

    // ------------------------------------------------------------------ files
    pub fn new_project(&mut self) {
        self.leave_queue();
        self.clipboard = Clipboard::Empty; // copied layers point to this project's footage and compositions
        self.proj = Project::new();
        self.media.clear();
        self.unfitted.clear();
        self.hist = History::new(&self.proj);
        self.comp_id = self.proj.open_comp;
        self.nav.clear();
        self.sel.clear();
        self.keysel.clear();
        self.project_path = None;
        self.time = 0.0;
        self.frame_dirty = true;
        self.saved_proj = self.proj.clone();
        self.saves += 1;
    }

    /// The project goes away: stop its render and forget what was queued from it (its composition
    /// ids mean something else in the next project). Finished renders stay listed.
    fn leave_queue(&mut self) {
        self.rq_cancel = self.rq_active;
        self.rq.retain(|i| i.status != RqStatus::Queued);
    }

    /// Unsaved changes since the last save/open/new.
    pub fn is_dirty(&self) -> bool { self.proj != self.saved_proj }

    /// Leave the current project (new, open, quit, restart to update): asks first when there are
    /// unsaved changes or a render is running, otherwise goes ahead.
    pub fn request(&mut self, then: AfterSave) {
        if self.is_dirty() || self.rq_active { self.dialog = Some(Dialog::Unsaved(then)); } else { self.proceed(then); }
    }

    /// Open a dropped or imported project: asks to save unsaved changes first.
    pub fn request_open(&mut self, path: PathBuf) {
        if matches!(self.dialog, Some(Dialog::Unsaved(_))) { return; } // already asking
        self.pending_open = Some(path);
        self.pending_copy = false;
        self.request(AfterSave::Open);
    }

    /// Go back to a safety copy: asks to save unsaved changes first.
    pub fn request_copy(&mut self, copy: PathBuf) {
        self.pending_open = Some(copy);
        self.pending_copy = true;
        self.request(AfterSave::Open);
    }

    pub fn proceed(&mut self, then: AfterSave) {
        match then {
            AfterSave::New => self.new_project(),
            AfterSave::Open => { let copy = std::mem::take(&mut self.pending_copy); if let Some(p) = self.pending_open.take().or_else(crate::ui::shortcuts::open_dialog) { if copy { self.open_copy(p) } else { self.open(p) } } }
            AfterSave::Quit | AfterSave::Update => { self.rq_cancel = self.rq_active; self.quit = true; }
        }
    }

    /// The updater wants to restart the app (the chip or Settings → About → Restart to update).
    pub fn request_quit(&mut self) { self.request(AfterSave::Update); }

    pub fn save(&mut self, path: PathBuf) {
        let open = self.comp_id;
        self.hist.amend(&mut self.proj, |p| {
            p.open_comp = open;
            if p.name == "Untitled" {
                if let Some(stem) = path.file_stem() { p.name = stem.to_string_lossy().into_owned(); }
            }
        });
        match serde_json::to_vec_pretty(&self.proj).map_err(|e| e.to_string()).and_then(|b| write_atomic(&path, &b).map_err(|e| e.to_string())) {
            Ok(_) => { self.status = format!("Saved {}", path.display()); self.project_path = Some(path); self.saved_proj = self.proj.clone(); self.saves += 1; }
            Err(e) => self.status = format!("Couldn't save: {e}"),
        }
    }

    pub fn open(&mut self, path: PathBuf) {
        // old copies are removed some day: never work in one
        if crate::autosave::is_copy(&path) { self.open_copy(path); } else { self.load(path); }
    }

    /// Open a safety copy as unsaved work. Save goes to the project's own file only if that wasn't
    /// changed since, and asks for a place otherwise.
    fn open_copy(&mut self, copy: PathBuf) {
        let Some(bytes) = self.load(copy.clone()) else { return };
        self.project_path = crate::autosave::origin(&copy, &bytes);
        // unsaved, whatever is in it: an empty project of the same name is never what was restored
        self.saved_proj = Project::new();
        self.saved_proj.name.clear();
        self.copy_now = self.autosave;
        self.status = format!("Restored {}: save it to keep it", self.proj.name);
    }

    /// Make the project in `path` the current one; returns the file's content.
    fn load(&mut self, path: PathBuf) -> Option<Vec<u8>> {
        let Ok(bytes) = std::fs::read(&path) else { self.status = format!("Couldn't read {}", path.display()); return None };
        let Ok(mut p) = serde_json::from_slice::<Project>(&bytes) else { self.status = "That file isn't a Cosmos Motion project.".into(); return None };
        p.sanitize();
        for f in &mut p.footage { f.path = beside_project(PathBuf::from(&f.path), &path).to_string_lossy().into_owned(); }
        self.leave_queue();
        self.clipboard = Clipboard::Empty;
        self.media.clear();
        self.unfitted.clear();
        for f in &p.footage { self.media.import(f.id, PathBuf::from(&f.path)); }
        self.comp_id = p.open_comp;
        self.proj = p;
        self.hist = History::new(&self.proj);
        self.nav.clear();
        self.sel.clear();
        self.keysel.clear();
        self.time = 0.0;
        self.project_path = Some(path);
        self.frame_dirty = true;
        self.saved_proj = self.proj.clone();
        self.saves += 1;
        self.status = format!("Opened {}", self.proj.name);
        Some(bytes)
    }

    pub fn focus_tab(&mut self, tab: Tab) {
        if let Some(path) = self.dock.find_tab(&tab) { let _ = self.dock.set_active_tab(path); } else { self.dock.push_to_focused_leaf(tab); }
    }
}

/// Where a project's file is: if it is gone, a file of that name next to the project (the folder was
/// moved or copied to another PC).
fn beside_project(file: PathBuf, project: &Path) -> PathBuf {
    if file.exists() { return file; }
    match (project.parent(), file.file_name()) { (Some(d), Some(n)) if d.join(n).is_file() => d.join(n), _ => file }
}

/// Centre the anchor, fit oversized footage into the composition (width, height, duration), trim to the clip length.
fn fit_footage(l: &mut Layer, (cw, ch, cd): (u32, u32, f64), fw: u32, fh: u32, dur: f64, still: bool) {
    l.tf.anchor.v = [fw as f32 * 0.5, fh as f32 * 0.5, 0.0, 0.0];
    let s = (cw as f32 / fw.max(1) as f32).min(ch as f32 / fh.max(1) as f32);
    if s < 1.0 && !l.tf.scale.animated() { l.tf.scale.v = [s * 100.0, s * 100.0, 0.0, 0.0]; }
    if !still && dur > 0.0 { l.out_pt = l.in_pt + dur.min(cd); }
}

pub fn timecode(t: f64, fps: f64) -> String {
    let fps_i = fps.round().max(1.0) as i64;
    let total = (t * fps).round() as i64;
    let f = total % fps_i;
    let s = total / fps_i;
    format!("{}:{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_project_finds_the_files_beside_it() {
        let dir = std::env::temp_dir().join(format!("motion-beside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (project, here) = (dir.join("p.galaxymotion"), dir.join("a.mp4"));
        std::fs::write(&here, b"x").unwrap();
        assert_eq!(beside_project(PathBuf::from("Q:\\old\\a.mp4"), &project), here);
        assert_eq!(beside_project(PathBuf::from("Q:\\old\\b.mp4"), &project), PathBuf::from("Q:\\old\\b.mp4"));
        assert_eq!(beside_project(here.clone(), &dir.join("sub").join("p.galaxymotion")), here);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renders_never_replace_a_file() {
        let d = std::env::temp_dir().join(format!("motion-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(free_path(&d, "Comp 1", ".mp4"), d.join("Comp 1.mp4"));
        write_atomic(&d.join("Comp 1.mp4"), b"a").unwrap();
        assert_eq!(free_path(&d, "Comp 1", ".mp4"), d.join("Comp 1 (2).mp4"));
        write_atomic(&d.join("Comp 1.mp4"), b"bb").unwrap(); // replaces, leaves no temporary file
        assert_eq!(std::fs::read(d.join("Comp 1.mp4")).unwrap(), b"bb");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
    fn project_with_two_comps() -> Project {
        let mut p = Project::new();
        let id = p.alloc_id();
        p.comps.push(Comp::new(id, "B".into(), 100, 100, 30.0, 10.0));
        p
    }

    fn app() -> App { App::new(Media::new(egui::Context::default()), String::new(), false) }

    #[test]
    fn undoing_a_new_composition_goes_back_to_one_that_exists() {
        let mut a = app();
        let first = a.comp_id;
        a.create_comp("B".into(), 100, 100, 30.0, 10.0, [0.0; 4]);
        a.undo();
        assert_eq!(a.comp_id, first);
        assert!(a.add_precomp_layer(first).is_none()); // it would contain itself
    }

    #[test]
    fn saving_is_not_an_undo_step() {
        let mut a = app();
        a.new_null();
        a.hist.commit(&a.proj);
        a.undo();
        let p = std::env::temp_dir().join(format!("motion-save-{}.galaxymotion", std::process::id()));
        a.save(p.clone());
        std::fs::remove_file(&p).unwrap();
        assert!(!a.is_dirty() && !a.hist.can_undo());
        a.hist.commit(&a.proj);
        a.redo(); // still possible after saving
        assert_eq!(a.comp().layers.len(), 1);
        assert_ne!(a.proj.name, "Untitled");
        a.undo();
        assert!(!a.is_dirty()); // back to what was saved
    }

    #[test]
    fn a_restored_copy_is_unsaved_and_never_takes_the_place_of_a_newer_file() {
        let d = std::env::temp_dir().join(format!("motion-restore-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (own, copy) = (d.join("film.galaxymotion"), d.join("film 2026-12-23 10.00.00.galaxymotion"));
        let mut a = app();
        a.save(own.clone());
        a.new_null();
        let mut v = serde_json::to_value(&a.proj).unwrap();
        v["autosave_of"] = serde_json::json!(own);
        std::fs::write(&copy, v.to_string()).unwrap();
        let mut b = app();
        b.request_copy(copy.clone());
        assert!(b.proj == a.proj && b.is_dirty() && b.copy_now);
        assert_eq!(b.project_path.as_ref(), Some(&own));
        // the project was saved again after the copy
        std::fs::File::options().write(true).open(&own).unwrap().set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
        b.open_copy(copy);
        assert!(b.project_path.is_none() && b.is_dirty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_first_blurred_layer_switches_the_composition_on() {
        let mut a = app();
        let (x, y) = (a.new_null(), a.new_null());
        a.toggle_motion_blur(x);
        assert!(a.comp().motion_blur && a.layer(x).unwrap().motion_blur);
        a.comp_mut().motion_blur = false;
        a.toggle_motion_blur(y);
        assert!(!a.comp().motion_blur, "switched off on purpose");
    }

    #[test]
    fn numbers_that_arent_numbers_are_ignored() {
        let mut a = app();
        let id = a.new_null();
        let before = a.proj.clone();
        a.set_prop(id, PropRef::Position, [f32::INFINITY, 0.0, 0.0, 0.0]);
        a.set_prop(id, PropRef::Rotation, [f32::NAN, 0.0, 0.0, 0.0]);
        assert!(a.proj == before);
    }

    #[test]
    fn amending_adds_no_undo_step() {
        let mut p = project_with_two_comps();
        let mut h = History::new(&p);
        h.amend(&mut p, |p| p.name = "x".into());
        assert!(!h.commit(&p) && !h.can_undo());
    }
}
