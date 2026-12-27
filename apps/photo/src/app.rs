//! Application state and user-level actions (shared by buttons, tools and shortcuts).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use crate::decode::{self, Decoded};
use crate::doc::*;
use crate::render::export;

/// %LOCALAPPDATA%\GalaxyStudio
pub fn suite_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("GalaxyStudio")
}
/// %LOCALAPPDATA%\GalaxyStudio\Photo
pub fn data_dir() -> PathBuf { suite_dir().join("Photo") }

/// What the decoder thread returns: the photo and its saved edits (or why they can't be read).
pub type Opened = Result<(Decoded, Result<Option<Doc>, String>), String>;
/// A filmstrip preview: RGBA, width, height. None = no preview for this photo.
pub type Thumb = (PathBuf, Option<(Vec<u8>, u32, u32)>);

/// The suite-wide theme (every Cosmos Studio app reads it at start and writes it when its
/// Appearance changes): {"backdrop": "Mica", "palette": "Windows 11 × One UI"}.
fn read_suite_theme() -> Option<(Backdrop, Option<usize>)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(suite_dir().join("suite.json")).ok()?).ok()?;
    let b = v.get("backdrop").and_then(|b| serde_json::from_value::<Backdrop>(b.clone()).ok()).unwrap_or_default();
    let p = v.get("palette").and_then(|n| n.as_str()).and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|p| p.eq_ignore_ascii_case(n)));
    Some((b, p))
}

pub fn write_suite_theme(app: &App) {
    let p = suite_dir().join("suite.json");
    // other apps may keep more in there
    let mut v = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).filter(|v| v.is_object()).unwrap_or_else(|| serde_json::json!({}));
    v["backdrop"] = serde_json::json!(app.backdrop);
    v["palette"] = serde_json::json!(crate::ui::PALETTE_NAMES[app.palette.min(crate::ui::PALETTE_NAMES.len() - 1)]);
    let _ = std::fs::create_dir_all(suite_dir());
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = write_file(&p, &b); }
}

/// Window material, like Windows 11's own apps.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Backdrop { Solid, #[default] Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    /// Opacity of panel backgrounds over the backdrop.
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.72, Backdrop::Acrylic => 0.6 } }
}

/// Preview resolution relative to the screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize, Default)]
pub enum Quality { #[default] Full, Balanced, Fast }
impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Full, Quality::Balanced, Quality::Fast];
    pub fn name(self) -> &'static str { match self { Quality::Full => "Full (sharpest)", Quality::Balanced => "Balanced (75 %)", Quality::Fast => "Fast (50 %)" } }
    pub fn scale(self) -> f64 { match self { Quality::Full => 1.0, Quality::Balanced => 0.75, Quality::Fast => 0.5 } }
}

/// %LOCALAPPDATA%\GalaxyStudio\Photo\settings.json
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UserSettings {
    pub backdrop: Backdrop,
    pub palette: usize,
    pub keys: std::collections::BTreeMap<String, Vec<String>>,
    pub quality: Quality,
    /// Lower the preview resolution while a slider or brush is being dragged.
    pub fast_drag: bool,
    pub export: export::Settings,
    pub clip_warn: bool,
    pub brush: Brush,
}

impl Default for UserSettings {
    fn default() -> Self {
        UserSettings { backdrop: Backdrop::Mica, palette: 0, keys: Default::default(), quality: Quality::Full, fast_drag: true,
            export: export::Settings::default(), clip_warn: false, brush: Brush::default() }
    }
}

impl UserSettings {
    fn path() -> PathBuf { data_dir().join("settings.json") }
    pub fn load() -> Self {
        let mut s: UserSettings = std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // the suite's shared theme wins, so all Cosmos Studio apps look the same
        if let Some((b, p)) = read_suite_theme() {
            s.backdrop = b;
            if let Some(p) = p { s.palette = p; }
        }
        s
    }
    pub fn save(&self) {
        let p = Self::path();
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
        if let Ok(b) = serde_json::to_vec_pretty(self) { let _ = write_file(&p, &b); }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool { Move, Crop, Brush, Eraser, Clone, Heal, Select, Gradient, Text, WhiteBalance, Zoom }

impl Tool {
    pub const ALL: [Tool; 11] = [Tool::Move, Tool::Crop, Tool::Brush, Tool::Eraser, Tool::Clone, Tool::Heal, Tool::Select, Tool::Gradient, Tool::Text, Tool::WhiteBalance, Tool::Zoom];
    pub fn name(self) -> &'static str {
        match self { Tool::Move => "Move / hand", Tool::Crop => "Crop & straighten", Tool::Brush => "Brush", Tool::Eraser => "Eraser", Tool::Clone => "Clone brush",
            Tool::Heal => "Healing brush", Tool::Select => "Selection", Tool::Gradient => "Gradient mask", Tool::Text => "Text", Tool::WhiteBalance => "White balance picker", Tool::Zoom => "Zoom" }
    }
    pub fn action(self) -> &'static str {
        match self { Tool::Move => "tool_move", Tool::Crop => "tool_crop", Tool::Brush => "tool_brush", Tool::Eraser => "tool_eraser", Tool::Clone => "tool_clone",
            Tool::Heal => "tool_heal", Tool::Select => "tool_select", Tool::Gradient => "tool_gradient", Tool::Text => "tool_text", Tool::WhiteBalance => "tool_wb", Tool::Zoom => "tool_zoom" }
    }
    pub fn paints(self) -> bool { matches!(self, Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal) }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Brush {
    /// Diameter in screen pixels (so it feels the same at any zoom).
    pub size: f32,
    pub hardness: f32,
    pub flow: f32,
    pub opacity: f32,
    /// sRGB colour for pixel layers.
    pub color: [f32; 3],
    /// Use pen pressure for size.
    pub pressure_size: bool,
    /// Selection: ellipse instead of rectangle.
    pub ellipse: bool,
    /// Selection feather in screen pixels.
    pub feather: f32,
}
impl Default for Brush {
    fn default() -> Self { Brush { size: 80.0, hardness: 0.6, flow: 0.8, opacity: 1.0, color: [1.0, 1.0, 1.0], pressure_size: true, ellipse: false, feather: 0.0 } }
}

/// Why the picker is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickFor { Open, Place }

/// A pause this long while typing ends the history step.
pub const TYPING_PAUSE: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RightTab { Develop, History }

/// Canvas zoom & pan.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Screen (physical) pixels per output pixel.
    pub zoom: f64,
    /// Offset of the image centre from the canvas centre, physical pixels.
    pub pan: (f64, f64),
    pub fit: bool,
}
impl Default for View { fn default() -> Self { View { zoom: 1.0, pan: (0.0, 0.0), fit: true } } }

