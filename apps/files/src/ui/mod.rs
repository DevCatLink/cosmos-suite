//! UI: theme (Windows 11 × One UI 9: true black, rounded cards, pills, One UI blue), shared
//! widgets and the top-level layout (tabs, address bar, command bar, sidebar, panes, preview).

pub mod batch;
pub mod chrome;
pub mod glyphs;
pub mod menu;
pub mod preview;
pub mod settings;
pub mod sidebar;
pub mod view;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;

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

pub const PALETTES: [Palette; 4] = [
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
    // Windows 11 × One UI = the One UI 9 dark tokens (SUITE.md) with the My Files amber accent:
    // background #000, card #171717, raised #1F1F1F, hover #2A2A2A, divider #2E2E2E; accent-bg =
    // accent at 18 % over the card, accent text = accent lightened ~35 %, dark text on the amber.
    Palette {
        accent: Color32::from_rgb(0xFF, 0xB3, 0x3E), accent_text: Color32::from_rgb(0xFF, 0xCE, 0x82), accent_bg: Color32::from_rgb(0x41, 0x33, 0x1E), on_accent: Color32::from_rgb(0x1A, 0x12, 0x00),
        bg: [Color32::BLACK, Color32::BLACK, Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E),
    },
    // shellkit: blue-grey #12141a, panels #1b1e27, hover #272b37, accent #5b8cff
    Palette {
        accent: Color32::from_rgb(0x5b, 0x8c, 0xff), accent_text: Color32::from_rgb(0x9d, 0xb8, 0xff), accent_bg: Color32::from_rgb(0x26, 0x32, 0x50), on_accent: Color32::WHITE,
        bg: [Color32::from_rgb(0x0e, 0x10, 0x15), Color32::from_rgb(0x12, 0x14, 0x1a), Color32::from_rgb(0x1b, 0x1e, 0x27), Color32::from_rgb(0x22, 0x26, 0x32), Color32::from_rgb(0x27, 0x2b, 0x37)],
        line: Color32::from_rgb(0x2a, 0x2e, 0x3a),
    },
];

pub const PALETTE_NAMES: [&str; 4] = ["Orange", "Windows 11 (black & blue)", "Windows 11 × One UI", "shellkit"];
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
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
/// Frosted surfaces (menus, popups, floating bars): #0B0B0F-tinted glass look, drawn opaque enough
/// to read over any content (egui can't blur what's behind a popup), 1 px white 8 % edge.
pub const FROST: Color32 = Color32::from_rgba_premultiplied(0x15, 0x15, 0x19, 0xF5);
pub const FROST_EDGE: Color32 = Color32::from_rgba_premultiplied(0x14, 0x14, 0x14, 0x14);
pub const PILL: CornerRadius = CornerRadius::same(255);

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.settings.backdrop.panel_alpha() } else { 1.0 };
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
    *FONT_LOADER.lock().unwrap() = std::thread::Builder::new().name("fonts".into()).spawn(read_fonts).ok();
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let files = FONT_LOADER.lock().unwrap().take().and_then(|h| h.join().ok()).unwrap_or_else(read_fonts);
    let [regular, bold, icons] = files;
    if let Some(b) = regular { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = bold { fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = icons { fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into()); }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    if fonts.font_data.contains_key("segoe") { prop.insert(0, "segoe".into()); }
    if fonts.font_data.contains_key("icons") { prop.push("icons".into()); } // Private Use Area: no clashes
    let mut bold = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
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
    v.menu_corner_radius = CornerRadius::same(16); // dropdowns match the context menu (SUITE.md)
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
    // One UI: pill buttons (text fields and checkboxes get a soft 12 px corner via the same radius cap)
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
    pub const FORWARD: &str = "\u{E72A}";
    pub const UP: &str = "\u{E74A}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const HOME: &str = "\u{E80F}";
    pub const CHEVRON: &str = "\u{E76C}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E711}";
    pub const SEARCH: &str = "\u{E721}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const NEW_FOLDER: &str = "\u{E8F4}";
    pub const CUT: &str = "\u{E8C6}";
    pub const COPY: &str = "\u{E8C8}";
    pub const PASTE: &str = "\u{E77F}";
    pub const RENAME: &str = "\u{E8AC}";
    pub const SHARE: &str = "\u{E72D}";
    pub const DELETE: &str = "\u{E74D}";
    pub const SORT: &str = "\u{E8CB}";
    pub const DETAILS: &str = "\u{E8EF}";
    pub const LIST: &str = "\u{EA37}";
    pub const GRID: &str = "\u{F0E2}";
    pub const GROUP: &str = "\u{F168}";
    pub const PREVIEW: &str = "\u{E8A1}";
    pub const DUAL: &str = "\u{E89F}";
    pub const MORE: &str = "\u{E712}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const DRIVE: &str = "\u{EDA2}";
    pub const SD: &str = "\u{E7F1}";
    pub const NETWORK: &str = "\u{E8CE}";
    pub const DVD: &str = "\u{E958}";
    pub const RECYCLE: &str = "\u{E74D}";
    pub const PIN: &str = "\u{E718}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const OPEN_WITH: &str = "\u{E7AC}";
    pub const NEW_TAB: &str = "\u{ECCD}";
    pub const NEW_WINDOW: &str = "\u{E8A7}";
    pub const PROPERTIES: &str = "\u{E946}";
    pub const ZIP: &str = "\u{F012}";
    pub const UNZIP: &str = "\u{E8B5}";
    pub const PHOTO: &str = "\u{EB9F}";
    pub const EDIT: &str = "\u{E70F}";
    pub const VIDEO: &str = "\u{E714}";
    pub const MAIL: &str = "\u{E715}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const RESTORE: &str = "\u{E777}";
    pub const CHECK: &str = "\u{E73E}";
    pub const SELECT_ALL: &str = "\u{E8B3}";
    pub const LINK: &str = "\u{E71B}";
    pub const TERMINAL: &str = "\u{E756}";
    pub const PLAY: &str = "\u{E768}";
    pub const HIDDEN: &str = "\u{ED1A}";
    pub const WARNING: &str = "\u{E7BA}";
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

/// Frame of a floating One UI pill bar (sits on the content with a soft shadow).
pub fn floating_bar() -> egui::Frame {
    egui::Frame::new()
        .fill(FROST)
        .stroke(Stroke::new(1.0, FROST_EDGE))
        .corner_radius(PILL)
        .inner_margin(4)
        .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(128) })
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

