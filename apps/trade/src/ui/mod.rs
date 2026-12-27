//! Look and layout: Windows 11 × One UI (true black, rounded cards, pills). Side bar on the left, the
//! page in the middle; one column with tabs at the bottom when the window is narrow.

pub mod chart;
pub mod markets;
pub mod orders;
pub mod portfolio;
pub mod race;
pub mod settings;
pub mod symbol;
pub mod welcome;

use egui::{Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Page};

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
    // #1F1F1F raised items, #2A2A2A pressed, #2E2E2E dividers — with a teal accent of our own
    // (accent bg = accent at 18 % over #171717, accent text = accent lightened).
    Palette {
        accent: Color32::from_rgb(0x2E, 0xC4, 0xD6), accent_text: Color32::from_rgb(0x8A, 0xE3, 0xEE), accent_bg: Color32::from_rgb(0x12, 0x33, 0x38), on_accent: Color32::from_rgb(0x04, 0x1B, 0x1F),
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
/// Gain and loss, checked for colour-blind people on #171717. Never alone: a sign or an arrow is always with it.
pub const UP: Color32 = Color32::from_rgb(0x2D, 0xB8, 0x8A);
pub const DOWN: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const PILL: CornerRadius = CornerRadius::same(255);

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.backdrop.panel_alpha() } else { 1.0 };
    if a >= 1.0 { return c; }
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn apply_theme(ctx: &egui::Context) {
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

/// Segoe Fluent Icons code points (Microsoft's glyph list).
pub mod ic {
    pub const BACK: &str = "\u{E72B}";
    pub const CLOSE: &str = "\u{E711}";
    pub const HOME: &str = "\u{E80F}";
    pub const INFO: &str = "\u{E946}";
    pub const FLAG: &str = "\u{E7C1}";
    pub const LIST: &str = "\u{E9D5}";
    pub const MARKET: &str = "\u{E9D2}";
    pub const SEARCH: &str = "\u{E721}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const STAR: &str = "\u{E734}";
    pub const STAR_ON: &str = "\u{E735}";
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

/// One UI switch (accent pill with a white knob).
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

pub fn modal_frame() -> egui::Frame {
    egui::Frame::new().fill(MENU_FILL).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, MENU_EDGE))
        .shadow(egui::epaint::Shadow { offset: [0, 12], blur: 36, spread: 0, color: Color32::from_black_alpha(160) })
}

pub fn bold_font(size: f32) -> FontId { FontId::new(size, egui::FontFamily::Name("bold".into())) }

/// One line of text that ends in "…" when it doesn't fit. Returns where it is and whether it was cut.
pub fn line_text(p: &egui::Painter, at: egui::Pos2, width: f32, text: &str, font: FontId, color: Color32) -> (Rect, bool) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(0.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let g = p.layout_job(job);
    let r = egui::Align2::LEFT_CENTER.anchor_size(at, g.size());
    let cut = g.elided;
    p.galley(r.min, g, color);
    (r, cut)
}

/// A round button with an icon and no background until the pointer is over it.
pub fn round(ui: &mut Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug, icon: &str, size: f32, color: Color32, tip: &str) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, PILL, bg(4)); }
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(size), color);
    focus_ring(ui, &resp, r);
    resp.on_hover_text(tip)
}

pub fn focus_ring(ui: &Ui, resp: &egui::Response, r: Rect) {
    if resp.has_focus() { ui.painter().rect_stroke(r, PILL, Stroke::new(2.0, accent_text()), egui::StrokeKind::Outside); }
}

pub fn center_note(ui: &mut Ui, icon: &str, title: &str, sub: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(64.0);
        ui.label(RichText::new(icon).size(36.0).color(MUTED));
        ui.add_space(8.0);
        ui.label(bold(title, 20.0));
        if !sub.is_empty() { ui.label(RichText::new(sub).size(14.0).color(MUTED)); }
    });
}


// ---------------------------------------------------------------- pieces of this app

/// Colour of a gain or loss.
pub fn tone(v: f64) -> Color32 { if v > 0.0 { UP } else if v < 0.0 { DOWN } else { MUTED } }