pub struct Histogram {
    /// Document revision it was measured from (keys the cached curve mesh).
    pub rev: u64,
    pub bins: [[u32; 256]; 4],
    pub clipped: (f32, f32),
}

pub struct SessionItem {
    pub path: PathBuf,
    pub thumb: Option<egui::TextureHandle>,
    pub checked: bool,
    pub failed: bool,
}

pub struct ExportUi {
    pub open: bool,
    pub settings: export::Settings,
    pub message: String,
    pub last: Option<PathBuf>,
    /// Batch: apply the current photo's develop settings to all, instead of each photo's own edits.
    pub batch_same_edits: bool,
}

/// What the export runner should do (handled by the runtime, which owns the GPU).
pub enum ExportRequest { Current(export::Settings), Batch(Vec<PathBuf>, export::Settings, bool) }

#[derive(Clone, Copy, PartialEq)]
pub enum Leaving { Exporting, Unsaved }

pub struct App {
    pub path: Option<PathBuf>,
    pub doc: Doc,
    /// This photo's defaults (as-shot white balance, automatic lens profile).
    pub neutral: Develop,
    pub is_raw: bool,
    pub meta: decode::Meta,
    pub photo_size: (u32, u32),
    pub note: String,
    history: Vec<(String, Doc)>,
    hist_cur: usize,
    pending: Option<String>,
    /// Bumped on every document change (the renderer redraws when it differs).
    pub rev: u64,
    save_due: Option<Instant>,
    /// Edits that couldn't be written next to their photo (locked card, full disk). Kept while the
    /// app runs and tried again whenever edits are saved.
    unsaved: Vec<(PathBuf, Doc)>,
    pub loading: Option<(PathBuf, Receiver<Opened>, Instant)>,
    /// The photo asked for last. When it can't be opened, the arrow keys go on from here.
    asked: Option<PathBuf>,
    pub session: Vec<SessionItem>,
    pub thumbs_rx: Option<Receiver<Thumb>>,

    pub tool: Tool,
    pub brush: Brush,
    /// Selected layer (None = the photo / Develop).
    pub sel_layer: Option<u32>,
    /// Brush paints the selected layer's mask (instead of its pixels).
    pub edit_mask: bool,
    /// Show the selected layer's mask as a red overlay.
    pub show_mask: bool,
    /// Gradient tool: the next gradient is radial instead of linear.
    pub radial: bool,
    /// Gradient tool: the selected gradient, as an index into the selected layer's mask operations.
    pub sel_gradient: Option<usize>,
    /// Last key press in a text layer: a burst of typing becomes one history step.
    pub typing: Option<Instant>,
    /// Put the cursor into the text box of the Text panel in the next frame.
    pub focus_text: bool,
    /// Installed fonts, listed when the Text panel is first shown.
    pub fonts: Option<Vec<String>>,
    pub selection: Option<Shape>,
    /// Clone/heal source point (source px).
    pub clone_src: Option<[f32; 2]>,
    /// Clone/heal offset (source px) once the first stroke after picking a source fixed it ("aligned").
    pub clone_offset: Option<[f32; 2]>,
    /// The next tap on the canvas picks the clone source (touch-friendly alternative to Alt+click).
    pub picking_source: bool,
    pub view: View,
    pub before_after: bool,
    /// Divider position, 0..1 of the image's on-screen width.
    pub split: f32,
    pub clip_warn: bool,
    pub right_tab: RightTab,
    pub curve_channel: usize,
    pub copied: Option<Develop>,
    pub user_presets: Vec<Preset>,
    pub preset_name: String,