/// Draw everything for one frame.
pub fn draw(ui: &mut Ui, app: &mut App) {
    // drop zones are collected fresh every frame (OLE drops and internal drags hit-test them)
    crate::shell::dnd::ZONES.lock().unwrap().clear();
    chrome::shortcuts(ui.ctx(), app);
    let fill = glass(bg(1), app);
    // spacing on the One UI scale (4/8/12/16/24): 12 px window edge, 12 px between sidebar and content
    egui::Panel::top("tabs").exact_size(44.0).show_separator_line(false)
        .frame(egui::Frame::new().fill(glass(bg(0), app)).inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 0 }))
        .show(ui, |ui| chrome::tabs(ui, app));
    egui::Panel::top("nav").exact_size(54.0).show_separator_line(false)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 }))
        .show(ui, |ui| chrome::nav_bar(ui, app));
    if !app.settings_open {
        egui::Panel::top("cmd").exact_size(48.0).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 4 }))
            .show(ui, |ui| chrome::command_bar(ui, app));
    }
    egui::Panel::bottom("status").exact_size(32.0).show_separator_line(false)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 24, right: 24, top: 4, bottom: 8 }))
        .show(ui, |ui| chrome::status(ui, app));
    egui::Panel::left("side").exact_size(236.0).resizable(false).show_separator_line(false)
        .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 8, top: 4, bottom: 12 }))
        .show(ui, |ui| sidebar::ui(ui, app));
    if app.settings_open {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 4, right: 12, top: 4, bottom: 4 }))
            .show(ui, |ui| settings::page(ui, app));
    } else {
        if app.settings.preview {
            egui::Panel::right("preview").exact_size(320.0).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 4 }))
                .show(ui, |ui| preview::ui(ui, app));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 4, right: if app.settings.preview { 0 } else { 12 }, top: 4, bottom: 4 }))
            .show(ui, |ui| view::panes(ui, app));
    }
    menu::ui(ui.ctx(), app);
    dialogs(ui.ctx(), app);
    batch::ui(ui.ctx(), app);
    password_box(ui.ctx(), app);
    view::drag_ghost(ui.ctx(), app);
    zip_progress(ui.ctx(), app);
    undo_toast(ui.ctx(), app);
    toast(ui.ctx(), app);
    if app.perf_hud { perf_overlay(ui.ctx(), app); }
    app.update_preview();
}

