//! Cosmos Photo UI: theme ("Windows 11 × One UI"), shared widgets and the Affinity-style layout:
//! command bar on top, tool tiles on the left, canvas in the middle, studio cards on the right
//! (Histogram, Develop/History, Layers), filmstrip and status bar at the bottom.

mod canvas;
mod develop;
pub mod icons;
mod export;
mod gradient;
mod layers;
mod settings;
pub mod shortcuts;
mod text;

pub use canvas::{VIEW_TEX as VIEW_TEX_ID, view_geo, view_pass};

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

use crate::app::{App, RightTab, Tool};
use crate::render::Engine;

/// Colour palette, switchable at runtime (Settings → Appearance).
pub struct Palette {
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub on_accent: Color32,
    /// 0 window, 1 canvas, 2 cards, 3 inner items, 4 hover
    pub bg: [Color32; 5],
    pub line: Color32,
    pub rail: Color32,
}

pub const PALETTES: [Palette; 3] = [
    // "Windows 11 × One UI" = the One UI 9 dark tokens (SUITE.md) with Cosmos Photo's own accent,
    // the colour of Samsung's Gallery / Photo Editor (#F2596E). accent_bg = accent at 18 % over
    // the card colour, accent_text = accent lightened ~35 %.
    Palette {
        accent: Color32::from_rgb(0xF2, 0x59, 0x6E), accent_text: Color32::from_rgb(0xF6, 0x93, 0xA1), accent_bg: Color32::from_rgb(0x3E, 0x23, 0x27), on_accent: Color32::WHITE,
        bg: [Color32::from_rgb(0, 0, 0), Color32::from_rgb(0x0B, 0x0B, 0x0B), Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E), rail: Color32::from_rgb(0x38, 0x38, 0x3B),
    },
    // Cosmos Studio classic: warm orange on graphite (the old Splice look)
    Palette {
        accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(58, 42, 33), on_accent: Color32::from_rgb(23, 17, 13),
        bg: [Color32::from_rgb(15, 15, 17), Color32::from_rgb(11, 11, 13), Color32::from_rgb(24, 24, 28), Color32::from_rgb(34, 34, 39), Color32::from_rgb(52, 52, 59)],
        line: Color32::from_rgb(42, 42, 48), rail: Color32::from_rgb(58, 58, 66),
    },
    // Windows 11: near-black layers with the Windows dark-mode blue
    Palette {
        accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(12, 42, 60), on_accent: Color32::from_rgb(0, 0, 0),
        bg: [Color32::from_rgb(6, 6, 8), Color32::from_rgb(10, 10, 12), Color32::from_rgb(20, 20, 23), Color32::from_rgb(32, 32, 36), Color32::from_rgb(50, 50, 56)],
        line: Color32::from_rgb(38, 38, 43), rail: Color32::from_rgb(56, 56, 62),
    },
];

pub const PALETTE_NAMES: [&str; 3] = ["Windows 11 × One UI", "Classic orange", "Windows 11 (black & blue)"];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }
#[inline] pub fn accent() -> Color32 { pal().accent }
#[inline] pub fn accent_text() -> Color32 { pal().accent_text }
#[inline] pub fn bg(i: usize) -> Color32 { pal().bg[i] }
#[inline] pub fn line() -> Color32 { pal().line }
// One UI 9 text tokens
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
/// One UI radii: cards 26, list groups 20, menus 16 (buttons are pills).
pub const CARD_R: u8 = 26;
pub const GROUP_R: u8 = 20;
pub const MENU_R: u8 = 16;

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.backdrop.panel_alpha() } else { 1.0 };
    if a >= 1.0 { return c; }
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

