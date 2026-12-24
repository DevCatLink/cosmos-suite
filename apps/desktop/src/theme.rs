//! Look of the suite (Windows 11 × One UI 9, true black & blue): palettes, fonts, icon glyphs and the
//! small custom controls (One UI switch, segmented pills, glass cards) used by widgets and Settings.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

pub struct Palette {
    pub name: &'static str,
    pub bg: Color32,
    pub card: Color32,
    pub item: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub on_accent: Color32,
    pub text: Color32,
    pub muted: Color32,
}

pub const PALETTES: [Palette; 4] = [
    // The suite's look, as One UI 9 dark tokens (SUITE.md): #000 background, #171717
    // cards, #1F1F1F raised, #2A2A2A pressed, #2E2E2E dividers, One UI system blue; accent_bg =
    // accent at 18 % over the card, accent_text = accent lightened ~35 %.
    Palette {
        name: "Windows 11 × One UI",
        bg: Color32::from_rgb(0, 0, 0), card: Color32::from_rgb(0x17, 0x17, 0x17), item: Color32::from_rgb(0x1f, 0x1f, 0x1f),
        hover: Color32::from_rgb(0x2a, 0x2a, 0x2a), line: Color32::from_rgb(0x2e, 0x2e, 0x2e), accent: Color32::from_rgb(0x3e, 0x91, 0xff),
        accent_text: Color32::from_rgb(0x8b, 0xbd, 0xff), accent_bg: Color32::from_rgb(0x1e, 0x2d, 0x41), on_accent: Color32::WHITE,
        text: Color32::from_rgb(0xfa, 0xfa, 0xfa), muted: Color32::from_rgb(0xa6, 0xa6, 0xab),
    },
    Palette {
        name: "Orange",
        bg: Color32::from_rgb(15, 15, 17), card: Color32::from_rgb(30, 30, 34), item: Color32::from_rgb(40, 40, 46),
        hover: Color32::from_rgb(50, 50, 56), line: Color32::from_rgb(42, 42, 48), accent: Color32::from_rgb(240, 122, 62),
        accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(70, 36, 18), on_accent: Color32::from_rgb(23, 17, 13),
        text: Color32::from_rgb(231, 231, 235), muted: Color32::from_rgb(156, 156, 166),
    },
    Palette {
        name: "Windows 11 classic",
        bg: Color32::from_rgb(28, 28, 28), card: Color32::from_rgb(40, 40, 40), item: Color32::from_rgb(50, 50, 50),
        hover: Color32::from_rgb(60, 60, 60), line: Color32::from_rgb(64, 64, 64), accent: Color32::from_rgb(76, 194, 255),
        accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(16, 50, 70), on_accent: Color32::BLACK,
        text: Color32::from_rgb(240, 240, 240), muted: Color32::from_rgb(160, 160, 160),
    },
    // shellkit: blue-grey #12141a, panels #1b1e27, hover #272b37, accent #5b8cff
    Palette {
        name: "shellkit",
        bg: Color32::from_rgb(0x12, 0x14, 0x1a), card: Color32::from_rgb(0x1b, 0x1e, 0x27), item: Color32::from_rgb(0x22, 0x26, 0x32),
        hover: Color32::from_rgb(0x27, 0x2b, 0x37), line: Color32::from_rgb(0x2a, 0x2e, 0x3a), accent: Color32::from_rgb(0x5b, 0x8c, 0xff), accent_text: Color32::from_rgb(0x9d, 0xb8, 0xff), accent_bg: Color32::from_rgb(0x26, 0x32, 0x50),
        on_accent: Color32::WHITE,
        text: Color32::from_rgb(0xe6, 0xe9, 0xf2), muted: Color32::from_rgb(0x8b, 0x93, 0xa7),
    },
];

static PALETTE: AtomicUsize = AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(Ordering::Relaxed)] }

