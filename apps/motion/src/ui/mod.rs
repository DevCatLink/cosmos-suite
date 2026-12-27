//! UI shell: suite theme (Windows 11 × One UI), dockable AE-style panels, top bar, status bar.

mod controls;
mod dialogs;
mod effects;
mod graph;
mod project;
mod render_queue;
mod settings;
pub mod shortcuts;
mod timeline;
mod viewer;
pub mod widgets;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};
use egui_dock::{DockArea, Style as DockStyle, TabViewer};

use crate::app::{App, Ram, Tab, Tool};

/// Colour palette, switchable at runtime (Settings → Appearance).
pub struct Palette { pub accent: Color32, pub accent_text: Color32, pub accent_bg: Color32, pub on_accent: Color32, pub bg: [Color32; 5], pub line: Color32 }

pub const PALETTES: [Palette; 3] = [
    // "Windows 11 × One UI" = the One UI 9 dark tokens (SUITE.md) with Cosmos Motion's own accent,
    // the colour of Samsung's Studio / Video Editor (#8C6CFF). accent_bg = accent at 18 % over the
    // card colour, accent_text = accent lightened ~35 %.
    Palette {
        accent: Color32::from_rgb(0x8C, 0x6C, 0xFF), accent_text: Color32::from_rgb(0xB4, 0x9F, 0xFF), accent_bg: Color32::from_rgb(0x2C, 0x26, 0x41), on_accent: Color32::WHITE,
        bg: [Color32::BLACK, Color32::from_rgb(0x0B, 0x0B, 0x0B), Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E),
    },
    // warm orange on graphite (the original Splice look)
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
];
pub const PALETTE_NAMES: [&str; 3] = ["Windows 11 × One UI", "Warm orange", "Windows 11 (black & blue)"];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }
#[inline] pub fn accent() -> Color32 { pal().accent }
#[inline] pub fn accent_text() -> Color32 { pal().accent_text }
#[inline] pub fn accent_bg() -> Color32 { pal().accent_bg }
#[inline] pub fn bg(i: usize) -> Color32 { pal().bg[i] }
#[inline] pub fn line() -> Color32 { pal().line }
// One UI 9 text tokens (SUBTLE sits between body and secondary text for property names)
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const SUBTLE: Color32 = Color32::from_rgb(0xC9, 0xC9, 0xCD);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
pub const KEY: Color32 = Color32::from_rgb(0xFF, 0xD3, 0x6E);
pub const PLAYHEAD: Color32 = Color32::from_rgb(255, 74, 61);
/// AE-style layer label colours.
pub const LABELS: [Color32; 8] = [
    Color32::from_rgb(0x2D, 0x54, 0x87), Color32::from_rgb(0x3A, 0x32, 0x46), Color32::from_rgb(0x2F, 0x5E, 0x4A), Color32::from_rgb(0x6A, 0x4A, 0x2A),
    Color32::from_rgb(0x5A, 0x2F, 0x46), Color32::from_rgb(0x2A, 0x55, 0x5E), Color32::from_rgb(0x55, 0x55, 0x2A), Color32::from_rgb(0x4A, 0x3A, 0x6E),
];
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

/// The suite's fonts. Another `generation` makes egui draw and send its font texture again.
pub fn fonts(generation: u32) -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI Variable (Windows 11) with Segoe UI as fallback; Fluent icons live in the PUA
    for (name, file) in [("segoe", "SegUIVar.ttf"), ("segoe-classic", "segoeui.ttf"), ("segoe-bold", "segoeuib.ttf"), ("icons", "SegoeIcons.ttf"), ("icons-mdl2", "segmdl2.ttf")] {
        if name == "icons-mdl2" && fonts.font_data.contains_key("icons") { continue; }
        if let Ok(bytes) = std::fs::read(format!("C:\\Windows\\Fonts\\{file}")) {
            fonts.font_data.insert(if name == "icons-mdl2" { "icons".into() } else { name.into() }, egui::FontData::from_owned(bytes).into());
        }
    }
    let prop = fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap();
    for n in ["segoe-classic", "segoe"] { if fonts.font_data.contains_key(n) { prop.insert(0, n.into()); } }
    let mut bold_fam = if fonts.font_data.contains_key("segoe-bold") { vec!["segoe-bold".to_string()] } else { vec![] };
    bold_fam.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    if fonts.font_data.contains_key("icons") {
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
        bold_fam.push("icons".into());
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_fam);
    let same = fonts.families[&egui::FontFamily::Proportional].clone();
    fonts.families.insert(egui::FontFamily::Name(format!("generation {generation}").into()), same);
    fonts
}