/// Reads the font files (a few MB); runs on a thread of its own while the window opens.
pub fn load_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI Variable (Windows 11) with Segoe UI as fallback; Segoe Fluent Icons for glyphs.
    for (name, files) in [("segoe", &["SegUIVar.ttf", "segoeui.ttf"][..]), ("segoe-bold", &["segoeuib.ttf"][..]), ("icons", &["SegoeIcons.ttf", "segmdl2.ttf"][..])] {
        if let Some(bytes) = files.iter().find_map(|f| std::fs::read(format!("C:\\Windows\\Fonts\\{f}")).ok()) {
            fonts.font_data.insert(name.into(), egui::FontData::from_owned(bytes).into());
        }
    }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    if fonts.font_data.contains_key("segoe") { prop.insert(0, "segoe".into()); }
    let mut bold_fam = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold_fam.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    if fonts.font_data.contains_key("icons") {
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
        bold_fam.push("icons".into());
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_fam);
    fonts
}

pub fn apply_theme(ctx: &egui::Context, fonts: egui::FontDefinitions) {
    ctx.set_fonts(fonts);
    apply_visuals(ctx);
}

/// Widget colours from the current palette (called again when the palette changes).
pub fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = bg(0);
    v.window_fill = bg(2);
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20)); // frosted surfaces: 1 px white 8 %
    v.window_corner_radius = CornerRadius::same(CARD_R);
    v.window_shadow = egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(140) };
    v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(130) };
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(3);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent_text();
    v.menu_corner_radius = CornerRadius::same(MENU_R);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(255); // One UI: pill buttons
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.noninteractive.fg_stroke.color = MUTED;
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.hovered.expansion = 0.0;
    v.widgets.active.bg_fill = bg(4);
    v.widgets.active.weak_bg_fill = bg(4);
    v.widgets.active.bg_stroke = Stroke::new(1.0, accent());
    v.widgets.active.expansion = 0.0;
    v.widgets.open.weak_bg_fill = bg(4);
    v.widgets.open.bg_stroke = Stroke::NONE;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // spacing scale 4 / 8 / 12 / 16 / 24 / 32
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(24);
        s.spacing.interact_size.y = 36.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.slider_rail_height = 10.0;
        s.spacing.combo_height = 400.0;
        // thin, auto-hiding scroll bars in the theme's own greys (no bright bar at the edge)
        s.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 6.0, floating_width: 3.0, floating_allocated_width: 0.0, bar_inner_margin: 2.0, bar_outer_margin: 2.0,
            dormant_handle_opacity: 0.0, dormant_background_opacity: 0.0, active_handle_opacity: 0.45, active_background_opacity: 0.0,
            interact_handle_opacity: 0.8, interact_background_opacity: 0.2, foreground_color: true,
            ..egui::style::ScrollStyle::floating()
        };
        s.animation_time = 0.12; // short eased transitions
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, egui::FontFamily::Name("bold".into())));
    });
}

/// Segoe Fluent Icons / MDL2 code points.
pub mod ic {
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const ADD: &str = "\u{E710}";
    pub const CLOSE: &str = "\u{E711}";
    pub const DELETE: &str = "\u{E74D}";
    pub const CHECK: &str = "\u{E73E}";
    pub const UP: &str = "\u{E70E}";
    pub const DOWN: &str = "\u{E70D}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const EYE: &str = "\u{E890}";
    pub const HIDDEN: &str = "\u{ED1A}";
    pub const COPY: &str = "\u{E8C8}";
    pub const OPEN: &str = "\u{E8E5}";
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// One UI card: 26 px corners, 16 px padding.
pub fn card<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(fill).corner_radius(CARD_R).inner_margin(egui::Margin::same(16))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// Card/section title (One UI section: 15/600).
pub fn title(ui: &mut Ui, t: &str) { ui.label(bold(t, 15.0)); }

/// Fully rounded pill button; `on` = selected.
pub fn pill(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (bg(4), TEXT) } else { (Color32::TRANSPARENT, MUTED) };
    ui.add(egui::Button::new(RichText::new(label).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0)))
}

/// Selected-state chip in the accent colour.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (pal().accent_bg, accent_text()) } else { (bg(3), TEXT) };
    ui.add(egui::Button::new(RichText::new(label).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0)))
}

/// Accent pill (the one primary action of a screen, e.g. Export).
pub fn accent_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(bold(label, 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(96.0, 36.0)))
}

/// Secondary pill button (raised surface).
pub fn command(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(13.5)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0)))
}

