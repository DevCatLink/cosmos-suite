//! UI: theme, top bar, page bar and the dockable Resolve-style workspace.

mod deliver;
mod inspector;
mod library;
mod menu;
mod settings;
pub mod shortcuts;
mod timeline;
mod viewer;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};
use egui_dock::{DockArea, Style as DockStyle, TabViewer};

use crate::app::{App, Tab};

/// Colour palette, switchable at runtime (Settings → Theme).
pub struct Palette { pub accent: Color32, pub accent_text: Color32, pub accent_bg: Color32, pub on_accent: Color32, pub bg: [Color32; 5], pub line: Color32 }

pub const PALETTES: [Palette; 3] = [
    // warm orange on graphite
    Palette {
        accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(58, 42, 33), on_accent: Color32::from_rgb(23, 17, 13),
        bg: [Color32::from_rgb(15, 15, 17), Color32::from_rgb(20, 20, 23), Color32::from_rgb(24, 24, 28), Color32::from_rgb(34, 34, 39), Color32::from_rgb(52, 52, 59)],
        line: Color32::from_rgb(42, 42, 48),
    },
    // Windows 11: near-black layers with the default Windows blue accent (dark-mode shade)
    Palette {
        accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(12, 42, 60), on_accent: Color32::from_rgb(0, 0, 0),
        bg: [Color32::from_rgb(6, 6, 8), Color32::from_rgb(12, 12, 14), Color32::from_rgb(17, 17, 20), Color32::from_rgb(32, 32, 36), Color32::from_rgb(50, 50, 56)],
        line: Color32::from_rgb(38, 38, 43),
    },
    // Windows 11 × One UI 9 (SUITE.md tokens): true black window, #171717 cards, #1F1F1F raised,
    // #2A2A2A pressed, #2E2E2E dividers, and Samsung Studio's violet #8C6CFF as the accent
    // (accent-bg = accent at 18 % over #171717, accent text = accent lightened ~35 %).
    Palette {
        accent: Color32::from_rgb(0x8C, 0x6C, 0xFF), accent_text: Color32::from_rgb(0xB4, 0x9F, 0xFF), accent_bg: Color32::from_rgb(0x2C, 0x26, 0x41), on_accent: Color32::from_rgb(255, 255, 255),
        bg: [Color32::from_rgb(0, 0, 0), Color32::from_rgb(0, 0, 0), Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E),
    },
];

pub const PALETTE_NAMES: [&str; 3] = ["Orange", "Windows 11 (black & blue)", "Windows 11 × One UI"];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }
#[inline] pub fn accent() -> Color32 { pal().accent }
#[inline] pub fn accent_text() -> Color32 { pal().accent_text }
#[inline] pub fn accent_bg() -> Color32 { pal().accent_bg }
#[inline] pub fn bg(i: usize) -> Color32 { pal().bg[i] }
#[inline] pub fn line() -> Color32 { pal().line }
// One UI 9 text and state tokens (shared by every palette)
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
/// Spacing scale (4/8/12/16/24/32) and radii from SUITE.md.
pub mod sp { pub const XS: f32 = 4.0; pub const S: f32 = 8.0; pub const M: f32 = 12.0; pub const L: f32 = 16.0; pub const XL: f32 = 24.0; }
pub const R_CARD: u8 = 26;
pub const R_GROUP: u8 = 20;
pub const R_MENU: u8 = 16;
/// Height of every toolbar control (pills, segmented groups, icon buttons): one row, one baseline.
pub const CTRL_H: f32 = 36.0;
pub const VIDEO: Color32 = Color32::from_rgb(54, 101, 156);
pub const AUDIO: Color32 = Color32::from_rgb(47, 110, 74);
/// Titles get a muted rose so they never read as the violet selection/accent colour.
pub const TITLE: Color32 = Color32::from_rgb(150, 74, 120);
pub const PLAYHEAD: Color32 = Color32::from_rgb(255, 74, 61);

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.backdrop.panel_alpha() } else { 1.0 };
    if a >= 1.0 { return c; }
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