    pub export: ExportUi,
    pub export_request: Option<ExportRequest>,
    /// The Cosmos Studio picker (gallery-style pop-up with "Use Windows dialog…") and what it's for.
    pub picker: Option<(galaxy_picker::Picker, PickFor)>,
    /// An image chosen to be placed as a layer (the runtime loads it to learn its size).
    pub place_request: Option<PathBuf>,
    /// Hand the finished export to this app.
    pub pending_send: Option<Handoff>,
    pub export_progress: Option<(f32, String)>,
    pub cancel_export: bool,
    pub histogram: Option<Histogram>,
    /// Histogram curves, built once per histogram/panel size: (key, mesh).
    pub hist_mesh: Option<((u64, u32, u32, u32), std::sync::Arc<egui::Mesh>)>,

    /// Cosmos Update: "Update ready" chip, Updates card, install on exit.
    pub upd: galaxy_update::ui::Updater,
    /// Close the app at the end of this frame (restart to update / roll back).
    pub quit: bool,
    /// Closing was asked for while something would be lost: the question on screen.
    pub leaving: Option<Leaving>,
    /// "Close when finished" was chosen.
    pub quit_after_export: bool,
    /// The last export had a problem worth reading.
    pub export_failed: bool,

    pub backdrop: Backdrop,
    pub translucent_ok: bool,
    pub palette: usize,
    pub quality: Quality,
    pub fast_drag: bool,
    pub keymap: crate::keymap::Keymap,
    pub settings_open: bool,
    pub settings_page: u8,
    pub key_listen: Option<&'static str>,
    pub settings_msg: String,
    pub perf_hud: bool,
    /// (fps, render ms, GPU MB, RAM MB)
    pub perf: (f32, f32, f32, f32),
    pub gpu_name: String,
    pub status: String,
    /// The pointer is dragging something that edits the photo (preview may drop resolution).
    pub interacting: bool,
    /// Canvas area in physical pixels (set by the UI each frame; the runtime renders into it).
    pub canvas_px: egui::Rect,
    pub ppp: f32,
}

impl App {
    pub fn new(gpu_name: String) -> Self {
        let s = UserSettings::load();
        App {
            path: None, doc: Doc::default(), neutral: Develop::default(), is_raw: false, meta: decode::Meta::default(), photo_size: (0, 0), note: String::new(),
            history: Vec::new(), hist_cur: 0, pending: None, rev: 1, save_due: None, unsaved: Vec::new(), loading: None, asked: None, session: Vec::new(), thumbs_rx: None,
            tool: Tool::Move, brush: s.brush.clone(), sel_layer: None, edit_mask: false, show_mask: false, radial: false, sel_gradient: None, typing: None, focus_text: false, fonts: None, selection: None, clone_src: None, clone_offset: None, picking_source: false,
            view: View::default(), before_after: false, split: 0.5, clip_warn: s.clip_warn, right_tab: RightTab::Develop, curve_channel: 0,
            copied: None, user_presets: user_presets(), preset_name: String::new(),
            export: ExportUi { open: false, settings: s.export.clone(), message: String::new(), last: None, batch_same_edits: false },
            export_request: None, picker: None, place_request: None, pending_send: None, export_progress: None, cancel_export: false, histogram: None, hist_mesh: None,
            upd: galaxy_update::ui::Updater::new("Photo", env!("CARGO_PKG_VERSION")), quit: false, leaving: None, quit_after_export: false, export_failed: false,
            backdrop: s.backdrop, translucent_ok: true, palette: s.palette, quality: s.quality, fast_drag: s.fast_drag,
            keymap: crate::keymap::Keymap::from_overrides(&s.keys), settings_open: false, settings_page: 0, key_listen: None, settings_msg: String::new(),
            perf_hud: false, perf: (0.0, 0.0, 0.0, 0.0), gpu_name, status: String::new(), interacting: false,
            canvas_px: egui::Rect::NOTHING, ppp: 1.0,
        }
    }

    /// The window's X. Asks first when an export runs or edits couldn't be written to the disk.
    pub fn close(&mut self) {
        self.flush_save();
        self.save_settings();
        self.leaving = if self.export_progress.is_some() || self.export_request.is_some() { Some(Leaving::Exporting) }
            else if self.has_unsaved() { Some(Leaving::Unsaved) } else { None };
        self.quit = self.leaving.is_none();
    }

    /// Every frame: the export that closing waited for is over.
    pub fn close_when_finished(&mut self) {
        if self.export_progress.is_some() || self.export_request.is_some() { return; }
        if self.leaving == Some(Leaving::Exporting) { self.leaving = None; }
        // after a failed export stay open: the message says why
        if std::mem::take(&mut self.quit_after_export) && !self.export_failed { self.close(); }
    }

    /// The updater wants to restart the app: save the edits first, and never while exporting.
    pub fn request_quit(&mut self) {
        if self.export_progress.is_some() || self.export_request.is_some() {
            self.upd.cancel_exit();
            self.status = "Finish or cancel the export first, then restart to update.".into();
            return;
        }
        self.flush_save();
        self.save_settings();
        self.quit = true;
    }