/// Widget colours and metrics from the current palette (called again when it changes).
pub fn apply_visuals(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = bg(2);
    v.window_fill = bg(2);
    v.extreme_bg_color = bg(1);
    v.faint_bg_color = bg(3);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent_text();
    v.window_corner_radius = CornerRadius::same(CARD_R);
    v.menu_corner_radius = CornerRadius::same(MENU_R);
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20)); // frosted surfaces: 1 px white 8 %
    v.window_shadow = egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: Color32::from_black_alpha(140) };
    v.popup_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(130) };
    v.handle_shape = egui::style::HandleShape::Circle;
    // One UI: pill buttons, no outlines; hover = pressed surface
    let r = CornerRadius::same(255);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.noninteractive.bg_fill = bg(2);
    v.widgets.noninteractive.fg_stroke.color = SUBTLE;
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = bg(4);
    v.widgets.active.weak_bg_fill = bg(4);
    v.widgets.active.bg_stroke = Stroke::new(1.0, accent());
    v.widgets.open.weak_bg_fill = bg(4);
    v.widgets.open.bg_stroke = Stroke::NONE;
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // spacing scale 4 / 8 / 12 / 16 / 24 / 32
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(24);
        s.spacing.interact_size.y = 32.0; // touch-friendly on a laptop screen
        s.spacing.slider_rail_height = 12.0; // One UI chunky sliders
        s.spacing.slider_width = 150.0;
        // thin, auto-hiding scroll bars in the theme's greys
        s.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 6.0, floating_width: 3.0, floating_allocated_width: 0.0, bar_inner_margin: 2.0, bar_outer_margin: 2.0,
            dormant_handle_opacity: 0.0, dormant_background_opacity: 0.0, active_handle_opacity: 0.45, active_background_opacity: 0.0,
            interact_handle_opacity: 0.8, interact_background_opacity: 0.2, foreground_color: true,
            ..egui::style::ScrollStyle::floating()
        };
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(17.0, egui::FontFamily::Name("bold".into())));
        s.animation_time = 0.12;
    });
}

/// Segoe Fluent Icons / MDL2 code points.
pub mod ic {
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const DELETE: &str = "\u{E74D}";
    pub const ADD: &str = "\u{E710}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E711}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const MENU: &str = "\u{E700}";
    pub const MORE: &str = "\u{E712}";
    pub const RESET: &str = "\u{E72C}";
    pub const SOUND: &str = "\u{E767}";
    pub const MUTED: &str = "\u{E74F}";
    pub const EYE: &str = "\u{E890}";
    pub const HIDDEN: &str = "\u{ED1A}";
    pub const LOCK: &str = "\u{E72E}";
    pub const STOPWATCH: &str = "\u{E916}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const DOWN: &str = "\u{E70D}";
    pub const LEFT: &str = "\u{E76B}";
    pub const UP: &str = "\u{E70E}";
    pub const LINK: &str = "\u{E71B}";
    pub const FIT: &str = "\u{E9A6}";
    pub const BACK: &str = "\u{E72B}";
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// Secondary pill button (raised surface, no outline).
pub fn cmd(ui: &mut Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Button::new(label).fill(bg(3)).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(36.0, BTN_H)))
}

/// Round icon button with tooltip (transparent until hovered).
pub fn icon(ui: &mut Ui, glyph: &str, tip: &str) -> egui::Response {
    icon_enabled(ui, glyph, tip, true)
}

pub fn icon_enabled(ui: &mut Ui, glyph: &str, tip: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(glyph).size(15.0).color(if enabled { TEXT } else { DISABLED })).fill(Color32::TRANSPARENT).stroke(Stroke::NONE)
        .corner_radius(255).min_size(vec2(BTN_H, BTN_H));
    ui.add_enabled(enabled, b).on_hover_text(tip).on_disabled_hover_text(tip)
}

/// Height of every button in the top bar and panel toolbars, so their baselines line up.
pub const BTN_H: f32 = 36.0;

