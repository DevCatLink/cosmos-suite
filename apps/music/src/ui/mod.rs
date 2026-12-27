//! Look and layout: Windows 11 × One UI (true black, rounded cards, pills). Side bar on the left, the
//! page in the middle, the player bar below; one column with a bottom bar when the window is narrow.

pub mod bar;
pub mod menu;
pub mod pages;
pub mod settings;
pub mod songs;
pub mod welcome;

use egui::{Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Page};
use crate::model::Covers;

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
    // #1F1F1F raised items, #2A2A2A pressed, #2E2E2E dividers — with an orchid accent of our own (never Spotify's green)
    // (accent bg = accent at 18 % over #171717, accent text = accent lightened ~35 %).
    Palette {
        accent: Color32::from_rgb(0xE0, 0x5C, 0xC8), accent_text: Color32::from_rgb(0xEB, 0x95, 0xDB), accent_bg: Color32::from_rgb(0x3B, 0x23, 0x37), on_accent: Color32::WHITE,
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
    pub const ADD: &str = "\u{E710}";
    pub const BACK: &str = "\u{E72B}";
    pub const CHECK: &str = "\u{E73E}";
    pub const CLOSE: &str = "\u{E711}";
    pub const COPY: &str = "\u{E8C8}";
    pub const DELETE: &str = "\u{E74D}";
    pub const DEVICES: &str = "\u{E772}";
    pub const DOWN: &str = "\u{E70D}";
    pub const HOME: &str = "\u{E80F}";
    pub const INFO: &str = "\u{E946}";
    pub const LIBRARY: &str = "\u{E8F1}";
    pub const MORE: &str = "\u{E712}";
    pub const MUTE: &str = "\u{E74F}";
    pub const NEXT: &str = "\u{E893}";
    pub const NOTE: &str = "\u{E8D6}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PC: &str = "\u{E7F8}";
    pub const PEOPLE: &str = "\u{E77B}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const PLAY: &str = "\u{E768}";
    pub const PREV: &str = "\u{E892}";
    pub const QUEUE: &str = "\u{E90B}";
    pub const REPEAT: &str = "\u{E8EE}";
    pub const REPEAT_ONE: &str = "\u{E8ED}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const SEARCH: &str = "\u{E721}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SHUFFLE: &str = "\u{E8B1}";
    pub const SPEAKER: &str = "\u{E7F5}";
    pub const TV: &str = "\u{E7F4}";
    pub const TIMER: &str = "\u{E823}";
    pub const VOLUME: &str = "\u{E767}";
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

/// Accent circle with play or pause.
pub fn play_circle(ui: &mut Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug, icon: &str) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    let k = if resp.hovered() { 1.04 } else { 1.0 };
    ui.painter().circle_filled(r.center(), r.width() / 2.0 * k, accent());
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(r.width() * 0.4), pal().on_accent);
    focus_ring(ui, &resp, r);
    resp
}

pub fn focus_ring(ui: &Ui, resp: &egui::Response, r: Rect) {
    if resp.has_focus() { ui.painter().rect_stroke(r, PILL, Stroke::new(2.0, accent_text()), egui::StrokeKind::Outside); }
}

/// A cover as Spotify asks for it: complete, unchanged, nothing on top, corners 4 px (small) or 8 px (large).
pub fn cover(ui: &Ui, app: &mut App, r: Rect, covers: &Covers, fallback: &str) -> Option<Color32> {
    let radius = CornerRadius::same(if r.width() < 100.0 { 4 } else { 8 });
    let got = covers.pick(r.width() * ui.ctx().pixels_per_point()).map(str::to_string).and_then(|u| app.images.get(&u));
    match got {
        Some((tex, color)) => {
            let shape = egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(tex, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
            ui.painter().add(shape);
            Some(color)
        }
        None => {
            ui.painter().rect_filled(r, radius, bg(3));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, fallback, FontId::proportional(r.width() * 0.32), MUTED);
            None
        }
    }
}

