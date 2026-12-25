//! The window: look and widgets shared by the pages, the bar with the open documents, and what lies on top.

pub mod canvas;
pub mod checks;
pub mod dialogs;
pub mod home;
pub mod icons;
pub mod settings;
pub mod toolbar;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, vec2};

use crate::app::App;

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
    // "Windows 11 × One UI" = the One UI 9 dark tokens with Cosmos Notes' own accent, close to the
    // orange of Samsung Notes. accent_bg = accent at 18 % over the card colour.
    Palette {
        accent: Color32::from_rgb(0xFF, 0x7A, 0x45), accent_text: Color32::from_rgb(0xFF, 0xA8, 0x82), accent_bg: Color32::from_rgb(0x41, 0x29, 0x1F), on_accent: Color32::from_rgb(0x1C, 0x0E, 0x07),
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
/// One UI radii: cards 26, list groups 20, menus 16 (buttons are pills).
pub const CARD_R: u8 = 26;
pub const GROUP_R: u8 = 20;
pub const MENU_R: u8 = 16;

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, app: &App) -> Color32 {
    let a = if app.translucent_ok { app.set.backdrop.panel_alpha() } else { 1.0 };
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

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// Card/section title (One UI section: 15/600).
pub fn title(ui: &mut Ui, t: &str) { ui.label(bold(t, 15.0)); }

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

/// Frosted surface (popups, floating bars): raised card, ~92 % opaque, 1 px white 8 % border, soft shadow.
pub fn frosted() -> egui::Frame {
    let c = bg(3);
    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 235)).stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(130) })
}


/// Round button with a line icon; `on` = selected.
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str, on: bool) -> egui::Response { icon_sized(ui, icon, tip, on, 36.0, 20.0) }

pub fn icon_sized(ui: &mut Ui, icon: &str, tip: &str, on: bool, size: f32, pic: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    let enabled = ui.is_enabled();
    if on { ui.painter().circle_filled(r.center(), size / 2.0, pal().accent_bg); } else if resp.hovered() && enabled { ui.painter().circle_filled(r.center(), size / 2.0, bg(4)); }
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(pic, pic)), icon, if !enabled { DISABLED } else if on { accent_text() } else { TEXT });
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// Pill with an icon in front of its text.
pub fn icon_pill(ui: &mut Ui, icon: &str, label: &str, fill: Color32, text: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.into(), egui::FontId::proportional(13.5), text);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 48.0, 36.0), egui::Sense::click());
    let f = if resp.hovered() { if fill == Color32::TRANSPARENT { bg(3) } else { fill.lerp_to_gamma(Color32::WHITE, 0.08) } } else { fill };
    ui.painter().rect_filled(r, 255.0, f);
    icons::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(22.0, 0.0), vec2(18.0, 18.0)), icon, text);
    ui.painter().galley(egui::pos2(r.left() + 36.0, r.center().y - g.size().y / 2.0), g, text);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// One line of a menu: icon, name and shortcut.
pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, keys: &str) -> egui::Response {
    let c = if ui.is_enabled() { TEXT } else { DISABLED };
    let g = ui.painter().layout_no_wrap(label.into(), egui::FontId::proportional(14.0), c);
    let k = ui.painter().layout_no_wrap(keys.into(), egui::FontId::proportional(12.0), MUTED);
    let w = (g.size().x + 44.0 + if keys.is_empty() { 12.0 } else { k.size().x + 36.0 }).max(ui.available_width().min(320.0)).max(ui.min_rect().width());
    let (r, resp) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::click());
    if resp.hovered() { ui.painter().rect_filled(r, 10.0, bg(4)); }
    if !icon.is_empty() { icons::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(18.0, 0.0), vec2(18.0, 18.0)), icon, c); }
    ui.painter().galley(egui::pos2(r.left() + 36.0, r.center().y - g.size().y / 2.0), g, c);
    ui.painter().galley(egui::pos2(r.right() - k.size().x - 12.0, r.center().y - k.size().y / 2.0), k, MUTED);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

/// Chunky One UI slider: 10 px rail, 20 px thumb.
pub fn slider(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, width: f32) -> egui::Response {
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 28.0), egui::Sense::click_and_drag());
    let rail = Rect::from_center_size(rect.center(), vec2(width - 20.0, 10.0));
    if let Some(p) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        let n = lo + ((p.x - rail.left()) / rail.width()).clamp(0.0, 1.0) * (hi - lo);
        if n != *v { *v = n; resp.mark_changed(); }
    }
    let x = rail.left() + (*v - lo) / (hi - lo) * rail.width();
    let p = ui.painter();
    p.rect_filled(rail, 255.0, pal().rail);
    p.rect_filled(Rect::from_min_max(rail.min, egui::pos2(x, rail.bottom())), 255.0, accent());
    p.circle_filled(egui::pos2(x, rail.center().y), 10.0, Color32::WHITE);
    resp
}

