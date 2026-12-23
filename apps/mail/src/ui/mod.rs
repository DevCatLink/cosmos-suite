//! UI: theme (Windows 11 × One UI: true black, rounded cards, pills, big headers), shared widgets
//! and the top-level layout — drawer, message list and reading pane side by side on the 13.3"
//! screen, one pane at a time when the window is narrow.

pub mod accounts;
pub mod compose;
pub mod list;
pub mod nav;
pub mod reader;
pub mod settings;

use egui::{Color32, CornerRadius, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Confirm, ToastAction};

/// Colour palette, shared with the rest of Cosmos Studio (same order and names in every app; suite.json stores the name).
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
    // Windows 11 × One UI 9 (the suite default): One UI dark tokens — true black, #171717 cards,
    // #1F1F1F raised items, #2A2A2A pressed, #2E2E2E dividers — with Samsung Email's coral accent
    // (accent bg = accent at 18 % over #171717, accent text = accent lightened ~35 %).
    Palette {
        accent: Color32::from_rgb(0xFF, 0x5A, 0x4E), accent_text: Color32::from_rgb(0xFF, 0x94, 0x8C), accent_bg: Color32::from_rgb(0x40, 0x23, 0x21), on_accent: Color32::WHITE,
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
#[inline] pub fn bg(i: usize) -> Color32 { pal().bg[i] }
#[inline] pub fn line() -> Color32 { pal().line }
// One UI 9 dark text and status tokens (SUITE.md)
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
/// Flags are One UI amber, so they never read as the coral accent or as "delete".
pub const FLAG_COLOR: Color32 = WARNING;
/// Filled red for destructive primary buttons (white text stays readable).
pub const DANGER_FILL: Color32 = Color32::from_rgb(0xD9, 0x3B, 0x30);
pub const PILL: CornerRadius = CornerRadius::same(255);

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.backdrop.panel_alpha() } else { 1.0 };
    if a >= 1.0 { return c; }
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI Variable (Windows 11) → Segoe UI; Segoe Fluent Icons → Segoe MDL2 Assets. Nothing to bundle.
    let read = |f: &str| std::fs::read(format!("C:\\Windows\\Fonts\\{f}")).ok();
    if let Some(b) = read("SegUIVar.ttf").or_else(|| read("segoeui.ttf")) { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("segoeuib.ttf") { fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) { fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into()); }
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
    // popups and menus: the suite's frosted menu card — raised One UI surface, 1 px white 8 % edge,
    // 16 px radius (menus) and a soft shadow; dialogs use 26 px (see modal_frame)
    v.window_fill = MENU_FILL;
    v.window_stroke = Stroke::new(1.0, MENU_EDGE);
    v.window_corner_radius = CornerRadius::same(26);
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(2);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent_text();
    v.menu_corner_radius = CornerRadius::same(16);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(170) };
    // One UI: buttons are pills; text fields and combo boxes get a 12 px radius (a pill would look
    // odd on multi-line fields). The helpers below set PILL explicitly on every button they draw.
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.noninteractive.bg_fill = bg(2);
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = bg(4).gamma_multiply(1.2);
    v.widgets.active.weak_bg_fill = bg(4).gamma_multiply(1.2);
    v.widgets.open.weak_bg_fill = bg(4);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // One UI spacing scale (4/8/12/16/24/32)
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 40.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.slider_rail_height = 10.0;
        s.spacing.menu_margin = egui::Margin::same(8);
        s.animation_time = 0.18;
        // One UI type scale: body 15, secondary 13, page titles 28/600
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(28.0, egui::FontFamily::Name("bold".into())));
    });
}

/// Frosted menu surface (popups, context menus, the tray menu).
pub const MENU_FILL: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1E);
pub const MENU_EDGE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);