const MARK: &str = "spotify_mark";

/// The graphics device is new: the mark is sent again when it's drawn next.
pub fn drop_textures(ctx: &egui::Context) { ctx.data_mut(|d| d.remove::<egui::TextureHandle>(egui::Id::unique(MARK))); }

/// Spotify's mark (white). Its rules ask for it next to their content; smallest size 21 px.
pub fn spotify_mark(ui: &Ui, r: Rect) {
    let id = egui::Id::unique(MARK);
    let tex = ui.ctx().data(|d| d.get_temp::<egui::TextureHandle>(id)).unwrap_or_else(|| {
        let px: Vec<u8> = include_bytes!("../../assets/spotify_mark_64.a8").iter().flat_map(|a| [*a; 4]).collect();
        let t = ui.ctx().load_texture(MARK, egui::ColorImage::from_rgba_premultiplied([64, 64], &px), egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, t.clone()));
        t
    });
    ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// "Open Spotify" pill with the mark: the link back that belongs to every page with Spotify's content.
pub fn open_spotify(ui: &mut Ui, uri: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(152.0, 44.0), Sense::click());
    ui.painter().rect_filled(r, PILL, if resp.hovered() { bg(4) } else { bg(3) });
    spotify_mark(ui, Rect::from_center_size(pos2(r.left() + 24.0, r.center().y), vec2(22.0, 22.0)));
    ui.painter().text(pos2(r.left() + 44.0, r.center().y), egui::Align2::LEFT_CENTER, "Open Spotify", FontId::proportional(14.0), TEXT);
    focus_ring(ui, &resp, r);
    if resp.on_hover_text("Show this in Spotify").clicked() { crate::sys::open_uri(&crate::model::web_link(uri)); }
}

/// Dark-to-black background in the cover's colour behind a page's title.
pub fn tint_top(ui: &Ui, r: Rect, c: Color32) {
    let top = c.gamma_multiply(0.55);
    let mut m = egui::Mesh::default();
    for (p, col) in [(r.left_top(), top), (r.right_top(), top), (r.right_bottom(), Color32::TRANSPARENT), (r.left_bottom(), Color32::TRANSPARENT)] { m.colored_vertex(p, col); }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(m));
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

const NAV: [(&str, &str, Page); 3] = [(ic::HOME, "Home", Page::Home), (ic::SEARCH, "Search", Page::Search), (ic::LIBRARY, "Library", Page::Library)];

/// Below this width: one column, tabs at the bottom.
pub const NARROW: f32 = 760.0;

