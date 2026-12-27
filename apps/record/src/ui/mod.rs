//! Look of the suite (One UI 9 dark tokens, SUITE.md) with Cosmos Record's own accent, the red of
//! Samsung's Screen recorder (#FF4D4D): palettes, fonts, icon glyphs, the frosted glass surfaces
//! (the same look as Cosmos Taskbar's pop-ups) and the few custom widgets (One UI switch, segmented
//! pills, round touch buttons) shared by the toolbar, cards, picker and Settings.

pub mod card;
pub mod hud;
pub mod picker;
pub mod pill;
pub mod settings;


use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

pub struct Palette {
    pub name: &'static str,
    /// Window background.
    pub bar: Color32,
    /// Items, pills, cards.
    pub item: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    /// Tinted chip background.
    pub accent_bg: Color32,
    pub on_accent: Color32,
    pub text: Color32,
    pub muted: Color32,
}

pub const PALETTES: [Palette; 3] = [
    // The suite look the owner approved: true black with One UI blue.
    // One UI 9 tokens; accent = Screen recorder red, accent-bg = accent at 18 % over #171717,
    // accent text = accent lightened ~35 %.
    Palette {
        name: "Windows 11 × One UI",
        bar: Color32::from_rgb(0, 0, 0), item: Color32::from_rgb(0x17, 0x17, 0x17), hover: Color32::from_rgb(0x2a, 0x2a, 0x2a),
        line: Color32::from_rgb(0x2e, 0x2e, 0x2e), accent: Color32::from_rgb(0xff, 0x4d, 0x4d), accent_text: Color32::from_rgb(0xff, 0x8b, 0x8b),
        accent_bg: Color32::from_rgb(0x41, 0x21, 0x21),
        on_accent: Color32::WHITE, text: Color32::from_rgb(0xfa, 0xfa, 0xfa), muted: Color32::from_rgb(0xa6, 0xa6, 0xab),
    },
    Palette {
        name: "Orange",
        bar: Color32::from_rgb(15, 15, 17), item: Color32::from_rgb(30, 30, 34), hover: Color32::from_rgb(44, 44, 50),
        line: Color32::from_rgb(42, 42, 48), accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138),
        accent_bg: Color32::from_rgb(0x47, 0x24, 0x12),
        on_accent: Color32::from_rgb(23, 17, 13), text: Color32::from_rgb(231, 231, 235), muted: Color32::from_rgb(156, 156, 166),
    },
    Palette {
        name: "Windows 11 classic",
        bar: Color32::from_rgb(28, 28, 28), item: Color32::from_rgb(45, 45, 45), hover: Color32::from_rgb(56, 56, 56),
        line: Color32::from_rgb(60, 60, 60), accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255),
        accent_bg: Color32::from_rgb(0x10, 0x33, 0x45),
        on_accent: Color32::BLACK, text: Color32::from_rgb(240, 240, 240), muted: Color32::from_rgb(160, 160, 160),
    },
];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }

/// Raised surface inside cards (One UI "raised card" #1F1F1F), for secondary buttons.
pub const RAISED: Color32 = Color32::from_rgb(0x1f, 0x1f, 0x1f);
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x5a, 0x52);
pub const WARN: Color32 = Color32::from_rgb(0xff, 0xb2, 0x24);
/// One UI radii.
pub const R_CARD: f32 = 26.0;

// ------------------------------------------------------------------ frosted glass (One UI 9)

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
static GLASS: AtomicBool = AtomicBool::new(false);
/// Light glass for buttons on frosted cards (white 7 %), instead of solid grey.
pub const GLASS_ITEM: Color32 = Color32::from_rgba_premultiplied(18, 18, 18, 18);
pub const GLASS_HOVER: Color32 = Color32::from_rgba_premultiplied(31, 31, 31, 31);

pub fn glass_on() -> bool { GLASS.load(Relaxed) }
pub fn set_glass(on: bool) { GLASS.store(on, Relaxed); }

/// The suite's frosted tint: #0B0B0F at ~62 % (the taskbar's menu level) over the blur.
pub fn tint() -> Color32 {
    let a = 0.62;
    Color32::from_rgba_premultiplied((11.0 * a) as u8, (11.0 * a) as u8, (15.0 * a) as u8, (a * 255.0) as u8)
}

thread_local! {
    /// The cards this frame wants blurred behind them: (rect in points, radius, opacity).
    static WANT: std::cell::RefCell<Vec<(egui::Rect, f32, f32)>> = const { std::cell::RefCell::new(Vec::new()) };
}
pub fn take_glass_requests() -> Vec<(egui::Rect, f32, f32)> { WANT.with(|w| std::mem::take(&mut *w.borrow_mut())) }