/// Round icon button (Segoe Fluent glyph) with a tooltip; 36 px, hover = raised surface.
pub fn icon_button(ui: &mut Ui, glyph: &str, tip: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(glyph).size(16.0).color(if enabled { TEXT } else { DISABLED })).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        .corner_radius(255).min_size(vec2(36.0, 36.0));
    ui.add_enabled(enabled, b).on_hover_text(tip).on_disabled_hover_text(tip)
}

/// Frosted surface (popups, floating bars): raised card, ~92 % opaque, 1 px white 8 % border, soft shadow.
pub fn frosted() -> egui::Frame {
    let c = bg(3);
    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 235)).stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(130) })
}

/// How a slider shows its value and reads a typed one.
#[derive(Clone, Copy)]
pub enum Unit {
    /// -1..1 shown as −100..+100.
    Signed,
    /// 0..1 shown as 0..100.
    Percent,
    /// The square of 0..1 as a percentage (finer steps for small values).
    Square,
    /// Exposure in stops.
    Ev,
    /// Shown as value × scale with a suffix and decimals.
    Plain(f32, &'static str, usize),
    /// 0..1 slider position over a mired scale, shown in Kelvin.
    Kelvin,
}

impl Unit {
    pub fn show(self, v: f32) -> String {
        match self {
            Unit::Signed => signed(v),
            Unit::Percent => format!("{:.0}", v * 100.0),
            Unit::Square => format!("{:.1} %", v * v * 100.0),
            Unit::Ev => if v.abs() < 0.005 { "0.00".into() } else { format!("{}{:.2}", if v > 0.0 { "+" } else { "−" }, v.abs()) },
            Unit::Plain(k, suf, d) => format!("{:.*}{suf}", d, v * k),
            Unit::Kelvin => format!("{:.0} K", kelvin_of(v)),
        }
    }
    pub fn parse(self, x: f32) -> f32 {
        match self { Unit::Signed | Unit::Percent => x / 100.0, Unit::Square => (x.max(0.0) / 100.0).sqrt(), Unit::Ev => x, Unit::Plain(k, ..) => x / k, Unit::Kelvin => kelvin_pos(x) }
    }
}
/// Kelvin slider: even steps in mired (perceptually even), 2000 K .. 25000 K.
pub fn kelvin_of(p: f32) -> f32 { 1e6 / (500.0 + (40.0 - 500.0) * p.clamp(0.0, 1.0)) }
pub fn kelvin_pos(k: f32) -> f32 { ((1e6 / k.clamp(2000.0, 25000.0) - 500.0) / (40.0 - 500.0)).clamp(0.0, 1.0) }

/// Chunky One UI slider (12 px rail, 24 px thumb) with a label/value row.
/// Double-click resets to `default`; click the value to type one; Shift+drag for fine control.
/// Bipolar ranges fill from the default value outwards. Returns true when the value changed.
pub fn slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, default: f32, unit: Unit) -> bool {
    let (lo, hi) = (*range.start(), *range.end());
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(13.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let id = ui.scope_id().with(label).with("edit");
            let editing: Option<String> = ui.data(|d| d.get_temp(id));
            if let Some(mut text) = editing {
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(64.0).align(egui::Align2::RIGHT_CENTER));
                r.request_focus();
                if r.lost_focus() {
                    let num: String = text.replace('−', "-").replace(',', ".").chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                    if let Ok(x) = num.parse::<f32>() {
                        let nv = unit.parse(x).clamp(lo, hi);
                        if nv != *v { *v = nv; changed = true; }
                    }
                    ui.data_mut(|d| d.remove::<String>(id));
                } else {
                    ui.data_mut(|d| d.insert_temp(id, text));
                }
            } else if ui.add(egui::Label::new(RichText::new(unit.show(*v)).color(MUTED).size(13.0)).sense(egui::Sense::click())).on_hover_text("Click to type a value · double-click the slider to reset").clicked() {
                ui.data_mut(|d| d.insert_temp(id, unit.show(*v).replace(" K", "").replace('−', "-")));
            }
        });
    });
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), egui::Sense::click_and_drag());
    let rail = egui::Rect::from_center_size(rect.center(), vec2(w - 24.0, 12.0));
    let to_x = |x: f32| rail.left() + (x - lo) / (hi - lo) * rail.width();
    if resp.double_clicked() {
        if *v != default { *v = default; changed = true; }
    } else if resp.dragged() || resp.clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            let mut nv = lo + ((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0) * (hi - lo);
            if ui.input(|i| i.modifiers.shift) && resp.dragged() {
                nv = *v + ui.input(|i| i.pointer.delta().x) / rail.width() * (hi - lo) * 0.1;
            }
            // snap to the default near it, so "back to zero" is easy by touch
            if ((nv - default) / (hi - lo)).abs() < 0.012 { nv = default; }
            let nv = nv.clamp(lo, hi);
            if nv != *v { *v = nv; changed = true; }
        }
    }
    let p = ui.painter();
    p.rect_filled(rail, 255.0, pal().rail);
    let (a, b) = { let (x0, x1) = (to_x(default.clamp(lo, hi)), to_x(v.clamp(lo, hi))); (x0.min(x1), x0.max(x1)) };
    if b - a > 0.5 { p.rect_filled(egui::Rect::from_min_max(egui::pos2(a, rail.top()), egui::pos2(b, rail.bottom())), 255.0, accent()); }
    let c = egui::pos2(to_x(v.clamp(lo, hi)), rail.center().y);
    p.circle_filled(c + vec2(0.0, 1.0), 12.5, Color32::from_black_alpha(110));
    p.circle_filled(c, 12.0, if resp.dragged() { Color32::from_rgb(230, 236, 255) } else { Color32::WHITE });
    changed
}