/// The fonts of the app, read from Windows.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI ships with Windows: crisp at 1080p and no font files to bundle.
    // Windows 11 icon font (Segoe Fluent Icons), falling back to Segoe MDL2 Assets on Windows 10.
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-bold", "segoeuib.ttf"), ("icons", "SegoeIcons.ttf"), ("icons-mdl2", "segmdl2.ttf")] {
        if name == "icons-mdl2" && fonts.font_data.contains_key("icons") { continue; }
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
        // icons live in the Private Use Area, so they never clash with text glyphs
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
    v.panel_fill = bg(2);
    v.window_fill = bg(2);
    v.extreme_bg_color = bg(1);
    v.faint_bg_color = bg(3);
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = accent();
    // One UI 9: buttons, combo boxes and single-line fields are pills; frames/cards set their own radius.
    v.handle_shape = egui::style::HandleShape::Circle;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(255);
    }
    v.widgets.noninteractive.corner_radius = CornerRadius::same(12);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, line());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, MUTED);
    v.widgets.inactive.bg_fill = bg(3);
    v.widgets.inactive.weak_bg_fill = bg(3);
    v.widgets.hovered.bg_fill = bg(4);
    v.widgets.hovered.weak_bg_fill = bg(4);
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = bg(4);
    v.widgets.active.weak_bg_fill = bg(4);
    v.widgets.open.weak_bg_fill = bg(4);
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.slider_trailing_fill = true;
    v.window_corner_radius = CornerRadius::same(R_CARD);
    v.menu_corner_radius = CornerRadius::same(R_MENU);
    v.window_stroke = Stroke::new(1.0, line());
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(160) };
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(sp::S, sp::S);
        s.spacing.button_padding = vec2(sp::M, 6.0);
        s.spacing.interact_size.y = 32.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.slider_rail_height = 10.0; // One UI 9's chunky sliders
        s.spacing.slider_width = 160.0;
        // One UI type scale at this density: body 14, secondary 12, section 13 semibold, titles bold
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(18.0, egui::FontFamily::Name("bold".into())));
    });
}

/// Segoe Fluent Icons / MDL2 code points.
pub mod ic {
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const CUT: &str = "\u{E8C6}";
    pub const DELETE: &str = "\u{E74D}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const EXPORT: &str = "\u{E896}";
    pub const ADD: &str = "\u{E710}";
    pub const FX: &str = "\u{E790}";
    pub const TRANSITION: &str = "\u{E8AB}";
    pub const POWER: &str = "\u{E7E8}";
    pub const SEARCH: &str = "\u{E721}";
    pub const CLOSE: &str = "\u{E711}";
    pub const UP: &str = "\u{E70E}";
    pub const SAVE: &str = "\u{E74E}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const CHECK: &str = "\u{E73E}";
    pub const SETTINGS: &str = "\u{E713}";
}

/// Keyframe diamond centred at `c` (half-diagonal `r`): filled, or an outline when `fill` is None.
pub fn diamond(p: &egui::Painter, c: egui::Pos2, r: f32, fill: Option<Color32>, stroke: Stroke) {
    let pts = vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)];
    p.add(egui::Shape::convex_polygon(pts, fill.unwrap_or(Color32::TRANSPARENT), stroke));
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// Segment of a segmented control (inside `segmented`): accent-tinted when selected.
pub fn pill(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let (fill, col) = if on { (accent_bg(), accent_text()) } else { (Color32::TRANSPARENT, MUTED) };
    ui.add(egui::Button::new(RichText::new(label).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE)
        .corner_radius(255).min_size(vec2(0.0, CTRL_H - 6.0)))
}

/// One UI segmented control: a #1F1F1F pill holding `pill`s, CTRL_H tall like every toolbar control.
pub fn segmented<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    // Always lay the segments out in one row: inside a top-down panel (the Library) the frame's
    // ui is vertical, which stacked the pills into a column with the pill background around them.
    egui::Frame::new().fill(bg(3)).corner_radius(255).inner_margin(3).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            add(ui)
        }).inner
    }).inner
}

/// Toolbar pill (icon + optional label). `on`: Some(state) makes it an on/off toggle (accent when on).
pub fn tool(ui: &mut Ui, icon: &str, label: &str, on: Option<bool>, hint: &str) -> egui::Response {
    let active = on == Some(true);
    let col = if active { accent_text() } else if on.is_some() { MUTED } else { TEXT };
    let text = if label.is_empty() { RichText::new(icon).size(15.0) } else if icon.is_empty() { RichText::new(label).size(13.0) } else { RichText::new(format!("{icon}  {label}")).size(13.0) };
    let min_w = if label.is_empty() { CTRL_H } else { 0.0 };
    ui.add(egui::Button::new(text.color(col)).fill(if active { accent_bg() } else { bg(3) }).stroke(Stroke::NONE)
        .corner_radius(255).min_size(vec2(min_w, CTRL_H))).on_hover_text(hint)
}

