//! UI: Windows 11 × One UI 9 look (true black, #17171A cards with radius 22, One UI blue, big page
//! titles, large touch-friendly switches and sliders), the navigation + search shell, shared
//! widgets, the confirmation dialog and toasts. One module per page.

mod accounts;
mod apps;
mod background;
mod bluetooth;
mod desktop;
mod battery;
mod changes;
mod device;
mod diet;
mod display;
mod network;
mod notifications;
mod performance;
mod personalization;
mod privacy;
mod search;
mod security;
mod sound;
mod storage;
mod system;
mod taskbar;
mod time;
mod winapps;
mod winupdate;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{Act, App, Confirm, Page};

pub struct Palette {
    pub name: &'static str,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub on_accent: Color32,
    /// 0 title bar, 1 window, 2 cards, 3 inner items, 4 hover
    pub bg: [Color32; 5],
    pub line: Color32,
}

/// Same order and names in every Cosmos app (suite.json stores the name).
pub const PALETTES: [Palette; 4] = [
    Palette { name: "Orange",
        accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(58, 42, 33), on_accent: Color32::from_rgb(23, 17, 13),
        bg: [Color32::from_rgb(15, 15, 17), Color32::from_rgb(20, 20, 23), Color32::from_rgb(24, 24, 28), Color32::from_rgb(34, 34, 39), Color32::from_rgb(52, 52, 59)],
        line: Color32::from_rgb(42, 42, 48) },
    Palette { name: "Windows 11 (black & blue)",
        accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(12, 42, 60), on_accent: Color32::BLACK,
        bg: [Color32::from_rgb(6, 6, 8), Color32::from_rgb(12, 12, 14), Color32::from_rgb(17, 17, 20), Color32::from_rgb(32, 32, 36), Color32::from_rgb(50, 50, 56)],
        line: Color32::from_rgb(38, 38, 43) },
    // One UI 9 dark tokens (SUITE.md): #000 window, #171717 cards, #1F1F1F raised, #2A2A2A pressed,
    // #2E2E2E dividers; accent = One UI system blue, accent_bg = accent at 18 % over the card.
    Palette { name: "Windows 11 × One UI",
        accent: Color32::from_rgb(0x3E, 0x91, 0xFF), accent_text: Color32::from_rgb(0x8B, 0xBD, 0xFF), accent_bg: Color32::from_rgb(0x1E, 0x2D, 0x41), on_accent: Color32::WHITE,
        bg: [Color32::BLACK, Color32::BLACK, Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E) },
    // shellkit: blue-grey #12141a, panels #1b1e27, hover #272b37, accent #5b8cff
    Palette { name: "shellkit",
        accent: Color32::from_rgb(0x5b, 0x8c, 0xff), accent_text: Color32::from_rgb(0x9d, 0xb8, 0xff), accent_bg: Color32::from_rgb(0x26, 0x32, 0x50), on_accent: Color32::WHITE,
        bg: [Color32::from_rgb(0x0e, 0x10, 0x15), Color32::from_rgb(0x12, 0x14, 0x1a), Color32::from_rgb(0x1b, 0x1e, 0x27), Color32::from_rgb(0x22, 0x26, 0x32), Color32::from_rgb(0x27, 0x2b, 0x37)],
        line: Color32::from_rgb(0x2a, 0x2e, 0x3a) },
];
pub const DEFAULT_PALETTE: usize = 2;
pub const BACKDROPS: [&str; 3] = ["Solid", "Mica", "Acrylic"];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(DEFAULT_PALETTE);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }
pub fn accent() -> Color32 { pal().accent }
pub fn bg(i: usize) -> Color32 { pal().bg[i] }
pub fn line() -> Color32 { pal().line }
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const GOOD: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x84);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
pub const PILL: CornerRadius = CornerRadius::same(255);

// One spacing system for every page (One UI 9 scale 4/8/12/16/24/32).
/// Page padding (left/right/top).
pub const PAD: f32 = 24.0;
/// Space between cards.
pub const GAP: f32 = 16.0;
/// Minimum row height inside cards (One UI list rows are at least 56 px).
pub const ROW_H: f32 = 56.0;
/// List-group (card of rows) corner radius; dialogs use 26.
pub const LIST_R: u8 = 20;
/// Height of every button.
pub const CTRL_H: f32 = 44.0;
/// Width of every slider.
pub const SLIDER_W: f32 = 240.0;
/// Content column width cap (SUITE.md: settings pages ~720–780 px, centred).
pub const MAX_W: f32 = 760.0;