pub fn signed(v: f32) -> String { let r = (v * 100.0).round(); if r > 0.0 { format!("+{r:.0}") } else if r < 0.0 { format!("−{:.0}", -r) } else { "0".into() } }

/// The whole window.
pub fn draw(ui: &mut Ui, app: &mut App, engine: &mut Engine) {
    if app.picker.is_none() { shortcuts::handle(ui.ctx(), app, engine); }
    pick(ui.ctx(), app);
    settings::window(ui.ctx(), app);
    export::window(ui.ctx(), app);
    export::leaving(ui.ctx(), app);
    app.ppp = ui.ctx().pixels_per_point();

    // Until a photo is open there is nothing to develop, paint or layer: only the command bar
    // and one calm card in the middle (no empty histogram / layer boxes, no idle tool rail).
    let has_photo = app.path.is_some() && engine.source.is_some();
    let g0 = glass(bg(0), app);
    ui.visuals_mut().panel_fill = g0;
    egui::Panel::top("commandbar").exact_size(60.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 8 }))
        .show(ui, |ui| command_bar(ui, app, has_photo));
    if has_photo || app.loading.is_some() || !app.status.is_empty() || app.export_progress.is_some() {
        egui::Panel::bottom("statusbar").exact_size(32.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin::symmetric(16, 4)))
            .show(ui, |ui| status_bar(ui, app, engine));
    }
    if app.session.len() > 1 {
        egui::Panel::bottom("filmstrip").exact_size(96.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 8 }))
            .show(ui, |ui| filmstrip(ui, app));
    }
    if has_photo {
        egui::Panel::left("tools").exact_size(80.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 0, top: 4, bottom: 16 }))
            .show(ui, |ui| tools(ui, app));
        egui::Panel::right("studio").exact_size(376.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 0, right: 16, top: 4, bottom: 16 }))
            .show(ui, |ui| studio(ui, app, engine));
    }
    let side = if has_photo { 12 } else { 16 };
    egui::CentralPanel::default().frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: side, right: side, top: 4, bottom: 16 }))
        .show(ui, |ui| canvas::ui(ui, app, engine));
}

/// The shared Cosmos Studio picker, when open.
fn pick(ctx: &egui::Context, app: &mut App) {
    let Some((p, why)) = &mut app.picker else { return };
    let why = *why;
    let Some(paths) = p.show(ctx) else { return };
    app.picker = None;
    if paths.is_empty() { return; }
    match why {
        crate::app::PickFor::Open => app.open_paths(paths),
        crate::app::PickFor::Place => app.place_request = paths.into_iter().next(),
    }
}

