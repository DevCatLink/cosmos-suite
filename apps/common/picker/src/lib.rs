//! Cosmos Suite media picker: a gallery-style pop-up for choosing photos and videos, used by Gallery, Mail,
//! Motion, Photo and Settings.
//!
//! Colours come from the app's egui visuals: accent = `visuals.selection.stroke.color`,
//! cards = `visuals.faint_bg_color`, chips/inner items = `visuals.widgets.inactive.bg_fill`. An app with
//! Samsung's One UI look passes the rest with `Picker::styled`.
//!
//! It reads Cosmos Gallery's index (`%LOCALAPPDATA%\GalaxyStudio\Gallery\index.jsonl`, see `index.rs`) and its
//! thumbnail cache; without an index it lists Pictures, Videos, Camera Roll, … directly.
//!
//! ```ignore
//! // open (e.g. from an "Import" button); `true` = allow several files
//! app.picker = Some(Picker::open(Filter::Photos, true));
//! // every frame, after your panels:
//! if let Some(p) = &mut app.picker {
//!     if let Some(paths) = p.show(ctx) {      // Some(..) once the user is done
//!         app.picker = None;                   // empty Vec = cancelled
//!         for path in paths { /* open it */ }
//!     }
//! }
//! ```
//! The pop-up has the sources sidebar (All, known folders, cameras found in the index), search,
//! photo/video filter chips, multi-select, "Open", and "Use Windows dialog…" which falls back to the
//! standard IFileOpenDialog. Keys: Enter = Open, Esc = Cancel, Ctrl+A = select all (multi).
//! The app has to repaint when `egui::Context::request_repaint` is called from another thread
//! (`set_request_repaint_callback`): that is how thumbnails arrive.

pub mod index;
pub mod loader;
pub mod wic;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use index::{Entry, Kind};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter { All, Photos, Videos }

impl Filter {
    fn admits(self, k: Kind) -> bool {
        match self { Filter::All => true, Filter::Photos => k != Kind::Video, Filter::Videos => k == Kind::Video }
    }
}

enum Source { All, Folder(PathBuf), Camera(String) }

/// Max thumbnails kept as textures (≈ 70 MB of GPU memory at the largest size).
const MAX_TEX: usize = 300;
const PILL: CornerRadius = CornerRadius::same(255);

/// The One UI look of Gallery and Settings, drawn with the app's own colours and widgets.
pub struct Look {
    pub window: Color32,
    pub edge: Color32,
    pub selected: Color32,
    pub selected_text: Color32,
    /// Bold text of this size.
    pub bold: fn(&str, f32) -> RichText,
    /// A slider of this width.
    pub slider: fn(&mut Ui, &mut f32, std::ops::RangeInclusive<f32>, f32) -> egui::Response,
}

