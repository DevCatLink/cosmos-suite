//! Look of the suite (Windows 11 × One UI 9 tokens, SUITE.md) with Cosmos AI's colours: the
//! #7C5CFF → #3E91FF gradient on primary actions and the selection, #6E74FF where one colour is
//! needed. Palettes, fonts, icon glyphs and the few custom widgets (One UI switch, segmented
//! pills, gradient button) shared by the overlay and Settings.

pub mod overlay;
pub mod settings;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

pub struct Palette {
    pub name: &'static str,
    /// Window background.
    pub bar: Color32,
    /// Cards and sheets (#171717).
    pub item: Color32,
    /// Raised items inside cards (#1F1F1F).
    pub raised: Color32,
    /// Pressed / hover (#2A2A2A).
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
    // One UI 9 tokens with the Cosmos AI accent (solid fallback of the purple → blue gradient).
    Palette {
        name: "Windows 11 × One UI",
        bar: Color32::from_rgb(0, 0, 0), item: Color32::from_rgb(0x17, 0x17, 0x17), raised: Color32::from_rgb(0x1F, 0x1F, 0x1F),
        hover: Color32::from_rgb(0x2A, 0x2A, 0x2A), line: Color32::from_rgb(0x2E, 0x2E, 0x2E),
        accent: Color32::from_rgb(0x6E, 0x74, 0xFF), accent_text: Color32::from_rgb(0xA1, 0xA5, 0xFF),
        accent_bg: Color32::from_rgb(0x27, 0x28, 0x41),
        on_accent: Color32::WHITE, text: Color32::from_rgb(0xFA, 0xFA, 0xFA), muted: Color32::from_rgb(0xA6, 0xA6, 0xAB),
    },
    Palette {
        name: "Orange",
        bar: Color32::from_rgb(15, 15, 17), item: Color32::from_rgb(30, 30, 34), raised: Color32::from_rgb(37, 37, 42), hover: Color32::from_rgb(44, 44, 50),
        line: Color32::from_rgb(42, 42, 48), accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138),
        accent_bg: Color32::from_rgb(0x47, 0x24, 0x12),
        on_accent: Color32::from_rgb(23, 17, 13), text: Color32::from_rgb(231, 231, 235), muted: Color32::from_rgb(156, 156, 166),
    },
    Palette {
        name: "Windows 11 classic",
        bar: Color32::from_rgb(28, 28, 28), item: Color32::from_rgb(45, 45, 45), raised: Color32::from_rgb(50, 50, 50), hover: Color32::from_rgb(56, 56, 56),
        line: Color32::from_rgb(60, 60, 60), accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255),
        accent_bg: Color32::from_rgb(0x10, 0x33, 0x45),
        on_accent: Color32::BLACK, text: Color32::from_rgb(240, 240, 240), muted: Color32::from_rgb(160, 160, 160),
    },
];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
#[inline] pub fn pal() -> &'static Palette { &PALETTES[PALETTE.load(std::sync::atomic::Ordering::Relaxed)] }

/// Cosmos AI gradient ends (only with the One UI palette; the others use their flat accent).
pub fn gradient() -> (Color32, Color32) {
    if PALETTE.load(std::sync::atomic::Ordering::Relaxed) == 0 { (Color32::from_rgb(0x7C, 0x5C, 0xFF), Color32::from_rgb(0x3E, 0x91, 0xFF)) }
    else { (pal().accent, pal().accent) }
}
pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
/// Card / list-group / menu radii and the spacing scale (SUITE.md).
pub const R_CARD: u8 = 26;
pub const R_GROUP: u8 = 20;