fn mode_title(app: &App, has_photo: bool) -> &'static str {
    if !has_photo { return "Cosmos Photo"; }
    match app.tool {
        Tool::Crop => "Crop",
        Tool::Clone | Tool::Heal => "Retouch",
        Tool::Brush | Tool::Eraser => if app.edit_mask || app.editing_adjustment() { "Mask" } else { "Paint" },
        Tool::Select => "Select",
        Tool::Gradient => "Mask",
        Tool::Text => "Text",
        _ => if app.editing_adjustment() { "Adjust" } else { "Develop" },
    }
}

/// Title, then (with a photo) Open · Before/after · Presets · Undo/Redo on the left and
/// photo info · Settings · Export on the right. Without a photo only the title and Settings:
/// the centre card has the one "Open photos" button.
fn command_bar(ui: &mut Ui, app: &mut App, has_photo: bool) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(bold(mode_title(app, has_photo), 22.0));
        if has_photo {
            ui.add_space(16.0);
            if command(ui, &format!("{}  Open", ic::OPEN)).on_hover_text("Open more photos (Ctrl+O)").clicked() { shortcuts::run_simple("open", app); }
            let ba = egui::Button::new(RichText::new("Before / after").size(13.5).color(if app.before_after { accent_text() } else { TEXT }))
                .fill(if app.before_after { pal().accent_bg } else { bg(3) }).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0));
            if ui.add(ba).on_hover_text("Compare with the unedited photo (\\). Drag the divider.").clicked() { app.before_after = !app.before_after; }
            presets_menu(ui, app);
            ui.add_space(4.0);
            let (can_undo, can_redo) = { let (l, c) = app.history(); (c > 0, c + 1 < l.len()) };
            if icon_button(ui, ic::UNDO, "Undo (Ctrl+Z)", can_undo).clicked() { app.undo(); }
            if icon_button(ui, ic::REDO, "Redo (Ctrl+Shift+Z)", can_redo).clicked() { app.redo(); }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if has_photo && accent_button(ui, "Export", app.export_progress.is_none()).on_hover_text("Export JPEG / PNG / TIFF (Ctrl+Shift+E)").clicked() { app.export.open = true; }
            if icon_button(ui, ic::SETTINGS, "Settings (Ctrl+,)", true).clicked() { app.settings_open = !app.settings_open; }
            if app.upd.chip(ui) { app.request_quit(); }
            if has_photo {
                let m = app.meta.summary();
                if !m.is_empty() { ui.add(egui::Label::new(RichText::new(m).color(MUTED).size(12.5)).truncate()); }
            }
        });
    });
}

fn presets_menu(ui: &mut Ui, app: &mut App) {
    let r = command(ui, &format!("Presets  {}", ic::DOWN));
    egui::Popup::menu(&r).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_min_width(240.0);
        ui.label(RichText::new(if app.editing_adjustment() { "Apply to the adjustment layer" } else { "Apply to the photo" }).color(MUTED).size(12.0));
        for p in crate::doc::builtin_presets() {
            if ui.button(&p.name).clicked() { app.apply_preset(&p); ui.close(); }
        }
        if !app.user_presets.is_empty() {
            ui.separator();
            for p in app.user_presets.clone() {
                ui.horizontal(|ui| {
                    if ui.button(&p.name).clicked() { app.apply_preset(&p); ui.close(); }
                    if ui.small_button(ic::DELETE).on_hover_text("Delete this preset").clicked() {
                        crate::doc::delete_user_preset(&p.name);
                        app.user_presets = crate::doc::user_presets();
                    }
                });
            }
        }
        ui.separator();
        ui.label(RichText::new("Save the current look").color(MUTED).size(12.0));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut app.preset_name).hint_text("Preset name").desired_width(150.0));
            if ui.add_enabled(!app.preset_name.trim().is_empty(), egui::Button::new("Save")).clicked() {
                let p = crate::doc::Preset::from_develop(app.preset_name.trim(), &app.doc.develop);
                match crate::doc::save_user_preset(&p) {
                    Ok(_) => { app.status = format!("Saved preset “{}”.", p.name); app.preset_name.clear(); app.user_presets = crate::doc::user_presets(); }
                    Err(e) => app.status = format!("Couldn't save the preset: {e}"),
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Copy settings").on_hover_text("Ctrl+Shift+C").clicked() { shortcuts::run_simple("copy_settings", app); ui.close(); }
            if ui.add_enabled(app.copied.is_some(), egui::Button::new("Paste settings")).on_hover_text("Ctrl+Shift+V").clicked() { app.paste_settings(); ui.close(); }
        });
        if ui.button("Reset develop").on_hover_text("Ctrl+Shift+R").clicked() { app.reset_develop(); ui.close(); }
    });
}