/// A One UI 9 surface: frosted (blur requested from the window's backdrop, tint, 1 px
/// inner highlight, soft outer shadow) like Cosmos Taskbar's pop-ups, or a solid #171717 card with
/// a 1 px line and the classic shadow when glass is off. `blur`: false where nothing can show
/// through (over the picker's frozen screen), which still gets the same tint and edge.
pub fn surface(painter: &egui::Painter, rect: egui::Rect, radius: f32, blur: bool) {
    let r = CornerRadius::same(radius.clamp(0.0, 255.0) as u8);
    if !glass_on() {
        shadow(painter, rect, radius);
        painter.rect_filled(rect, r, pal().item);
        painter.rect_stroke(rect, r, Stroke::new(1.0, pal().line), egui::StrokeKind::Inside);
        return;
    }
    ring_shadow(painter, rect, radius);
    if blur { WANT.with(|w| w.borrow_mut().push((rect, radius, painter.opacity()))); }
    painter.rect_filled(rect, r, if blur { tint() } else { Color32::from_rgba_premultiplied(9, 9, 12, 225) });
    painter.rect_stroke(rect, r, Stroke::new(1.0, Color32::from_rgba_premultiplied(23, 23, 23, 23)), egui::StrokeKind::Inside);
}

/// Shadow drawn only outside the card (a full shadow would darken the glass from below).
fn ring_shadow(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    const STEPS: usize = 8;
    for i in 0..STEPS {
        let t = (i as f32 + 0.5) / STEPS as f32;
        let e = 1.5 + t * 10.0;
        let a = 0.22 * (1.0 - t) * (1.0 - t);
        let ring = rect.expand(e).translate(vec2(0.0, e * 0.25));
        let rr = CornerRadius::same((radius + e).clamp(0.0, 255.0) as u8);
        painter.rect_stroke(ring, rr, Stroke::new(1.5, Color32::from_black_alpha((a * 255.0) as u8)), egui::StrokeKind::Middle);
    }
}

/// Fill for a secondary button on a surface (light glass on frosted cards, raised grey on solid).
pub fn item_fill() -> Color32 { if glass_on() { GLASS_ITEM } else { RAISED } }

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const VIDEO: &str = "\u{E714}";
    pub const CAMERA: &str = "\u{E722}";
    pub const WEBCAM: &str = "\u{E8B8}";
    pub const MIC: &str = "\u{E720}";
    pub const MUTE: &str = "\u{E74F}";
    pub const VOLUME: &str = "\u{E767}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PLAY: &str = "\u{E768}";
    pub const STOP: &str = "\u{E71A}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const PEN: &str = "\u{E70F}";
    pub const FOLDER: &str = "\u{E838}";
    pub const SHARE: &str = "\u{E72D}";
    pub const DELETE: &str = "\u{E74D}";
    pub const COPY: &str = "\u{E8C8}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const WINDOW_BACK: &str = "\u{E73F}";
    pub const REGION: &str = "\u{E7A8}";
    pub const WINDOW: &str = "\u{E8A7}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const REPLAY: &str = "\u{E81C}";
    pub const GRIP: &str = "\u{E76F}";
    pub const BIG: &str = "\u{E7F4}";
    pub const ADD: &str = "\u{E710}";
    pub const UP: &str = "\u{E70E}";
    pub const DOWN: &str = "\u{E70D}";
    pub const EYE: &str = "\u{E7B3}";
    pub const EYE_OFF: &str = "\u{ED1A}";
    pub const LOCK: &str = "\u{E72E}";
    pub const UNLOCK: &str = "\u{E785}";
    pub const IMAGE: &str = "\u{E8B9}";
    pub const SLIDES: &str = "\u{E786}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const COLOR: &str = "\u{E790}";
    pub const DISPLAY: &str = "\u{E7F8}";
}

thread_local! {
    /// Font files are read once; every window's egui context shares the bytes (Arc).
    static FONTS: std::cell::OnceCell<egui::FontDefinitions> = const { std::cell::OnceCell::new() };
}

pub fn apply_theme(ctx: &egui::Context) {
    ctx.set_fonts(FONTS.with(|f| f.get_or_init(load_fonts).clone()));
    apply_visuals(ctx);
}

fn load_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    // Segoe UI Variable is the Windows 11 UI font; Segoe UI is the fallback. Icons come from
    // Segoe Fluent Icons (Windows 11), else Segoe MDL2 Assets.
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
    bold.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) {
        // icons live in the Private Use Area, so they never clash with text glyphs
        fonts.font_data.insert("icons".into(), egui::FontData::from_owned(b).into());
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
        bold.push("icons".into());
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold);
    fonts
}