/// Windows 11 (build 22000+)? Mica and Acrylic exist only there; on Windows 10 a see-through window would show
/// what's behind it. Build number from KUSER_SHARED_DATA.NtBuildNumber (0x7FFE0260, fixed since Windows NT and
/// readable in every process), so no extra Windows API is needed.
pub fn win11() -> bool {
    let build = unsafe { std::ptr::read_volatile(0x7FFE_0260 as *const u32) };
    build >= 22000
}

/// (backdrop index, palette index) from %LOCALAPPDATA%\GalaxyStudio\suite.json.
pub fn load_look() -> (usize, usize) {
    let b = crate::sys::suite::suite_key("backdrop").and_then(|v| v.as_str().and_then(|s| BACKDROPS.iter().position(|x| *x == s))).unwrap_or(1);
    let b = if win11() { b } else { 0 };
    let p = crate::sys::suite::suite_key("palette").and_then(|v| v.as_str().and_then(|s| PALETTES.iter().position(|x| x.name.eq_ignore_ascii_case(s)))).unwrap_or(DEFAULT_PALETTE);
    (b, p)
}

/// Panel colour over Mica/Acrylic (opaque for Solid).
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if !app.translucent_ok || app.backdrop == 0 { 1.0 } else if app.backdrop == 1 { 0.7 } else { 0.58 };
    if a >= 1.0 { c } else { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8) }
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let read = |f: &str| std::fs::read(format!("C:\\Windows\\Fonts\\{f}")).ok();
    if let Some(b) = read("SegUIVar.ttf").or_else(|| read("segoeui.ttf")) { fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("segoeuib.ttf") { fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into()); }
    if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) { fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into()); }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    if fonts.font_data.contains_key("segoe") { prop.insert(0, "segoe".into()); }
    if fonts.font_data.contains_key("icons") { prop.push("icons".into()); }
    let mut bold = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
    ctx.set_fonts(fonts);
    apply_visuals(ctx);
}

pub fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = bg(1);
    // raised surfaces (popups, combo lists, menus): #1F1F1F with a 1 px white 8 % edge
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
    v.window_corner_radius = CornerRadius::same(26);
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(2);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.hyperlink_color = pal().accent_text;
    // popups (combo box lists) use the suite's One UI menu look (SUITE.md "Context menus",
    // desktop/src/menu.rs): raised card, radius 16, soft shadow, accent_bg hover pill
    v.window_fill = bg(3);
    v.menu_corner_radius = CornerRadius::same(16);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) };
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.weak_bg_fill = bg(4);
    v.widgets.open.weak_bg_fill = bg(4);
    v.selection.bg_fill = pal().accent_bg;
    v.selection.stroke = Stroke::new(1.0, pal().accent_text);
    v.text_cursor.stroke = Stroke::new(2.0, accent());
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 44.0; // touch targets ≥ 44 px on the 13.3" touchscreen
        s.spacing.scroll = scroll_style();
        s.spacing.menu_margin = egui::Margin::same(8);
        s.animation_time = 0.15;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
    });
}

/// Thin themed scroll bar: a 4 px light handle that is always faintly visible and widens to 8 px
/// under the pointer; no track until hovered.
pub fn scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        floating: true, bar_width: 8.0, floating_width: 4.0, floating_allocated_width: 0.0, handle_min_length: 32.0,
        bar_inner_margin: 4.0, bar_outer_margin: 2.0, foreground_color: true,
        dormant_background_opacity: 0.0, active_background_opacity: 0.0, interact_background_opacity: 0.25,
        dormant_handle_opacity: 0.22, active_handle_opacity: 0.35, interact_handle_opacity: 0.6,
        ..egui::style::ScrollStyle::floating()
    }
}

pub mod ic {
    pub const SEARCH: &str = "\u{E721}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const CHECK: &str = "\u{E73E}";
    pub const WARN: &str = "\u{E7BA}";
    pub const BACK: &str = "\u{E72B}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const LOCK: &str = "\u{E72E}";
}

pub fn bold(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).family(egui::FontFamily::Name("bold".into())).size(size) }
pub fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(13.0) }