/// Tool rail: one card, 44 px icon tiles with the tool name and shortcut as tooltip.
fn tools(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(CARD_R).inner_margin(egui::Margin::symmetric(8, 12)).show(ui, |ui| {
        ui.set_width(48.0);
        ui.set_min_height(ui.available_height());
        ui.vertical_centered(|ui| {
            // on a low window the buttons move closer together, so the last tool stays reachable
            let n = Tool::ALL.len() as f32;
            let step = (ui.available_height() / n).clamp(32.0, 52.0);
            let gap = (step - 44.0).clamp(0.0, 8.0);
            ui.spacing_mut().item_spacing.y = gap;
            for t in Tool::ALL {
                let on = app.tool == t;
                let (rect, resp) = ui.allocate_exact_size(vec2(44.0, step - gap), egui::Sense::click());
                let fill = if on { pal().accent_bg } else if resp.hovered() { bg(4) } else { Color32::TRANSPARENT };
                ui.painter().rect_filled(rect, 14.0, fill);
                icons::paint(ui.painter(), egui::Rect::from_center_size(rect.center(), vec2(22.0, 22.0)), icons::Icon::Tool(t), if on { accent_text() } else { TEXT });
                let key = app.keymap.map.get(t.action()).and_then(|v| v.first()).map(|b| b.label()).unwrap_or_default();
                let tip = if key.is_empty() { t.name().to_string() } else { format!("{}  ({key})", t.name()) };
                if resp.on_hover_text(tip).clicked() { app.tool = t; }
            }
        });
    });
}

fn studio(ui: &mut Ui, app: &mut App, engine: &mut Engine) {
    ui.spacing_mut().item_spacing.y = 12.0;
    let fill = glass(bg(2), app);
    card(ui, fill, |ui| histogram(ui, app));
    // Develop/History gets the room; Layers keeps what it needs (more once layers exist)
    let layers_h = if app.doc.layers.is_empty() { 168.0f32 } else { 280.0f32.min(ui.available_height() * 0.42) };
    let mid_h = (ui.available_height() - layers_h - 12.0).max(160.0);
    egui::Frame::new().fill(fill).corner_radius(CARD_R).inner_margin(egui::Margin { left: 16, right: 8, top: 12, bottom: 12 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(mid_h - 24.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let dev_name = if app.editing_adjustment() { "Adjustment" } else if app.text_layer().is_some() { "Text" } else { "Develop" };
            if pill(ui, dev_name, app.right_tab == RightTab::Develop).clicked() { app.right_tab = RightTab::Develop; }
            if pill(ui, "History", app.right_tab == RightTab::History).clicked() { app.right_tab = RightTab::History; }
        });
        ui.add_space(4.0);
        // Every scroll area has its own id: with the default one, this list and the layer list share
        // their state, and the window keeps drawing forever when only one of them needs a bar.
        egui::ScrollArea::vertical().id_salt(("studio", app.right_tab == RightTab::Develop)).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 8.0);
            match app.right_tab {
                RightTab::Develop if app.text_layer().is_some() => text::panel(ui, app),
                RightTab::Develop => develop::ui(ui, app, engine),
                RightTab::History => history(ui, app),
            }
        });
    });
    card(ui, fill, |ui| { ui.set_min_height((ui.available_height() - 32.0).max(layers_h - 32.0)); layers::ui(ui, app, engine) });
}