/// Thin vertical divider between toolbar groups.
pub fn group_gap(ui: &mut Ui) {
    ui.add_space(sp::XS);
    let (r, _) = ui.allocate_exact_size(vec2(1.0, CTRL_H - 12.0), egui::Sense::hover());
    ui.painter().rect_filled(r, 0.0, line());
    ui.add_space(sp::XS);
}

/// Section label inside a panel (One UI: 13 semibold, secondary colour, no caps).
pub fn section_label(ui: &mut Ui, t: &str) {
    ui.label(bold(t, 13.0).color(MUTED));
}

pub fn accent_button(ui: &mut Ui, label: &str, size: egui::Vec2) -> egui::Response {
    ui.add_sized(size, egui::Button::new(bold(label, 15.0).color(pal().on_accent)).fill(accent()).corner_radius(255))
}

/// Run a sibling Cosmos Suite app (`<own exe dir>\..\<Stem>\<Stem>.exe`); None if it isn't installed.
pub fn sibling(stem: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.parent()?.join(stem).join(format!("{stem}.exe"));
    p.exists().then_some(p)
}

/// Reveal a file: Cosmos Files when installed, else Explorer.
pub fn reveal(path: &std::path::Path) {
    use std::os::windows::process::CommandExt; // quotes around the whole argument, as `arg` sets them, make Explorer open Documents
    match sibling("GalaxyFiles") {
        Some(f) => { let _ = std::process::Command::new(f).arg("--select").arg(path).spawn(); }
        None => { let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn(); }
    }
}

struct Viewer<'a> { app: &'a mut App }