/// Card: bold title (same size on every page), then rows. Highlighted when reached through search.
pub fn section(ui: &mut Ui, app: &mut App, title: &str, add: impl FnOnce(&mut Ui, &mut App)) {
    ui.add_space(GAP);
    // the whole card is outlined when the search result names no row
    let hl = card_wanted(app, title);
    let r = egui::Frame::new().fill(glass(bg(2), app)).corner_radius(LIST_R).inner_margin(egui::Margin::symmetric(24, 16))
        .stroke(if hl { Stroke::new(2.0, accent()) } else { Stroke::NONE })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(bold(title, 17.0));
            add(ui, app);
        });
    if hl { card_shown(app, &r.response); }
}

fn card_wanted(app: &App, title: &str) -> bool {
    app.highlight.as_ref().is_some_and(|(t, r, at)| t == title && r.is_empty() && at.elapsed().as_secs_f32() < 2.5)
}

fn card_shown(app: &App, r: &egui::Response) {
    HL_SEEN.set(true);
    if app.highlight.as_ref().is_some_and(|h| h.2.elapsed().as_secs_f32() < 0.6) { r.scroll_to_me(Some(egui::Align::Center)); }
    r.ctx.request_repaint_after(std::time::Duration::from_millis(250));
}

/// A card that isn't drawn with `section` (Cosmos Update's own): outlined the same way.
pub fn foreign_card<R>(ui: &mut Ui, app: &mut App, title: &str, add: impl FnOnce(&mut Ui, &mut App) -> R) -> R {
    let r = ui.vertical(|ui| add(ui, app));
    if card_wanted(app, title) {
        ui.painter().rect_stroke(r.response.rect, LIST_R, Stroke::new(2.0, accent()), egui::StrokeKind::Inside);
        card_shown(app, &r.response);
    }
    r.inner
}

/// Group heading inside a card (One UI section label: 13 px semibold, secondary colour).
pub fn subhead(ui: &mut Ui, t: &str) {
    ui.add_space(4.0);
    ui.label(bold(t, 13.0).color(MUTED));
}

/// Thin divider between rows inside a card (item spacing above and below it).
pub fn sep(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, line()));
}

thread_local! {
    /// Row title to outline this frame (from a search result) and how old the highlight is.
    static HL_ROW: std::cell::RefCell<Option<(String, f32)>> = const { std::cell::RefCell::new(None) };
    /// The highlighted row or card was drawn in this frame.
    static HL_SEEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Row: title + one-line description on the left, controls right-aligned in one column.
/// Outlined in the accent colour for 2.5 s when a search result pointed at it.
pub fn row<R>(ui: &mut Ui, title: &str, sub: &str, trailing: impl FnOnce(&mut Ui) -> R) -> R {
    let hl = HL_ROW.with(|h| h.borrow().as_ref().filter(|(t, _)| t == title).map(|(_, age)| *age));
    let r = ui.horizontal(|ui| {
        ui.set_min_height(ROW_H);
        let w = ui.available_width();
        let right = (w * 0.48).clamp(150.0, 440.0);
        ui.vertical(|ui| {
            ui.set_width(w - right - 16.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap());
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap()); }
            ui.add_space(8.0);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.set_width(right); trailing(ui) }).inner
    });
    if let Some(age) = hl {
        HL_SEEN.set(true);
        ui.painter().rect_stroke(r.response.rect.expand2(vec2(10.0, 2.0)), CornerRadius::same(14), Stroke::new(2.0, accent()), egui::StrokeKind::Outside);
        if age < 0.6 { r.response.scroll_to_me(Some(egui::Align::Center)); }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
    }
    r.inner
}

/// One UI list row that opens a sub-page ("›"). Returns true when tapped.
pub fn nav_row(ui: &mut Ui, title: &str, sub: &str) -> bool {
    let r = ui.horizontal(|ui| {
        ui.set_min_height(ROW_H);
        let w = ui.available_width();
        ui.vertical(|ui| {
            ui.set_width(w - 40.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap().selectable(false));
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap().selectable(false)); }
            ui.add_space(8.0);
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(RichText::new("\u{E76C}").size(14.0).color(MUTED)); });
    });
    let resp = ui.interact(r.response.rect, ui.scope_id().with(("nav_row", title)), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r.response.rect.expand2(vec2(10.0, 0.0)), CornerRadius::same(12), Color32::from_white_alpha(6)); }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Header of a sub-page: "‹ Back" to the page, then the sub-page title.