/// One UI primary button: accent pill.
pub fn primary(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(bold(label, 14.5).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(88.0, BTN_H)))
}

/// Pill segmented control; returns the clicked index. Same outer height as the buttons (36 px).
pub fn segmented(ui: &mut Ui, items: &[&str], selected: usize) -> Option<usize> {
    let mut out = None;
    egui::Frame::new().fill(bg(3)).corner_radius(255).inner_margin(4).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            for (i, it) in items.iter().enumerate() {
                let on = i == selected;
                let text = if on { bold(*it, 13.0).color(pal().on_accent) } else { RichText::new(*it).size(13.0).color(SUBTLE) };
                let b = egui::Button::new(text).fill(if on { accent() } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, BTN_H - 8.0));
                if ui.add(b).clicked() { out = Some(i); }
            }
        });
    });
    out
}

/// Small pill toggle (chips).
pub fn chip(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (accent_bg(), accent_text()) } else { (bg(3), SUBTLE) };
    ui.add(egui::Button::new(RichText::new(label).size(13.0).color(col)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0)))
}

/// One UI menu row: 40 px, label left, shortcut right in the secondary colour.
pub fn menu_item(ui: &mut Ui, label: &str, keys: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).size(14.0)).shortcut_text(RichText::new(keys).size(12.5).color(MUTED)).min_size(vec2(ui.available_width(), 40.0)))
}

/// Section title inside a panel.
pub fn title(ui: &mut Ui, t: &str) { ui.label(bold(t, 17.0)); }

struct Panels<'a> { app: &'a mut App }

impl TabViewer for Panels<'_> {
    type Tab = Tab;
    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        bold(match tab {
            Tab::Project => "Project", Tab::Viewer => "Composition", Tab::Effects => "Effects & presets", Tab::Controls => "Effect controls",
            Tab::Timeline => "Timeline", Tab::RenderQueue => "Render queue",
        }, 14.5).into()
    }
    fn id(&mut self, tab: &mut Tab) -> egui::Id { egui::Id::unique(("tab", *tab as u8)) }
    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        match tab {
            Tab::Project => project::ui(ui, self.app),
            Tab::Viewer => viewer::ui(ui, self.app),
            Tab::Effects => effects::ui(ui, self.app),
            Tab::Controls => controls::ui(ui, self.app),
            Tab::Timeline => timeline::ui(ui, self.app),
            Tab::RenderQueue => render_queue::ui(ui, self.app),
        }
    }
    fn is_closeable(&self, _tab: &Tab) -> bool { false }
    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] { match tab { Tab::Project | Tab::Effects | Tab::Controls | Tab::RenderQueue => [false, true], _ => [false, false] } }
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    shortcuts::handle(ui.ctx(), app);
    settings::window(ui.ctx(), app);
    dialogs::show(ui.ctx(), app);
    if let Some(p) = &mut app.picker {
        if let Some(paths) = p.show(ui.ctx()) {
            app.picker = None;
            if !paths.is_empty() { app.import(paths, false); }
        }
    }

    let g0 = glass(bg(0), app);
    ui.visuals_mut().panel_fill = g0;
    egui::Panel::top("topbar").exact_size(60.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 8 }))
        .show(ui, |ui| top_bar(ui, app));
    if status_has_content(app) {
        egui::Panel::bottom("statusbar").exact_size(32.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin::symmetric(16, 4)))
            .show(ui, |ui| status_bar(ui, app));
    }

    // panels look like One UI cards: rounded, separated by black gaps
    let card = glass(bg(2), app);
    let mut style = DockStyle::from_egui(ui.style());
    style.dock_area_padding = Some(egui::Margin { left: 12, right: 12, top: 4, bottom: 12 });
    style.tab_bar.bg_fill = card;
    style.tab_bar.height = 44.0;
    style.tab_bar.corner_radius = CornerRadius { nw: CARD_R, ne: CARD_R, sw: 0, se: 0 };
    style.tab_bar.hline_color = Color32::TRANSPARENT;
    style.tab_bar.inner_margin = egui::Margin { left: 12, right: 12, top: 4, bottom: 0 };
    style.tab_bar.show_scroll_bar_on_overflow = false;
    style.tab.tab_body.bg_fill = card;
    style.tab.tab_body.corner_radius = CornerRadius { nw: 0, ne: 0, sw: CARD_R, se: CARD_R };
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.tab_body.inner_margin = egui::Margin { left: 16, right: 16, top: 8, bottom: 16 };
    for (st, txt) in [(&mut style.tab.active, TEXT), (&mut style.tab.focused, TEXT), (&mut style.tab.inactive, MUTED), (&mut style.tab.hovered, SUBTLE),
                      (&mut style.tab.active_with_kb_focus, TEXT), (&mut style.tab.inactive_with_kb_focus, MUTED), (&mut style.tab.focused_with_kb_focus, TEXT)] {
        st.bg_fill = Color32::TRANSPARENT;
        st.outline_color = Color32::TRANSPARENT;
        st.text_color = txt;
        st.corner_radius = CornerRadius::same(255);
    }
    style.tab.hline_below_active_tab_name = true;
    style.separator.color_idle = Color32::TRANSPARENT;
    style.separator.color_hovered = accent().gamma_multiply(0.6);
    style.separator.color_dragged = accent();
    style.separator.width = 12.0;
    style.main_surface_border_stroke = Stroke::NONE;
    let mut dock = std::mem::replace(&mut app.dock, egui_dock::DockState::new(vec![]));
    // panels can be rearranged by dragging their tabs, but never closed by accident
    // (no per-tab ×, no "close all" × in the tab bar, no tab context menu)
    DockArea::new(&mut dock).style(style).show_close_buttons(false).show_add_buttons(false).show_leaf_collapse_buttons(false)
        .show_leaf_close_all_buttons(false).tab_context_menus(false)
        .show_inside(ui, &mut Panels { app });
    app.dock = dock;
}