impl TabViewer for Viewer<'_> {
    type Tab = Tab;
    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let t = match tab { Tab::Library => "Library", Tab::Viewer => "Viewer", Tab::Inspector => "Inspector", Tab::Timeline => "Timeline", Tab::Deliver => "Deliver" };
        bold(t, 16.0).into()
    }
    fn id(&mut self, tab: &mut Tab) -> egui::Id { egui::Id::NULL.with(*tab as u8) }
    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        match tab {
            Tab::Library => library::ui(ui, self.app),
            Tab::Viewer => viewer::ui(ui, self.app),
            Tab::Inspector => inspector::ui(ui, self.app),
            Tab::Timeline => timeline::ui(ui, self.app),
            Tab::Deliver => deliver::ui(ui, self.app),
        }
    }
    fn is_closeable(&self, _tab: &Tab) -> bool { false }
    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] { match tab { Tab::Inspector | Tab::Deliver | Tab::Library => [false, true], _ => [false, false] } }
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    // During the frame everything sees the skimmer the viewer's picture was rendered for (S splits
    // there, the viewer labels it); the timeline proposes the new one in `skim_next` while the
    // mouse is over its tracks, and it takes over at the end. Any other frame it's gone.
    shortcuts::handle(ui.ctx(), app);
    app.skim_next = None;
    settings::window(ui.ctx(), app);

    let (g0, g2) = (glass(bg(0), app), glass(bg(2), app));
    ui.painter().rect_filled(ui.max_rect(), 0.0, glass(bg(1), app));
    ui.visuals_mut().panel_fill = g2;
    egui::Panel::top("topbar").exact_size(56.0).frame(egui::Frame::new().fill(g2).inner_margin(egui::Margin::symmetric(16, 10)))
        .show(ui, |ui| top_bar(ui, app));
    egui::Panel::bottom("pagebar").exact_size(28.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin::symmetric(16, 4)))
        .show(ui, |ui| page_bar(ui, app));

    // Panels are One UI–style cards: the window colour shows in the gaps between them.
    let mut style = DockStyle::from_egui(ui.style());
    style.dock_area_padding = Some(egui::Margin { left: 8, right: 8, top: 8, bottom: 4 });
    style.tab_bar.bg_fill = g2;
    style.tab_bar.height = 40.0;
    style.tab_bar.corner_radius = CornerRadius { nw: R_CARD, ne: R_CARD, sw: 0, se: 0 };
    style.tab_bar.hline_color = Color32::TRANSPARENT;
    style.tab.tab_body.bg_fill = g2;
    style.tab.tab_body.corner_radius = CornerRadius { nw: 0, ne: 0, sw: R_CARD, se: R_CARD };
    style.tab.tab_body.stroke = Stroke::NONE;
    style.tab.hline_below_active_tab_name = false;
    style.main_surface_border_stroke = Stroke::NONE;
    style.tab.active.bg_fill = g2;
    for ts in [&mut style.tab.active, &mut style.tab.inactive, &mut style.tab.focused, &mut style.tab.hovered,
               &mut style.tab.active_with_kb_focus, &mut style.tab.inactive_with_kb_focus, &mut style.tab.focused_with_kb_focus] {
        ts.outline_color = Color32::TRANSPARENT;
        ts.corner_radius = CornerRadius::same(255);
    }
    style.tab.inactive.bg_fill = g2;
    style.tab.hovered.bg_fill = glass(bg(3), app);
    style.tab.active.text_color = TEXT;
    style.tab.inactive.text_color = MUTED;
    style.tab.focused.bg_fill = g2;
    style.tab.focused.text_color = TEXT;
    style.separator.color_idle = glass(bg(1), app);
    style.separator.color_hovered = accent().gamma_multiply(0.6);
    style.separator.width = 8.0;
    let mut dock = std::mem::replace(&mut app.dock, egui_dock::DockState::new(vec![]));
    DockArea::new(&mut dock).style(style).show_close_buttons(false).show_add_buttons(false)
        .show_leaf_close_all_buttons(false).show_leaf_collapse_buttons(false)
        .show_inside(ui, &mut Viewer { app });
    app.dock = dock;
    // the timeline is hidden: no place for the menu
    if std::mem::take(&mut app.marker_wanted) { app.marker(ui.max_rect().center()); }
    menu::ui(ui.ctx(), app);
    attributes_question(ui.ctx(), app);
    save_question(ui.ctx(), app);
    if app.leaving.is_none() { restore_question(ui.ctx(), app); }

    let prev_skim = app.skim;
    app.skim = app.skim_next.take().filter(|_| app.skim_on && !app.playing);
    // "Moving" lasts 120 ms after the skimmer last changed: meanwhile the viewer shows quick
    // nearest-keyframe previews; one frame after that it decodes the exact frame, then nothing
    // runs until the mouse moves again (idle CPU 0).
    const SETTLE: f64 = 0.12;
    let moved_id = egui::Id::NULL.with("skim-moved");
    let now = ui.input(|i| i.time);
    if app.skim.is_some() && app.skim != prev_skim { ui.data_mut(|d| d.insert_temp(moved_id, now)); }
    let since = now - ui.data(|d| d.get_temp::<f64>(moved_id)).unwrap_or(f64::NEG_INFINITY);
    let was_moving = app.skim_moving;
    app.skim_moving = app.skim.is_some() && since < SETTLE;
    if app.skim_moving {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(SETTLE - since + 0.005));
    } else if was_moving && app.skim.is_some() {
        app.frame_dirty = true;
    }
    if app.skim != prev_skim {
        // the viewer follows the mouse; leaving the timeline returns it to the playhead frame
        app.frame_dirty = true;
        if app.skim.is_some() && !app.hint_split {
            app.hint_split = true;
            app.status = "Tip: S splits at the mouse, ← → step frames, P turns skimming off.".into();
            app.save_view_prefs();
        }
    }
}