pub fn sub_header(ui: &mut Ui, app: &mut App, title: &str, sub: &str) {
    ui.add_space(PAD);
    let back = egui::Button::new(RichText::new(format!("{}  {}", ic::BACK, app.page.name())).size(14.0).color(pal().accent_text)).fill(Color32::TRANSPARENT).corner_radius(PILL).min_size(vec2(0.0, 36.0));
    if ui.add(back).clicked() { app.sub = None; }
    ui.add(egui::Label::new(bold(title, 28.0)).wrap());
    if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap()); }
    ui.add_space(8.0);
}

// ---- rows backed by another Cosmos app's settings file (sys/appcfg.rs)

/// The app's settings file as last read (empty object while it doesn't exist).
pub fn cfg(app: &App, name: &str) -> serde_json::Value {
    app.cfgs.get(name).cloned().flatten().unwrap_or_else(|| serde_json::json!({}))
}

/// Switch row for a boolean key; `default` = the owning app's default when the key is missing.
pub fn cfg_switch(ui: &mut Ui, app: &mut App, file: &'static str, key: &str, title: &str, sub: &str, default: bool) {
    let on = crate::sys::appcfg::get_bool(&cfg(app, file), key, default);
    row(ui, title, sub, |ui| {
        if switch(ui, on) {
            app.cfg_set(file, key, format!("{title}: {} → {}", onoff(on), onoff(!on)), &[(key, Some(serde_json::json!(!on)))]);
        }
        undo_chip(ui, app, &format!("cfg:{file}:{key}"));
    });
}

/// Segmented row for a key with a few values (strings or numbers), `opts` = (value, label).
pub fn cfg_choice(ui: &mut Ui, app: &mut App, file: &'static str, key: &str, title: &str, sub: &str, opts: &[(serde_json::Value, &str)], default: serde_json::Value) {
    let v = crate::sys::appcfg::get(&cfg(app, file), key).cloned().unwrap_or(default);
    let cur = opts.iter().position(|o| o.0 == v);
    row(ui, title, sub, |ui| {
        undo_chip(ui, app, &format!("cfg:{file}:{key}"));
        let labels: Vec<&str> = opts.iter().map(|o| o.1).collect();
        if let Some(i) = segmented(ui, &labels, cur) {
            if Some(i) != cur {
                let from = cur.map(|c| opts[c].1).unwrap_or("?");
                app.cfg_set(file, key, format!("{title}: {from} → {}", opts[i].1), &[(key, Some(opts[i].0.clone()))]);
            }
        }
    });
}

pub fn clear_search_history() { taskbar::clear_history(); }

pub fn onoff(b: bool) -> &'static str { if b { "On" } else { "Off" } }

/// Rows whose value is still being read (skeleton instead of empty space).
pub fn skeleton(ui: &mut Ui, rows: usize) {
    for i in 0..rows {
        if i > 0 { sep(ui); }
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
        let t = ui.input(|i| i.time) as f32;
        let a = (18.0 + 10.0 * (t * 2.5 + i as f32).sin()) as u8;
        ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(0.0, 16.0), vec2(r.width() * 0.45, 12.0)), PILL, Color32::from_white_alpha(a));
        ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(0.0, 34.0), vec2(r.width() * 0.3, 9.0)), PILL, Color32::from_white_alpha(a / 2));
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(66));
}

// ---- what the shared media picker (picker/, from Cosmos Gallery) needs from the theme
pub const FROST_EDGE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
pub fn accent_bg() -> Color32 { pal().accent_bg }
pub fn accent_text() -> Color32 { pal().accent_text }
pub fn chunky_slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> egui::Response { slider(ui, value, range, width) }

/// Set the desktop wallpaper of every monitor (journaled with each monitor's previous picture, `prev`).
pub fn set_wallpaper(app: &mut App, path: &str, prev: Vec<(String, String)>) {
    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    app.change(crate::actions::Plan { key: "wallpaper".into(), page: "Personalization", label: format!("Wallpaper: {name}"),
        changes: vec![crate::undo::Change::Wallpaper { prev }], ops: vec![crate::actions::Op::Wallpaper(path.to_string())] }, "");
}