/// A small triangle that points up or down (drawn, because the fonts' arrows differ), then the text in the text
/// colour. `at`: where the text ends or begins, by `align`.
pub fn change(p: &egui::Painter, at: egui::Pos2, align: egui::Align, v: f64, text: &str, size: f32) -> Rect {
    let g = p.layout_no_wrap(text.into(), FontId::proportional(size), TEXT);
    let tri = if v == 0.0 { 0.0 } else { size * 0.95 };
    let w = g.size().x + tri;
    let left = if align == egui::Align::Max { at.x - w } else { at.x };
    if v != 0.0 {
        let (c, h) = (pos2(left + size * 0.32, at.y), size * 0.27);
        let up = if v > 0.0 { -1.0 } else { 1.0 };
        p.add(egui::Shape::convex_polygon(vec![pos2(c.x - h, c.y - up * h * 0.8), pos2(c.x + h, c.y - up * h * 0.8), pos2(c.x, c.y + up * h * 0.8)], tone(v), Stroke::NONE));
    }
    let r = Rect::from_min_size(pos2(left + tri, at.y - g.size().y / 2.0), g.size());
    p.galley(r.min, g, TEXT);
    r
}
/// The same as a widget in a row.
pub fn change_label(ui: &mut Ui, v: f64, text: &str, size: f32) {
    let w = ui.painter().layout_no_wrap(text.into(), FontId::proportional(size), TEXT).size().x + if v == 0.0 { 0.0 } else { size * 0.95 };
    let (r, _) = ui.allocate_exact_size(vec2(w, size * 1.4), Sense::hover());
    change(ui.painter(), r.left_center(), egui::Align::Min, v, text, size);
}

pub fn grey_pill(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(14.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}
/// The one main button of a form, as wide as the form.
pub fn wide_button(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), if on { Sense::click() } else { Sense::hover() });
    ui.painter().rect_filled(r, PILL, if !on { bg(3) } else if resp.hovered() { accent().lerp_to_gamma(Color32::WHITE, 0.12) } else { accent() });
    let g = { let mut j = egui::text::LayoutJob::simple_singleline(label.into(), bold_font(15.0), if on { pal().on_accent } else { MUTED }); j.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 32.0); ui.painter().layout_job(j) };
    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT);
    focus_ring(ui, &resp, r);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, label));
    resp
}
pub fn note(ui: &mut Ui, text: &str) { ui.add(egui::Label::new(RichText::new(text).size(13.0).color(MUTED)).wrap()); }

/// A card for one text, with an info sign in front.
pub fn hint(ui: &mut Ui, app: &App, text: &str) {
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| { ui.label(RichText::new(ic::INFO).size(15.0).color(accent_text())); ui.add(egui::Label::new(RichText::new(text).size(13.0)).wrap()); });
    });
}

/// A page: scrolls, is centred, and doesn't get wider than `max`.
pub fn page(ui: &mut Ui, id: &str, max: f32, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        let avail = ui.available_width();
        let w = (avail - if avail < 700.0 { 24.0 } else { 48.0 }).min(max);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space((avail - w) / 2.0);
            ui.vertical(|ui| { ui.set_width(w); ui.spacing_mut().item_spacing = vec2(8.0, 8.0); ui.add_space(20.0); add(ui); ui.add_space(24.0); });
        });
    });
}

/// Round sign with the first letters of a symbol.
pub fn badge(p: &egui::Painter, c: egui::Pos2, r: f32, sym: &str) {
    p.circle_filled(c, r, pal().accent_bg);
    let s: String = sym.split('/').next().unwrap_or(sym).chars().take(4).collect::<String>().trim_end_matches('.').to_string();
    let size = r * match s.len() { 0..=2 => 0.8, 3 => 0.68, _ => 0.5 };
    p.text(c, egui::Align2::CENTER_CENTER, s, bold_font(size), accent_text());
}