pub struct Picker {
    look: Option<Look>,
    filter: Filter,
    multi: bool,
    pending: Arc<Mutex<Option<Vec<Entry>>>>,
    entries: Vec<Entry>,
    loading: bool,
    sources: Vec<(String, &'static str, Source)>,
    source: usize,
    search: String,
    view: Vec<usize>,
    view_dirty: bool,
    selected: Vec<usize>,
    tex: HashMap<usize, (egui::TextureHandle, u64)>,
    /// Files without any thumbnail: never asked for again (asking every frame kept the CPU busy).
    failed: HashSet<usize>,
    requested: HashSet<usize>,
    loader: Option<loader::Loader>,
    frame: u64,
    tile: f32,
    done: Option<Vec<PathBuf>>,
}

impl Picker {
    /// Start the pop-up. The index is read on a background thread; the window shows at once.
    pub fn open(filter: Filter, multi: bool) -> Self {
        let pending = Arc::new(Mutex::new(None));
        let p2 = pending.clone();
        let _ = std::thread::Builder::new().name("picker-index".into()).spawn(move || {
            unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
            let list = match index::load() {
                Some(v) => v.into_iter().filter(|e| e.junk.is_none()).collect(),
                None => {
                    // no index yet: list the user's media folders directly
                    let mut v = Vec::new();
                    for (_, _, dir) in index::known_folders() { index::list_folder(&dir, 4, 40_000, &mut v); }
                    let mut seen = HashSet::new();
                    v.retain(|e: &Entry| seen.insert(e.path.clone()));
                    v
                }
            };
            *p2.lock().unwrap() = Some(list);
        });
        let mut sources: Vec<(String, &'static str, Source)> = vec![("All photos & videos".into(), "\u{E8B9}", Source::All)];
        for (name, icon, path) in index::known_folders() { sources.push((name.into(), icon, Source::Folder(path))); }
        Picker {
            look: None, filter, multi, pending, entries: Vec::new(), loading: true, sources, source: 0, search: String::new(),
            view: Vec::new(), view_dirty: true, selected: Vec::new(), tex: HashMap::new(), failed: HashSet::new(), requested: HashSet::new(),
            loader: None, frame: 0, tile: 150.0, done: None,
        }
    }

    pub fn styled(self, look: Look) -> Self { Picker { look: Some(look), ..self } }

    /// The textures were lost with the graphics device: ask for the thumbnails again.
    pub fn forget_textures(&mut self) {
        self.tex.clear();
        self.requested.clear();
    }

    fn bold(&self, text: &str, size: f32) -> RichText {
        match &self.look { Some(l) => (l.bold)(text, size), None => RichText::new(text).size(size).strong() }
    }

    /// Draw the pop-up. Returns Some(paths) once the user picked (or cancelled: empty).
    pub fn show(&mut self, ctx: &egui::Context) -> Option<Vec<PathBuf>> {
        self.frame += 1;
        if self.loader.is_none() { self.loader = Some(loader::Loader::new(ctx.clone())); }
        self.poll(ctx);
        let screen = ctx.content_rect();
        let size = vec2((screen.width() * 0.92).min(1180.0), (screen.height() * 0.88).min(760.0));
        let style = ctx.global_style();
        let accent = style.visuals.selection.stroke.color;
        let (window, edge, radius, margin) = match &self.look {
            Some(l) => (l.window, l.edge, 26, 24),
            None => (style.visuals.window_fill, style.visuals.widgets.noninteractive.bg_stroke.color, 22, 18),
        };
        let modal = egui::Modal::new(egui::Id::unique("splice_picker"))
            .backdrop_color(Color32::from_black_alpha(150))
            .frame(egui::Frame::new().fill(window).corner_radius(radius).inner_margin(margin).stroke(Stroke::new(1.0, edge))
                .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 40, spread: 0, color: Color32::from_black_alpha(140) }))
            .show(ctx, |ui| {
                ui.set_min_size(size);
                ui.set_max_size(size);
                self.ui(ui, accent);
            });
        if modal.should_close() && self.done.is_none() { self.done = Some(Vec::new()); }
        // the index is read on another thread that can't wake us; thumbnails wake us themselves
        if self.loading { ctx.request_repaint_after(std::time::Duration::from_millis(100)); }
        self.done.take()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.loading {
            if let Some(v) = self.pending.lock().unwrap().take() {
                self.entries = v;
                self.loading = false;
                self.view_dirty = true;
                // cameras found in the index become sources too (e.g. "SAMSUNG NX300M")
                let mut cams: Vec<String> = self.entries.iter().filter(|e| !e.camera.is_empty()).map(|e| e.camera.clone())
                    .collect::<HashSet<_>>().into_iter().collect();
                cams.sort();
                for c in cams { self.sources.push((c.clone(), "\u{E722}", Source::Camera(c))); }
            }
        }
        if let Some(l) = &self.loader {
            while let Ok((id, img)) = l.results.try_recv() {
                self.requested.remove(&id);
                match img {
                    Some(img) => {
                        let t = ctx.load_texture(format!("picker{id}"), img, egui::TextureOptions::LINEAR);
                        self.tex.insert(id, (t, self.frame));
                    }
                    None => { self.failed.insert(id); }
                }
            }
        }
        if self.tex.len() > MAX_TEX {
            let mut v: Vec<(usize, u64)> = self.tex.iter().map(|(k, (_, f))| (*k, *f)).collect();
            v.sort_by_key(|x| x.1);
            for (k, _) in v.iter().take(self.tex.len() - MAX_TEX) { self.tex.remove(k); }
        }
        if self.view_dirty { self.rebuild(); }
    }