/// One UI switch (52 × 30, blue when on). Returns true when tapped.
pub fn switch(ui: &mut Ui, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(54.0, 32.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, on);
    let track = if on { accent() } else { bg(4) };
    let p = ui.painter();
    p.rect_filled(rect, PILL, track);
    if !on { p.rect_stroke(rect, PILL, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 16.0..=rect.right() - 16.0, t);
    p.circle_filled(pos2(x, rect.center().y), 11.0, if on { Color32::WHITE } else { Color32::from_gray(200) });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// One UI 9 chunky slider: 12 px rail, 24 px white thumb.
pub fn slider(ui: &mut Ui, value: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> egui::Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let rail = Rect::from_center_size(rect.center(), vec2(rect.width() - 24.0, 12.0));
    if let Some(p) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on() {
            let v = lo + ((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0) * (hi - lo);
            if (v - *value).abs() > f32::EPSILON { *value = v; resp.mark_changed(); }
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

/// Pill button (accent = primary).
pub fn pill(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, col) = if primary { (accent(), pal().on_accent) } else { (bg(3), TEXT) };
    ui.add(egui::Button::new(RichText::new(label).size(14.5).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(0.0, CTRL_H)))
}

/// Admin action button: shield icon, Windows will ask for permission.
pub fn shield(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(format!("{}  {label}", ic::SHIELD)).size(14.5).color(pal().on_accent)).fill(accent()).corner_radius(PILL).min_size(vec2(0.0, CTRL_H)))
        .on_hover_text("Needs administrator permission: Windows will ask once for this change.")
}

/// "Open in Windows Settings" deep link.
pub fn link(ui: &mut Ui, label: &str, uri: &str) {
    if ui.add(egui::Button::new(RichText::new(format!("{label}  {}", ic::OPEN)).size(14.0).color(pal().accent_text)).fill(Color32::TRANSPARENT).corner_radius(PILL)).clicked() {
        crate::sys::shell::open(uri);
    }
}

/// Small "Undo" chip shown next to anything Cosmos Settings changed.
pub fn undo_chip(ui: &mut Ui, app: &mut App, key: &str) {
    if app.journal.find(key).is_none() { return; }
    if ui.add(egui::Button::new(RichText::new(format!("{} Undo", ic::UNDO)).size(13.0).color(pal().accent_text)).fill(pal().accent_bg).corner_radius(PILL).min_size(vec2(0.0, 32.0)))
        .on_hover_text("Put back the value from before Cosmos Settings changed it").clicked() {
        app.undo_key(key);
    }
}

/// One UI segmented control (pills). Returns the tapped index.
pub fn segmented(ui: &mut Ui, items: &[&str], selected: Option<usize>) -> Option<usize> {
    let mut out = None;
    egui::Frame::new().fill(bg(3)).corner_radius(PILL).inner_margin(4).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // in a row's trailing column widgets are placed from the right: add them last to first,
            // so the choices still read left to right
            let rtl = ui.layout().prefer_right_to_left();
            for k in 0..items.len() {
                let i = if rtl { items.len() - 1 - k } else { k };
                let it = &items[i];
                let on = selected == Some(i);
                let b = egui::Button::new(RichText::new(*it).size(14.5).color(if on { pal().on_accent } else { TEXT }))
                    .fill(if on { accent() } else { Color32::TRANSPARENT }).corner_radius(PILL).min_size(vec2(0.0, CTRL_H - 8.0));
                if ui.add(b).clicked() { out = Some(i); }
            }
        });
    });
    out
}

/// Horizontal usage bar.
pub fn bar(ui: &mut Ui, frac: f32, color: Color32, width: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(4));
    let w = (r.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 10.0 } else { 0.0 });
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w, r.height())), PILL, color);
}

/// Number with its label (no box: cards never contain cards).
pub fn stat(ui: &mut Ui, label: &str, value: &str, w: f32) {
    ui.vertical(|ui| {
        ui.set_width(w);
        ui.label(muted(label));
        ui.label(bold(value, 20.0));
    });
}