pub fn apply_visuals(ctx: &egui::Context) {
    let p = pal();
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = p.item;
    v.extreme_bg_color = p.bar;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.weak_text_color = Some(p.muted);
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(16);
    // buttons sit on cards: light glass when frosted, the raised grey otherwise
    let (item, hover) = if glass_on() { (GLASS_ITEM, GLASS_HOVER) } else { (RAISED, p.hover) };
    v.widgets.inactive.bg_fill = item;
    v.widgets.inactive.weak_bg_fill = item;
    v.widgets.inactive.bg_stroke = Stroke::NONE;
    v.widgets.hovered.bg_fill = hover;
    v.widgets.hovered.weak_bg_fill = hover;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.hover;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // One UI spacing scale (4 / 8 / 12 / 16 / 24 / 32)
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 36.0; // touch-friendly on the 13.3" touchscreen
        s.interaction.tooltip_delay = 0.3;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, egui::FontFamily::Name("bold".into())));
    });
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// One UI switch: a pill track with a white knob that slides.
pub fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(52.0, 30.0), egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let track = if *on { p.accent } else { p.hover };
    ui.painter().rect_filled(rect, 15.0, track);
    if !*on { ui.painter().rect_stroke(rect, 15.0, Stroke::new(1.5, Color32::from_rgb(0x5c, 0x5c, 0x60)), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 15.0..=rect.right() - 15.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 10.5, if *on { Color32::WHITE } else { Color32::from_gray(0xc8) });
    resp
}

/// Segmented pill selector (One UI): returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    egui::Frame::new().fill(item_fill()).corner_radius(255).inner_margin(4).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            // in a row that is filled from the right, the last option comes first
            let back = ui.layout().prefer_right_to_left();
            for i in 0..options.len() {
                let (v, label) = &options[if back { options.len() - 1 - i } else { i }];
                let sel = *value == *v;
                let (fill, col) = if sel { (p.accent, p.on_accent) } else { (Color32::TRANSPARENT, p.text) };
                let b = egui::Button::new(RichText::new(*label).color(col).size(14.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0));
                if ui.add(b).clicked() && !sel { *value = *v; changed = true; }
            }
        });
    });
    changed
}

/// Soft One UI card shadow drawn into transparent window margins.
pub fn shadow(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    let s = egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(115) };
    painter.add(s.as_shape(rect, CornerRadius::same(radius.min(255.0) as u8)));
}

/// Round touch button (44 px, One UI): an icon on a filled circle. `on` = selected (accent tint).
pub fn round(ui: &mut Ui, glyph: &str, on: bool, tip: &str) -> egui::Response {
    // selected = the accent tint (One UI), the solid accent is kept for the record button itself
    round_colored(ui, glyph, if on { pal().accent_bg } else { item_fill() }, if on { pal().accent_text } else { pal().text }, tip)
}

pub fn round_colored(ui: &mut Ui, glyph: &str, fill: Color32, fg: Color32, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::click());
    // premultiplied: lighten by adding white, keeping the alpha (works for glass fills too)
    let lift = |c: Color32| Color32::from_rgba_premultiplied(c.r().saturating_add(16), c.g().saturating_add(16), c.b().saturating_add(16), c.a().saturating_add(16));
    let fill = if resp.is_pointer_button_down_on() { fill.gamma_multiply(0.7) } else if resp.hovered() { lift(fill) } else { fill };
    ui.painter().circle_filled(rect.center(), 22.0, fill);
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(18.0), fg);
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// The record button: a red dot in a ring (or a white square while recording).
pub fn record_button(ui: &mut Ui, recording: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(48.0, 48.0), egui::Sense::click());
    let c = rect.center();
    let red = pal().accent;
    let press = resp.is_pointer_button_down_on();
    ui.painter().circle_filled(c, 24.0, if press { red.gamma_multiply(0.7) } else { red });
    if recording {
        ui.painter().rect_filled(egui::Rect::from_center_size(c, vec2(16.0, 16.0)), 3.0, Color32::WHITE);
    } else {
        ui.painter().circle_stroke(c, 17.0, Stroke::new(2.5, Color32::WHITE));
        ui.painter().circle_filled(c, 12.0, Color32::WHITE);
    }
    resp
}

/// A card with the One UI radius on the panel colour (Settings window).
pub fn card_frame() -> egui::Frame {
    egui::Frame::new().fill(pal().item).corner_radius(R_CARD as u8).inner_margin(egui::Margin::symmetric(20, 16))
}

/// "1:05" / "1:02:03"
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// "12.3 MB" / "1.2 GB"
pub fn size(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.1} MB") }
}