/// "29.97", "30", "23.976": frame rate without trailing zeros.
pub fn fps_label(fps: f64) -> String {
    let t = format!("{fps:.3}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

pub const FRAME_RATES: [f64; 8] = [24000.0 / 1001.0, 24.0, 25.0, 30000.0 / 1001.0, 30.0, 50.0, 60000.0 / 1001.0, 60.0];

/// "50%": playback speed.
pub fn speed_label(s: f64) -> String { format!("{}%", fps_label(s * 100.0)) }

fn top_bar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = sp::S;
        let (r, _) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 9.0, accent());
        let c = r.center();
        ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-5.0, -7.0), c + vec2(8.0, 0.0), c + vec2(-5.0, 7.0)], pal().on_accent, Stroke::NONE));
        ui.label(bold("Cosmos Studio", 17.0));
        ui.add_space(sp::M);
        // project name: looks like a title, edits in place (frame shows only on hover/focus)
        let name = egui::TextEdit::singleline(&mut app.proj.name).desired_width(180.0).hint_text("Project name")
            .frame(egui::Frame::NONE).margin(egui::Margin::symmetric(8, 4));
        let r = ui.add(name).on_hover_text("Project name");
        if r.hovered() || r.has_focus() { ui.painter().rect_stroke(r.rect, 255.0, Stroke::new(1.0, line()), egui::StrokeKind::Inside); }
        if r.changed() { app.deliver.name = app.proj.name.clone(); }
        ui.label(RichText::new(format!("{}×{}", app.proj.width, app.proj.height)).color(MUTED).size(13.0));
        egui::ComboBox::from_id_salt("project-fps").width(84.0).height(340.0).selected_text(RichText::new(format!("{} fps", fps_label(app.proj.fps))).size(13.0)).show_ui(ui, |ui| {
            for f in FRAME_RATES {
                if ui.selectable_label((app.proj.fps - f).abs() < 0.002, format!("{} fps", fps_label(f))).clicked() { app.set_fps(f); }
            }
        }).response.on_hover_text("Frame rate of the project. The export can use another one");
        segmented(ui, |ui| {
            let (w, h) = (app.proj.width, app.proj.height);
            let long = w.max(h);
            let short = w.min(h);
            if pill(ui, "16:9", w * 9 == h * 16).on_hover_text("Landscape").clicked() { app.set_format(long, (long * 9 / 16) & !1); }
            if pill(ui, "9:16", w * 16 == h * 9).on_hover_text("Portrait (Reels, Shorts, TikTok)").clicked() { app.set_format(short.max(long * 9 / 16) & !1, long); }
            if pill(ui, "1:1", w == h).on_hover_text("Square").clicked() { app.set_format(short, short); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            if accent_button(ui, &format!("{}  Export", ic::EXPORT), vec2(112.0, CTRL_H)).clicked() { app.focus_tab(Tab::Deliver); }
            if tool(ui, ic::SETTINGS, "", None, "Settings (Ctrl+,)").clicked() { app.settings_open = !app.settings_open; }
            group_gap(ui);
            ui.add_enabled_ui(app.hist.can_redo(), |ui| if tool(ui, ic::REDO, "", None, "Redo (Ctrl+Shift+Z)").clicked() { app.redo(); });
            ui.add_enabled_ui(app.hist.can_undo(), |ui| if tool(ui, ic::UNDO, "", None, "Undo (Ctrl+Z)").clicked() { app.undo(); });
            group_gap(ui);
            if tool(ui, ic::SAVE, "Save", None, "Save project (Ctrl+S)").clicked() { shortcuts::save(app, false); }
            if tool(ui, ic::OPEN, "Open", None, "Open project (Ctrl+O)").clicked() { shortcuts::open(app); }
            if app.export_progress.is_none() && app.upd.chip(ui) { close_for_update(app); }
        });
    });
}

/// "Save changes?" before closing or opening another project. Enter saves, Esc goes back.
fn save_question(ctx: &egui::Context, app: &mut App) {
    let Some(to) = app.leaving.clone() else { return };
    if app.leaving_export { export_question(ctx, app, to); return; }
    let (mut save, mut discard, mut cancel) = (false, false, false);
    let frame = egui::Frame::new().fill(bg(3)).corner_radius(R_CARD).inner_margin(sp::XL);
    let modal = egui::Modal::new(egui::Id::NULL.with("save-question")).frame(frame).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = sp::S;
        ui.add(egui::Label::new(bold(format!("Save changes to \u{201C}{}\u{201D}?", app.proj.name.trim()), 17.0)).wrap());
        ui.add(egui::Label::new(RichText::new(match to {
            crate::app::Leave::Close => "If you close Cosmos Studio without saving, your changes are lost.",
            crate::app::Leave::Open { .. } => "If you open the other project without saving, your changes are lost.",
        }).color(MUTED).size(13.0)).wrap());
        if app.export_progress.is_some() {
            ui.add(egui::Label::new(RichText::new("The export that is running will be cancelled.").color(WARNING).size(13.0)).wrap());
        }
        ui.add_space(sp::S);
        let w = (ui.available_width() - sp::S * 2.0) / 3.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            let quiet = |t: &str| egui::Button::new(RichText::new(t.to_owned()).size(14.0)).fill(bg(4)).corner_radius(255);
            cancel = ui.add_sized(vec2(w, CTRL_H), quiet("Cancel")).clicked();
            discard = ui.add_sized(vec2(w, CTRL_H), quiet("Don't save")).clicked();
            let r = accent_button(ui, "Save", vec2(w, CTRL_H));
            if app.leaving_new { r.request_focus(); }
            save = r.clicked();
        });
    });
    app.leaving_new = false;
    if save {
        shortcuts::save(app, false);
        // the file dialog was cancelled or writing failed (the status line says why): stay here
        if app.unsaved() { app.leaving = None; } else { app.leave_now(to); }
    } else if discard {
        app.leave_now(to);
    } else if cancel || modal.should_close() {
        app.leaving = None;
    }
}