    pub fn save_settings(&self) {
        UserSettings { backdrop: self.backdrop, palette: self.palette, keys: self.keymap.overrides(), quality: self.quality, fast_drag: self.fast_drag,
            export: self.export.settings.clone(), clip_warn: self.clip_warn, brush: self.brush.clone() }.save();
    }

    // ------------------------------------------------------------------------------------------ files

    /// Add photos to the session (filmstrip) and open the first one.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>) {
        let paths: Vec<PathBuf> = paths.into_iter().filter(|p| decode::is_photo(p)).collect();
        if paths.is_empty() { self.status = "That isn't a photo Cosmos Photo can open.".into(); return; }
        let first = paths[0].clone();
        for p in paths {
            if !self.session.iter().any(|s| s.path == p) { self.session.push(SessionItem { path: p, thumb: None, checked: false, failed: false }); }
        }
        self.start_thumbs();
        self.open(first);
    }

    /// Decode on a worker thread (the user is waiting for it, so it runs at normal priority).
    pub fn open(&mut self, path: PathBuf) {
        self.asked = Some(path.clone());
        if self.path.as_ref() == Some(&path) {
            // back to the photo on screen: it is still loaded, with all its edits
            self.loading = None;
            return;
        }
        // asked again while it is still being decoded
        if self.loading.as_ref().is_some_and(|l| l.0 == path) { return; }
        self.status.clear();
        self.flush_save();
        let (tx, rx) = channel();
        let p = path.clone();
        let _ = std::thread::Builder::new().name("decode".into()).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            let r = decode::decode(&p, 16384).map(|d| (d, load_sidecar(&p)));
            let _ = tx.send(r);
        });
        self.loading = Some((path, rx, Instant::now()));
    }

    /// Called by the runtime once the GPU has the photo.
    pub fn on_loaded(&mut self, path: PathBuf, sidecar: Result<Option<Doc>, String>, cam: Option<&crate::color::CamColor>, meta: decode::Meta, size: (u32, u32), note: String, millis: u32) {
        // edits made while this photo was loading still belong to the previous one
        self.flush_save();
        let mut problem = (!self.unsaved.is_empty()).then(|| self.status.clone());
        let sidecar = sidecar.unwrap_or_else(|e| { problem = Some(e); None });
        let sidecar = self.unsaved_edits(&path).or(sidecar);
        self.is_raw = cam.is_some();
        let neutral = neutral_for(cam, &meta);
        self.neutral = neutral.clone();
        self.doc = sidecar.unwrap_or(Doc { develop: neutral, ..Default::default() });
        self.history = vec![("Open".into(), self.doc.clone())];
        self.hist_cur = 0;
        self.pending = None;
        self.rev += 1;
        self.path = Some(path);
        self.meta = meta;
        self.photo_size = size;
        self.note = note;
        self.sel_layer = None;
        self.edit_mask = false;
        self.sel_gradient = None;
        self.typing = None;
        self.selection = None;
        self.clone_src = None;
        self.clone_offset = None;
        self.view.fit = true;
        self.histogram = None;
        self.status = problem.unwrap_or_else(|| format!("Opened in {:.2} s", millis as f32 / 1000.0));
    }

    pub fn photo_name(&self) -> String {
        self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn start_thumbs(&mut self) {
        let todo: Vec<PathBuf> = self.session.iter().filter(|s| s.thumb.is_none() && !s.failed).map(|s| s.path.clone()).collect();
        if todo.is_empty() { return; }
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("thumbs".into()).spawn(move || {
            crate::power::background_thread();
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            for p in todo {
                // a decoder that panics on a damaged file must not take the other previews with it
                let t = std::panic::catch_unwind(|| decode::thumbnail(&p, 160)).unwrap_or(None);
                if tx.send((p, t)).is_err() { break; }
            }
        });
        self.thumbs_rx = Some(rx);
    }

    pub fn poll_thumbs(&mut self, ctx: &egui::Context) -> bool {
        let Some(rx) = &self.thumbs_rx else { return false };
        let mut any = false;
        while let Ok((p, t)) = rx.try_recv() {
            any = true;
            if let Some(it) = self.session.iter_mut().find(|s| s.path == p) {
                match t {
                    Some((rgba, w, h)) => {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                        it.thumb = Some(ctx.load_texture(p.to_string_lossy(), img, egui::TextureOptions::LINEAR));
                    }
                    None => it.failed = true,
                }
            }
        }
        any
    }

    pub fn step_photo(&mut self, d: i32) {
        if self.loading.is_some() { return; } // a held key: one photo after the other
        let Some(cur) = self.asked.as_ref().and_then(|p| self.session.iter().position(|s| &s.path == p)) else { return };
        let n = self.session.len() as i32;
        if n < 2 { return; }
        let i = (cur as i32 + d).rem_euclid(n) as usize;
        self.open(self.session[i].path.clone());
    }

    // ------------------------------------------------------------------------------------------ history

    /// Record that the document changed. Consecutive changes with the same label (a slider drag,
    /// a brush stroke) become one history step, committed when the pointer is released.
    pub fn changed(&mut self, label: &str) {
        self.rev += 1;
        if self.pending.as_deref() != Some(label) {
            if self.pending.is_some() { self.commit(); }
            self.pending = Some(label.to_string());
        }
    }

    pub fn commit(&mut self) {
        let Some(label) = self.pending.take() else { return };
        self.history.truncate(self.hist_cur + 1);
        self.history.push((label, self.doc.clone()));
        // bounded: brush strokes share their dab lists, so 200 steps stay small
        if self.history.len() > 200 { self.history.remove(1); }
        self.hist_cur = self.history.len() - 1;
        self.save_due = Some(Instant::now() + Duration::from_millis(800));
    }

    /// End of frame: commit when nothing is being dragged any more.
    pub fn end_frame(&mut self, pointer_down: bool) {
        let typing = self.typing.is_some_and(|t| t.elapsed() < TYPING_PAUSE);
        if !typing { self.typing = None; }
        if !pointer_down && !typing && self.pending.is_some() { self.commit(); }
        if self.save_due.is_some_and(|t| Instant::now() >= t) { self.flush_save(); }
    }

    pub fn flush_save(&mut self) {
        if self.pending.is_some() { self.commit(); }
        if self.save_due.take().is_some() && let Some(p) = &self.path {
            self.unsaved.retain(|u| &u.0 != p);
            self.unsaved.push((p.clone(), self.doc.clone()));
        }
        let mut error = None;
        self.unsaved.retain(|(p, doc)| match save_sidecar(p, doc) { Ok(_) => false, Err(e) => { error = Some(e); true } });
        if let Some(e) = error { self.status = format!("Couldn't save the edits next to the photo: {e}"); }
    }

    /// Edits of this photo that are newer than its sidecar, because they couldn't be written yet.
    pub fn unsaved_edits(&self, photo: &Path) -> Option<Doc> { self.unsaved.iter().find(|u| u.0 == photo).map(|u| u.1.clone()) }

    /// Some edits couldn't be written yet (no space, a card that was pulled out).
    pub fn has_unsaved(&self) -> bool { !self.unsaved.is_empty() }

    /// Ctrl+S: write the sidecar now (edits are also saved automatically).
    pub fn flush_save_now(&mut self) {
        if self.path.is_none() { return; }
        self.save_due = Some(Instant::now());
        self.flush_save();
        if self.unsaved.is_empty() {
            self.status = format!("Edits saved next to the photo ({}).", self.path.as_ref().map(|p| sidecar_path(p)).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default());
        }
    }

    pub fn save_due_in(&self) -> Option<Duration> { self.save_due.map(|t| t.saturating_duration_since(Instant::now())) }

    pub fn history(&self) -> (&[(String, Doc)], usize) { (&self.history, self.hist_cur) }

    pub fn jump_history(&mut self, i: usize) {
        if self.pending.is_some() { self.commit(); }
        if i >= self.history.len() || i == self.hist_cur { return; }
        self.hist_cur = i;
        self.doc = self.history[i].1.clone();
        if self.sel_layer.is_some_and(|id| self.doc.layer(id).is_none()) { self.sel_layer = None; }
        self.rev += 1;
        self.save_due = Some(Instant::now() + Duration::from_millis(800));
    }
    pub fn undo(&mut self) { if self.pending.is_some() { self.commit(); } if self.hist_cur > 0 { self.jump_history(self.hist_cur - 1); } }
    pub fn redo(&mut self) { if self.pending.is_some() { self.commit(); } if self.hist_cur + 1 < self.history.len() { self.jump_history(self.hist_cur + 1); } }

    // ------------------------------------------------------------------------------------------ develop

    pub fn reset_develop(&mut self) {
        let geom = self.doc.develop.geom.clone();
        self.doc.develop = self.neutral.clone();
        self.doc.develop.geom = geom;
        self.changed("Reset develop");
    }

    pub fn apply_preset(&mut self, p: &Preset) {
        match self.sel_layer.and_then(|id| self.doc.layer_mut(id)) {
            Some(Layer { kind: LayerKind::Adjust(t), .. }) => {
                let (tt, tk) = (t.temp, t.tint);
                *t = p.tone.clone();
                t.temp = tt;
                t.tint = tk;
            }
            _ => p.apply(&mut self.doc.develop, self.neutral.tone.temp),
        }
        self.changed(&format!("Preset: {}", p.name));
    }

    pub fn paste_settings(&mut self) {
        let Some(c) = self.copied.clone() else { self.status = "Copy settings from a photo first (Ctrl+Shift+C).".into(); return };
        let keep_geom = self.doc.develop.geom.clone();
        self.doc.develop = c;
        // crops are per photo; white balance in Kelvin only makes sense between raws
        self.doc.develop.geom = keep_geom;
        if !self.is_raw { self.doc.develop.tone.temp = self.neutral.tone.temp; self.doc.develop.tone.tint = self.neutral.tone.tint; }
        self.changed("Paste settings");
    }

    /// The tone the Develop/Adjust panel is editing.
    pub fn tone_mut(&mut self) -> &mut Tone {
        let i = self.sel_layer.and_then(|id| self.doc.layers.iter().position(|l| l.id == id && matches!(l.kind, LayerKind::Adjust(_))));
        match i.map(|i| &mut self.doc.layers[i].kind) {
            Some(LayerKind::Adjust(t)) => t,
            _ => &mut self.doc.develop.tone,
        }
    }
    pub fn editing_adjustment(&self) -> bool { self.sel_layer.and_then(|id| self.doc.layer(id)).is_some_and(|l| matches!(l.kind, LayerKind::Adjust(_))) }

    // ------------------------------------------------------------------------------------------ layers

    fn insert_layer(&mut self, mut l: Layer) -> u32 {
        l.id = self.doc.alloc_id();
        let at = self.sel_layer.and_then(|id| self.doc.layers.iter().position(|x| x.id == id)).map(|i| i + 1).unwrap_or(self.doc.layers.len());
        let id = l.id;
        self.doc.layers.insert(at, l);
        self.sel_layer = Some(id);
        id
    }

    /// New adjustment layer; with an active selection its mask shows only the selection.
    pub fn add_adjustment(&mut self, hidden: bool) {
        let mask = match (self.selection, hidden) {
            (_, true) => Mask { base: 0.0, ops: vec![], enabled: true, inverted: false },
            (Some(s), false) => Mask { base: 0.0, ops: vec![Op { geom: Geom::Shape(s), hardness: 1.0, color: [1.0; 4], erase: false, clip: None }], enabled: true, inverted: false },
            (None, false) => Mask { base: 1.0, ops: vec![], enabled: true, inverted: false },
        };
        let n = self.doc.layers.iter().filter(|l| matches!(l.kind, LayerKind::Adjust(_))).count() + 1;
        self.insert_layer(Layer { id: 0, name: format!("Adjustment {n}"), kind: LayerKind::Adjust(Tone::default()), visible: true, opacity: 1.0, blend: Blend::Normal, mask: Some(mask) });
        self.edit_mask = true;
        self.right_tab = RightTab::Develop;
        self.changed("New adjustment layer");
        if hidden { self.tool = Tool::Brush; self.status = "Paint where the adjustment should apply (Eraser removes it).".into(); }
    }

    pub fn add_pixel_layer(&mut self) -> u32 {
        let n = self.doc.layers.iter().filter(|l| matches!(l.kind, LayerKind::Pixel(_))).count() + 1;
        let id = self.insert_layer(Layer { id: 0, name: format!("Pixel {n}"), kind: LayerKind::Pixel(vec![]), visible: true, opacity: 1.0, blend: Blend::Normal, mask: None });
        self.edit_mask = false;
        self.changed("New pixel layer");
        id
    }

    pub fn add_image_layer(&mut self, path: PathBuf, size: (u32, u32)) {
        let (sw, sh) = (self.photo_size.0 as f32, self.photo_size.1 as f32);
        // fit inside half the photo, centred
        let w = (sw * 0.5).min(sh * 0.5 * size.0 as f32 / size.1.max(1) as f32);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Image".into());
        self.insert_layer(Layer { id: 0, name, kind: LayerKind::Image { path: path.to_string_lossy().into_owned(), center: [sw * 0.5, sh * 0.5], width: w, angle: 0.0 },
            visible: true, opacity: 1.0, blend: Blend::Normal, mask: None });
        self.edit_mask = false;
        self.tool = Tool::Move;
        self.changed("Place image");
    }

    /// Add a gradient to the selected layer's mask, or to a new adjustment layer when the photo itself
    /// is selected. Returns the layer.
    pub fn add_gradient(&mut self, geom: Geom) -> u32 {
        let mut op = Op { geom, hardness: 1.0, color: [1.0; 4], erase: false, clip: None };
        let label = if matches!(op.geom, Geom::Linear { .. }) { "Linear gradient" } else { "Radial gradient" };
        let id = match self.sel_layer.and_then(|id| self.doc.layer_mut(id)) {
            Some(l) => {
                let m = l.mask.get_or_insert(Mask { base: 1.0, ops: vec![], enabled: true, inverted: false });
                if m.ops.is_empty() {
                    // an empty mask shows (or hides) everything: from now on only the gradient shows
                    m.base = 0.0;
                    m.inverted = false;
                } else if m.base > 0.5 {
                    op.color = [0.0, 0.0, 0.0, 1.0]; // everything shows already: the gradient takes away
                }
                m.enabled = true;
                m.ops.push(op);
                l.id
            }
            None => {
                let mask = Mask { base: 0.0, ops: vec![op], enabled: true, inverted: false };
                let n = self.doc.layers.iter().filter(|l| l.name.starts_with(label)).count() + 1;
                self.insert_layer(Layer { id: 0, name: format!("{label} {n}"), kind: LayerKind::Adjust(Tone::default()), visible: true, opacity: 1.0, blend: Blend::Normal, mask: Some(mask) })
            }
        };
        self.sel_gradient = self.doc.layer(id).and_then(|l| l.mask.as_ref()).map(|m| m.ops.len() - 1);
        self.edit_mask = true;
        self.right_tab = RightTab::Develop;
        self.changed(label);
        id
    }

    /// The selected layer and gradient, if they still exist (undo or "Hide all" may have removed them).
    pub fn gradient(&self) -> Option<(u32, usize)> {
        let (id, i) = (self.sel_layer?, self.sel_gradient?);
        self.doc.layer(id)?.mask.as_ref()?.ops.get(i)?.is_gradient().then_some((id, i))
    }

    pub fn delete_gradient(&mut self) {
        let Some((id, i)) = self.gradient() else { return };
        if let Some(m) = self.doc.layer_mut(id).and_then(|l| l.mask.as_mut()) { m.ops.remove(i); }
        self.sel_gradient = None;
        self.changed("Delete gradient");
    }

    /// A gradient on an adjustment that doesn't change anything yet would be invisible.
    pub fn gradient_needs_preview(&self) -> bool {
        self.tool == Tool::Gradient && self.gradient().is_some()
            && self.sel_layer.and_then(|id| self.doc.layer(id)).is_some_and(|l| matches!(&l.kind, LayerKind::Adjust(t) if *t == Tone::default()))
    }

    /// New text at a point of the photo, ready to be typed over.
    pub fn add_text_layer(&mut self, center: [f32; 2], angle: f32) {
        // the last text's look is the best guess for the next one
        let look = self.doc.layers.iter().rev().find_map(|l| match &l.kind { LayerKind::Text(t) => Some(t.clone()), _ => None });
        let size = (self.photo_size.0.min(self.photo_size.1) as f32 * 0.08).max(8.0);
        let t = TextLayer { text: String::new(), center, angle, ..look.unwrap_or(TextLayer { size, ..Default::default() }) };
        self.sel_layer = None; // on top of everything, so no other layer changes its colour
        self.insert_layer(Layer { id: 0, name: "Text".into(), kind: LayerKind::Text(t), visible: true, opacity: 1.0, blend: Blend::Normal, mask: None });
        self.edit_mask = false;
        self.right_tab = RightTab::Develop;
        self.tool = Tool::Text;
        self.focus_text = true;
        self.changed("New text");
    }

    pub fn text_layer(&self) -> Option<(u32, &TextLayer)> {
        match self.sel_layer.and_then(|id| self.doc.layer(id)) { Some(Layer { id, kind: LayerKind::Text(t), .. }) => Some((*id, t)), _ => None }
    }

    pub fn delete_layer(&mut self, id: u32) {
        self.doc.layers.retain(|l| l.id != id);
        if self.sel_layer == Some(id) { self.sel_layer = None; }
        self.changed("Delete layer");
    }

    pub fn duplicate_layer(&mut self, id: u32) {
        let Some(mut l) = self.doc.layer(id).cloned() else { return };
        l.name = format!("{} copy", l.name);
        self.insert_layer(l);
        self.changed("Duplicate layer");
    }

    pub fn move_layer(&mut self, id: u32, up: bool) {
        let Some(i) = self.doc.layers.iter().position(|l| l.id == id) else { return };
        let j = if up { i + 1 } else { i.wrapping_sub(1) };
        if j < self.doc.layers.len() { self.doc.layers.swap(i, j); self.changed("Reorder layers"); }
    }

    /// Delete key: clear the selected area on the pixel layer, or hide it in the mask.
    pub fn clear_selection_area(&mut self) {
        if self.tool == Tool::Gradient && self.gradient().is_some() { return self.delete_gradient(); }
        if self.tool == Tool::Text && self.selection.is_none() { if let Some((id, _)) = self.text_layer() { return self.delete_layer(id); } }
        let Some(sel) = self.selection else { self.status = "Make a selection first (M).".into(); return };
        let Some(id) = self.sel_layer else { self.status = "Select a pixel layer or a layer with a mask.".into(); return };
        let edit_mask = self.edit_mask;
        let Some(l) = self.doc.layer_mut(id) else { return };
        let op = Op { geom: Geom::Shape(sel), hardness: 1.0, color: [0.0, 0.0, 0.0, 1.0], erase: true, clip: None };
        let pixel = matches!(l.kind, LayerKind::Pixel(_));
        match (&mut l.kind, &mut l.mask) {
            (_, Some(m)) if edit_mask || !pixel => m.ops.push(op),
            (LayerKind::Pixel(ops), _) => ops.push(op),
            _ => { self.status = "This layer has no pixels or mask to clear.".into(); return; }
        }
        self.changed("Clear selection");
    }

    /// Fill the selection on a pixel layer with the brush colour.
    pub fn fill_selection(&mut self) {
        let Some(sel) = self.selection else { return };
        let color = self.brush.color;
        let op = Op { geom: Geom::Shape(sel), hardness: 1.0, color: [color[0], color[1], color[2], self.brush.opacity], erase: false, clip: None };
        let id = match self.sel_layer.and_then(|id| self.doc.layer(id)) {
            Some(Layer { kind: LayerKind::Pixel(_), id, .. }) => *id,
            _ => self.add_pixel_layer(),
        };
        if let Some(Layer { kind: LayerKind::Pixel(ops), .. }) = self.doc.layer_mut(id) { ops.push(op); }
        self.changed("Fill selection");
    }

    pub fn mask_from_selection(&mut self, id: u32) {
        let Some(sel) = self.selection else { self.status = "Make a selection first (M).".into(); return };
        if let Some(l) = self.doc.layer_mut(id) {
            l.mask = Some(Mask { base: 0.0, ops: vec![Op { geom: Geom::Shape(sel), hardness: 1.0, color: [1.0; 4], erase: false, clip: None }], enabled: true, inverted: false });
            self.edit_mask = true;
            self.changed("Mask from selection");
        }
    }

    // ------------------------------------------------------------------------------------------ interlinking

    /// Hand the photo to a sibling app. Apps that need the finished picture (video, share, mail,
    /// search) get the original when it's an unedited JPEG/PNG, otherwise a JPEG exported first.
    pub fn handoff(&mut self, h: Handoff) {
        let Some(p) = self.path.clone() else { return };
        let plain = !self.is_raw && self.doc == Doc { develop: self.neutral.clone(), ..Default::default() }
            && matches!(decode::ext_of(&p).as_str(), "jpg" | "jpeg" | "png");
        if !h.needs_render() || plain {
            self.launch(h, &p);
        } else if self.export_progress.is_some() || self.export_request.is_some() {
            // otherwise the export already running would be handed over instead of this photo
            self.status = format!("Finish or cancel the export first, then send the photo to {}.", h.app_name());
        } else {
            self.pending_send = Some(h);
            let s = export::Settings { format: export::Format::Jpeg, quality: 0.95, size: 0, folder: String::new(), suffix: "-edit".into() };
            self.export_request = Some(ExportRequest::Current(s));
            self.status = format!("Exporting a JPEG for {}…", h.app_name());
        }
    }

    fn launch(&mut self, h: Handoff, file: &Path) {
        match crate::system::launch_sibling(h.exe(), &h.args(file)) {
            Ok(_) => self.status = format!("Opened in {}.", h.app_name()),
            Err(e) => self.status = e,
        }
    }
}

