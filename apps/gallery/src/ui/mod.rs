//! UI: theme (Windows 11 × One UI: true black, cards, pills, chunky sliders), shared widgets and
//! the top-level layout (library grid or viewer, settings, dialogs, toasts).

pub mod develop;
pub mod grid;
mod rows;
pub mod settings;
pub mod viewer;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Ask, Source};

/// Colour palette, shared with the rest of Cosmos Suite (same order and names in every app; suite.json stores the name).
pub struct Palette {
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub on_accent: Color32,
    /// 0 title bar, 1 window, 2 cards/panels, 3 inner items/buttons/chips, 4 hover
    pub bg: [Color32; 5],
    pub line: Color32,
}

pub const PALETTES: [Palette; 3] = [
    // Orange: warm orange on graphite (the original Splice look)
    Palette {
        accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(58, 42, 33), on_accent: Color32::from_rgb(23, 17, 13),
        bg: [Color32::from_rgb(15, 15, 17), Color32::from_rgb(20, 20, 23), Color32::from_rgb(24, 24, 28), Color32::from_rgb(34, 34, 39), Color32::from_rgb(52, 52, 59)],
        line: Color32::from_rgb(42, 42, 48),
    },
    // Windows 11: near-black layers with the default Windows blue accent
    Palette {
        accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(12, 42, 60), on_accent: Color32::from_rgb(0, 0, 0),
        bg: [Color32::from_rgb(6, 6, 8), Color32::from_rgb(12, 12, 14), Color32::from_rgb(17, 17, 20), Color32::from_rgb(32, 32, 36), Color32::from_rgb(50, 50, 56)],
        line: Color32::from_rgb(38, 38, 43),
    },
    // Windows 11 × One UI = the One UI 9 dark tokens (SUITE.md) with Samsung Gallery's pink:
    // background #000, card #171717, raised #1F1F1F, hover #2A2A2A, divider #2E2E2E; accent-bg =
    // accent at 18 % over the card, accent text = accent lightened ~35 %.
    Palette {
        accent: Color32::from_rgb(0xF2, 0x59, 0x6E), accent_text: Color32::from_rgb(0xF6, 0x93, 0xA1), accent_bg: Color32::from_rgb(0x3E, 0x23, 0x27), on_accent: Color32::WHITE,
        bg: [Color32::BLACK, Color32::BLACK, Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E),
    },
];

pub const PALETTE_NAMES: [&str; 3] = ["Orange", "Windows 11 (black & blue)", "Windows 11 × One UI"];
/// Default look of the suite.
pub const DEFAULT_PALETTE: usize = 2;

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DEFAULT_PALETTE);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }
#[inline] pub fn accent() -> Color32 { pal().accent }
#[inline] pub fn accent_text() -> Color32 { pal().accent_text }
#[inline] pub fn accent_bg() -> Color32 { pal().accent_bg }
#[inline] pub fn bg(i: usize) -> Color32 { pal().bg[i] }
#[inline] pub fn line() -> Color32 { pal().line }
// One UI 9 text and status tokens
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
/// Frosted surfaces (menus, popups, floating bars over photos): the #0B0B0F-tinted glass look,
/// opaque enough to read over any picture (egui can't blur what's behind it), 1 px white 8 % edge.
pub const FROST: Color32 = Color32::from_rgba_premultiplied(0x13, 0x13, 0x17, 0xEB);
pub const FROST_EDGE: Color32 = Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14);
pub const RAW_BADGE: Color32 = Color32::from_rgb(138, 90, 30);
pub const PILL: CornerRadius = CornerRadius::same(255);

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.backdrop.panel_alpha() } else { 1.0 };
    if a >= 1.0 { return c; }
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

type FontFiles = [Option<Vec<u8>>; 3];
static FONT_LOADER: std::sync::Mutex<Option<std::thread::JoinHandle<FontFiles>>> = std::sync::Mutex::new(None);