fn histogram(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        title(ui, "Histogram");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let on = app.clip_warn;
            let r = ui.add(egui::Button::new(RichText::new("Clipping").size(12.5).color(if on { accent_text() } else { MUTED }))
                .fill(if on { pal().accent_bg } else { bg(3) }).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 28.0)));
            if r.on_hover_text("Show clipped highlights (red) and shadows (blue) on the photo (Shift+C)").clicked() { app.clip_warn = !app.clip_warn; app.save_settings(); }
        });
    });
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12.0, bg(3));
    let Some(h) = &app.histogram else {
        p.text(rect.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(14.0), MUTED);
        return;
    };
    // the curves only change with the histogram (or the panel size): build the mesh once
    let key = (h.rev, rect.min.x.to_bits(), rect.min.y.to_bits(), rect.width().to_bits());
    if app.hist_mesh.as_ref().is_none_or(|(k, _)| *k != key) {
        let max = h.bins.iter().take(3).flat_map(|b| b[2..254].iter()).copied().max().unwrap_or(1).max(1) as f32;
        let cols = [Color32::from_rgba_unmultiplied(255, 80, 80, 110), Color32::from_rgba_unmultiplied(80, 220, 110, 110), Color32::from_rgba_unmultiplied(80, 140, 255, 120), Color32::from_rgba_unmultiplied(230, 230, 235, 70)];
        let mut mesh = egui::Mesh::default();
        mesh.reserve_triangles(4 * 255 * 2);
        mesh.reserve_vertices(4 * 255 * 4);
        let top = |ch: usize, i: usize| {
            let v = (h.bins[ch][i] as f32 / max).sqrt().min(1.0);
            egui::pos2(rect.left() + i as f32 / 255.0 * rect.width(), rect.bottom() - v * (rect.height() - 6.0))
        };
        // filled area as thin quads (the outline isn't convex); luminance first, under the colours
        for ch in [3usize, 0, 1, 2] {
            let col = cols[ch];
            for i in 0..255 {
                let (a, b) = (top(ch, i), top(ch, i + 1));
                let base = mesh.vertices.len() as u32;
                for q in [a, b, egui::pos2(b.x, rect.bottom()), egui::pos2(a.x, rect.bottom())] { mesh.colored_vertex(q, col); }
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
        }
        app.hist_mesh = Some((key, std::sync::Arc::new(mesh)));
    }
    if let Some((_, m)) = &app.hist_mesh { p.add(egui::Shape::mesh(m.clone())); }
    let (lo, hi) = h.clipped;
    if hi > 0.001 { p.circle_filled(rect.right_top() + vec2(-8.0, 8.0), 4.0, Color32::from_rgb(255, 80, 80)); }
    if lo > 0.001 { p.circle_filled(rect.left_top() + vec2(8.0, 8.0), 4.0, Color32::from_rgb(80, 140, 255)); }
}

fn history(ui: &mut Ui, app: &mut App) {
    let (list, cur) = app.history();
    let names: Vec<String> = list.iter().map(|e| e.0.clone()).collect();
    let mut jump = None;
    ui.add_space(4.0);
    for (i, n) in names.iter().enumerate().rev() {
        let on = i == cur;
        let col = if on { accent_text() } else if i > cur { MUTED } else { TEXT };
        let b = egui::Button::new(RichText::new(n).color(col).size(13.5)).fill(if on { pal().accent_bg } else { bg(3) }).stroke(Stroke::NONE).corner_radius(12)
            .min_size(vec2(ui.available_width(), 36.0));
        if ui.add(b).clicked() { jump = Some(i); }
    }
    if let Some(i) = jump { app.jump_history(i); }
    if names.len() <= 1 { ui.label(RichText::new("Your edits appear here. Tap one to go back to it.").color(MUTED).size(12.5)); }
}