    fn rebuild(&mut self) {
        self.view_dirty = false;
        let q = self.search.to_lowercase();
        let src = &self.sources[self.source.min(self.sources.len() - 1)].2;
        self.view = (0..self.entries.len()).filter(|&i| {
            let e = &self.entries[i];
            if !self.filter.admits(e.kind) { return false; }
            let ok = match src { Source::All => true, Source::Folder(d) => e.path.starts_with(d), Source::Camera(c) => e.camera == *c };
            ok && (q.is_empty() || e.path.to_string_lossy().to_lowercase().contains(&q) || e.camera.to_lowercase().contains(&q))
        }).collect();
        let es = &self.entries;
        self.view.sort_by(|a, b| es[*b].taken.cmp(&es[*a].taken));
    }

    fn finish(&mut self, ids: &[usize]) {
        self.done = Some(ids.iter().filter_map(|i| self.entries.get(*i)).map(|e| e.path.clone()).collect());
    }

    fn ui(&mut self, ui: &mut Ui, accent: Color32) {
        let on_accent = on_accent(accent);
        let one_ui = self.look.is_some();
        let (space, foot_h) = if one_ui { (16.0, 64.0) } else { (10.0, 60.0) };
        let card = ui.visuals().faint_bg_color;
        let chip = ui.visuals().widgets.inactive.bg_fill;
        let muted = ui.visuals().weak_text_color();
        // ---- header: big bold title, search pill
        ui.horizontal(|ui| {
            let title = match self.filter { Filter::Photos => "Choose photos", Filter::Videos => "Choose videos", Filter::All => "Choose photos or videos" };
            ui.label(self.bold(title, 28.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                pill_widgets(ui);
                let s = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("\u{E721}  Search names, folders, cameras")
                    .desired_width(280.0).margin(vec2(14.0, 9.0)));
                if s.changed() { self.view_dirty = true; }
            });
        });
        ui.add_space(space);
        let body = ui.available_size() - vec2(0.0, foot_h);
        ui.horizontal_top(|ui| {
            // ---- sources (Windows 11 navigation pane: selected row + accent bar)
            // (a layout of its own: allocate_ui would put the rows side by side, like the row around it)
            ui.allocate_ui_with_layout(vec2(220.0, body.y), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_min_size(vec2(220.0, body.y));
                egui::ScrollArea::vertical().id_salt("picker_src").show(ui, |ui| {
                    for i in 0..self.sources.len() {
                        let on = i == self.source;
                        let (r, resp) = ui.allocate_exact_size(if one_ui { vec2(208.0, 44.0) } else { vec2(212.0, 40.0) }, Sense::click());
                        let text = ui.visuals().text_color();
                        // icon and name: where, how big, and the name's colour
                        let (icon_x, icon_size, name_x, name_size, color) = if let Some(l) = &self.look {
                            // One UI selected row: accent-tinted pill, accent icon and text
                            if on { ui.painter().rect_filled(r.shrink2(vec2(0.0, 2.0)), PILL, l.selected); }
                            else if resp.hovered() { ui.painter().rect_filled(r.shrink2(vec2(0.0, 2.0)), PILL, chip); }
                            (18.0, 16.0, 48.0, 14.0, if on { l.selected_text } else { text })
                        } else {
                            if on || resp.hovered() { ui.painter().rect_filled(r, 8.0, if on { chip } else { chip.gamma_multiply(0.5) }); }
                            if on { ui.painter().rect_filled(Rect::from_center_size(pos2(r.min.x + 1.5, r.center().y), vec2(3.0, 16.0)), 2.0, accent); }
                            (14.0, 15.0, 42.0, 13.5, text)
                        };
                        let (name, icon, _) = &self.sources[i];
                        ui.painter().text(r.left_center() + vec2(icon_x, 0.0), egui::Align2::LEFT_CENTER, *icon, egui::FontId::proportional(icon_size), if on { accent } else { muted });
                        let clip = ui.painter().with_clip_rect(r.shrink2(vec2(12.0, 0.0)));
                        clip.text(r.left_center() + vec2(name_x, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(name_size), color);
                        if resp.clicked() { self.source = i; self.view_dirty = true; }
                    }
                });
            });
            // ---- grid card
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    for (f, n) in [(Filter::All, "All"), (Filter::Photos, "Photos"), (Filter::Videos, "Videos")] {
                        let on = self.filter == f;
                        let b = egui::Button::new(RichText::new(n).size(13.0).color(if on { on_accent } else { ui.visuals().text_color() }).strong())
                            .fill(if on { accent } else { chip }).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(72.0, 34.0));
                        if ui.add(b).clicked() { self.filter = f; self.view_dirty = true; }
                    }
                    ui.label(RichText::new(if self.loading { "Loading…".to_string() } else { format!("{} items", self.view.len()) }).color(muted));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let size = 96.0..=240.0;
                        match &self.look {
                            Some(l) => (l.slider)(ui, &mut self.tile, size, 160.0),
                            None => ui.add(egui::Slider::new(&mut self.tile, size).show_value(false)),
                        }.on_hover_text("Thumbnail size");
                    });
                });
                ui.add_space(8.0);
                egui::Frame::new().fill(card).corner_radius(if one_ui { 26 } else { 22 }).inner_margin(12).show(ui, |ui| {
                    let h = ui.available_height() - 12.0;
                    self.grid(ui, accent, h);
                });
            });
        });
        // ---- footer
        ui.add_space(space);
        ui.horizontal(|ui| {
            let label = "\u{E8E5}  Use Windows dialog…";
            let win = if one_ui { egui::Button::new(RichText::new(label).size(14.0)).corner_radius(PILL).min_size(vec2(0.0, 44.0)) }
                else { egui::Button::new(RichText::new(label).size(13.5)).min_size(vec2(0.0, 40.0)) };
            if ui.add(win).on_hover_text("Pick with the standard Windows Open dialog instead").clicked() {
                let picked = windows_dialog(self.filter, self.multi);
                if !picked.is_empty() { self.done = Some(picked); }
            }
            let n = self.selected.len();
            if n > 0 { ui.label(RichText::new(format!("{n} selected")).color(muted)); }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let open = egui::Button::new(self.bold("Open", 14.5).color(on_accent)).fill(accent).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(124.0, 44.0));
                if ui.add_enabled(n > 0, open).clicked() { let s = self.selected.clone(); self.finish(&s); }
                if ui.add(egui::Button::new(RichText::new("Cancel").size(14.5)).corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked() { self.done = Some(Vec::new()); }
            });
        });
        // keys
        let typing = ui.ctx().egui_wants_keyboard_input();
        let (enter, all) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.modifiers.command && i.key_pressed(egui::Key::A)));
        if enter && !self.selected.is_empty() { let s = self.selected.clone(); self.finish(&s); }
        if all && self.multi && !typing { self.selected = self.view.clone(); }
    }

    fn grid(&mut self, ui: &mut Ui, accent: Color32, height: f32) {
        let width = ui.available_width();
        let gap = if self.look.is_some() { 4.0 } else { 6.0 };
        let cols = ((width + gap) / (self.tile + gap)).floor().max(1.0) as usize;
        let cell = (width - gap * (cols as f32 - 1.0)) / cols as f32;
        let rows = self.view.len().div_ceil(cols);
        let mut visible = Vec::new();
        let mut prefetch = Vec::new();
        let mut clicked: Option<(usize, bool)> = None;
        if self.view.is_empty() {
            ui.allocate_ui(vec2(width, height), |ui| {
                ui.centered_and_justified(|ui| ui.label(RichText::new(if self.loading { "Loading your photos and videos…" } else { "Nothing here" }).color(ui.visuals().weak_text_color())));
            });
            return;
        }
        egui::ScrollArea::vertical().id_salt("picker_grid").max_height(height).auto_shrink([false, false])
            .show_rows(ui, cell, rows, |ui, range| {
                ui.spacing_mut().item_spacing.y = gap;
                for r in range.clone() {
                    let (row_rect, _) = ui.allocate_exact_size(vec2(width, cell), Sense::hover());
                    for c in 0..cols {
                        let Some(&id) = self.view.get(r * cols + c) else { break };
                        let rect = Rect::from_min_size(pos2(row_rect.min.x + c as f32 * (cell + gap), row_rect.min.y), vec2(cell, cell));
                        let resp = ui.interact(rect, ui.scope_id().with(("ptile", id)), Sense::click());
                        if resp.double_clicked() { clicked = Some((id, true)); } else if resp.clicked() { clicked = Some((id, false)); }
                        self.tile_ui(ui, rect, id, accent, resp.hovered());
                        if !self.tex.contains_key(&id) && !self.failed.contains(&id) { visible.push(id); }
                    }
                }
                // prefetch the next two rows below the viewport
                for i in (range.end * cols)..((range.end + 2) * cols).min(self.view.len()) {
                    let id = self.view[i];
                    if !self.tex.contains_key(&id) && !self.failed.contains(&id) { prefetch.push(id); }
                }
            });
        if let Some((id, dbl)) = clicked {
            if dbl { self.finish(&[id]); }
            else if self.multi {
                if let Some(p) = self.selected.iter().position(|x| *x == id) { self.selected.remove(p); } else { self.selected.push(id); }
            } else { self.selected = vec![id]; }
        }
        // the loader serves the end of the list first: prefetch first, visible (top-left last) at the end
        let mut want: Vec<usize> = prefetch;
        want.extend(visible.into_iter().rev());
        if want.iter().any(|id| !self.requested.contains(id)) {
            self.requested = want.iter().copied().collect();
            let jobs = want.iter().map(|id| {
                let e = &self.entries[*id];
                loader::Job { id: *id, path: e.path.clone(), kind: e.kind, thumb: e.thumb.clone(), cloud: e.cloud }
            }).collect();
            if let Some(l) = &self.loader { l.want(jobs); }
        }
    }

    fn tile_ui(&mut self, ui: &Ui, rect: Rect, id: usize, accent: Color32, hovered: bool) {
        let p = ui.painter();
        let r = CornerRadius::same(if self.look.is_some() { 8 } else { 12 });
        p.rect_filled(rect, r, ui.visuals().widgets.inactive.bg_fill);
        if let Some((t, used)) = self.tex.get_mut(&id) {
            *used = self.frame;
            let [w, h] = t.resolution();
            let (w, h) = (w as f32, h as f32);
            // centre-crop to a square
            let uv = if w > h { let d = (1.0 - h / w) / 2.0; Rect::from_min_max(pos2(d, 0.0), pos2(1.0 - d, 1.0)) }
                     else { let d = (1.0 - w / h) / 2.0; Rect::from_min_max(pos2(0.0, d), pos2(1.0, 1.0 - d)) };
            egui::Image::new((t.id(), rect.size())).uv(uv).corner_radius(r).paint_at(ui, rect);
        }
        let e = &self.entries[id];
        if e.kind == Kind::Video {
            let label = if e.duration > 0.0 { index::duration_label(e.duration) } else { "\u{E768}".into() };
            badge(p, rect.right_bottom() + vec2(-6.0, -6.0), egui::Align2::RIGHT_BOTTOM, &label, Color32::from_black_alpha(155));
        } else if e.kind == Kind::Raw {
            badge(p, rect.left_top() + vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "RAW", Color32::from_rgb(138, 90, 30));
        }
        let sel = self.selected.iter().position(|x| *x == id);
        if sel.is_some() { p.rect_stroke(rect, r, Stroke::new(3.0, accent), egui::StrokeKind::Inside); }
        if hovered && sel.is_none() { p.rect_filled(rect, r, Color32::from_white_alpha(18)); }
        let c = rect.right_top() + vec2(-18.0, 18.0);
        if let Some(n) = sel {
            p.circle_filled(c, 11.0, accent);
            let t = if self.multi { (n + 1).to_string() } else { "\u{E73E}".into() };
            p.text(c, egui::Align2::CENTER_CENTER, t, egui::FontId::proportional(12.0), on_accent(accent));
        } else if hovered && self.multi {
            p.circle_stroke(c, 10.0, Stroke::new(2.0, Color32::WHITE));
        }
    }
}