/// Everything in the window.
pub fn draw(ui: &mut Ui, app: &mut App) {
    let ctx = ui.ctx().clone();
    app.tick();
    let g0 = glass(bg(0), app);
    ui.visuals_mut().panel_fill = g0;
    egui::Panel::top("tabs").show_separator_line(false).exact_size(56.0).frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 16, top: 10, bottom: 6 })).show(ui, |ui| tabs(ui, app));
    if app.tab.is_some() { toolbar::panels(ui, app, g0); } else {
        crate::pen::set_area([0.0; 4]);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(g0).inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 16 })).show(ui, |ui| home::ui(ui, app));
    }
    // after the page has taken what was typed before the shortcut, or Ctrl+S would miss the last letters
    keys(&ctx, app);
    settings::window(&ctx, app);
    dialogs::window(&ctx, app);
    toast(&ctx, app);
}

/// Shortcuts that work wherever the keyboard is.
fn keys(ctx: &egui::Context, app: &mut App) {
    use egui::{Key, KeyboardShortcut as S, Modifiers as M};
    if app.ask.is_some() { return; }
    let hit = |m: M, k: Key| { let h = ctx.input_mut(|i| i.consume_shortcut(&S::new(m, k))); if h { ctx.request_repaint(); } h };
    let cs = M::COMMAND | M::SHIFT;
    if hit(cs, Key::S) { app.export("docx"); }
    if hit(M::COMMAND, Key::S) && let Some(i) = app.tab { app.save(i); if app.tabs[i].format == crate::editor::Format::Note { app.say("Notes save by themselves."); } }
    if hit(cs, Key::N) { app.new_note(false); }
    if hit(M::COMMAND, Key::N) { app.new_note(true); }
    if hit(M::COMMAND, Key::O) { app.open_dialog(); }
    if hit(M::COMMAND, Key::P) { app.print(); }
    if hit(M::COMMAND, Key::W) && let Some(i) = app.tab { app.close(i, false); }
    if hit(M::COMMAND, Key::Comma) { app.settings_open = !app.settings_open; }
    if hit(cs, Key::Tab) || hit(M::COMMAND, Key::Tab) {
        let n = app.tabs.len();
        if n > 0 { let back = ctx.input(|i| i.modifiers.shift); let i = match app.tab { Some(i) if back => (i + n - 1) % n, Some(i) => (i + 1) % n, None => 0 }; app.show(i); }
    }
    if app.tab.is_some() {
        if hit(M::COMMAND, Key::F) || hit(M::COMMAND, Key::H) {
            if let Some(e) = app.ed() && !e.sel.empty() && e.sel.from.para == e.sel.to.para { let (a, b) = e.sel.range(); let t = e.doc.paras[a.para].text[a.off..b.off].to_string(); app.find.what = t; }
            app.find.open = true;
            app.find.focus = true;
        }
        if hit(M::NONE, Key::F7) { app.next_mistake(); }
        if hit(M::NONE, Key::F3) { app.jump(1); }
        if hit(M::SHIFT, Key::F3) { app.jump(-1); }
        if hit(M::COMMAND, Key::Plus) || hit(M::COMMAND, Key::Equals) { canvas::zoom_step(app, 1); }
        if hit(M::COMMAND, Key::Minus) { canvas::zoom_step(app, -1); }
        if hit(M::COMMAND, Key::Num0) { canvas::zoom_step(app, 0); }
    } else if hit(M::COMMAND, Key::F) { ctx.memory_mut(|m| m.request_focus(home::search_id())); }
}

