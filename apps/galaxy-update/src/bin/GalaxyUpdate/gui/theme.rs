//! One UI 9 dark look shared by the Cosmos Studio apps (SUITE.md tokens): true black window,
//! #171717 cards, system blue #3E91FF accent (Cosmos Update's One UI counterpart is Settings),
//! green for "up to date", amber for updates. Segoe UI Variable + Segoe Fluent Icons, touch sizes.

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

pub const BG: Color32 = Color32::BLACK;
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const RAISED: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
pub const PRESSED: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
pub const DIVIDER: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x2E);
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const GOOD: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x84);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
pub const ACCENT: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
/// accent lightened ~35 %
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x8B, 0xBD, 0xFF);
pub const PILL: CornerRadius = CornerRadius::same(255);
pub const CARD_R: u8 = 26;
pub const GROUP_R: u8 = 20;

/// A colour at 18 % over the card: the fill behind chips and selected items in that colour.
pub fn tint(c: Color32) -> Color32 {
    let k = |a: u8, b: u8| (a as f32 * 0.18 + b as f32 * 0.82).round() as u8;
    Color32::from_rgb(k(c.r(), CARD.r()), k(c.g(), CARD.g()), k(c.b(), CARD.b()))
}

pub mod ic {
    pub const CHECK: &str = "\u{E73E}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const MORE: &str = "\u{E712}";
    pub const CHEVRON_D: &str = "\u{E70D}";
    pub const CHEVRON_U: &str = "\u{E70E}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const STORE: &str = "\u{E719}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const UPLOAD: &str = "\u{E898}";
    pub const NETWORK: &str = "\u{E968}";
}

pub fn bold(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).family(egui::FontFamily::Name("bold".into())).size(size) }
pub fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(13.0) }

/// Backdrop from `%LOCALAPPDATA%\GalaxyStudio\suite.json` ("Solid" | "Mica" | "Acrylic"), as every
/// Cosmos app follows it. 0 = solid.
pub fn load_backdrop() -> usize {
    let j: serde_json::Value = std::fs::read(galaxy_window_state::suite_dir().join("suite.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    match j.get("backdrop").and_then(|v| v.as_str()) { Some("Mica") => 1, Some("Acrylic") => 2, _ => 0 }
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let read = |f: &str| std::fs::read(format!("C:\\Windows\\Fonts\\{f}")).ok();
    if let Some(b) = read("SegUIVar.ttf").or_else(|| read("segoeui.ttf")) { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("segoeuib.ttf") { fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) { fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("CascadiaMono.ttf").or_else(|| read("consola.ttf")) { fonts.font_data.insert("mono".into(), egui::FontData::from_owned(b).into()); }
    if let Some(prop) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        if fonts.font_data.contains_key("segoe") { prop.insert(0, "segoe".into()); }
        if fonts.font_data.contains_key("icons") { prop.push("icons".into()); }
    }
    if fonts.font_data.contains_key("mono") && let Some(m) = fonts.families.get_mut(&egui::FontFamily::Monospace) { m.insert(0, "mono".into()); }
    let mut bold = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold.extend(fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = RAISED;
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
    v.window_corner_radius = CornerRadius::same(CARD_R);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) };
    v.extreme_bg_color = RAISED;
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = tint(ACCENT);
    v.selection.stroke = Stroke::new(1.0, ACCENT_TEXT);
    v.hyperlink_color = ACCENT_TEXT;
    v.menu_corner_radius = CornerRadius::same(16);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, DIVIDER);
    v.widgets.inactive.bg_fill = RAISED;
    v.widgets.inactive.weak_bg_fill = RAISED;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = PRESSED;
    v.widgets.hovered.weak_bg_fill = PRESSED;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.weak_bg_fill = PRESSED;
    v.widgets.open.weak_bg_fill = PRESSED;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 40.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.scroll = egui::style::ScrollStyle {
            floating: true, bar_width: 8.0, floating_width: 4.0, floating_allocated_width: 0.0, handle_min_length: 32.0,
            bar_inner_margin: 4.0, bar_outer_margin: 2.0, foreground_color: true,
            dormant_background_opacity: 0.0, active_background_opacity: 0.0, interact_background_opacity: 0.25,
            dormant_handle_opacity: 0.22, active_handle_opacity: 0.35, interact_handle_opacity: 0.6,
            ..egui::style::ScrollStyle::floating()
        };
        s.animation_time = 0.15;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5));
    });
}

/// Pill button: primary = accent fill.
pub fn pill(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> egui::Response {
    let (fill, col) = match (primary, enabled) { (true, true) => (ACCENT, Color32::WHITE), (false, true) => (PRESSED, TEXT), _ => (RAISED, DISABLED) };
    ui.add_enabled(enabled, egui::Button::new(RichText::new(label).size(14.5).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}

/// Small coloured status chip.
pub fn chip(ui: &mut Ui, text: &str, fg: Color32) -> egui::Response {
    egui::Frame::new().fill(tint(fg)).corner_radius(PILL).inner_margin(egui::Margin::symmetric(10, 3))
        .show(ui, |ui| ui.label(RichText::new(text).size(12.5).color(fg))).response
}

/// One UI switch. True when tapped.
pub fn switch(ui: &mut Ui, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(54.0, 32.0), egui::Sense::click());
    let t = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    p.rect_filled(rect, PILL, if on { ACCENT } else { PRESSED });
    if !on { p.rect_stroke(rect, PILL, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 16.0..=rect.right() - 16.0, t);
    p.circle_filled(egui::pos2(x, rect.center().y), 11.0, if on { Color32::WHITE } else { Color32::from_gray(200) });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub fn divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, DIVIDER));
}

/// Section label above a card (13 px semibold, secondary, aligned with the card's text).
pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.horizontal(|ui| { ui.add_space(16.0); ui.label(bold(title, 13.0).color(MUTED)); });
    ui.add_space(4.0);
}

/// Thin progress bar.
pub fn progress(ui: &mut Ui, f: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), egui::Sense::hover());
    ui.painter().rect_filled(r, PILL, PRESSED);
    let w = (r.width() * f.clamp(0.0, 1.0)).max(4.0);
    ui.painter().rect_filled(egui::Rect::from_min_size(r.min, vec2(w, r.height())), PILL, ACCENT);
}