/// Draw everything for one frame.
pub fn draw(ui: &mut Ui, app: &mut App) {
    if !app.api.signed_in() { welcome::draw(ui, app); toast(ui.ctx(), app, 28.0); return; }
    keys(ui.ctx(), app);
    let fill = glass(bg(1), app);
    let width = ui.available_width();
    let narrow = width < NARROW;
    if narrow {
        egui::Panel::bottom("tabs").exact_size(60.0).show_separator_line(false).frame(egui::Frame::new().fill(fill)).show(ui, |ui| tabs(ui, app));
    }
    // the large view has all controls itself
    if !(narrow && app.now_open) {
        egui::Panel::bottom("bar").exact_size(if narrow { 84.0 } else { 96.0 }).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: if narrow { 4 } else { 12 } })).show(ui, |ui| bar::draw(ui, app, narrow));
    }
    if !narrow {
        egui::Panel::left("nav").exact_size(232.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 12, right: 4, top: 12, bottom: 0 })).show(ui, |ui| side(ui, app));
    }
    if app.queue_open && width >= 1080.0 && !app.now_open {
        egui::Panel::right("queue").exact_size(320.0).resizable(false).show_separator_line(false)
            .frame(egui::Frame::new().fill(fill).inner_margin(egui::Margin { left: 4, right: 12, top: 12, bottom: 0 })).show(ui, |ui| bar::queue(ui, app));
    }
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
        if app.now_open { bar::now_playing(ui, app); }
        else if app.queue_open && width < 1080.0 { egui::Frame::new().inner_margin(12).show(ui, |ui| bar::queue(ui, app)); }
        else { pages::draw(ui, app); }
    });
    bar::devices(ui.ctx(), app);
    bar::sleep(ui.ctx(), app);
    menu::draw(ui.ctx(), app);
    menu::new_playlist(ui.ctx(), app);
    toast(ui.ctx(), app, if narrow { 156.0 } else { 108.0 });
    if let Some((ms, mb)) = app.hud {
        let at = ui.ctx().content_rect().right_top() + vec2(-12.0, 8.0);
        egui::Area::new(egui::Id::unique("hud")).order(egui::Order::Tooltip).interactable(false).fixed_pos(at).pivot(egui::Align2::RIGHT_TOP).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(10).inner_margin(8).show(ui, |ui| ui.label(RichText::new(format!("frame {ms:.1} ms · {mb:.0} MB")).monospace().size(11.0)));
        });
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
    for (icon, label, page) in NAV { if nav_row(ui, icon, label, app.page == page).clicked() { app.go(page); } }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(bold("Playlists", 13.0).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
            if round(ui, r, "new playlist", ic::ADD, 14.0, MUTED, "New playlist").clicked() { app.new_playlist = Some(crate::app::NewPlaylist { name: String::new(), uri: None, fresh: true }); }
        });
    });
    let foot = 56.0;
    let n = app.lib.playlists.len() + 1;
    egui::ScrollArea::vertical().id_salt("side").auto_shrink([false, false]).max_height((ui.available_height() - foot).max(0.0)).show_rows(ui, 44.0, n, |ui, range| {
        for i in range {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 8.0, 44.0), Sense::click());
            let pic = Rect::from_min_size(r.min + vec2(10.0, 6.0), vec2(32.0, 32.0));
            let item = if i == 0 { None } else { app.lib.playlists.get(i - 1).cloned() };
            let (on, playing) = match &item {
                None => (app.page == Page::Liked, app.now.context.as_ref().is_some_and(|c| c.ends_with(":collection")) && app.connected()),
                Some(p) => (app.page == Page::Item(p.kind, p.id.clone()), app.is_context(&p.uri())),
            };
            if on || resp.hovered() { ui.painter().rect_filled(r, 14.0, if on { pal().accent_bg } else { bg(3) }); }
            let name = match &item {
                None => { ui.painter().rect_filled(pic, 4.0, pal().accent_bg); ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, ic::CHECK, FontId::proportional(14.0), accent_text()); "Liked Songs".to_string() }
                Some(p) => { cover(ui, app, pic, &p.covers, ic::NOTE); p.name.clone() }
            };
            let (_, cut) = line_text(ui.painter(), pos2(pic.right() + 12.0, r.center().y), r.right() - pic.right() - 24.0, &name, FontId::proportional(14.0), if on || playing { accent_text() } else { TEXT });
            focus_ring(ui, &resp, r);
            let resp = if cut { resp.on_hover_text(&name) } else { resp };
            if resp.clicked() { match &item { None => app.go(Page::Liked), Some(p) => app.open(p) } }
            if let Some(p) = item { menu::on_right_click(&resp, app, || crate::app::Target::Item(p)); }
        }
    });
    if app.upd.chip(ui) { app.quit = true; }
    if nav_row(ui, ic::SETTINGS, "Settings", app.page == Page::Settings).clicked() { app.go(Page::Settings); }
}