/// Page title (same size everywhere) with one plain line under it.
fn title(ui: &mut Ui, page: Page) {
    ui.add_space(PAD + 8.0);
    ui.add(egui::Label::new(bold(page.name(), 28.0)).wrap());
    let sub = match page {
        Page::Performance => "Power mode, processor settings, animations and what's using your PC right now",
        Page::Diet => "Fewer things running in the background. Every step can be undone",
        Page::Battery if !crate::sys::about::has_battery() => "Power mode, screen and sleep times, the power button",
        Page::Battery => "Power mode, battery condition, energy saver, screen and sleep times, the lid",
        Page::Background => "What starts with Windows and what runs while closed",
        Page::Storage => "Free up space safely",
        Page::Display => "Brightness, resolution, orientation, touch and pen",
        Page::Privacy => "Location, camera, microphone and what Windows may share",
        Page::Taskbar => "Everything about Cosmos Taskbar: layout, search, Now Bar, Control Center, pins",
        Page::Desktop => "Widgets, desktop icons, the grid and the wallpaper of Cosmos Desktop",
        Page::Network => "Wi-Fi, airplane mode and your connection",
        Page::Bluetooth => "Bluetooth, mouse, keyboard, touchpad and pen",
        Page::Sound => "Speakers, microphone, volume and every app's level",
        Page::Personalization => "Dark mode, accent colour, transparency and wallpaper",
        Page::WinApps => "Installed apps, uninstalling, default and startup apps",
        Page::Accounts => "Who's signed in and how",
        Page::Time => "Time zone, clock and date formats, languages and keyboards",
        Page::Notifications => "Which apps may show banners, and the Cosmos notification panel",
        Page::WinUpdate => "Status and active hours. Updates are never paused or turned off here",
        Page::System => "Storage, clipboard, this PC's name and details",
        Page::Security => "Microsoft Defender stays on; scans get lighter",
        Page::Apps => "Your Cosmos apps, their look and updates",
        Page::Device => if crate::sys::about::samsung_pc() { "This laptop at a glance, and a check that the Fn keys work" } else { "This PC at a glance" },
        Page::Changes => "Everything Cosmos Settings changed, and how to put it back",
    };
    ui.add(egui::Label::new(muted(sub)).wrap());
    ui.add_space(8.0);
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    // the row a search result pointed at (rows outline themselves, see `row`)
    let hl = app.highlight.as_ref().filter(|h| !h.1.is_empty() && h.2.elapsed().as_secs_f32() < 2.5).map(|h| (h.1.clone(), h.2.elapsed().as_secs_f32()));
    HL_ROW.with(|h| *h.borrow_mut() = hl);
    HL_SEEN.set(false);
    let narrow = ui.available_width() < 820.0;
    egui::Panel::left("nav").resizable(false).exact_size(if narrow { 96.0 } else { 240.0 })
        .frame(egui::Frame::new().fill(glass(bg(1), app)).inner_margin(egui::Margin { left: 12, right: 12, top: 16, bottom: 12 }))
        .show(ui, |ui| nav(ui, app, narrow));
    egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::TRANSPARENT)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(app.page.name()).auto_shrink([false, false]).show(ui, |ui| {
            let w = (ui.available_width() - 2.0 * PAD).min(MAX_W);
            let pad = ((ui.available_width() - w) / 2.0).max(PAD);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    // "Update ready – Restart to update" (draws nothing unless an update is downloaded)
                    if app.upd.ready().is_some() { ui.add_space(PAD); if app.upd.chip(ui) { app.quit = true; } }
                    if !app.search.trim().is_empty() { search::page(ui, app); } else {
                        if app.sub.is_none() { title(ui, app.page); }
                        match app.page {
                            Page::Taskbar => taskbar::page(ui, app),
                            Page::Desktop => desktop::page(ui, app),
                            Page::Network => network::page(ui, app),
                            Page::Bluetooth => bluetooth::page(ui, app),
                            Page::Sound => sound::page(ui, app),
                            Page::Personalization => personalization::page(ui, app),
                            Page::WinApps => winapps::page(ui, app),
                            Page::Accounts => accounts::page(ui, app),
                            Page::Time => time::page(ui, app),
                            Page::Notifications => notifications::page(ui, app),
                            Page::WinUpdate => winupdate::page(ui, app),
                            Page::System => system::page(ui, app),
                            Page::Performance => performance::page(ui, app),
                            Page::Diet => diet::page(ui, app),
                            Page::Battery => battery::page(ui, app),
                            Page::Background => background::page(ui, app),
                            Page::Storage => storage::page(ui, app),
                            Page::Display => display::page(ui, app),
                            Page::Privacy => privacy::page(ui, app),
                            Page::Security => security::page(ui, app),
                            Page::Apps => apps::page(ui, app),
                            Page::Device => device::page(ui, app),
                            Page::Changes => changes::page(ui, app),
                        }
                    }
                    ui.add_space(PAD * 2.0);
                });
            });
        });
    });
    dialog(ui.ctx(), app);
    keep_mode(ui.ctx(), app);
    if let Some(p) = &mut app.picker {
        if let Some(paths) = p.show(ui.ctx()) {
            app.picker = None;
            if let Some(f) = paths.first() { let f = f.display().to_string(); app.choose_wallpaper(f); }
        }
    }
    toast(ui.ctx(), app);
    // the page may still be loading: the 2.5 s of the outline start once it is there (5 s at most)
    if let Some(t) = app.hl_wait {
        if HL_SEEN.get() || t.elapsed().as_secs_f32() > 5.0 { app.hl_wait = None; }
        else if let Some(h) = &mut app.highlight { h.2 = std::time::Instant::now(); ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
    }
}