/// The library, the open documents, a new one, settings.
fn tabs(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if icon_sized(ui, icons::HOME, "Library", app.tab.is_none(), 40.0, 21.0).clicked() { app.home(); }
        let (mut show, mut close) = (None, None);
        let room = ui.available_width() - 150.0;
        let n = app.tabs.len().max(1) as f32;
        let w = ((room - n * 6.0) / n).clamp(56.0, 210.0);
        egui::ScrollArea::horizontal().max_width(room.max(60.0)).auto_shrink([true, false]).show(ui, |ui| {
            ui.horizontal_centered(|ui| for (i, e) in app.tabs.iter().enumerate() {
                let on = app.tab == Some(i);
                let (r, resp) = ui.allocate_exact_size(vec2(w, 38.0), egui::Sense::click());
                let resp = resp.on_hover_text(e.path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Not saved yet".into()));
                if on { ui.painter().rect_filled(r, 255.0, bg(3)); } else if resp.hovered() { ui.painter().rect_filled(r, 255.0, bg(2)); }
                let c = if on { TEXT } else { MUTED };
                let x = Rect::from_center_size(r.right_center() - vec2(19.0, 0.0), vec2(26.0, 26.0));
                let mut job = egui::text::LayoutJob::simple_singleline(e.name(), egui::FontId::proportional(13.5), c);
                job.wrap = egui::text::TextWrapping::truncate_at_width(w - 52.0);
                let g = ui.painter().layout_job(job);
                ui.painter().galley(egui::pos2(r.left() + 18.0, r.center().y - g.size().y / 2.0), g, c);
                let cr = ui.interact(x, ui.scope_id().with(("close", e.key)), egui::Sense::click());
                // a dot instead of the cross: this file has changes that aren't saved
                if e.format != crate::editor::Format::Note && e.unsaved() && !cr.hovered() { ui.painter().circle_filled(x.center(), 4.0, accent()); }
                else if on || resp.hovered() || cr.hovered() { if cr.hovered() { ui.painter().circle_filled(x.center(), 13.0, bg(4)); } icons::paint(ui.painter(), x.shrink(5.0), icons::CLOSE, MUTED); }
                if cr.clicked() || resp.middle_clicked() { close = Some(i); } else if resp.clicked() { show = Some(i); }
                if on { resp.scroll_to_me(None); }
            });
        });
        if let Some(i) = show { app.show(i); }
        if let Some(i) = close { app.close(i, false); }
        let add = icon_button(ui, icons::PLUS, "New", false);
        egui::Popup::menu(&add).show(|ui| new_menu(ui, app));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, icons::GEAR, "Settings (Ctrl+,)", app.settings_open).clicked() { app.settings_open = !app.settings_open; }
            if app.upd.chip(ui) { app.request_quit(); }
        });
    });
}

pub fn new_menu(ui: &mut Ui, app: &mut App) {
    ui.set_min_width(250.0);
    if menu_item(ui, icons::PEN, "Handwritten note", "Ctrl+N").clicked() { app.new_note(true); }
    if menu_item(ui, icons::NOTE, "Text document", "Ctrl+Shift+N").clicked() { app.new_note(false); }
    ui.separator();
    if menu_item(ui, icons::FOLDER, "Open file…", "Ctrl+O").clicked() { app.open_dialog(); }
}

fn toast(ctx: &egui::Context, app: &App) {
    let Some((t, _)) = &app.toast else { return };
    egui::Area::new(egui::Id::unique("toast")).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -56.0)).order(egui::Order::Foreground).interactable(false).show(ctx, |ui| {
        frosted().corner_radius(255).inner_margin(egui::Margin::symmetric(20, 12)).show(ui, |ui| { ui.set_max_width(700.0); ui.label(RichText::new(t).size(14.0)); });
    });
}

/// A switch with its text behind it.
pub fn switch(ui: &mut Ui, on: &mut bool, text: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(14.0), TEXT);
    let (r, mut resp) = ui.allocate_exact_size(vec2(44.0 + 12.0 + g.size().x, 32.0), Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, text));
    let k = ui.ctx().animate_bool(resp.id, *on);
    let b = Rect::from_center_size(egui::pos2(r.left() + 22.0, r.center().y), vec2(44.0, 24.0));
    let fill = if *on { accent() } else if resp.hovered() { Color32::from_gray(0x4A) } else { Color32::from_gray(0x3A) };
    ui.painter().rect_filled(b, 12.0, fill);
    if resp.has_focus() { ui.painter().rect_stroke(b.expand(2.0), 14.0, egui::Stroke::new(1.5, accent_text()), egui::StrokeKind::Outside); }
    ui.painter().circle_filled(egui::pos2(egui::lerp(b.left() + 12.0..=b.right() - 12.0, k), b.center().y), 9.0, Color32::WHITE);
    ui.painter().galley(egui::pos2(b.right() + 12.0, r.center().y - g.size().y / 2.0), g, TEXT);
    resp
}