/// Segoe Fluent Icons code points, checked against Microsoft's glyph list (Segoe Fluent Icons has
/// no inbox or numbered-list glyph: those two are our own vector icons, see `paint_icon`).
pub mod ic {
    pub const ADD: &str = "\u{E710}";
    pub const ARCHIVE: &str = "\u{E7B8}"; // Package: One UI's archive box
    pub const ATTACH: &str = "\u{E723}";
    pub const BACK: &str = "\u{E72B}";
    pub const BELL: &str = "\u{EA8F}";
    pub const BOLD: &str = "\u{E8DD}";
    pub const CHECK: &str = "\u{E73E}";
    pub const CLOSE: &str = "\u{E711}";
    pub const DELETE: &str = "\u{E74D}";
    pub const DOWN: &str = "\u{E70D}";
    pub const DRAFT: &str = "\u{EC87}";
    pub const EDIT: &str = "\u{E70F}";
    pub const FLAG: &str = "\u{E7C1}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const FORWARD: &str = "\u{E72A}";
    pub const GLOBE: &str = "\u{E774}";
    /// Vector icon (Private Use code point that no font maps): drawn by `paint_icon`.
    pub const INBOX: &str = "\u{F8F0}";
    pub const INFO: &str = "\u{E946}";
    pub const ITALIC: &str = "\u{E8DB}";
    pub const KEY: &str = "\u{E8D7}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const LINK: &str = "\u{E71B}";
    pub const LIST: &str = "\u{E8FD}";
    pub const MAIL: &str = "\u{E715}";
    pub const MENU: &str = "\u{E700}";
    pub const MORE: &str = "\u{E712}";
    pub const MOVE: &str = "\u{E8DE}";
    /// Vector icon, drawn by `paint_icon`.
    pub const NUMBERED: &str = "\u{F8F1}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const OUTBOX: &str = "\u{E8F3}";
    pub const PAINT: &str = "\u{E790}";
    pub const PEN: &str = "\u{E70F}";
    pub const PEOPLE: &str = "\u{E716}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const PHOTO: &str = "\u{EB9F}";
    pub const POWER: &str = "\u{E7E8}";
    pub const MINIMIZE: &str = "\u{E921}";
    pub const QUOTE: &str = "\u{E9B1}";
    pub const READ: &str = "\u{E8C3}";
    pub const REPLY: &str = "\u{E97A}";
    pub const REPLY_ALL: &str = "\u{E8C2}";
    pub const SAVE: &str = "\u{E74E}";
    pub const SEARCH: &str = "\u{E721}";
    pub const SEND: &str = "\u{E724}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SHARE: &str = "\u{E72D}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const SPAM: &str = "\u{E783}";
    pub const STAR: &str = "\u{E734}";
    pub const SYNC: &str = "\u{E895}";
    pub const UNREAD: &str = "\u{E715}";
    pub const UP: &str = "\u{E70E}";
    pub const VIDEO: &str = "\u{E714}";
    pub const WARN: &str = "\u{E7BA}";
}

/// Draw an icon at `pos` like `Painter::text` would: a Segoe Fluent glyph, or one of our own vector
/// icons for the glyphs the font doesn't have (inbox tray, numbered list).
pub fn paint_icon(p: &egui::Painter, pos: egui::Pos2, align: egui::Align2, icon: &str, size: f32, color: Color32) -> egui::Rect {
    if icon != ic::INBOX && icon != ic::NUMBERED {
        return p.text(pos, align, icon, egui::FontId::proportional(size), color);
    }
    let r = align.anchor_size(pos, vec2(size, size));
    let s = Stroke::new((size / 12.0).max(1.1), color);
    let (x, y, w, h) = (r.left(), r.top(), r.width(), r.height());
    let at = |fx: f32, fy: f32| pos2(x + w * fx, y + h * fy);
    if icon == ic::INBOX {
        // tray: rounded box, open "slot" in the lower half
        let body = egui::Rect::from_min_max(at(0.1, 0.18), at(0.9, 0.86));
        p.rect_stroke(body, size * 0.14, s, egui::StrokeKind::Middle);
        p.add(egui::Shape::line(vec![at(0.1, 0.56), at(0.34, 0.56), at(0.4, 0.68), at(0.6, 0.68), at(0.66, 0.56), at(0.9, 0.56)], s));
    } else {
        // numbered list: 1 2 3 + three lines
        let f = egui::FontId::new(size * 0.36, egui::FontFamily::Name("bold".into()));
        for (i, n) in ["1", "2", "3"].iter().enumerate() {
            let fy = 0.2 + 0.3 * i as f32;
            p.text(at(0.16, fy), egui::Align2::CENTER_CENTER, *n, f.clone(), color);
            p.line_segment([at(0.36, fy), at(0.92, fy)], s);
        }
    }
    r
}