/// The project is saved, but closing would throw away the running export. Enter and Esc keep it.
fn export_question(ctx: &egui::Context, app: &mut App, to: crate::app::Leave) {
    let Some((done, ..)) = app.export_progress else { app.leaving = None; return }; // finished meanwhile
    let (mut stop, mut stay) = (false, false);
    let frame = egui::Frame::new().fill(bg(3)).corner_radius(R_CARD).inner_margin(sp::XL);
    let modal = egui::Modal::new(egui::Id::NULL.with("export-question")).frame(frame).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = sp::S;
        ui.add(egui::Label::new(bold("Stop the export?", 17.0)).wrap());
        ui.add(egui::Label::new(RichText::new(format!("The video is {:.0}% exported. If you close Cosmos Studio now, the export is cancelled.", done * 100.0)).color(MUTED).size(13.0)).wrap());
        ui.add_space(sp::S);
        let w = (ui.available_width() - sp::S) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            stop = ui.add_sized(vec2(w, CTRL_H), egui::Button::new(RichText::new("Stop and close").size(14.0)).fill(bg(4)).corner_radius(255)).clicked();
            let r = accent_button(ui, "Keep exporting", vec2(w, CTRL_H));
            if app.leaving_new { r.request_focus(); }
            stay = r.clicked();
        });
    });
    app.leaving_new = false;
    if stop { app.leave_now(to); } else if stay || modal.should_close() { app.leaving = None; }
}

/// After a crash: "Restore unsaved changes?". Esc leaves the question for the next start.
fn restore_question(ctx: &egui::Context, app: &mut App) {
    let Some((note, n)) = app.autosave.found.first().cloned() else { return };
    let (mut restore, mut no) = (false, false);
    let frame = egui::Frame::new().fill(bg(3)).corner_radius(R_CARD).inner_margin(sp::XL);
    let modal = egui::Modal::new(egui::Id::NULL.with("restore-question")).frame(frame).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.spacing_mut().item_spacing.y = sp::S;
        ui.add(egui::Label::new(bold(format!("Restore changes to \u{201C}{}\u{201D}?", n.name.trim()), 17.0)).wrap());
        ui.add(egui::Label::new(RichText::new(format!("Cosmos Studio ended before they were saved. There is an automatic copy from {}.", crate::autosave::when(crate::autosave::time_of(&n.copy)))).color(MUTED).size(13.0)).wrap());
        ui.add(egui::Label::new(RichText::new("Your project file stays as it is until you save. You find the copies in Settings, Storage.").color(MUTED).size(13.0)).wrap());
        ui.add_space(sp::S);
        let w = (ui.available_width() - sp::S) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            no = ui.add_sized(vec2(w, CTRL_H), egui::Button::new(RichText::new("Don't restore").size(14.0)).fill(bg(4)).corner_radius(255)).clicked();
            restore = accent_button(ui, "Restore", vec2(w, CTRL_H)).clicked();
        });
    });
    if !(restore || no || modal.should_close()) { return; }
    app.autosave.found.remove(0);
    if restore { app.restore(&note, &n); } else if no { let _ = std::fs::remove_file(&note); }
}