fn dialogs(ctx: &egui::Context, app: &mut App) {
    let Some(c) = &app.confirm else { return };
    let (title, body) = (c.title.clone(), c.body.clone());
    let m = egui::Modal::new(egui::Id::unique("confirm_delete"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(bold(title, 20.0));
            ui.add_space(8.0);
            ui.label(RichText::new(body).size(13.0).color(MUTED));
            ui.add_space(24.0);
            let mut close = None;
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let del = egui::Button::new(bold("Delete", 14.0).color(Color32::BLACK)).fill(DANGER).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 44.0));
                    if ui.add(del).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { close = Some(true); }
                    if ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked() { close = Some(false); }
                });
            });
            close
        });
    match m.inner {
        Some(true) => app.confirm_delete(),
        Some(false) => app.confirm = None,
        None => if m.should_close() { app.confirm = None; },
    }
}

/// Asks for an archive's password. Enter or the button tries it, Esc closes the box.
fn password_box(ctx: &egui::Context, app: &mut App) {
    let Some(b) = &mut app.password else { return };
    let name = b.job.archive().file_name().unwrap_or_default().to_string_lossy().into_owned();
    let m = egui::Modal::new(egui::Id::unique("rar_password"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(bold("Password needed", 20.0));
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{name} is protected with a password.")).size(13.0).color(MUTED));
            ui.add_space(16.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut b.text).password(!b.show).hint_text("Password").desired_width(f32::INFINITY).margin(vec2(14.0, 10.0)));
            if std::mem::take(&mut b.focus) { edit.request_focus(); }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if b.wrong {
                ui.add_space(6.0);
                ui.label(RichText::new("That password didn't work. Try again.").size(13.0).color(DANGER));
            }
            ui.add_space(8.0);
            ui.checkbox(&mut b.show, "Show password");
            ui.add_space(20.0);
            let mut go = None;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = egui::Button::new(bold(if matches!(b.job, crate::app::Job::All(_)) { "Extract" } else { "Open" }, 14.0).color(Color32::BLACK)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 44.0));
                if (ui.add_enabled(!b.text.is_empty(), ok).clicked() || enter) && !b.text.is_empty() { go = Some(true); }
                if ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked() { go = Some(false); }
            });
            go
        });
    match m.inner {
        Some(true) => if let Some(b) = app.password.take() { app.use_password(b); },
        Some(false) => app.password = None,
        None => if m.should_close() { app.password = None; },
    }
}

fn zip_progress(ctx: &egui::Context, app: &mut App) {
    let Some(z) = app.zip.as_ref().filter(|z| z.slow()) else { return };
    use std::sync::atomic::Ordering;
    let (d, t) = (z.prog.done.load(Ordering::Relaxed), z.prog.total.load(Ordering::Relaxed).max(1));
    let label = z.label.clone();
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("zip")).order(egui::Order::Foreground)
        .fixed_pos(pos2(screen.right() - 24.0, screen.bottom() - 48.0)).pivot(egui::Align2::RIGHT_BOTTOM)
        .show(ctx, |ui| {
            egui::Frame::new().fill(FROST).corner_radius(26).inner_margin(16).stroke(Stroke::new(1.0, FROST_EDGE))
                .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) })
                .show(ui, |ui| {
                    ui.set_width(320.0);
                    ui.label(bold(label, 14.0));
                    ui.add_space(8.0);
                    let f = (d as f32 / t as f32).clamp(0.0, 1.0);
                    let (r, _) = ui.allocate_exact_size(vec2(320.0, 10.0), Sense::hover());
                    ui.painter().rect_filled(r, PILL, bg(4));
                    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2((r.width() * f).max(10.0), r.height())), PILL, accent());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{} of {}", crate::fs::size_label(d), crate::fs::size_label(t))).size(13.0).color(MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Button::new("Cancel").corner_radius(PILL)).clicked() { z.prog.cancel.store(true, Ordering::Relaxed); }
                        });
                    });
                });
        });
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((msg, at)) = &app.toast else { return };
    let age = at.elapsed().as_secs_f32();
    if age > 4.0 { app.toast = None; return; }
    let alpha = ((4.0 - age) / 0.3).clamp(0.0, 1.0);
    let screen = ctx.content_rect();
    // above the Undo toast when both show
    let y = screen.bottom() - if app.undo_toast.is_some() { 116.0 } else { 60.0 };
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(pos2(screen.center().x, y)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            floating_bar().inner_margin(egui::Margin::symmetric(18, 10)).show(ui, |ui| {
                ui.set_max_width(620.0);
                ui.label(RichText::new(msg.as_str()).size(13.5).color(TEXT));
            });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(if age > 3.6 { 30 } else { 400 }));
}