/// An icon-only button (square, pill-shaped hover) that also handles our vector icons.
pub fn icon_widget(ui: &mut Ui, icon: &str, size: egui::Vec2, icon_size: f32, fill: Color32, tip: &str) -> egui::Response {
    let vector = icon == ic::INBOX || icon == ic::NUMBERED;
    let text = if vector { RichText::new("") } else { RichText::new(icon).size(icon_size) };
    let resp = ui.add_sized(size, egui::Button::new(text).fill(fill).corner_radius(PILL)).on_hover_text(tip);
    if vector { paint_icon(ui.painter(), resp.rect.center(), egui::Align2::CENTER_CENTER, icon, icon_size, ui.visuals().text_color()); }
    resp
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// Pill chip: accent when on, inner-item grey when off.
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (accent(), pal().on_accent) } else { (bg(3), TEXT) };
    let t = if on { bold(label, 13.0) } else { RichText::new(label).size(13.0) };
    ui.add(egui::Button::new(t.color(col)).fill(fill).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 36.0)))
}

/// Accent pill button (primary action).
pub fn accent_pill(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(bold(label, 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}

/// Plain pill inside a floating pill bar.
pub fn bar_pill(ui: &mut Ui, label: &str, color: Color32) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(14.0).color(color)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}

/// Round command button with an icon (+ tooltip), 40 px touch target.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    icon_widget(ui, icon, vec2(40.0, 40.0), 16.0, bg(3), tip)
}

/// Frame of a floating One UI pill bar (sits on the content with a soft shadow).
pub fn floating_bar() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0x26, 0x26, 0x28, 246))
        .stroke(Stroke::new(1.0, MENU_EDGE))
        .corner_radius(PILL)
        .inner_margin(4)
        .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(128) })
}

/// One UI card (radius 26, 16 px padding).
pub fn card(app: &App) -> egui::Frame {
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(26).inner_margin(16)
}



/// Inside a menu closure: the suite's One UI menu items (40 px rows, pill hover in accent_bg with
/// accent text, no frames) — see "Context menus" in SUITE.md.
pub fn one_ui_menu(ui: &mut Ui) {
    let s = ui.style_mut();
    s.spacing.button_padding = vec2(14.0, 11.0);
    s.spacing.interact_size.y = 40.0;
    s.spacing.item_spacing.y = 2.0;
    s.spacing.menu_margin = egui::Margin::same(6);
    for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active] {
        w.corner_radius = PILL;
        w.bg_stroke = Stroke::NONE;
    }
    s.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    s.visuals.widgets.hovered.weak_bg_fill = pal().accent_bg;
    s.visuals.widgets.hovered.fg_stroke.color = accent_text();
    s.visuals.widgets.active.weak_bg_fill = pal().accent_bg;
    ui.set_min_width(230.0);
}

/// One UI switch (blue pill with a white knob).
pub fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let (r, mut resp) = ui.allocate_exact_size(vec2(46.0, 26.0), Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let p = ui.painter();
    p.rect_filled(r, PILL, if *on { accent() } else { bg(4) });
    let x = egui::lerp(r.left() + 13.0..=r.right() - 13.0, t);
    p.circle_filled(pos2(x, r.center().y), 9.5, Color32::WHITE);
    resp
}