fn filmstrip(ui: &mut Ui, app: &mut App) {
    egui::ScrollArea::horizontal().id_salt("filmstrip").auto_shrink([false, false]).show(ui, |ui| {
        ui.horizontal(|ui| {
            let mut open = None;
            for (i, it) in app.session.iter_mut().enumerate() {
                let cur = app.path.as_ref() == Some(&it.path);
                let (rect, resp) = ui.allocate_exact_size(vec2(112.0, 78.0), egui::Sense::click());
                let p = ui.painter();
                p.rect_filled(rect, 14.0, bg(3));
                if let Some(t) = &it.thumb {
                    let [w, h] = t.resolution();
                    let s = (rect.width() / w as f32).min(rect.height() / h as f32);
                    let r = egui::Rect::from_center_size(rect.center(), vec2(w as f32 * s, h as f32 * s));
                    p.add(egui::epaint::RectShape::filled(r, 10.0, Color32::WHITE).with_texture(t.id(), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))));
                } else {
                    let name = it.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    p.text(rect.center(), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(11.0), MUTED);
                }
                if cur { p.rect_stroke(rect, 14.0, Stroke::new(2.5, accent()), egui::StrokeKind::Inside); }
                // batch checkbox (top-left), large enough for touch
                let cb = egui::Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(26.0, 26.0));
                let cbr = ui.interact(cb, ui.scope_id().with(("chk", i)), egui::Sense::click());
                p.circle_filled(cb.center(), 10.0, if it.checked { accent() } else { Color32::from_black_alpha(150) });
                p.circle_stroke(cb.center(), 10.0, Stroke::new(1.5, Color32::WHITE));
                if it.checked { p.text(cb.center(), egui::Align2::CENTER_CENTER, ic::CHECK, egui::FontId::proportional(11.0), pal().on_accent); }
                if cbr.on_hover_text("Include in batch export").clicked() { it.checked = !it.checked; }
                else if resp.on_hover_text(it.path.display().to_string()).clicked() { open = Some(it.path.clone()); }
            }
            if let Some(p) = open { app.open(p); }
        });
    });
}

/// Photo facts and what's happening (opening, exporting, messages). No battery: the taskbar shows it;
/// no zoom: the canvas' own view bar shows it.
fn status_bar(ui: &mut Ui, app: &mut App, engine: &Engine) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if app.loading.is_some() {
            ui.add(egui::Spinner::new().size(14.0));
            ui.label(RichText::new("Opening…").color(MUTED).size(12.5));
        } else if let Some(src) = &engine.source {
            let kind = if src.is_raw() { "Raw · 16-bit" } else { "sRGB" };
            ui.label(RichText::new(format!("{} × {} px · {kind}", src.w, src.h)).color(MUTED).size(12.5));
        }
        if crate::power::throttle() {
            ui.label(RichText::new("Lighter preview to save battery").color(MUTED).size(12.5))
                .on_hover_text("On battery saver (or below 20 % on battery) the preview drops to 75 % resolution. Export is not affected.");
        }
        if app.perf_hud {
            let (fps, ms, gpu, ram) = app.perf;
            ui.label(RichText::new(format!("{fps:.0} fps · render {ms:.1} ms · GPU {gpu:.0} MB · RAM {ram:.0} MB")).color(MUTED).size(12.5)).on_hover_text(&app.gpu_name);
        }
        let msg = if !app.status.is_empty() { &app.status } else { &app.note };
        if !msg.is_empty() { ui.add(egui::Label::new(RichText::new(msg.as_str()).color(accent_text()).size(12.5)).truncate()); }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some((p, name)) = &app.export_progress {
                // no higher than the bar, or the bar would be pushed out of the window
                ui.spacing_mut().button_padding.y = 2.0;
                ui.spacing_mut().interact_size.y = 22.0;
                if ui.add(egui::Button::new(RichText::new("Cancel").size(12.5)).fill(bg(3)).corner_radius(255).min_size(vec2(0.0, 22.0))).clicked() { app.cancel_export = true; }
                ui.add(egui::ProgressBar::new(*p).desired_width(160.0).desired_height(8.0).fill(accent()).corner_radius(255));
                ui.label(RichText::new(format!("Exporting {name}")).color(MUTED).size(12.5));
            }
        });
    });
}