/// A thin line without axes: the shape of the day.
pub fn spark(p: &egui::Painter, r: Rect, v: &[f64], up: bool) {
    if v.len() < 2 { return; }
    let (lo, hi) = v.iter().fold((f64::MAX, f64::MIN), |a, x| (a.0.min(*x), a.1.max(*x)));
    let span = (hi - lo).max(hi.abs() * 1e-4).max(1e-9);
    let pts = v.iter().enumerate().map(|(i, x)| pos2(r.left() + r.width() * i as f32 / (v.len() - 1) as f32, r.bottom() - ((x - lo) / span) as f32 * r.height())).collect();
    p.add(egui::Shape::line(pts, Stroke::new(1.5, if up { UP } else { DOWN })));
}

const NAV: [(&str, &str, Page); 5] = [(ic::HOME, "Portfolio", Page::Portfolio), (ic::MARKET, "Markets", Page::Markets), (ic::LIST, "Orders", Page::Orders), (ic::FLAG, "Race", Page::Race), (ic::SETTINGS, "Settings", Page::Settings)];

/// Below this width: one column, tabs at the bottom.
pub const NARROW: f32 = 760.0;

/// Draw everything for one frame.
pub fn draw(ui: &mut Ui, app: &mut App) {
    let fill = glass(bg(1), app);
    if !app.s.welcomed { egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| welcome::draw(ui, app)); return; }
    keys(ui.ctx(), app);
    let narrow = ui.available_width() < NARROW;
    if narrow {
        egui::Panel::bottom("tabs").exact_size(60.0).show_separator_line(false).frame(egui::Frame::new().fill(fill)).show(ui, |ui| tabs(ui, app));
        egui::Panel::top("book").exact_size(56.0).show_separator_line(false).frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 8))).show(ui, |ui| books(ui, app));
    } else {
        egui::Panel::left("nav").exact_size(232.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 4, top: 12, bottom: 12 })).show(ui, |ui| side(ui, app));
    }
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| match app.page.clone() {
        Page::Portfolio => portfolio::draw(ui, app),
        Page::Markets => markets::draw(ui, app),
        Page::Symbol(s, c) => symbol::draw(ui, app, &s, c),
        Page::Orders => orders::draw(ui, app),
        Page::Race => race::draw(ui, app),
        Page::Settings => settings::draw(ui, app),
    });
    settings::reset_dialog(ui.ctx(), app);
    race::stop_dialog(ui.ctx(), app);
    toast(ui.ctx(), app, if narrow { 76.0 } else { 28.0 });
}

fn on_page(app: &App, p: &Page) -> bool { app.page == *p || (*p == Page::Markets && matches!(app.page, Page::Symbol(..))) }

/// The two books side by side: real prices, practice market.
fn books(ui: &mut Ui, app: &mut App) {
    use crate::app::Mode;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(360.0), 40.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(2));
    let w = r.width() / 2.0;
    for (i, (label, m, tip)) in [("Real prices", Mode::Real, "Play money, with prices from the real markets"), ("Practice", Mode::Practice, "Play money in a made-up market that never closes")].into_iter().enumerate() {
        let c = Rect::from_min_size(r.min + vec2(w * i as f32, 0.0), vec2(w, r.height())).shrink(3.0);
        let resp = ui.interact(c, ui.scope_id().with(label), Sense::click());
        let on = app.s.mode == m;
        if on || resp.hovered() { ui.painter().rect_filled(c, PILL, if on { pal().accent_bg } else { bg(3) }); }
        ui.painter().text(c.center(), egui::Align2::CENTER_CENTER, label, if on { bold_font(13.0) } else { FontId::proportional(13.0) }, if on { accent_text() } else { MUTED });
        focus_ring(ui, &resp, c);
        if resp.on_hover_text(tip).clicked() { app.set_mode(m); }
    }
}

fn nav_row(ui: &mut Ui, icon: &str, label: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click());
    if on || resp.hovered() { ui.painter().rect_filled(r, PILL, if on { pal().accent_bg } else { bg(3) }); }
    let c = if on { accent_text() } else { TEXT };
    ui.painter().text(pos2(r.left() + 26.0, r.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(17.0), if on { c } else { MUTED });
    line_text(ui.painter(), pos2(r.left() + 48.0, r.center().y), r.width() - 60.0, label, FontId::proportional(15.0), c);
    focus_ring(ui, &resp, r);
    resp
}