/// Settings row: title + optional description on the left, a control on the right.
pub fn setting_row(ui: &mut Ui, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 96.0).max(160.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).size(15.0));
            if !desc.is_empty() { ui.label(RichText::new(desc).size(13.0).color(MUTED)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(12.0);
}

/// Round avatar with the sender's initial in an account-tinted colour (One UI contacts style).
pub fn avatar(ui: &mut Ui, name: &str, size: f32, selected: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    let p = ui.painter();
    if selected {
        p.circle_filled(r.center(), size / 2.0, accent());
        p.text(r.center(), egui::Align2::CENTER_CENTER, ic::CHECK, egui::FontId::proportional(size * 0.42), pal().on_accent);
    } else {
        let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
        const TINTS: [Color32; 8] = [Color32::from_rgb(0x3E, 0x91, 0xFF), Color32::from_rgb(0x8E, 0x6C, 0xFF), Color32::from_rgb(0x2E, 0xB8, 0x8A), Color32::from_rgb(0xF0, 0x8A, 0x3C),
            Color32::from_rgb(0xE0, 0x5A, 0x7A), Color32::from_rgb(0x3C, 0xB4, 0xD8), Color32::from_rgb(0xC9, 0xA2, 0x27), Color32::from_rgb(0x6F, 0x8F, 0xA8)];
        let c = TINTS[(h % 8) as usize];
        p.circle_filled(r.center(), size / 2.0, c.gamma_multiply(0.28));
        let initial: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
        p.text(r.center(), egui::Align2::CENTER_CENTER, initial, egui::FontId::new(size * 0.42, egui::FontFamily::Name("bold".into())), c.gamma_multiply(1.4));
    }
    resp
}

/// Small rounded chip used for statuses ("Using phone data", "Offline").
pub fn status_chip(ui: &mut Ui, icon: &str, text: &str, fill: Color32, color: Color32) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(format!("{icon}  {text}")).size(13.0).color(color)).fill(fill).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 28.0)))
}

pub fn heading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(bold(t, 28.0));
    if !sub.is_empty() { ui.add(egui::Label::new(RichText::new(sub).color(MUTED).size(13.0)).wrap()); }
    ui.add_space(16.0);
}

/// Draw everything for one frame.
pub fn draw(ui: &mut Ui, app: &mut App) {
    crate::shortcuts::handle(ui.ctx(), app);
    // first start: one calm full-window "Add your e-mail" screen instead of empty panes
    if app.s.accounts.is_empty() {
        welcome(ui, app);
        settings::window(ui.ctx(), app);
        dialogs(ui.ctx(), app);
        toast(ui.ctx(), app);
        if app.perf_hud { hud(ui.ctx(), app); }
        return;
    }
    if app.list_dirty { app.reload_list(); }
    let width = ui.available_width();
    app.narrow = width < 900.0;
    // the folder drawer sits beside the list only when there's room for full labels; otherwise it
    // opens over the list from the menu button (never an icon rail with cut-off labels)
    app.drawer_docked = width >= 1180.0;
    let fill = glass(bg(1), app);
    if app.narrow {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 10))).show(ui, |ui| {
            if app.compose.is_some() { compose::ui(ui, app); }
            else if app.open.is_some() { reader::ui(ui, app); }
            else { list::ui(ui, app); }
        });
        drawer_overlay(ui, app);
    } else {
        if app.drawer_docked {
            egui::Panel::left("nav").exact_size(248.0).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 10, right: 6, top: 12, bottom: 12 }))
                .show(ui, |ui| nav::ui(ui, app));
        }
        let lw = app.s.list_width.clamp(320.0, (width * 0.45).clamp(340.0, 560.0));
        let resp = egui::Panel::left("list").default_size(lw).size_range(320.0..=(width * 0.5).clamp(340.0, 560.0)).resizable(true).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 6, right: 8, top: 12, bottom: 0 }))
            .show(ui, |ui| list::ui(ui, app));
        let w = resp.response.rect.width();
        if (w - app.s.list_width).abs() > 4.0 && !ui.ctx().input(|i| i.pointer.any_down()) { app.s.list_width = w; app.save_settings(); }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 6, right: 14, top: 12, bottom: 12 })).show(ui, |ui| {
            // reading/writing column capped at ~780 px and centred: never stretched across 1920 px
            let avail = ui.available_rect_before_wrap();
            let col = egui::Rect::from_min_size(egui::pos2(avail.center().x - avail.width().min(780.0) / 2.0, avail.top()), vec2(avail.width().min(780.0), avail.height()));
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(col));
            let ui = &mut ui;
            if app.compose.is_some() { compose::ui(ui, app); }
            else if app.open.is_some() { reader::ui(ui, app); }
            else { empty_state(ui, app); }
        });
        if !app.drawer_docked { drawer_overlay(ui, app); }
    }
    settings::window(ui.ctx(), app);
    dialogs(ui.ctx(), app);
    move_dialog(ui.ctx(), app);
    if let Some(c) = &mut app.compose {
        if let Some(p) = &mut c.picker {
            if let Some(paths) = p.show(ui.ctx()) {
                c.picker = None;
                for path in paths { c.attach_path(path); }
            }
        }
    }
    tray_menu(ui.ctx(), app);
    toast(ui.ctx(), app);
    if app.perf_hud { hud(ui.ctx(), app); }
}