/// Segoe UI Variable (Windows 11) → Segoe UI; bold; Segoe Fluent Icons → Segoe MDL2 Assets. Nothing to bundle.
fn read_fonts() -> FontFiles {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    let read = |f: &str| std::fs::read(dir.join(f)).ok();
    [read("SegUIVar.ttf").or_else(|| read("segoeui.ttf")), read("segoeuib.ttf"), read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf"))]
}

/// Start reading the font files on a helper thread (overlaps with window + GPU creation).
pub fn preload_fonts() {
    if let Ok(mut g) = FONT_LOADER.lock() { *g = std::thread::Builder::new().name("fonts".into()).spawn(read_fonts).ok(); }
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let files = FONT_LOADER.lock().ok().and_then(|mut g| g.take()).and_then(|h| h.join().ok()).unwrap_or_else(read_fonts);
    let [regular, bold, icons] = files;
    if let Some(b) = regular { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = bold { fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = icons { fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into()); }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    if fonts.font_data.contains_key("segoe") { prop.insert(0, "segoe".into()); }
    let has_segoe = fonts.font_data.contains_key("segoe");
    if fonts.font_data.contains_key("icons") { prop.push("icons".into()); } // Private Use Area: no clashes
    let mut bold = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
    // anything that asks for Monospace (text edits, tooltips) still gets Segoe + icons, never tofu
    if has_segoe {
        let mono = fonts.families.entry(egui::FontFamily::Monospace).or_default();
        mono.insert(0, "segoe".into());
        if fonts.font_data.contains_key("icons") { mono.push("icons".into()); }
    }
    ctx.set_fonts(fonts);
    apply_visuals(ctx);
}

/// Widget colours from the current palette (called again when the palette changes).
pub fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = bg(1);
    v.window_fill = FROST;
    v.window_stroke = Stroke::new(1.0, FROST_EDGE);
    v.window_corner_radius = CornerRadius::same(26);
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(2);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent_text();
    v.menu_corner_radius = CornerRadius::same(16); // menus: 16 px (SUITE.md)
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
    // One UI: round buttons and fields (pills are set per button; this is the soft default)
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.noninteractive.bg_fill = bg(2);
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, line());
    v.widgets.active.bg_fill = bg(4).gamma_multiply(1.2);
    v.widgets.active.weak_bg_fill = bg(4).gamma_multiply(1.2);
    v.widgets.open.weak_bg_fill = bg(4);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 36.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.slider_rail_height = 10.0;
        s.spacing.menu_margin = egui::Margin::same(8);
        s.animation_time = 0.18;
        // One UI 9 type scale: body 15, secondary 13, page titles 28
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(28.0, egui::FontFamily::Name("bold".into())));
    });
}

/// Segoe Fluent Icons / MDL2 code points.
pub mod ic {
    pub const BACK: &str = "\u{E72B}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const DELETE: &str = "\u{E74D}";
    pub const ADD: &str = "\u{E710}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E711}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const ROTATE: &str = "\u{E7AD}";
    pub const INFO: &str = "\u{E946}";
    pub const COPY: &str = "\u{E8C8}";
    pub const SHARE: &str = "\u{E72D}";
    pub const EDIT: &str = "\u{E70F}";
    pub const SLIDESHOW: &str = "\u{E786}";
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const UNFULLSCREEN: &str = "\u{E73F}";
    pub const ZOOM_IN: &str = "\u{E8A3}";
    pub const ZOOM_OUT: &str = "\u{E71F}";
    pub const FIT: &str = "\u{E9A6}";
    pub const VOLUME: &str = "\u{E767}";
    pub const MUTE: &str = "\u{E74F}";
    pub const LOOP: &str = "\u{E8EE}";
    pub const STEP_BACK: &str = "\u{E892}";
    pub const STEP_FWD: &str = "\u{E893}";
    pub const MORE: &str = "\u{E712}";
    pub const SORT: &str = "\u{E8CB}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const CHECK: &str = "\u{E73E}";
    pub const HIDDEN: &str = "\u{ED1A}";
    pub const VIDEO: &str = "\u{E714}";
    pub const CAMERA: &str = "\u{E722}";
    pub const DRIVE: &str = "\u{E88E}";
    pub const ALL: &str = "\u{E8B9}";
    pub const MAIL: &str = "\u{E715}";
    pub const HEART: &str = "\u{EB51}";
    pub const HEART_FILL: &str = "\u{EB52}";
    pub const ALBUM: &str = "\u{E7AA}";
    pub const RENAME: &str = "\u{E8AC}";
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// Pill chip: accent when on, inner-item grey when off.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (accent(), pal().on_accent) } else { (bg(3), TEXT) };
    let t = if on { bold(label, 13.0) } else { RichText::new(label).size(13.0) };
    ui.add(egui::Button::new(t.color(col)).fill(fill).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 34.0)))
}

/// Accent pill button (primary action).
pub fn accent_pill(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(bold(label, 13.5).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 38.0)))
}

/// Plain pill inside a floating pill bar.
pub fn bar_pill(ui: &mut Ui, label: &str, color: Color32) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(13.5).color(color)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 38.0)))
}

/// Round icon button (+ tooltip), 40 px.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    ui.add_sized(vec2(40.0, 40.0), egui::Button::new(RichText::new(icon).size(16.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL)).on_hover_text(tip)
}

/// A row in a menu (context menus, ⋯ menus): Fluent icon + label, 40 px, accent pill on hover,
/// red for destructive actions — the suite's One UI menu look (SUITE.md "Context menus").
pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, danger: bool) -> bool {
    let w = ui.available_width().max(220.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
    let hot = resp.hovered();
    if hot { ui.painter().rect_filled(rect, PILL, if danger { Color32::from_rgb(0x46, 0x1C, 0x1A) } else { accent_bg() }); }
    let fg = if danger { DANGER } else if hot { accent_text() } else { TEXT };
    ui.painter().text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(15.0), if danger { DANGER } else { accent_text() });
    ui.painter().text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), fg);
    resp.clicked()
}