/// "Paste attributes": what to take over from the copied clip.
fn attributes_question(ctx: &egui::Context, app: &mut App) {
    if !app.paste_open { return; }
    let (mut paste, mut cancel) = (false, false);
    let has = |audio: bool| app.clipboard.iter().any(|c| (c.kind == crate::model::ClipKind::Audio) == audio);
    let (picture, sound) = (has(false), has(true));
    let fx: Vec<&str> = app.clipboard.iter().find(|c| c.kind != crate::model::ClipKind::Audio).map(|c| c.fx.iter().map(|e| crate::model::fx_def(e.kind).name).collect()).unwrap_or_default();
    let fx = if fx.is_empty() { "The copied clip has none, so this removes them".to_string() } else { format!("{}. Replaces the effects there", fx.join(", ")) };
    let mut a = app.attributes;
    let frame = egui::Frame::new().fill(bg(3)).corner_radius(R_CARD).inner_margin(sp::XL);
    let modal = egui::Modal::new(egui::Id::NULL.with("attributes-question")).frame(frame).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.spacing_mut().item_spacing.y = sp::S;
        ui.add(egui::Label::new(bold("Paste attributes", 17.0)));
        ui.add(egui::Label::new(RichText::new(match app.sel.len() { 1 => "From the copied clip onto the selected clip, with keyframes.".into(), n => format!("From the copied clip onto {n} selected clips, with keyframes.") }).color(MUTED).size(13.0)).wrap());
        ui.add_space(sp::XS);
        for (on, label, detail, ok) in [
            (&mut a.effects, "Effects and colour", fx.as_str(), picture), (&mut a.transform, "Position, zoom, rotation", "", picture),
            (&mut a.crop, "Crop", "", picture), (&mut a.opacity, "Opacity", "", picture), (&mut a.volume, "Volume", "", sound)] {
            ui.add_enabled_ui(ok, |ui| {
                if ok { ui.checkbox(on, RichText::new(label).size(14.0)); } else { ui.checkbox(&mut false, RichText::new(label).size(14.0)); }
                if ok && !detail.is_empty() { ui.add(egui::Label::new(RichText::new(detail).color(MUTED).size(12.0)).truncate()); }
            });
        }
        ui.add_space(sp::S);
        let any = picture && (a.effects || a.transform || a.crop || a.opacity) || sound && a.volume;
        let w = (ui.available_width() - sp::S) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            cancel = ui.add_sized(vec2(w, CTRL_H), egui::Button::new(RichText::new("Cancel").size(14.0)).fill(bg(4)).corner_radius(255)).clicked();
            ui.add_enabled_ui(any, |ui| paste = accent_button(ui, "Paste", vec2(w, CTRL_H)).clicked());
        });
        paste |= any && ui.input(|i| i.key_pressed(egui::Key::Enter)) && ui.memory(|m| m.focused().is_none());
    });
    app.attributes = a;
    if paste { app.paste_open = false; app.paste_attributes(); } else if cancel || modal.should_close() { app.paste_open = false; }
}

/// "Restart to update" / "Roll back": save the project (Cosmos Update reopens it), then close.
pub fn close_for_update(app: &mut App) {
    if app.export_progress.is_some() { app.upd.cancel_exit(); app.status = "Wait for the export to finish, then restart.".into(); return; }
    if !app.proj.clips.is_empty() {
        shortcuts::save(app, false);
        // the file dialog was cancelled or writing failed: stay open
        if app.unsaved() { app.upd.cancel_exit(); return; }
    }
    app.quit = true;
}

/// Thin status line: GPU/decoder, perf overlay, last message. Battery/clock live in the taskbar,
/// so only the "background work paused" state shows here (it explains slower optimizing).
fn page_bar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = sp::S;
        let hw = if app.hw_decode { "hardware decode" } else { "software decode" };
        ui.label(RichText::new(format!("{} · {}", app.gpu_name, hw)).color(MUTED).size(12.0));
        if app.perf_hud {
            let (fps, ms, dec, mb) = app.perf;
            ui.label(RichText::new(format!("·  {fps:.0} fps · render {ms:.1} ms · {dec} decoders · {mb:.0} MB")).color(accent_text()).size(12.0));
        }
        if !app.status.is_empty() {
            // messages are transient: shown for 8 s after they last changed, then the line goes quiet
            let id = egui::Id::NULL.with("status-seen");
            let now = ui.input(|i| i.time);
            let (seen, t0): (String, f64) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            let t0 = if seen != app.status { ui.data_mut(|d| d.insert_temp(id, (app.status.clone(), now))); now } else { t0 };
            if now - t0 > 8.0 { app.status.clear(); } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(8.0 - (now - t0) + 0.05));
                ui.add(egui::Label::new(RichText::new(format!("·  {}", app.status)).color(TEXT).size(12.0)).truncate());
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let p = app.power;
            if p.constrained() {
                let why = if p.saver { "Battery saver" } else { "Low battery" };
                ui.label(RichText::new(format!("{why}: background work paused")).color(WARNING).size(12.0))
                    .on_hover_text("Optimizing media and waveforms resume when you plug in or turn battery saver off.");
            }
        });
    });
}