fn tabs(ui: &mut Ui, app: &mut App) {
    let r = ui.max_rect();
    let all = NAV.into_iter().chain([(ic::SETTINGS, "Settings", Page::Settings)]);
    let w = r.width() / 4.0;
    for (i, (icon, label, page)) in all.enumerate() {
        let c = Rect::from_min_size(pos2(r.left() + w * i as f32, r.top()), vec2(w, r.height()));
        let resp = ui.interact(c, ui.scope_id().with(label), Sense::click());
        let col = if app.page == page && !app.now_open { accent_text() } else { MUTED };
        ui.painter().text(c.center() - vec2(0.0, 9.0), egui::Align2::CENTER_CENTER, icon, FontId::proportional(18.0), col);
        ui.painter().text(c.center() + vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, label, FontId::proportional(12.0), col);
        if resp.clicked() { app.queue_open = false; app.go(page); }
    }
}

fn toast(ctx: &egui::Context, app: &App, above: f32) {
    let Some(t) = &app.toast else { return };
    let life = crate::app::TOAST.as_secs_f32();
    let left = life - t.at.elapsed().as_secs_f32();
    let s = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos2(s.center().x, s.bottom() - above)).pivot(egui::Align2::CENTER_BOTTOM).show(ctx, |ui| {
        ui.set_opacity((left / 0.3).clamp(0.0, 1.0));
        floating_bar().inner_margin(egui::Margin::symmetric(20, 12)).show(ui, |ui| { ui.set_max_width((s.width() - 80.0).min(560.0)); ui.label(RichText::new(&t.text).size(14.0)); });
    });
    ctx.request_repaint_after(std::time::Duration::from_secs_f32(if left < 0.35 { 0.03 } else { left - 0.3 }));
}

fn keys(ctx: &egui::Context, app: &mut App) {
    use egui::{Key, Modifiers};
    let press = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if press(Modifiers::NONE, Key::Escape) {
        if app.menu.is_some() { app.menu = None; }
        else if app.new_playlist.is_some() { app.new_playlist = None; }
        else if app.devices_open > 0 { app.devices_open = 0; }
        else if app.sleep_open > 0 { app.sleep_open = 0; }
        else if app.now_open { app.now_open = false; }
        else if app.queue_open { app.queue_open = false; }
    }
    if press(Modifiers::COMMAND, Key::F) || press(Modifiers::COMMAND, Key::L) { if app.page == Page::Search { app.focus_search = true; app.now_open = false; } else { app.go(Page::Search); } }
    if press(Modifiers::ALT, Key::ArrowLeft) { app.go_back(); }
    if press(Modifiers::COMMAND, Key::ArrowRight) { app.skip(true); }
    if press(Modifiers::COMMAND, Key::ArrowLeft) { app.skip(false); }
    if press(Modifiers::COMMAND, Key::S) && app.connected() && app.now.allows("toggling_shuffle") { app.toggle_shuffle(); }
    if press(Modifiers::COMMAND, Key::R) && app.connected() && app.now.allows("toggling_repeat_context") { app.cycle_repeat(); }
    if press(Modifiers::COMMAND | Modifiers::SHIFT, Key::ArrowDown) { app.toggle_mute(); }
    if press(Modifiers::COMMAND, Key::Comma) { app.go(Page::Settings); }
    // Shift+arrows select text in a text field
    if ctx.memory(|m| m.focused().is_none()) {
        if press(Modifiers::SHIFT, Key::ArrowRight) { app.jump(10); }
        if press(Modifiers::SHIFT, Key::ArrowLeft) { app.jump(-10); }
    }
    if let Some(v) = app.volume() {
        if press(Modifiers::COMMAND, Key::ArrowUp) { app.set_volume((v + 5).min(100)); }
        if press(Modifiers::COMMAND, Key::ArrowDown) { app.set_volume(v.saturating_sub(5)); }
    }
    if press(Modifiers::COMMAND | Modifiers::SHIFT, Key::P) { app.hud = if app.hud.is_some() { None } else { Some((0.0, 0.0)) }; }
    // Space belongs to a text field or a focused button first
    if ctx.memory(|m| m.focused().is_none()) && press(Modifiers::NONE, Key::Space) { app.toggle(); }
}