/// Text colour on accent fills: white on darker accents (One UI blue), near-black on bright ones.
fn on_accent(a: Color32) -> Color32 {
    let lum = 0.299 * a.r() as f32 + 0.587 * a.g() as f32 + 0.114 * a.b() as f32;
    if lum > 160.0 { Color32::from_rgb(6, 16, 28) } else { Color32::WHITE }
}

/// Fully rounded (pill) widgets for the rest of this `ui`.
fn pill_widgets(ui: &mut Ui) {
    let w = &mut ui.visuals_mut().widgets;
    for s in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] { s.corner_radius = PILL; }
}

/// Small rounded label on a thumbnail (video duration, RAW).
pub fn badge(p: &egui::Painter, at: egui::Pos2, align: egui::Align2, text: &str, fill: Color32) {
    let g = p.layout_no_wrap(text.to_string(), egui::FontId::proportional(10.5), Color32::WHITE);
    let r = align.anchor_size(at, g.size() + vec2(12.0, 2.0));
    p.rect_filled(r, CornerRadius::same(6), fill);
    p.galley(r.min + vec2(6.0, 1.0), g, Color32::WHITE);
}

/// The standard Windows "Open" dialog (fallback / power users).
pub fn windows_dialog(filter: Filter, multi: bool) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    use windows::core::{HSTRING, PCWSTR};
    let spec = |exts: &[&[&str]]| exts.iter().flat_map(|l| l.iter()).map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
    let (name, pattern) = match filter {
        Filter::Photos => ("Photos", spec(&[index::IMAGE_EXT, index::RAW_EXT])),
        Filter::Videos => ("Videos", spec(&[index::VIDEO_EXT])),
        Filter::All => ("Photos and videos", spec(&[index::IMAGE_EXT, index::RAW_EXT, index::VIDEO_EXT])),
    };
    let (hn, hp, an, ap) = (HSTRING::from(name), HSTRING::from(pattern), HSTRING::from("All files"), HSTRING::from("*.*"));
    let mut out = Vec::new();
    unsafe {
        let Ok(d): windows::core::Result<IFileOpenDialog> = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let specs = [COMDLG_FILTERSPEC { pszName: PCWSTR(hn.as_ptr()), pszSpec: PCWSTR(hp.as_ptr()) },
                     COMDLG_FILTERSPEC { pszName: PCWSTR(an.as_ptr()), pszSpec: PCWSTR(ap.as_ptr()) }];
        let _ = d.SetFileTypes(&specs);
        if multi { if let Ok(o) = d.GetOptions() { let _ = d.SetOptions(o | FOS_ALLOWMULTISELECT); } }
        if d.Show(None).is_err() { return out; }
        if let Ok(items) = d.GetResults() {
            for i in 0..items.GetCount().unwrap_or(0) {
                if let Ok(p) = items.GetItemAt(i).and_then(|it| it.GetDisplayName(SIGDN_FILESYSPATH)) {
                    out.push(PathBuf::from(p.to_string().unwrap_or_default()));
                    CoTaskMemFree(Some(p.0 as _));
                }
            }
        }
    }
    out
}