/// Widget card fill: true black glass over the wallpaper.
pub fn glass() -> Color32 { Color32::from_rgba_unmultiplied(0, 0, 0, 150) }
pub const CARD_RADIUS: f32 = 26.0;
/// Frosted surfaces (menus, popups): #0B0B0F tint over the blur, ~60 % (opaque-ish without blur).
pub const FROST_TINT: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0f);
/// 1 px white 8 % inner border of frosted surfaces and widget cards.
pub fn edge() -> Color32 { Color32::from_white_alpha(20) }
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x5a, 0x52);
pub const GOOD: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
/// One attention colour for the newer widgets (holidays, a timer's end, a shortened clipboard copy).
pub const ATTN: Color32 = Color32::from_rgb(0xff, 0xad, 0x5c);
pub const DISABLED: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x60);

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const SETTINGS: &str = "\u{E713}";
    pub const EDIT: &str = "\u{E70F}";
    pub const ADD: &str = "\u{E710}";
    pub const REMOVE: &str = "\u{E738}";
    pub const SEARCH: &str = "\u{E721}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const NEXT: &str = "\u{E893}";
    pub const PREV: &str = "\u{E892}";
    pub const MUSIC: &str = "\u{E8D6}";
    pub const WIFI: &str = "\u{E701}";
    pub const BLUETOOTH: &str = "\u{E702}";
    pub const SAVER: &str = "\u{EBC0}";
    pub const BRIGHT: &str = "\u{E706}";
    pub const DARK: &str = "\u{E708}";
    pub const DND: &str = "\u{E7ED}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const LAPTOP: &str = "\u{E7F8}";
    pub const MAIL: &str = "\u{E715}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const PHOTO: &str = "\u{E91B}";
    pub const APPS: &str = "\u{ECAA}";
    pub const RECENT: &str = "\u{E81C}";
    pub const WEATHER: &str = "\u{E9CA}";
    pub const FOLDER: &str = "\u{E838}";
    pub const RESIZE: &str = "\u{E740}";
    pub const RING: &str = "\u{EA8F}";
    pub const DISPLAY: &str = "\u{E7F4}";
}

/// Font files are read once per process and shared by every egui context (FontData clones share
/// the bytes), so a second window or the Settings page costs no extra font memory.
fn font_defs() -> &'static egui::FontDefinitions {
    static DEFS: OnceLock<egui::FontDefinitions> = OnceLock::new();
    DEFS.get_or_init(|| {
        let mut fonts = egui::FontDefinitions::default();
        // Segoe UI Variable is the Windows 11 UI font; icons come from Segoe Fluent Icons (else MDL2).
        let font_dir = std::env::var("WINDIR").map(|w| format!(r"{w}\Fonts")).unwrap_or_else(|_| r"C:\Windows\Fonts".into());
        let read = |f: &str| std::fs::read(format!(r"{font_dir}\{f}")).ok();
        if let Some(b) = read("SegUIVar.ttf").or_else(|| read("segoeui.ttf")) {
            fonts.font_data.insert("segoe".into(), egui::FontData::from_owned(b).into());
            fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "segoe".into());
        }
        let mut bold = Vec::new();
        if let Some(b) = read("segoeuib.ttf") {
            fonts.font_data.insert("segoe-bold".into(), egui::FontData::from_owned(b).into());
            bold.push("segoe-bold".to_string());
        }
        let mut semibold = Vec::new();
        if let Some(b) = read("seguisb.ttf") {
            fonts.font_data.insert("segoe-semibold".into(), egui::FontData::from_owned(b).into());
            semibold.push("segoe-semibold".to_string());
        }
        let mut light = Vec::new();
        if let Some(b) = read("segoeuil.ttf") {
            // the big One UI clock digits are thin
            fonts.font_data.insert("segoe-light".into(), egui::FontData::from_owned(b).into());
            light.push("segoe-light".to_string());
        }
        semibold.extend(bold.iter().cloned());
        semibold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
        bold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
        light.extend(fonts.families[&egui::FontFamily::Proportional].clone());
        if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) {
            // icons live in the Private Use Area, so they never clash with text glyphs
            fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into());
            fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
            bold.push("icons".into());
            light.push("icons".into());
        }
        fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
        fonts.families.insert(egui::FontFamily::Name("semibold".into()), semibold);
        fonts.families.insert(egui::FontFamily::Name("light".into()), light);
        fonts
    })
}

pub fn apply_theme(ctx: &egui::Context) {
    ctx.set_fonts(font_defs().clone());
    apply_visuals(ctx);
}