/// A filled rounded rectangle with a left → right gradient (tessellated once, then recoloured
/// per vertex, so the anti-aliased edge keeps its feathering).
pub fn gradient_rect(painter: &egui::Painter, rect: egui::Rect, radius: impl Into<CornerRadius>, a: Color32, b: Color32) {
    let mut mesh = egui::Mesh::default();
    let ppp = painter.ctx().pixels_per_point();
    let mut t = egui::epaint::Tessellator::new(ppp, egui::epaint::TessellationOptions::default(), [1, 1], Vec::new());
    t.tessellate_rect(&egui::epaint::RectShape::filled(rect, radius, Color32::WHITE), &mut mesh);
    for v in &mut mesh.vertices {
        let k = ((v.pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        let mix = Color32::from_rgb(
            egui::lerp(a.r() as f32..=b.r() as f32, k) as u8,
            egui::lerp(a.g() as f32..=b.g() as f32, k) as u8,
            egui::lerp(a.b() as f32..=b.b() as f32, k) as u8);
        v.color = mix.gamma_multiply(v.color.a() as f32 / 255.0);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Primary pill button in the Cosmos AI gradient.
pub fn gradient_button(ui: &mut Ui, text: RichText, min_h: f32) -> egui::Response {
    let (a, b) = gradient();
    let galley = egui::WidgetText::from(text.color(pal().on_accent)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
    let size = vec2(galley.size().x + 36.0, min_h.max(galley.size().y + 12.0));
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let (a, b) = if resp.is_pointer_button_down_on() { (a.gamma_multiply(0.85), b.gamma_multiply(0.85)) } else if resp.hovered() { (lighten(a), lighten(b)) } else { (a, b) };
        gradient_rect(ui.painter(), rect, CornerRadius::same(255), a, b);
        ui.painter().galley(rect.center() - galley.size() * 0.5, galley, pal().on_accent);
    }
    resp
}

fn lighten(c: Color32) -> Color32 {
    let l = |v: u8| (v as f32 + (255.0 - v as f32) * 0.12) as u8;
    Color32::from_rgb(l(c.r()), l(c.g()), l(c.b()))
}

/// Frosted surface (SUITE.md: #0B0B0F tint + 1 px white 8 % border) for the overlay's toolbar,
/// sheet and hints. They sit over the frozen screen, which egui can't blur, so the tint is denser.
pub fn frosted(radius: u8) -> egui::Frame {
    egui::Frame::new().fill(Color32::from_rgba_unmultiplied(0x0B, 0x0B, 0x0F, 235)).corner_radius(radius)
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(20)))
        .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(140) })
}

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const SEARCH: &str = "\u{E721}";
    pub const LENS: &str = "\u{E722}"; // camera
    pub const TRANSLATE: &str = "\u{E8C1}";
    pub const CHAT: &str = "\u{E8BD}";
    pub const COPY: &str = "\u{E8C8}";
    pub const PHOTO: &str = "\u{E91B}";
    pub const SAVE: &str = "\u{E74E}";
    pub const SHARE: &str = "\u{E72D}";
    pub const EDIT: &str = "\u{E70F}";
    pub const MAIL: &str = "\u{E715}";
    pub const LINK: &str = "\u{E71B}";
    pub const PHONE: &str = "\u{E717}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const QR: &str = "\u{ED14}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const CIRCLE: &str = "\u{EA3A}"; // ring
    pub const RECT: &str = "\u{E7A8}"; // crop-like rectangle
    pub const TEXT: &str = "\u{E8D2}"; // "T" font glyph
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const PEN: &str = "\u{EDC6}";
    pub const FOLDER: &str = "\u{E838}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const RECORD: &str = "\u{E7C8}";
    pub const CHECK: &str = "\u{E73E}";
}

pub fn apply_theme(ctx: &egui::Context) {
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
    ctx.set_fonts(fonts);
    apply_visuals(ctx);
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
    v.widgets.noninteractive.corner_radius = CornerRadius::same(12);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(255);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.inactive.bg_fill = p.raised;
    v.widgets.inactive.weak_bg_fill = p.raised;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = p.hover;
    v.widgets.active.weak_bg_fill = p.hover;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(12.0, 6.0);
        s.spacing.interact_size.y = 32.0; // touch-friendly on the 13.3" touchscreen
        s.interaction.tooltip_delay = 0.3;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
        s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, egui::FontFamily::Name("bold".into())));
    });
}

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

/// One UI switch: a pill track with a white knob that slides.
pub fn switch(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let p = pal();
    let (rect, mut resp) = ui.allocate_exact_size(vec2(46.0, 26.0), egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let track = if *on { p.accent } else { p.hover };
    ui.painter().rect_filled(rect, 13.0, track);
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 9.5, Color32::WHITE);
    resp
}

/// Segmented pill selector (One UI): returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    egui::Frame::new().fill(p.bar).corner_radius(255).inner_margin(3).stroke(Stroke::new(1.0, p.line)).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for (v, label) in options {
                let sel = *value == *v;
                // One UI: selected = accent at 18 % with accent text
                let (fill, col) = if sel { (p.accent_bg, p.accent_text) } else { (Color32::TRANSPARENT, p.muted) };
                let b = egui::Button::new(RichText::new(*label).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 30.0));
                if ui.add(b).clicked() && !sel { *value = *v; changed = true; }
            }
        });
    });
    changed
}