/// Thin divider between menu groups.
pub fn menu_sep(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(12.0), r.center().y, Stroke::new(1.0, line()));
}

/// One UI switch. Returns true when flipped.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(48.0, 28.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, *on);
    ui.painter().rect_filled(r, PILL, if *on { accent() } else { bg(4) });
    let x = egui::lerp(r.left() + 14.0..=r.right() - 14.0, t);
    ui.painter().circle_filled(pos2(x, r.center().y), 10.0, Color32::WHITE);
    if resp.clicked() { *on = !*on; return true; }
    false
}

/// Frame of a floating One UI pill bar (sits on the content with a soft shadow).
pub fn floating_bar() -> egui::Frame {
    egui::Frame::new()
        .fill(FROST)
        .stroke(Stroke::new(1.0, FROST_EDGE))
        .corner_radius(PILL)
        .inner_margin(4)
        .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(128) })
}

/// Card frame (One UI card: #171717, radius 26).
pub fn card(app: &App) -> egui::Frame {
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(26).inner_margin(16)
}

/// Our colours and widgets for the media picker.
pub fn picker_look() -> galaxy_picker::Look {
    galaxy_picker::Look {
        window: bg(1), edge: FROST_EDGE, selected: accent_bg(), selected_text: accent_text(),
        bold: |t, size| bold(t, size), slider: chunky_slider,
    }
}

/// One UI 9 chunky slider: 12 px rail, 24 px white thumb. Returns (response, changed).
pub fn chunky_slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let rail = Rect::from_center_size(rect.center(), vec2(rect.width() - 24.0, 12.0));
    if let Some(p) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on() {
            let t = ((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
            let v = lo + t * (hi - lo);
            if v != *value { *value = v; resp.mark_changed(); }
        }
    }
    let t = ((*value - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
    let x = rail.left() + t * rail.width();
    let p = ui.painter();
    p.rect_filled(rail, PILL, bg(4));
    p.rect_filled(Rect::from_min_max(rail.min, pos2(x.max(rail.left() + 12.0), rail.max.y)), PILL, accent());
    p.circle_filled(pos2(x, rail.center().y) + vec2(0.0, 1.5), 12.5, Color32::from_black_alpha(90));
    p.circle_filled(pos2(x, rail.center().y), 12.0, Color32::WHITE);
    resp
}

/// Text in a label is selected (e.g. a file name in Details): then Ctrl+C copies that text, not the photo.
pub fn text_selected(ctx: &egui::Context) -> bool {
    ctx.with_plugin::<egui::text_selection::LabelSelectionState, _>(|s| s.has_selection()).unwrap_or(false)
}

/// Draw everything for one frame.
pub fn draw(ui: &mut Ui, app: &mut App) {
    crate::shortcuts::handle(ui.ctx(), app);
    if app.viewer.is_some() { viewer::ui(ui, app); } else { grid::ui(ui, app); }
    settings::window(ui.ctx(), app);
    dialogs(ui.ctx(), app);
    develop::window(ui.ctx(), app);
    develop::progress(ui.ctx(), app);
    album_dialogs(ui.ctx(), app);
    if let Some(p) = &mut app.picker {
        if let Some(paths) = p.show(ui.ctx()) {
            app.picker = None;
            if !paths.is_empty() { app.open_paths(paths); }
        }
    }
    toast(ui.ctx(), app);
}

fn dialogs(ctx: &egui::Context, app: &mut App) {
    let Some(ids) = app.confirm_delete.clone() else { return };
    let n = ids.len();
    let what = if n == 1 {
        app.items.get(ids[0] as usize).map(|i| i.e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()).unwrap_or_default()
    } else { format!("{n} items") };
    let m = egui::Modal::new(egui::Id::unique("confirm_delete"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(bold(if n == 1 { "Delete this file?" } else { "Delete these files?" }, 20.0));
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{what} will be moved to the Recycle Bin. You can restore it from there.")).size(13.0).color(MUTED));
            if matches!(app.source, Source::Album(_)) && app.viewer.is_none() {
                ui.add_space(8.0);
                ui.label(RichText::new("To take it only out of this album, use “Remove from album” instead.").size(13.0).color(MUTED));
            }
            ui.add_space(24.0);
            let mut close = false;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let del = egui::Button::new(bold("Delete", 14.0).color(Color32::BLACK)).fill(DANGER).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 44.0));
                    if ui.add(del).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { app.delete_now(&ids); close = true; }
                    if ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked() { close = true; }
                });
            });
            close
        });
    if m.inner || m.should_close() { app.confirm_delete = None; }
}