/// The tray icon's menu, drawn as our own One UI menu near the clock corner of the window.
fn tray_menu(ctx: &egui::Context, app: &mut App) {
    if !app.tray_menu { return; }
    let screen = ctx.content_rect();
    let mut pick = None;
    let r = egui::Area::new(egui::Id::unique("tray_menu")).order(egui::Order::Foreground).fixed_pos(screen.right_bottom() - vec2(16.0, 16.0)).pivot(egui::Align2::RIGHT_BOTTOM).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            one_ui_menu(ui);
            ui.with_layout(egui::Layout::top_down_justified(egui::Align::LEFT), |ui| for (icon, label, id) in [(ic::PEN, "New message", 0), (ic::SYNC, "Check for mail now", 1), (ic::MINIMIZE, "Hide", 2), (ic::POWER, "Quit Cosmos Mail", 3)] {
                let text = if id == 3 { RichText::new(format!("{icon}   {label}")).color(DANGER) } else { RichText::new(format!("{icon}   {label}")) };
                if ui.add(egui::Button::new(text).min_size(vec2(240.0, 40.0))).clicked() { pick = Some(id); }
            });
        });
    });
    if r.response.clicked_elsewhere() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) { app.tray_menu = false; }
    match pick {
        Some(0) => { app.tray_menu = false; list::nav_open_new(app); }
        Some(1) => { app.tray_menu = false; app.sync_now(); }
        Some(2) => { app.tray_menu = false; app.hide_request = true; }
        Some(3) => app.quit = true,
        _ => {}
    }
}

/// The folder drawer over the content (narrow and medium windows); tapping outside closes it.
fn drawer_overlay(ui: &mut Ui, app: &mut App) {
    if !app.drawer { return; }
    let screen = ui.ctx().content_rect();
    let dim = egui::Area::new(egui::Id::unique("drawer_dim")).order(egui::Order::Middle).fixed_pos(screen.min).show(ui.ctx(), |ui| {
        let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(120));
        resp.clicked()
    });
    if dim.inner { app.drawer = false; return; }
    egui::Area::new(egui::Id::unique("drawer")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ui.ctx(), |ui| {
        egui::Frame::new().fill(bg(1)).corner_radius(egui::CornerRadius { ne: 26, se: 26, nw: 0, sw: 0 }).inner_margin(12)
            .shadow(egui::epaint::Shadow { offset: [8, 0], blur: 30, spread: 0, color: Color32::from_black_alpha(160) }).show(ui, |ui| {
                ui.set_width(280.0);
                ui.set_min_height(screen.height() - 24.0);
                nav::ui(ui, app);
            });
    });
}

/// First start (no account yet): the app is just this — logo, "Add your e-mail" and the provider
/// grid, then the sign-in form, in a centred column. The add-account form lives in the settings
/// state, so the same code serves Settings → Accounts → Add account.
fn welcome(ui: &mut Ui, app: &mut App) {
    if app.settings.is_none() { app.settings = Some(settings::SettingsState::add_account()); }
    let hosting = app.settings.as_ref().is_some_and(|s| s.add.is_some());
    let fill = glass(bg(1), app);
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(16, 0))).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("welcome").auto_shrink([false, false]).show(ui, |ui| {
            let avail = ui.available_width();
            let w = avail.min(600.0);
            let top = (ui.available_height() * 0.08).clamp(24.0, 72.0);
            ui.add_space(top);
            ui.horizontal(|ui| {
                ui.add_space(((avail - w) / 2.0).max(0.0));
                ui.vertical(|ui| {
                    ui.set_width(w);
                    let (r, _) = ui.allocate_exact_size(vec2(w, 72.0), Sense::hover());
                    ui.painter().circle_filled(pos2(r.left() + 36.0, r.center().y), 36.0, accent());
                    ui.painter().text(pos2(r.left() + 36.0, r.center().y), egui::Align2::CENTER_CENTER, ic::MAIL, egui::FontId::proportional(30.0), pal().on_accent);
                    ui.add_space(16.0);
                    if hosting { accounts::add_form(ui, app); }
                    else { heading(ui, "Add your e-mail", "Finish in Settings, then come back here."); }
                    ui.add_space(32.0);
                });
            });
        });
    });
}