fn side(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing.y = 4.0;
    books(ui, app);
    ui.add_space(12.0);
    for (icon, label, page) in &NAV[..4] { if nav_row(ui, icon, label, on_page(app, page)).clicked() { app.go(page.clone()); } }
    ui.add_space((ui.available_height() - 92.0).max(0.0));
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let real = app.s.mode == crate::app::Mode::Real;
    let (dot, text) = if !real { (accent(), "Made-up prices".to_string()) } else { exchange(app) };
    ui.painter().circle_filled(pos2(r.left() + 26.0, r.center().y), 4.0, dot);
    line_text(ui.painter(), pos2(r.left() + 48.0, r.center().y), r.width() - 52.0, &text, FontId::proportional(13.0), MUTED);
    if app.upd.chip(ui) { app.quit = true; }
    if nav_row(ui, ic::SETTINGS, "Settings", app.page == Page::Settings).clicked() { app.go(Page::Settings); }
}

/// Whether the US exchanges are open, in this PC's time.
pub fn exchange(app: &App) -> (Color32, String) { trading(app, cosmos_trade_core::Class::Stock) }
/// The same for any market that closes.
pub fn trading(app: &App, class: cosmos_trade_core::Class) -> (Color32, String) {
    let now = crate::sys::now();
    let who = if class == cosmos_trade_core::Class::Metal { "Gold" } else { "US" };
    match class.next(now, &app.hours) {
        Some(s) if s.open <= now => (UP, format!("{who} open until {}", crate::sys::clock(s.close))),
        Some(s) => (MUTED, format!("{who} opens {}", crate::sys::moment(s.open))),
        None => (MUTED, format!("{who} closed")),
    }
}

fn tabs(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let w = r.width() / NAV.len() as f32;
    for (i, (icon, label, page)) in NAV.into_iter().enumerate() {
        let c = Rect::from_min_size(pos2(r.left() + w * i as f32, r.top()), vec2(w, r.height()));
        let resp = ui.interact(c, ui.scope_id().with(label), Sense::click());
        let col = if on_page(app, &page) { accent_text() } else { MUTED };
        ui.painter().text(c.center() - vec2(0.0, 9.0), egui::Align2::CENTER_CENTER, icon, FontId::proportional(18.0), col);
        ui.painter().text(c.center() + vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(12.0), col);
        if resp.clicked() { app.go(page); }
    }
}

fn toast(ctx: &egui::Context, app: &mut App, above: f32) {
    let Some(t) = &app.toast else { return };
    let left = crate::app::TOAST.as_secs_f32() - t.at.elapsed().as_secs_f32();
    if left <= 0.0 { app.toast = None; return; }
    let s = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos2(s.center().x, s.bottom() - above)).pivot(egui::Align2::CENTER_BOTTOM).show(ctx, |ui| {
        ui.set_opacity((left / 0.3).clamp(0.0, 1.0));
        floating_bar().corner_radius(24).inner_margin(egui::Margin::symmetric(20, 12)).show(ui, |ui| { ui.set_max_width((s.width() - 80.0).min(560.0)); ui.label(RichText::new(&t.text).size(14.0)); });
    });
    ctx.request_repaint_after(std::time::Duration::from_secs_f32(if left < 0.35 { 0.03 } else { left - 0.3 }));
}

fn keys(ctx: &egui::Context, app: &mut App) {
    use egui::{Key, Modifiers};
    let press = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if app.ask_reset.is_some() || app.race.ask_stop { return; }
    if press(Modifiers::ALT, Key::ArrowLeft) { app.go_back(); }
    if press(Modifiers::COMMAND, Key::F) { app.go(Page::Markets); app.focus_search = true; }
    for (k, p) in [(Key::Num1, Page::Portfolio), (Key::Num2, Page::Markets), (Key::Num3, Page::Orders), (Key::Num4, Page::Race)] { if press(Modifiers::COMMAND, k) { app.go(p); } }
    if ctx.memory(|m| m.focused().is_none()) && press(Modifiers::NONE, Key::Escape) && matches!(app.page, Page::Symbol(..)) { app.go_back(); }
}
