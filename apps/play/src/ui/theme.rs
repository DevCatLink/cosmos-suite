//! One UI 9 dark theme shared by every Cosmos Suite app (SUITE.md "One UI 9 colour theme"):
//! true black background, calm monotone #171717 cards, and Cosmos Play's own accent, the purple of
//! Samsung's Game Launcher (#B45CFF), used only for selected states, switches, primary buttons,
//! progress and focus rings. Segoe UI Variable + Segoe Fluent Icons, touch-sized controls.

use egui::{Color32, CornerRadius, Stroke, vec2};

pub struct Palette {
    pub name: &'static str,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_bg: Color32,
    pub on_accent: Color32,
    /// 0 title bar, 1 window, 2 cards, 3 raised items, 4 hover / pressed
    pub bg: [Color32; 5],
    pub line: Color32,
}

/// Same order and names in every Cosmos Suite app (suite.json stores the name). The suite
/// palette "Windows 11 × One UI" now means the One UI 9 tokens with the app's own accent.
pub const PALETTES: [Palette; 3] = [
    Palette { name: "Orange",
        accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138), accent_bg: Color32::from_rgb(58, 42, 33), on_accent: Color32::from_rgb(23, 17, 13),
        bg: [Color32::from_rgb(15, 15, 17), Color32::from_rgb(20, 20, 23), Color32::from_rgb(24, 24, 28), Color32::from_rgb(34, 34, 39), Color32::from_rgb(52, 52, 59)],
        line: Color32::from_rgb(42, 42, 48) },
    Palette { name: "Windows 11 (black & blue)",
        accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255), accent_bg: Color32::from_rgb(12, 42, 60), on_accent: Color32::BLACK,
        bg: [Color32::from_rgb(6, 6, 8), Color32::from_rgb(12, 12, 14), Color32::from_rgb(17, 17, 20), Color32::from_rgb(32, 32, 36), Color32::from_rgb(50, 50, 56)],
        line: Color32::from_rgb(38, 38, 43) },
    // One UI 9 tokens; accent = Game Launcher purple, accent-bg = accent at 18 % over #171717,
    // accent text = accent lightened ~35 %.
    Palette { name: "Windows 11 × One UI",
        accent: Color32::from_rgb(0xB4, 0x5C, 0xFF), accent_text: Color32::from_rgb(0xCE, 0x95, 0xFF), accent_bg: Color32::from_rgb(0x33, 0x23, 0x41), on_accent: Color32::WHITE,
        bg: [Color32::BLACK, Color32::BLACK, Color32::from_rgb(0x17, 0x17, 0x17), Color32::from_rgb(0x1F, 0x1F, 0x1F), Color32::from_rgb(0x2A, 0x2A, 0x2A)],
        line: Color32::from_rgb(0x2E, 0x2E, 0x2E) },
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
/// Frosted surfaces drawn over the stream: the suite's #0B0B0F tint (no blur behind a flip-model
/// swap chain, so a little more opaque than the taskbar's glass).
pub const GLASS: Color32 = Color32::from_rgba_premultiplied(10, 10, 13, 230);
pub const GLASS_EDGE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);
pub const PILL: CornerRadius = CornerRadius::same(255);
/// One UI radii.
pub const R_CARD: u8 = 26;
pub const R_GROUP: u8 = 20;
pub const R_MENU: u8 = 16;

/// (backdrop index, palette index) from %LOCALAPPDATA%\GalaxyStudio\suite.json (written by the
/// other Cosmos apps' Appearance settings). Cosmos Play follows the palette; it is always solid
/// (a flip-model swap chain for the stream, no Mica).
pub fn load_look() -> (usize, usize) {
    let j: serde_json::Value = std::fs::read(crate::sys::shell::suite_dir().join("suite.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let key = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let b = key("backdrop").and_then(|s| BACKDROPS.iter().position(|x| *x == s)).unwrap_or(1);
    let p = key("palette").and_then(|s| PALETTES.iter().position(|x| x.name.eq_ignore_ascii_case(&s))).unwrap_or(DEFAULT_PALETTE);
    (b, p)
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
    // pop-up menus and tooltips: One UI menu card (#121214-ish raised surface, 16 px, 1 px edge)
    v.window_fill = Color32::from_rgb(0x1A, 0x1A, 0x1A);
    v.window_stroke = Stroke::new(1.0, line());
    v.window_corner_radius = CornerRadius::same(R_MENU);
    v.window_shadow = egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(140) };
    v.popup_shadow = v.window_shadow;
    v.menu_corner_radius = CornerRadius::same(R_MENU);
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(2);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = accent().gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, accent());
    v.hyperlink_color = pal().accent_text;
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
    v.widgets.active.bg_fill = bg(4);
    v.widgets.active.weak_bg_fill = bg(4);
    v.widgets.open.weak_bg_fill = bg(4);
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // One UI spacing scale: 4 / 8 / 12 / 16 / 24 / 32
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.interact_size.y = 44.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.scroll.bar_width = 8.0;
        s.animation_time = 0.12;
        s.interaction.tooltip_delay = 0.35;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(13.0));
    });
}
