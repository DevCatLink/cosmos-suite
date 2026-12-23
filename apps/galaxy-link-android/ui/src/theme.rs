//! TRUE BLACK + BLUE (Windows 11 × One UI), sized for touch: big type, 52 pt rows, round cards.

use std::sync::Arc;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};

pub const BG: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x1A);
pub const INNER: Color32 = Color32::from_rgb(0x24, 0x24, 0x28);
pub const HOVER: Color32 = Color32::from_rgb(0x2F, 0x2F, 0x35);
pub const LINE: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x30);
pub const ACCENT: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0xA9, 0xCC, 0xFF);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x0F, 0x27, 0x47);
pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF2, 0xF5);
pub const MUTED: Color32 = Color32::from_rgb(0x9A, 0x9B, 0xA3);
pub const GOOD: Color32 = Color32::from_rgb(0x4C, 0xD9, 0x7B);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x65);

/// One UI card corners.
pub const R_CARD: u8 = 26;
pub const R_ITEM: u8 = 18;
/// Minimum touch target (Material/One UI: 48 dp).
pub const ROW: f32 = 56.0;

/// System fonts instead of bundling egui's (saves ~1.3 MB in the APK).
/// Samsung ships SamsungOne/Roboto; every Android has Roboto in some form.
pub fn fonts(ctx: &egui::Context) {
    const CANDIDATES: &[&str] = &[
        "/system/fonts/SamsungOneUI-Regular.ttf",
        "/system/fonts/Roboto-Regular.ttf",
        "/system/fonts/RobotoStatic-Regular.ttf",
        "/system/fonts/NotoSans-Regular.ttf",
        "/system/fonts/DroidSans.ttf",
    ];
    const SYMBOLS: &[&str] = &["/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf", "/system/fonts/NotoSansSymbols-Regular-Subsetted2.ttf"];
    let mut defs = FontDefinitions::empty();
    let main = CANDIDATES.iter().find_map(|p| std::fs::read(p).ok()).or_else(any_system_font);
    let mut names = Vec::new();
    if let Some(bytes) = main {
        defs.font_data.insert("system".into(), Arc::new(FontData::from_owned(bytes)));
        names.push("system".to_string());
    }
    for (i, p) in SYMBOLS.iter().enumerate() {
        if let Ok(bytes) = std::fs::read(p) {
            let n = format!("symbols{i}");
            defs.font_data.insert(n.clone(), Arc::new(FontData::from_owned(bytes)));
            names.push(n);
        }
    }
    defs.families.insert(FontFamily::Proportional, names.clone());
    defs.families.insert(FontFamily::Monospace, names);
    ctx.set_fonts(defs);
}

fn any_system_font() -> Option<Vec<u8>> {
    std::fs::read_dir("/system/fonts").ok()?.flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "ttf") && !p.to_string_lossy().contains("Emoji"))
        .and_then(|p| std::fs::read(p).ok())
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Heading, FontId::proportional(26.0)),
            (TextStyle::Body, FontId::proportional(17.0)),
            (TextStyle::Button, FontId::proportional(17.0)),
            (TextStyle::Small, FontId::proportional(14.0)),
            (TextStyle::Monospace, FontId::monospace(15.0)),
        ].into();
        s.spacing.item_spacing = egui::vec2(10.0, 10.0);
        s.spacing.button_padding = egui::vec2(18.0, 12.0);
        s.spacing.interact_size.y = 48.0;
        s.spacing.scroll.floating = true;
        s.interaction.tooltip_delay = f32::INFINITY; // no hover on a touchscreen
        let mut v = Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = BG;
        v.faint_bg_color = CARD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT_BG;
        v.selection.stroke = Stroke::new(1.0, ACCENT_TEXT);
        v.hyperlink_color = ACCENT_TEXT;
        let r = CornerRadius::same(R_ITEM);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r;
            w.bg_stroke = Stroke::NONE;
        }
        v.widgets.noninteractive.bg_fill = CARD;
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.inactive.bg_fill = INNER;
        v.widgets.inactive.weak_bg_fill = INNER;
        v.widgets.hovered.bg_fill = HOVER;
        v.widgets.hovered.weak_bg_fill = HOVER;
        v.widgets.active.bg_fill = ACCENT_BG;
        v.widgets.active.weak_bg_fill = ACCENT_BG;
        s.visuals = v;
    });
}

pub fn card() -> egui::Frame {
    egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(R_CARD)).inner_margin(egui::Margin::same(18))
}