/// Frame of a question in the middle of the window.
fn ask_modal<R>(ctx: &egui::Context, id: &str, title: &str, add: impl FnOnce(&mut Ui) -> R) -> egui::ModalResponse<R> {
    egui::Modal::new(egui::Id::unique(id))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(bold(title, 20.0));
            ui.add_space(12.0);
            add(ui)
        })
}

/// The two buttons of a question, right-aligned: (confirmed, cancelled).
fn ask_buttons(ui: &mut Ui, yes: &str, enabled: bool, danger: bool) -> (bool, bool) {
    ui.add_space(24.0);
    ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let b = egui::Button::new(bold(yes, 14.0).color(if danger { Color32::BLACK } else { pal().on_accent })).fill(if danger { DANGER } else { accent() }).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 44.0));
        let y = ui.add_enabled(enabled, b).clicked() || (enabled && ui.input(|i| i.key_pressed(egui::Key::Enter)));
        (y, ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked())
    }).inner).inner
}

/// Name an album, choose one, delete one.
fn album_dialogs(ctx: &egui::Context, app: &mut App) {
    let Some(ask) = app.ask.take() else { return };
    // whatever is open stays open unless it was answered or closed
    app.ask = match ask {
        Ask::Name { id, mut name, add } => {
            let m = ask_modal(ctx, "album_name", if id.is_some() { "Rename album" } else { "New album" }, |ui| {
                let te = egui::TextEdit::singleline(&mut name).hint_text("Name, e.g. Summer 2026").char_limit(60).desired_width(f32::INFINITY).margin(vec2(14.0, 10.0));
                let r = ui.add(te);
                if !r.has_focus() && !r.lost_focus() { r.request_focus(); }
                let taken = app.marks.name_taken(name.trim(), id);
                ui.add_space(8.0);
                ui.label(RichText::new(if taken { "You already have an album with this name." } else { "Albums only point to your photos. Nothing is copied or moved." })
                    .size(13.0).color(if taken { DANGER } else { MUTED }));
                ask_buttons(ui, if id.is_some() { "Rename" } else { "Create" }, !taken && !name.trim().is_empty(), false)
            });
            if m.inner.0 { app.name_album(id, name.trim(), &add); None } else if m.inner.1 || m.should_close() { None } else { Some(Ask::Name { id, name, add }) }
        }
        Ask::AddTo(ids) => {
            let mut pick = None;
            let m = ask_modal(ctx, "album_add", "Add to album", |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if menu_item(ui, ic::ADD, "New album…", false) { pick = Some(None); }
                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                    for a in app.marks.albums() {
                        if grid::nav_row(ui, ic::ALBUM, &a.name, None, false).clicked() { pick = Some(Some(a.id)); }
                    }
                });
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked()).inner
            });
            match pick {
                Some(None) => Some(Ask::Name { id: None, name: String::new(), add: ids }),
                Some(Some(a)) => { app.add_to_album(a, &ids); None }
                None if m.inner || m.should_close() => None,
                None => Some(Ask::AddTo(ids)),
            }
        }
        Ask::DeleteAlbum(id) => {
            let name = app.marks.album(id).map(|a| a.name.clone()).unwrap_or_default();
            let m = ask_modal(ctx, "album_delete", "Delete this album?", |ui| {
                ui.label(RichText::new(format!("“{name}” goes away. Its photos and videos stay in their folders.")).size(13.0).color(MUTED));
                ask_buttons(ui, "Delete album", true, true)
            });
            if m.inner.0 { app.delete_album(id); None } else if m.inner.1 || m.should_close() { None } else { Some(Ask::DeleteAlbum(id)) }
        }
        Ask::Note { title, text } => {
            let m = ask_modal(ctx, "note", &title, |ui| {
                ui.label(RichText::new(&text).size(13.0).color(MUTED));
                ui.add_space(24.0);
                let ok = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| accent_pill(ui, "OK").clicked()).inner;
                ok || ui.input(|i| i.key_pressed(egui::Key::Enter))
            });
            if m.inner || m.should_close() { None } else { Some(Ask::Note { title, text }) }
        }
    };
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((msg, at)) = &app.toast else { return };
    let age = at.elapsed().as_secs_f32();
    if age > 4.0 { app.toast = None; return; }
    let alpha = ((4.0 - age) / 0.3).clamp(0.0, 1.0);
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(pos2(screen.center().x, screen.bottom() - 96.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            floating_bar().inner_margin(egui::Margin::symmetric(18, 10)).show(ui, |ui| {
                ui.set_max_width(620.0);
                ui.label(RichText::new(msg.as_str()).size(13.5).color(TEXT));
            });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(if age > 3.6 { 30 } else { 400 }));
}