/// Reading pane with nothing open: a calm centred hint, no empty box.
fn empty_state(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().show(ui, |ui| {
        let r = ui.available_rect_before_wrap();
        ui.allocate_rect(r, Sense::hover());
        let c = r.center();
        let p = ui.painter();
        p.circle_filled(c - vec2(0.0, 40.0), 40.0, bg(2));
        p.text(c - vec2(0.0, 40.0), egui::Align2::CENTER_CENTER, ic::MAIL, egui::FontId::proportional(32.0), MUTED);
        let (title, sub) = if app.rows.is_empty() { ("All caught up", "Nothing here right now.") }
            else { ("Select a message", "Pick a conversation from the list to read it here.") };
        p.text(c + vec2(0.0, 28.0), egui::Align2::CENTER_CENTER, title, egui::FontId::new(22.0, egui::FontFamily::Name("bold".into())), TEXT);
        p.text(c + vec2(0.0, 56.0), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(14.0), MUTED);
    });
}

fn modal_frame() -> egui::Frame {
    egui::Frame::new().fill(MENU_FILL).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, MENU_EDGE))
        .shadow(egui::epaint::Shadow { offset: [0, 12], blur: 36, spread: 0, color: Color32::from_black_alpha(160) })
}

fn dialogs(ctx: &egui::Context, app: &mut App) {
    let Some(c) = &app.confirm else { return };
    let (title, text, button) = match c {
        Confirm::DeleteForever(v) => ("Delete forever?".to_string(), format!("{} message{} will be removed from the server. This can't be undone.", v.len(), if v.len() == 1 { "" } else { "s" }), "Delete forever"),
        Confirm::RemoveAccount(id) => ("Remove account?".to_string(), format!("{} will be removed from Cosmos Mail with its downloaded mail and saved sign-in. Nothing is deleted on the server.", app.account(id).map(|a| a.label()).unwrap_or_default()), "Remove"),
        Confirm::EmptyFolder(id) => ("Empty folder?".to_string(), format!("Every message in {} will be deleted forever.", app.folder(*id).map(crate::app::folder_label).unwrap_or_default()), "Empty"),
    };
    let mut result = None;
    let m = egui::Modal::new(egui::Id::unique("confirm")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(bold(&title, 20.0));
        ui.add_space(8.0);
        ui.label(RichText::new(text).color(MUTED));
        ui.add_space(24.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let del = egui::Button::new(bold(button, 14.0).color(Color32::WHITE)).fill(DANGER_FILL).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 40.0));
                if ui.add(del).clicked() { result = Some(true); }
                if ui.add(egui::Button::new("Cancel").fill(bg(3)).corner_radius(PILL).min_size(vec2(100.0, 40.0))).clicked() { result = Some(false); }
            });
        });
    });
    if m.should_close() { result = Some(false); }
    match result {
        Some(true) => match app.confirm.take() {
            Some(Confirm::DeleteForever(v)) => app.delete_forever(v),
            Some(Confirm::RemoveAccount(id)) => settings::remove_account(app, &id),
            Some(Confirm::EmptyFolder(id)) => {
                let msgs: Vec<_> = app.db.list(crate::mail::store::Scope::Folder(id), false, false, 100_000);
                app.delete_forever(msgs);
            }
            None => {}
        },
        Some(false) => app.confirm = None,
        None => {}
    }
}