/// Left: menu, breadcrumb, composition name + facts, tools. Right: RAM preview, Render, undo/redo,
/// Settings. Every control is 36 px high so the rows line up.
fn top_bar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let more = cmd(ui, RichText::new(format!("{}  More", ic::MENU)).size(14.0)).on_hover_text("Project, import, render queue, settings");
        egui::Popup::menu(&more).show(|ui| more_menu(ui, app));
        // breadcrumb back to the parent composition
        if let Some(&parent) = app.nav.last() {
            let pname = app.proj.comp(parent).map(|c| c.name.clone()).unwrap_or_default();
            if cmd(ui, format!("{}  {pname}", ic::BACK)).on_hover_text("Back to the parent composition").clicked() {
                app.nav.pop();
                app.open_comp(parent, false);
            }
        }
        ui.add_space(4.0);
        let c = app.comp();
        let info = format!("{}×{} · {} fps · {} s", c.w, c.h, fmt_fps(c.fps), fmt_fps((c.duration * 10.0).round() / 10.0));
        let (id, name) = (c.id, c.name.clone());
        let r = ui.add(egui::Label::new(bold(name, 22.0)).sense(egui::Sense::click()).selectable(false)).on_hover_text("Composition settings (Ctrl+K)");
        if r.clicked() { app.dialog = Some(dialogs::comp_dialog(app, Some(id))); }
        ui.label(RichText::new(info).size(13.0).color(MUTED));
        ui.add_space(12.0);
        let tools = [(Tool::Select, "Select"), (Tool::Hand, "Hand"), (Tool::Anchor, "Anchor"), (Tool::Shape, "Shape"), (Tool::Pen, "Pen mask"), (Tool::Text, "Text")];
        let cur = tools.iter().position(|(t, _)| *t == app.tool).unwrap_or(0);
        let labels = tools.map(|t| t.1);
        if let Some(i) = segmented(ui, &labels, cur) {
            app.tool = tools[i].0;
            app.pen = None;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icon(ui, ic::SETTINGS, "Settings (Ctrl+,)").clicked() { app.settings_open = !app.settings_open; }
            if icon_enabled(ui, ic::REDO, "Redo (Ctrl+Shift+Z)", app.hist.can_redo()).clicked() { app.redo(); }
            if icon_enabled(ui, ic::UNDO, "Undo (Ctrl+Z)", app.hist.can_undo() || app.hist.committed != app.proj).clicked() { app.undo(); }
            if app.upd.chip(ui) { app.request_quit(); }
            ui.add_space(4.0);
            let video = crate::assoc::has(crate::assoc::VIDEO);
            let tip = if video { "Render this composition to MP4 and open it in Cosmos Studio (Ctrl+M adds it to the render queue)" } else { "Render this composition to MP4" };
            let busy = app.rq_active;
            if ui.add_enabled(!busy, egui::Button::new(bold("Render", 14.5).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(88.0, BTN_H)))
                .on_hover_text(tip).on_disabled_hover_text("Rendering…").clicked() { app.render_to_video(); }
            let ram_on = app.ram != Ram::Off;
            let ram = egui::Button::new(RichText::new(if ram_on { "Stop preview" } else { "RAM preview" }).size(14.0).color(if ram_on { accent_text() } else { TEXT }))
                .fill(if ram_on { accent_bg() } else { bg(3) }).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, BTN_H));
            if ui.add(ram).on_hover_text("Render the work area into memory, then play it in real time (0)").clicked() { app.ram_preview(); }
        });
    });
}