/// "Keep these display settings?" with a 15 s countdown (like Windows); no answer = put back.
fn keep_mode(ctx: &egui::Context, app: &mut App) {
    let Some(p) = &app.pending_mode else { return };
    let left = p.until.map(|t| t.saturating_duration_since(std::time::Instant::now()).as_secs_f32().ceil() as u32);
    let mut answer = None;
    egui::Modal::new(egui::Id::unique("keep-mode"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(bold("Keep these display settings?", 20.0));
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(&p.label).size(14.0)).wrap());
            ui.add_space(4.0);
            match left {
                Some(n) => { ui.label(muted(format!("Going back to the previous settings in {n} s."))); }
                None => { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Changing…")); }); }
            }
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if left.is_some() && ui.add(egui::Button::new(bold("Keep changes", 14.5).color(Color32::WHITE)).fill(accent()).corner_radius(PILL).min_size(vec2(140.0, CTRL_H))).clicked() { answer = Some(true); }
                if ui.add(egui::Button::new("Revert").fill(bg(3)).corner_radius(PILL).min_size(vec2(104.0, CTRL_H))).clicked() { answer = Some(false); }
            });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(250));
    if let Some(k) = answer { app.finish_mode(k); }
}

/// Sidebar: search + every page with a monochrome icon and its full label (under the icon when narrow).
fn nav(ui: &mut Ui, app: &mut App, narrow: bool) {
    if !narrow {
        ui.horizontal(|ui| { ui.add_space(8.0); ui.label(bold("Cosmos Settings", 20.0)); });
        ui.add_space(8.0);
        egui::Frame::new().fill(bg(2)).corner_radius(PILL).inner_margin(egui::Margin::symmetric(16, 2)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::SEARCH).color(MUTED));
                let r = ui.add(egui::TextEdit::singleline(&mut app.search).hint_text("Search settings").frame(egui::Frame::NONE).desired_width(f32::INFINITY).min_size(vec2(0.0, 36.0)));
                if r.changed() && app.search.is_empty() { app.highlight = None; }
            });
        });
        ui.add_space(12.0);
    }
    egui::ScrollArea::vertical().id_salt("navscroll").auto_shrink([false, false]).show(ui, |ui| {
        let mut group = usize::MAX;
        for p in Page::ALL {
            if p.group() != group {
                // One UI settings list: a quiet label over each group
                if group != usize::MAX { ui.add_space(8.0); }
                group = p.group();
                if narrow { if group > 0 { sep(ui); ui.add_space(4.0); } }
                else { ui.horizontal(|ui| { ui.add_space(16.0); ui.label(bold(["Cosmos Suite", "Windows", "Tune-up"][group], 12.5).color(MUTED)); }); ui.add_space(2.0); }
            }
            let sel = app.page == p && app.search.is_empty();
            let h = if narrow { 64.0 } else { 44.0 };
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
            if sel || resp.hovered() {
                ui.painter().rect_filled(rect, if narrow { CornerRadius::same(16) } else { PILL }, if sel { pal().accent_bg } else { bg(2) });
            }
            let col = if sel { pal().accent_text } else { TEXT };
            // monochrome icons; only the selected page takes the accent
            let icol = if sel { pal().accent_text } else { MUTED };
            let label = if narrow { p.short() } else { p.name() };
            let badge = (p == Page::Changes && !app.journal.entries.is_empty()).then(|| app.journal.entries.len().to_string());
            let badge_w = badge.as_ref().map(|n| (n.len() as f32 * 7.0 + 12.0).max(22.0)).unwrap_or(0.0);
            let room = if narrow { rect.width() - 8.0 } else { rect.width() - 56.0 - if badge_w > 0.0 { badge_w + 8.0 } else { 0.0 } };
            // full label always: shrink the font instead of cutting it off
            let mut size = if narrow { 12.0 } else { 14.5 };
            let galley = loop {
                let g = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(size), col);
                if g.size().x <= room || size <= 10.0 { break g; }
                size -= 0.5;
            };
            if narrow {
                ui.painter().text(pos2(rect.center().x, rect.top() + 21.0), egui::Align2::CENTER_CENTER, p.icon(), egui::FontId::proportional(19.0), icol);
                ui.painter().galley(pos2(rect.center().x - galley.size().x / 2.0, rect.bottom() - 22.0), galley, col);
            } else {
                ui.painter().text(pos2(rect.left() + 24.0, rect.center().y), egui::Align2::CENTER_CENTER, p.icon(), egui::FontId::proportional(17.0), icol);
                ui.painter().galley(pos2(rect.left() + 48.0, rect.center().y - galley.size().y / 2.0), galley, col);
            }
            if let Some(n) = badge {
                // count pill sized to its digits: right-aligned in the row, or on the icon's corner when narrow
                let r = if narrow {
                    egui::Rect::from_min_size(pos2(rect.center().x + 6.0, rect.top() + 4.0), vec2(badge_w, 18.0))
                } else {
                    egui::Rect::from_min_size(pos2(rect.right() - 12.0 - badge_w, rect.center().y - 9.0), vec2(badge_w, 18.0))
                };
                ui.painter().rect_filled(r, PILL, if sel { accent() } else { bg(4) });
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(11.5), if sel { pal().on_accent } else { TEXT });
            }
            let resp = if narrow { resp.on_hover_text(p.name()) } else { resp };
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { app.search.clear(); app.sub = None; app.open(p); }
            ui.add_space(2.0);
        }
        if app.jobs > 0 {
            ui.add_space(8.0);
            ui.horizontal(|ui| { ui.spinner(); if !narrow { ui.label(muted("Checking…")); } });
        }
    });
}