/// "Move to…" folder chooser for the messages in `app.move_ids`.
fn move_dialog(ctx: &egui::Context, app: &mut App) {
    let Some(msgs) = &app.move_ids else { return };
    let account = msgs.first().map(|m| m.account.clone()).unwrap_or_default();
    let from: std::collections::HashSet<i64> = msgs.iter().map(|m| m.folder).collect();
    let folders: Vec<crate::mail::store::FolderRow> = app.folders.iter().filter(|f| f.account == account && !f.noselect && !from.contains(&f.id) && f.role != "all").cloned().collect();
    let mut pick = None;
    let mut close = false;
    let m = egui::Modal::new(egui::Id::unique("move")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(bold("Move to", 20.0));
        if app.s.accounts.len() > 1 { ui.label(RichText::new(app.account(&account).map(|a| a.label()).unwrap_or_default()).color(MUTED).size(12.5)); }
        ui.add_space(10.0);
        egui::ScrollArea::vertical().id_salt("move_to").max_height(420.0).show(ui, |ui| {
            for f in &folders {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, PILL, pal().accent_bg); }
                let col = if resp.hovered() { accent_text() } else { TEXT };
                let x = r.left() + 16.0 + 16.0 * f.depth().min(4) as f32;
                paint_icon(ui.painter(), pos2(x, r.center().y), egui::Align2::LEFT_CENTER, nav::folder_icon(&f.role), 16.0, if resp.hovered() { accent_text() } else { MUTED });
                ui.painter().text(pos2(x + 30.0, r.center().y), egui::Align2::LEFT_CENTER, crate::app::folder_label(f), egui::FontId::proportional(15.0), col);
                if resp.clicked() { pick = Some(f.clone()); }
            }
        });
        ui.add_space(16.0);
        if ui.add(egui::Button::new("Cancel").fill(bg(3)).corner_radius(PILL).min_size(vec2(100.0, 40.0))).clicked() { close = true; }
    });
    if let Some(f) = pick {
        let msgs = app.move_ids.take().unwrap_or_default();
        app.move_to(msgs, &f);
    } else if close || m.should_close() { app.move_ids = None; }
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some(t) = &app.toast else { return };
    let life = if t.action.is_some() { 6.0 } else { 4.0 };
    let age = t.at.elapsed().as_secs_f32();
    if age > life { app.toast = None; return; }
    let alpha = ((life - age) / 0.3).clamp(0.0, 1.0);
    let screen = ctx.content_rect();
    let mut act = false;
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip)
        .fixed_pos(pos2(screen.center().x, screen.bottom() - 28.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            ui.set_opacity(alpha);
            floating_bar().inner_margin(egui::Margin { left: 20, right: 8, top: 8, bottom: 8 }).show(ui, |ui| {
                ui.set_max_width(640.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(t.text.as_str()).size(13.5).color(TEXT));
                    if let Some((label, _)) = &t.action {
                        ui.add_space(8.0);
                        if ui.add(egui::Button::new(bold(label, 13.5).color(accent_text())).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 32.0))).clicked() { act = true; }
                    } else { ui.add_space(12.0); }
                });
            });
        });
    if act {
        if let Some(Some((_, a))) = app.toast.take().map(|t| t.action) {
            match a {
                ToastAction::Undo { ops, ids } => app.undo(ops, ids),
                ToastAction::Reveal(p) => crate::sys::reveal(&p),
                ToastAction::Outbox => if app.close_compose() { app.show_outbox = true; app.open = None; }
            }
        }
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(if life - age < 0.4 { 30 } else { 500 }));
}

fn hud(ctx: &egui::Context, app: &App) {
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("hud")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos2(screen.right() - 12.0, screen.top() + 8.0)).pivot(egui::Align2::RIGHT_TOP).show(ctx, |ui| {
        egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(10).inner_margin(8).show(ui, |ui| {
            ui.label(RichText::new(format!("frame {:.1} ms · list {:.1} ms · {:.0} MB · {} rows", app.hud.0, app.hud.1, app.hud.2, app.rows.len())).monospace().size(11.0).color(TEXT));
        });
    });
}
