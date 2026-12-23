//! Look and feel: Windows 11 × One UI, TRUE BLACK + BLUE (SUITE.md palette), Segoe UI + Segoe
//! Fluent Icons from Windows, touch-sized controls, One UI rounded cards, switches and segments.

pub mod main_view;
pub mod qr;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

use crate::settings::Backdrop;

// One UI 9 dark tokens (SUITE.md); Cosmos Display's counterpart is One UI's own Settings/DeX,
// so its accent is the system blue #3E91FF (accent-bg = 18 % over #171717, text = +35 % lighter).
pub const WINDOW: Color32 = Color32::from_rgb(0, 0, 0);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const ITEM: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
pub const LINE: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x2E);
pub const ACCENT: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x82, 0xB7, 0xFF);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x1E, 0x2D, 0x41);
pub const ON_ACCENT: Color32 = Color32::WHITE;
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const R_CARD: u8 = 26;
pub const R_GROUP: u8 = 20;

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const TABLET: &str = "\u{E70A}";
    pub const WIFI: &str = "\u{E701}";
    pub const HOTSPOT: &str = "\u{E88A}";
    pub const USB: &str = "\u{E88E}";
    pub const SHIELD: &str = "\u{E83D}";
    pub const CLOSE: &str = "\u{E711}";
    pub const ADD: &str = "\u{E710}";
    pub const DELETE: &str = "\u{E74D}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const WARN: &str = "\u{E7BA}";
    pub const DOWN: &str = "\u{E70D}";
    pub const UP: &str = "\u{E70E}";
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI Variable is the Windows 11 UI font (Segoe UI as the fallback)
    for (name, file) in [("segoe", "SegUIVar.ttf"), ("segoe-old", "segoeui.ttf"), ("segoe-bold", "segoeuib.ttf"), ("icons", "SegoeIcons.ttf"), ("icons-mdl2", "segmdl2.ttf")] {
        if name == "icons-mdl2" && fonts.font_data.contains_key("icons") { continue; }
        if name == "segoe-old" {
            if !fonts.font_data.contains_key("segoe") {
                if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(bytes).into()); }
            }
            continue;
        }
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(if name == "icons-mdl2" { "icons".into() } else { name.into() }, egui::FontData::from_owned(bytes).into());
        }
    }
    if fonts.font_data.contains_key("segoe") {
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "segoe".into());
    }
    let mut bold_fam = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold_fam.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    if fonts.font_data.contains_key("icons") {
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
        bold_fam.push("icons".into());
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_fam);
    ctx.set_fonts(fonts);

    let mut v = egui::Visuals::dark();
    v.panel_fill = WINDOW;
    v.window_fill = CARD;
    v.extreme_bg_color = ITEM;
    v.faint_bg_color = ITEM;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT_TEXT;
    v.window_stroke = Stroke::new(1.0, LINE);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(16);
    v.weak_text_color = Some(MUTED);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.bg_fill = ITEM;
    v.widgets.inactive.weak_bg_fill = ITEM;
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = Color32::from_rgb(0x33, 0x33, 0x33);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(0x33, 0x33, 0x33);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 44.0; // touch-friendly on the 13.3" touchscreen
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, egui::FontFamily::Name("bold".into())));
    });
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

pub fn muted(text: impl Into<String>) -> RichText { RichText::new(text).color(MUTED).size(13.0) }

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, b: Backdrop, translucent: bool) -> Color32 {
    let a = if translucent { b.panel_alpha() } else { 1.0 };
    if a >= 1.0 { c } else { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8) }
}

/// One UI card: #171717, 26 px radius, 16/20 padding.
pub fn card<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(fill).corner_radius(R_CARD).inner_margin(egui::Margin::symmetric(20, 16))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// Card title (One UI section style: 15/600).
pub fn card_title(ui: &mut Ui, t: &str) { ui.label(bold(t, 15.0)); ui.add_space(4.0); }

pub fn accent_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(bold(label, 15.0).color(ON_ACCENT)).fill(ACCENT).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

pub fn soft_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(ACCENT_TEXT).size(15.0)).fill(ITEM).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

/// Borderless text button in the accent colour (One UI "More options" links).
pub fn text_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(ACCENT_TEXT).size(15.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

pub fn danger_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(DANGER).size(15.0)).fill(ITEM).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(icon).size(16.0)).fill(ITEM).corner_radius(255).min_size(vec2(44.0, 44.0))).on_hover_text(tip)
}

/// One UI switch. Returns true when toggled.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 30.0), egui::Sense::click());
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let track = if *on { ACCENT } else { HOVER };
    ui.painter().rect_filled(rect, 15.0, track);
    if !*on { ui.painter().rect_stroke(rect, 15.0, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 15.0..=rect.right() - 15.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 10.5, if *on { Color32::WHITE } else { Color32::from_gray(0xC8) });
    if resp.clicked() { *on = !*on; true } else { false }
}

/// A settings row (≥ 56 px): the switch is laid out first on the right, so the title and its
/// one-line description wrap in the space that is left instead of pushing the switch away.
pub fn switch_row(ui: &mut Ui, title: &str, sub: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 56.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(56.0);
        changed = switch(ui, on);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap());
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap()); }
            ui.add_space(6.0);
        });
    });
    changed
}

/// Thin divider between rows of a list group.
pub fn divider(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, LINE));
    ui.add_space(1.0);
}


/// One UI segmented control. Returns the index clicked this frame.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let mut clicked = None;
    egui::Frame::new().fill(ITEM).corner_radius(255).inner_margin(egui::Margin::same(4)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = ((ui.available_width() - 4.0 * (labels.len() as f32 - 1.0)) / labels.len() as f32).max(60.0);
            for (i, l) in labels.iter().enumerate() {
                let on = i == selected;
                let text = if on { bold(*l, 14.0).color(ON_ACCENT) } else { RichText::new(*l).size(14.0).color(TEXT) };
                let b = egui::Button::new(text).fill(if on { ACCENT } else { Color32::TRANSPARENT }).corner_radius(255).min_size(vec2(w, 36.0));
                if ui.add(b).clicked() && !on { clicked = Some(i); }
            }
        });
    });
    clicked
}

/// Small rounded status chip.
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new().fill(bg).corner_radius(255).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
        ui.label(RichText::new(text).size(13.0).color(fg));
    });
}