/// A photo's default develop settings: as-shot white balance (raw), automatic lens profile.
pub fn neutral_for(cam: Option<&crate::color::CamColor>, meta: &decode::Meta) -> Develop {
    let mut d = Develop::default();
    if let Some(c) = cam {
        let (t, k) = c.temp_tint_for(c.as_shot);
        d.tone.temp = t.round() as f32;
        d.tone.tint = k.round() as f32;
    }
    d.lens.focal = meta.focal;
    d
}

/// Actions that open the photo in another Cosmos Studio app (hidden when that app isn't installed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handoff { Gallery, Files, Video, Share, Mail, Select }

impl Handoff {
    pub const ALL: [Handoff; 6] = [Handoff::Gallery, Handoff::Files, Handoff::Video, Handoff::Share, Handoff::Mail, Handoff::Select];
    pub fn exe(self) -> &'static str {
        match self { Handoff::Gallery => "GalaxyGallery", Handoff::Files => "GalaxyFiles", Handoff::Video => "GalaxyVideo", Handoff::Share => "GalaxyShare", Handoff::Mail => "GalaxyMail", Handoff::Select => "GalaxySelect" }
    }
    pub fn app_name(self) -> &'static str {
        match self { Handoff::Gallery => "Cosmos Gallery", Handoff::Files => "Cosmos Files", Handoff::Video => "Cosmos Studio", Handoff::Share => "Cosmos Share", Handoff::Mail => "Cosmos Mail", Handoff::Select => "Cosmos Select" }
    }
    pub fn label(self) -> &'static str {
        match self { Handoff::Gallery => "Show in Gallery", Handoff::Files => "Show in Files", Handoff::Video => "Use in a video", Handoff::Share => "Share (Quick Share)", Handoff::Mail => "Email it", Handoff::Select => "Search this image" }
    }
    fn needs_render(self) -> bool { !matches!(self, Handoff::Gallery | Handoff::Files) }
    fn args(self, f: &Path) -> Vec<std::ffi::OsString> {
        let f = f.as_os_str().to_owned();
        match self {
            Handoff::Gallery => vec![f],
            Handoff::Files => vec!["--select".into(), f],
            Handoff::Video => vec!["--import".into(), f],
            Handoff::Share => vec!["--send".into(), f],
            Handoff::Mail => vec!["--compose".into(), "--attach".into(), f],
            Handoff::Select => vec!["--image".into(), f],
        }
    }
    /// Cached (checked at start and whenever the window gets focus, not every frame).
    pub fn installed(self) -> bool { INSTALLED.load(std::sync::atomic::Ordering::Relaxed) & (1 << self as u8) != 0 }
    pub fn refresh() {
        let mut m = 0u8;
        for h in Handoff::ALL { if crate::system::installed(h.exe()) { m |= 1 << h as u8; } }
        INSTALLED.store(m, std::sync::atomic::Ordering::Relaxed);
    }
}
static INSTALLED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

impl App {
    pub fn on_export_done(&mut self, path: &Path) {
        self.export.last = Some(path.to_path_buf());
        if let Some(h) = self.pending_send.take() { self.launch(h, path); }
    }
}