fn dialog(ctx: &egui::Context, app: &mut App) {
    let Some(c) = &app.confirm else { return };
    let mut close = false;
    let mut accept = false;
    let m = egui::Modal::new(egui::Id::unique("confirm"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                if c.admin { ui.label(RichText::new(ic::SHIELD).size(22.0).color(accent())); }
                ui.add(egui::Label::new(bold(&c.title, 20.0)).wrap());
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("confirm").max_height(360.0).show(ui, |ui| {
                for l in &c.body { ui.add(egui::Label::new(RichText::new(l).size(14.0)).wrap()); ui.add_space(2.0); }
            });
            if c.admin {
                ui.add_space(8.0);
                ui.label(muted("Windows will ask for administrator permission once. Cosmos Settings runs only this change elevated, then closes that helper. You can undo it on the Changes page."));
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let fill = if c.danger { DANGER } else { accent() };
                    let label = if c.admin { format!("{}  {}", ic::SHIELD, c.button) } else { c.button.clone() };
                    if ui.add(egui::Button::new(bold(label, 14.5).color(Color32::WHITE)).fill(fill).corner_radius(PILL).min_size(vec2(120.0, CTRL_H))).clicked() { accept = true; }
                    if ui.add(egui::Button::new("Cancel").fill(bg(3)).corner_radius(PILL).min_size(vec2(104.0, CTRL_H))).clicked() { close = true; }
                });
            });
        });
    if m.should_close() { close = true; }
    if accept {
        let c = app.confirm.take().unwrap();
        app.accept(c.act);
    } else if close { app.confirm = None; }
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((msg, at)) = &app.toast else { return };
    let age = at.elapsed().as_secs_f32();
    let life = 3.5 + msg.len() as f32 / 40.0;
    if age > life { app.toast = None; return; }
    let screen = ctx.content_rect();
    let undo = app.toast_undo;
    let msg = msg.clone();
    let mut clicked = false;
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(undo)
        .fixed_pos(pos2(screen.center().x + 120.0, screen.bottom() - 32.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            egui::Frame::new().fill(bg(4)).stroke(Stroke::new(1.0, Color32::from_white_alpha(20))).corner_radius(PILL).inner_margin(egui::Margin::symmetric(24, if undo { 6 } else { 12 }))
                .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) })
                .show(ui, |ui| {
                    ui.set_max_width(640.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg.as_str()).size(14.0));
                        // One UI snackbar action: undo what just happened
                        if undo && ui.add(egui::Button::new(bold("Undo", 14.0).color(pal().accent_text)).fill(Color32::TRANSPARENT).min_size(vec2(64.0, 36.0))).clicked() { clicked = true; }
                    });
                });
        });
    if clicked { app.toast = None; app.undo_last(); }
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
}