pub fn fmt_fps(f: f64) -> String { let s = format!("{f:.3}"); s.trim_end_matches('0').trim_end_matches('.').to_string() }

fn more_menu(ui: &mut Ui, app: &mut App) {
    ui.set_min_width(280.0);
    let item = menu_item;
    if item(ui, "New project", "").clicked() { ui.close(); app.request(crate::app::AfterSave::New); }
    if item(ui, "Open project…", "Ctrl+O").clicked() { ui.close(); shortcuts::open(app); }
    if item(ui, "Save", "Ctrl+S").clicked() { shortcuts::save(app, false); ui.close(); }
    if item(ui, "Save as…", "Ctrl+Shift+S").clicked() { shortcuts::save(app, true); ui.close(); }
    if item(ui, "Safety copies…", "").on_hover_text("Go back to an earlier state that Cosmos Motion kept by itself").clicked() {
        app.dialog = Some(crate::app::Dialog::Copies { crash: false, items: crate::autosave::list(), pick: 0 });
        ui.close();
    }
    ui.separator();
    if item(ui, "Import footage…", "Ctrl+I").clicked() { shortcuts::run("import", app); ui.close(); }
    if item(ui, "Import sound…", "").clicked() { shortcuts::import_sound(app); ui.close(); }
    if item(ui, "Render queue", "").on_hover_text("MP4 (H.264/HEVC) and PNG sequences").clicked() { app.focus_tab(Tab::RenderQueue); ui.close(); }
    ui.separator();
    if item(ui, "Settings", "Ctrl+,").clicked() { app.settings_open = true; ui.close(); }
    if item(ui, "About Cosmos Motion", "").clicked() { app.dialog = Some(crate::app::Dialog::About); ui.close(); }
}

/// The status bar only appears when it has something to say (no GPU name or battery: those are
/// in About and the taskbar).
fn status_has_content(app: &App) -> bool {
    app.cache_used_mb > 0.0 || app.perf_hud || app.rq_progress.is_some() || !app.status.is_empty() || app.power_save
}

fn status_bar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if let Some((p, eta, fps)) = app.rq_progress {
            let eta = if eta.is_finite() { format!(" · {:.0} s left", eta) } else { String::new() };
            ui.add(egui::ProgressBar::new(p).desired_width(140.0).desired_height(8.0).fill(accent()).corner_radius(255));
            ui.label(RichText::new(format!("Rendering {:.0} % · {fps:.0} fps{eta}", p * 100.0)).color(MUTED).size(12.5));
        }
        if app.cache_used_mb > 0.0 {
            ui.label(RichText::new(format!("RAM preview {:.0} / {} MB", app.cache_used_mb, app.cache_mb)).color(MUTED).size(12.5));
        }
        if app.power_save {
            ui.label(RichText::new("Battery saver: half-resolution preview").color(MUTED).size(12.5))
                .on_hover_text("On battery saver (or below 20 % on battery) the viewer renders at half resolution and RAM preview uses at most 256 MB.");
        }
        if app.perf_hud {
            let (fps, ms, mb) = app.perf;
            let hw = if app.hw_decode { "hardware video decode" } else { "software video decode" };
            ui.label(RichText::new(format!("{fps:.0} fps · render {ms:.1} ms · {mb:.0} MB RAM")).color(MUTED).size(12.5)).on_hover_text(format!("{} · {hw}", app.gpu_name));
        }
        if !app.status.is_empty() { ui.add(egui::Label::new(RichText::new(app.status.as_str()).color(accent_text()).size(12.5)).truncate()); }
    });
}