/// "Moved 'GalaxyDesktop' to GalaxyShare · Undo" after a drag & drop. Stays 8 s (longer while the
/// pointer is on it); Undo (or Ctrl+Z) puts the items back.
fn undo_toast(ctx: &egui::Context, app: &mut App) {
    const LIFE: f32 = 8.0;
    let Some(t) = &app.undo_toast else { return };
    // gone once something newer was recorded or undone (the Undo would revert something else)
    if app.undo.len() != t.depth { app.undo_toast = None; return; }
    let age = t.at.elapsed().as_secs_f32();
    if age > LIFE { app.undo_toast = None; return; }
    let alpha = ((LIFE - age) / 0.3).clamp(0.0, 1.0);
    let text = t.text.clone();
    let screen = ctx.content_rect();
    let mut undo = false;
    let r = egui::Area::new(egui::Id::unique("undo_toast")).order(egui::Order::Foreground)
        .fixed_pos(pos2(screen.center().x, screen.bottom() - 60.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            floating_bar().inner_margin(egui::Margin { left: 18, right: 6, top: 4, bottom: 4 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_max_width(640.0);
                    ui.add(egui::Label::new(RichText::new(text).size(13.5).color(TEXT)).truncate());
                    ui.add_space(4.0);
                    let b = egui::Button::new(bold("Undo", 13.5).color(accent_text())).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(72.0, 38.0));
                    if ui.add(b).on_hover_text("Ctrl+Z").clicked() { undo = true; }
                });
            });
        });
    if undo { app.undo(); return; }
    // keep it while the pointer rests on it
    if r.response.contains_pointer() { if let Some(t) = &mut app.undo_toast { t.at = std::time::Instant::now() - std::time::Duration::from_secs_f32(age.min(LIFE - 2.0)); } }
    ctx.request_repaint_after(std::time::Duration::from_millis(if age > LIFE - 0.4 { 30 } else { 400 }));
}

fn perf_overlay(ctx: &egui::Context, app: &App) {
    let f = &app.perf.frames;
    let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
    let p = app.pane();
    let text = format!(
        "start {:.0} ms · frame {:.2} ms avg · RAM {:.0} MB · list {} · {} items · {}",
        app.perf.start_ms, avg, crate::perf::memory_mb(),
        p.list_ms.map(|m| format!("{m} ms")).unwrap_or_else(|| "…".into()), p.entries.len(), app.perf.adapter,
    );
    egui::Area::new(egui::Id::unique("perf")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(pos2(ctx.content_rect().right() - 12.0, 50.0)).pivot(egui::Align2::RIGHT_TOP)
        .show(ctx, |ui| {
            egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(10).inner_margin(8).show(ui, |ui| {
                ui.label(RichText::new(text).size(11.5).monospace().color(Color32::from_rgb(160, 255, 170)));
            });
        });
}

/// Small rounded icon button (Windows 11 command bar look).
pub fn tool(ui: &mut Ui, icon: &str, tip: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(icon).size(16.0).color(if enabled { TEXT } else { DISABLED }))
        .fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(40.0, 40.0));
    ui.add_enabled(enabled, b).on_hover_text(tip)
}

/// Command-bar button with icon + label.
pub fn cmd(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> egui::Response {
    let col = if enabled { TEXT } else { DISABLED };
    let mut job = egui::text::LayoutJob::default();
    job.append(icon, 0.0, egui::TextFormat { font_id: egui::FontId::proportional(15.0), color: col, valign: egui::Align::Center, ..Default::default() });
    job.append(label, 8.0, egui::TextFormat { font_id: egui::FontId::proportional(13.5), color: col, valign: egui::Align::Center, ..Default::default() });
    ui.add_enabled(enabled, egui::Button::new(job).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}

/// A spinning arc (loading), requests its own repaints while visible.
pub fn spinner(ui: &Ui, center: egui::Pos2, r: f32) {
    let t = ui.input(|i| i.time) as f32;
    let start = t * 5.0;
    let pts: Vec<egui::Pos2> = (0..=24).map(|i| { let a = start + i as f32 / 24.0 * 4.2; center + vec2(a.cos(), a.sin()) * r }).collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(3.0, accent())));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}