pub fn apply_visuals(ctx: &egui::Context) {
    let p = pal();
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    // raised surfaces (combo lists, tooltips): #1F1F1F, 16 px menu corners, 1 px white 8 % edge
    v.window_fill = p.item;
    v.window_stroke = Stroke::new(1.0, edge());
    v.window_corner_radius = CornerRadius::same(CARD_RADIUS as u8);
    v.menu_corner_radius = CornerRadius::same(16);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) };
    v.extreme_bg_color = p.item;
    v.override_text_color = Some(p.text);
    v.weak_text_color = Some(p.muted);
    v.selection.bg_fill = p.accent_bg;
    v.selection.stroke = Stroke::new(1.0, p.accent_text);
    v.hyperlink_color = p.accent_text;
    v.text_cursor.stroke = Stroke::new(2.0, p.accent);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.inactive.bg_fill = p.item;
    v.widgets.inactive.weak_bg_fill = p.item;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.hover;
    v.widgets.open.weak_bg_fill = p.hover;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 36.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.scroll = egui::style::ScrollStyle {
            // thin themed bar: 4 px light handle, 8 px under the pointer, no track until hovered
            floating: true, bar_width: 8.0, floating_width: 4.0, floating_allocated_width: 0.0, handle_min_length: 32.0,
            bar_inner_margin: 4.0, bar_outer_margin: 2.0, foreground_color: true,
            dormant_background_opacity: 0.0, active_background_opacity: 0.0, interact_background_opacity: 0.25,
            dormant_handle_opacity: 0.22, active_handle_opacity: 0.35, interact_handle_opacity: 0.6,
            ..egui::style::ScrollStyle::floating()
        };
        s.interaction.tooltip_delay = 0.4;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        // One UI 9 page title: 28 px semibold
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(28.0, egui::FontFamily::Name("bold".into())));
    });
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}
pub fn font_bold(size: f32) -> egui::FontId { egui::FontId::new(size, egui::FontFamily::Name("bold".into())) }
pub fn font_semibold(size: f32) -> egui::FontId { egui::FontId::new(size, egui::FontFamily::Name("semibold".into())) }
pub fn font_light(size: f32) -> egui::FontId { egui::FontId::new(size, egui::FontFamily::Name("light".into())) }
pub fn font(size: f32) -> egui::FontId { egui::FontId::proportional(size) }

/// Paint one line of text no wider than `max_w`, cut with "…" when it doesn't fit (widget labels
/// never run into their neighbours or past the card).
pub fn text_fit(p: &egui::Painter, pos: egui::Pos2, align: egui::Align2, text: &str, font: egui::FontId, color: Color32, max_w: f32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping { max_width: max_w.max(8.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let g = p.layout_job(job);
    let r = align.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
}

/// One UI switch: a pill track with a white knob that slides.
pub fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(46.0, 26.0), egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let track = if *on { p.accent } else { p.hover };
    ui.painter().rect_filled(rect, 13.0, track);
    if !*on { ui.painter().rect_stroke(rect, 13.0, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 9.5, Color32::WHITE);
    resp
}

/// A settings row: label (+ optional hint) on the left, a switch on the right.
pub fn switch_row(ui: &mut Ui, label: &str, hint: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.set_min_height(48.0);
        ui.vertical(|ui| {
            ui.label(label);
            if !hint.is_empty() { ui.label(RichText::new(hint).small().color(pal().muted)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { changed = switch(ui, on).changed(); });
    });
    changed
}

/// Segmented pill selector (One UI): returns true when the value changed.
pub fn segmented<T: PartialEq + Clone>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    egui::Frame::new().fill(p.bg).corner_radius(255).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal_wrapped(|ui| {
            for (v, label) in options {
                let sel = *value == *v;
                let (fill, col) = if sel { (p.accent, p.on_accent) } else { (Color32::TRANSPARENT, p.muted) };
                let b = egui::Button::new(RichText::new(*label).color(col).size(13.5)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0));
                if ui.add(b).clicked() && !sel { *value = v.clone(); changed = true; }
            }
        });
    });
    changed
}

/// Filled accent pill button.
pub fn accent_button(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal();
    ui.add(egui::Button::new(RichText::new(text).color(p.on_accent)).fill(p.accent).corner_radius(255).min_size(vec2(0.0, 40.0)))
}

/// Neutral pill button.
pub fn pill(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Button::new(text).fill(pal().item).corner_radius(255).min_size(vec2(0.0, 40.0)))
}

/// Soft One UI card shadow.
pub fn shadow(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    let s = egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(90) };
    painter.add(s.as_shape(rect, CornerRadius::same(radius.min(255.0) as u8)));
}

/// A titled settings card (a group of rows).
pub fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal();
    // One UI section label (13 px semibold, secondary) above a 20 px list group
    if !title.is_empty() { ui.add_space(8.0); ui.horizontal(|ui| { ui.add_space(16.0); ui.label(bold(title, 13.0).color(p.muted)); }); }
    egui::Frame::new().fill(p.card).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    }).inner
}
