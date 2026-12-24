//! Windows 11 × One UI look shared by every Cosmos Suite app (true black, #17171A cards, One UI
//! blue), Segoe UI Variable + Segoe Fluent Icons, touch-sized controls.

use egui::{Color32, CornerRadius, Stroke, vec2};

use crate::app::App;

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

/// Same order and names in every Cosmos Suite app (suite.json stores the name).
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
/// Windows 11 corner radii: 8 for cards and dialogs, 4 for buttons and rows (asked for the look
/// of Windows Task Manager, so this app differs from the One UI 9 radii in SUITE.md).
pub const CARD_R: u8 = 8;
pub const BTN_R: u8 = 4;

/// A status colour at 18 % over the card colour: the fill behind chips in that colour.
pub fn tint(c: Color32) -> Color32 {
    let k = |a: u8, b: u8| (a as f32 * 0.18 + b as f32 * 0.82).round() as u8;
    let base = bg(2);
    Color32::from_rgb(k(c.r(), base.r()), k(c.g(), base.g()), k(c.b(), base.b()))
}

/// Thin themed scroll bar: a 4 px light handle, always faintly visible, 8 px under the pointer.
pub fn scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        floating: true, bar_width: 8.0, floating_width: 4.0, floating_allocated_width: 0.0, handle_min_length: 32.0,
        bar_inner_margin: 4.0, bar_outer_margin: 2.0, foreground_color: true,
        dormant_background_opacity: 0.0, active_background_opacity: 0.0, interact_background_opacity: 0.25,
        dormant_handle_opacity: 0.22, active_handle_opacity: 0.35, interact_handle_opacity: 0.6,
        ..egui::style::ScrollStyle::floating()
    }
}

/// Windows 11 (build 22000+)? Mica and Acrylic exist only there; on Windows 10 a see-through window would show
/// what's behind it. Build number from KUSER_SHARED_DATA.NtBuildNumber (0x7FFE0260, fixed since Windows NT and
/// readable in every process), so no extra Windows API is needed.
pub fn win11() -> bool {
    let build = unsafe { std::ptr::read_volatile(0x7FFE_0260 as *const u32) };
    build >= 22000
}

/// (backdrop index, palette index) from %LOCALAPPDATA%\GalaxyStudio\suite.json (written by the
/// other Cosmos apps' Appearance settings; Cosmos Tasks only follows it).
pub fn load_look() -> (usize, usize) {
    let j: serde_json::Value = std::fs::read(crate::sys::shell::suite_dir().join("suite.json")).ok()
        .and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let key = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let b = key("backdrop").and_then(|s| BACKDROPS.iter().position(|x| *x == s)).unwrap_or(1);
    let b = if win11() { b } else { 0 };
    let p = key("palette").and_then(|s| PALETTES.iter().position(|x| x.name.eq_ignore_ascii_case(&s))).unwrap_or(DEFAULT_PALETTE);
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
    // raised surfaces (menus, popups): #1F1F1F with a 1 px white 8 % edge
    v.window_fill = bg(3);
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
    v.window_corner_radius = CornerRadius::same(CARD_R);
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(150) };
    v.extreme_bg_color = bg(3);
    v.faint_bg_color = bg(2);
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = pal().accent_bg;
    v.selection.stroke = Stroke::new(1.0, pal().accent_text);
    v.text_cursor.stroke = Stroke::new(2.0, accent());
    v.hyperlink_color = pal().accent_text;
    v.menu_corner_radius = CornerRadius::same(CARD_R);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(BTN_R);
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
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 34.0; // touch-friendly on the 13.3" touchscreen
        s.spacing.scroll = scroll_style();
        s.spacing.menu_margin = egui::Margin::same(8);
        s.animation_time = 0.15;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
    });
}

