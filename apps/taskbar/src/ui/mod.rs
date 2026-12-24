//! Look of the suite (Windows 11 × One UI 9, true black & blue): palettes, fonts, icon glyphs and
//! the few custom widgets (One UI switch, segmented pills) shared by the bar, popups and Settings.

pub mod bar;
pub mod battery;
pub mod control;
pub mod launcher;
pub mod menu;
pub mod motion;
pub mod nowbar;
pub mod panel;
pub mod peek;
pub mod settings;
pub mod start;
pub mod tray;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

pub struct Palette {
    pub name: &'static str,
    /// Bar / window background.
    pub bar: Color32,
    /// Items, pills, cards.
    pub item: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub on_accent: Color32,
    pub text: Color32,
    pub muted: Color32,
}

/// One UI 9 dark-theme tokens (SUITE.md "One UI 9 colour theme per app"). The taskbar is a
/// "System / Settings / DeX" app: accent = system blue #3E91FF, used only for toggles, selected
/// states, primary buttons and progress; everything else is calm monotone. (Only the tokens
/// the taskbar draws are here; the full list is in SUITE.md.)
pub mod tok {
    use egui::Color32;
    pub const BG: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
    pub const SURFACE: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
    pub const PRESSED: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
    pub const DIVIDER: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
    pub const TEXT: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xfa);
    pub const TEXT2: Color32 = Color32::from_rgb(0xa6, 0xa6, 0xab);
    pub const DESTRUCTIVE: Color32 = Color32::from_rgb(0xff, 0x5a, 0x52);
    pub const DISABLED: Color32 = Color32::from_rgb(0x5c, 0x5c, 0x60);
    pub const SUCCESS: Color32 = Color32::from_rgb(0x3d, 0xdc, 0x84);
    pub const WARNING: Color32 = Color32::from_rgb(0xff, 0xb2, 0x24);
    pub const ACCENT: Color32 = Color32::from_rgb(0x3e, 0x91, 0xff);
    /// accent lightened ~35 % (text/icons on dark)
    pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x82, 0xb8, 0xff);
    /// selected background: accent at 18 % over SURFACE
    pub const ACCENT_BG: Color32 = Color32::from_rgb(0x1e, 0x2d, 0x41);
    /// the same 18 % accent as a premultiplied overlay, for selected rows on glass
    pub const ACCENT_GLASS: Color32 = Color32::from_rgba_premultiplied(11, 26, 46, 46);
    /// Cosmos Record's accent (the recording dot in the status area)
    pub const RECORD: Color32 = Color32::from_rgb(0xff, 0x4d, 0x4d);
}

/// Windows 11 (build 22000+)? Mica and Acrylic exist only there; on Windows 10 a see-through window would show
/// what's behind it. Build number from KUSER_SHARED_DATA.NtBuildNumber (0x7FFE0260, fixed since Windows NT and
/// readable in every process), so no extra Windows API is needed.
pub fn win11() -> bool {
    let build = unsafe { std::ptr::read_volatile(0x7FFE_0260 as *const u32) };
    build >= 22000
}

pub const PALETTES: [Palette; 4] = [
    // The suite look the user approved, now on the One UI 9 tokens: true black with system blue.
    Palette {
        name: "Windows 11 × One UI",
        bar: tok::BG, item: tok::SURFACE, hover: tok::PRESSED,
        line: tok::DIVIDER, accent: tok::ACCENT, accent_text: tok::ACCENT_TEXT,
        on_accent: Color32::WHITE, text: tok::TEXT, muted: tok::TEXT2,
    },
    Palette {
        name: "Orange",
        bar: Color32::from_rgb(15, 15, 17), item: Color32::from_rgb(30, 30, 34), hover: Color32::from_rgb(44, 44, 50),
        line: Color32::from_rgb(42, 42, 48), accent: Color32::from_rgb(240, 122, 62), accent_text: Color32::from_rgb(255, 176, 138),
        on_accent: Color32::from_rgb(23, 17, 13), text: Color32::from_rgb(231, 231, 235), muted: Color32::from_rgb(156, 156, 166),
    },
    Palette {
        name: "Windows 11 classic",
        bar: Color32::from_rgb(28, 28, 28), item: Color32::from_rgb(45, 45, 45), hover: Color32::from_rgb(56, 56, 56),
        line: Color32::from_rgb(60, 60, 60), accent: Color32::from_rgb(76, 194, 255), accent_text: Color32::from_rgb(153, 235, 255),
        on_accent: Color32::BLACK, text: Color32::from_rgb(240, 240, 240), muted: Color32::from_rgb(160, 160, 160),
    },
    // shellkit: blue-grey #12141a, panels #1b1e27, hover #272b37, accent #5b8cff
    Palette {
        name: "shellkit",
        bar: Color32::from_rgb(0x12, 0x14, 0x1a), item: Color32::from_rgb(0x1b, 0x1e, 0x27), hover: Color32::from_rgb(0x27, 0x2b, 0x37),
        line: Color32::from_rgb(0x2a, 0x2e, 0x3a), accent: Color32::from_rgb(0x5b, 0x8c, 0xff), accent_text: Color32::from_rgb(0x9d, 0xb8, 0xff),
        on_accent: Color32::WHITE, text: Color32::from_rgb(0xe6, 0xe9, 0xf2), muted: Color32::from_rgb(0x8b, 0x93, 0xa7),
    },
];

/// The same palettes over frosted glass: items are light glass (white 7 %), not solid grey.
const fn glassy(p: &Palette) -> Palette {
    Palette {
        name: p.name, bar: Color32::from_rgba_premultiplied(0, 0, 0, 72),
        item: Color32::from_rgba_premultiplied(18, 18, 18, 18), hover: Color32::from_rgba_premultiplied(31, 31, 31, 31),
        line: Color32::from_rgba_premultiplied(36, 36, 36, 36), accent: p.accent, accent_text: p.accent_text, on_accent: p.on_accent,
        text: p.text, muted: tok::TEXT2,
    }
}
pub const GLASS_PALETTES: [Palette; 4] = [glassy(&PALETTES[0]), glassy(&PALETTES[1]), glassy(&PALETTES[2]), glassy(&PALETTES[3])];

/// One UI 9's quick panel: white instead of the colour accent for sliders, active toggles,
/// selections, the today circle and progress (semantic red/green/amber stay). Text and icons on
/// the white are near-black.
const fn white(p: &Palette) -> Palette {
    Palette { accent: Color32::from_rgb(0xeb, 0xeb, 0xeb), accent_text: Color32::WHITE, on_accent: Color32::from_rgb(0x11, 0x11, 0x11), ..*p }
}
pub const WHITE_PALETTES: [Palette; 4] = [white(&PALETTES[0]), white(&PALETTES[1]), white(&PALETTES[2]), white(&PALETTES[3])];
pub const WHITE_GLASS_PALETTES: [Palette; 4] = [white(&GLASS_PALETTES[0]), white(&GLASS_PALETTES[1]), white(&GLASS_PALETTES[2]), white(&GLASS_PALETTES[3])];

static PALETTE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ACCENT_WHITE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn set_palette(i: usize) { PALETTE.store(i.min(PALETTES.len() - 1), std::sync::atomic::Ordering::Relaxed); }
/// settings.json "accent": "White" (default) or "Blue".
pub fn set_accent_white(on: bool) { ACCENT_WHITE.store(on, std::sync::atomic::Ordering::Relaxed); }
pub fn accent_white() -> bool { ACCENT_WHITE.load(std::sync::atomic::Ordering::Relaxed) }
#[inline] pub fn pal() -> &'static Palette {
    let i = PALETTE.load(std::sync::atomic::Ordering::Relaxed);
    // shellkit keeps its blue accent (One UI white would replace it)
    match (glass_on(), accent_white() && PALETTES[i].name != "shellkit") {
        (true, true) => &WHITE_GLASS_PALETTES[i], (true, false) => &GLASS_PALETTES[i],
        (false, true) => &WHITE_PALETTES[i], (false, false) => &PALETTES[i],
    }
}

/// Selected / hovered row fill: white 14 % (white accent) or the accent at 18 %.
pub fn selected_fill() -> Color32 {
    if accent_white() { Color32::from_white_alpha(36) } else if glass_on() { tok::ACCENT_GLASS } else { tok::ACCENT_BG }
}

// ------------------------------------------------------------------ frosted glass (One UI 9)

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
static GLASS: AtomicBool = AtomicBool::new(false);
static BAR_ACCENT: AtomicBool = AtomicBool::new(false);
static BOOST: AtomicU32 = AtomicU32::new(0);
/// Solid surfaces when glass is off.
pub const SOLID: Color32 = Color32::from_rgb(0x12, 0x12, 0x14);

pub fn glass_on() -> bool { GLASS.load(Relaxed) }
pub fn set_glass(on: bool, bar_accent: bool) { GLASS.store(on, Relaxed); BAR_ACCENT.store(on && bar_accent, Relaxed); }
/// Brighter wallpaper → more tint (0 = dark wallpaper, 1 = very bright).
pub fn set_boost(b: f32) { BOOST.store(b.clamp(0.0, 1.0).to_bits(), Relaxed); }
fn boost() -> f32 { f32::from_bits(BOOST.load(Relaxed)) }

#[derive(Clone, Copy, PartialEq)]
pub enum Level { Bar, Panel, Menu, Chip }

/// `settings.json` "glass_tint" (0..1): one tint for every surface, no wallpaper boost (A/B tests).
static TINT_OVERRIDE: AtomicU32 = AtomicU32::new(u32::MAX);
pub fn set_tint_override(t: Option<f32>) { TINT_OVERRIDE.store(t.map_or(u32::MAX, |v| v.clamp(0.0, 1.0).to_bits()), Relaxed); }

/// Tint opacity of #0B0B0F over the blur. One UI 9 is strong blur + a light dark tint, so the
/// colours behind glow through: panels 34 %, menus/chips 40 %, bar 42 %, plus at most +12 % over
/// bright wallpapers so text stays readable.
pub fn tint_alpha(l: Level) -> f32 {
    let o = TINT_OVERRIDE.load(Relaxed);
    if o != u32::MAX { return f32::from_bits(o); }
    let base = match l { Level::Bar => 0.42, Level::Panel => 0.34, Level::Menu => 0.40, Level::Chip => 0.40 };
    (base + boost() * 0.12).min(0.9)
}
pub fn tint(l: Level) -> Color32 {
    let a = tint_alpha(l);
    Color32::from_rgba_premultiplied((11.0 * a) as u8, (11.0 * a) as u8, (15.0 * a) as u8, (a * 255.0) as u8)
}

/// The card a frame wants blurred behind its window: rect (points), radius, opacity, tint alpha.
#[derive(Clone, Copy)]
pub struct GlassRequest { pub rect: egui::Rect, pub radius: f32, pub opacity: f32, pub tint: f32, pub blur: bool }

thread_local! {
    /// The first glass card drawn this frame (the window's own card; nested chips just draw tint).
    static WANT: std::cell::Cell<Option<GlassRequest>> = const { std::cell::Cell::new(None) };
}
pub fn take_glass_request() -> Option<GlassRequest> { WANT.with(|w| w.take()) }

/// One UI 9 glass card: live blur behind (requested from the window's backdrop), tint, 1 px
/// inner highlight and a soft outer shadow; solid #121214 with the classic shadow when glass is off.
pub fn glass(painter: &egui::Painter, rect: egui::Rect, radius: f32, level: Level) {
    let r = CornerRadius::same(radius.clamp(0.0, 255.0) as u8);
    if !glass_on() {
        if level != Level::Bar { shadow(painter, rect, radius); }
        painter.rect_filled(rect, r, SOLID);
        if level != Level::Bar { painter.rect_stroke(rect, r, Stroke::new(1.0, tok::DIVIDER), egui::StrokeKind::Inside); }
        return;
    }
    let bar_accent = level == Level::Bar && BAR_ACCENT.load(Relaxed);
    let floating_bar = level == Level::Bar && radius > 0.0;
    // A popup's own card with the window accent (crate::glass::Method::Accent): DWM draws blur and
    // tint, and the window region cuts everything outside the card. Drawing the tint here as well
    // would darken it twice (what made 0.2.0 look solid); the shadow would be cut off anyway.
    let window_card = level != Level::Bar && WANT.with(|w| w.get().is_none());
    let cur = crate::glass::current();
    if window_card && cur.is_none() {
        // a surface without blur (tooltips, previews, banners in "auto"): solid One UI raised card
        // (opaque, and the window is still cut to it where DWM may draw a material behind)
        WANT.with(|w| w.set(Some(GlassRequest { rect, radius, opacity: painter.opacity(), tint: 0.0, blur: false })));
        shadow(painter, rect, radius);
        painter.rect_filled(rect, r, Color32::from_rgb(0x1f, 0x1f, 0x1f));
        painter.rect_stroke(rect, r, Stroke::new(1.0, Color32::from_rgba_premultiplied(20, 20, 20, 20)), egui::StrokeKind::Inside);
        return;
    }
    // glass popups are cut to their card (surface.rs): no shadow rings around them, which also
    // read as a second edge; only the floating bar keeps its shadow
    if floating_bar { ring_shadow(painter, rect, radius); }
    if !bar_accent {
        WANT.with(|w| if w.get().is_none() { w.set(Some(GlassRequest { rect, radius, opacity: painter.opacity(), tint: tint_alpha(level), blur: true })) });
    }
    painter.rect_filled(rect, r, tint(level));
    // (no grain any more: the user wants a clean live blur, not the frosted noise)
    let hl = Color32::from_rgba_premultiplied(23, 23, 23, 23); // white ~9 %
    if level == Level::Bar && !floating_bar { painter.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, hl)); }
    else { painter.rect_stroke(rect, r, Stroke::new(1.0, hl), egui::StrokeKind::Inside); }
}

/// Shadow drawn only outside the card (a full shadow would darken the glass from below).
fn ring_shadow(painter: &egui::Painter, rect: egui::Rect, radius: f32) {
    const STEPS: usize = 10;
    for i in 0..STEPS {
        let t = (i as f32 + 0.5) / STEPS as f32;
        let e = 1.5 + t * 15.0;
        let a = 0.22 * (1.0 - t) * (1.0 - t);
        let ring = rect.expand(e).translate(vec2(0.0, e * 0.25));
        let rr = CornerRadius::same((radius + e).clamp(0.0, 255.0) as u8);
        painter.rect_stroke(ring, rr, Stroke::new(1.7, Color32::from_black_alpha((a * 255.0) as u8)), egui::StrokeKind::Middle);
    }
}

/// Window attention (a flashing app) and Battery saver: One UI warning.
pub const ATTENTION: Color32 = tok::WARNING;

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const SEARCH: &str = "\u{E721}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const WIFI: [&str; 4] = ["\u{E872}", "\u{E873}", "\u{E874}", "\u{E701}"]; // Wifi1..3, full
    pub const ETHERNET: &str = "\u{E839}";
    pub const HOTSPOT: &str = "\u{E704}"; // InternetSharing (phone hotspot)
    pub const MOBILE: &str = "\u{EC3B}"; // MobSignal5 (cellular)
    pub const CONNECTED: &str = "\u{E774}"; // globe: connected through another adapter
    pub const VOLUME: [&str; 4] = ["\u{E992}", "\u{E993}", "\u{E994}", "\u{E995}"];
    pub const MUTE: &str = "\u{E74F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const PIN: &str = "\u{E718}";
    pub const UNPIN: &str = "\u{E77A}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const FOLDER: &str = "\u{E838}";
    pub const NEW_WINDOW: &str = "\u{E78B}";
    pub const TASK_MANAGER: &str = "\u{E9D9}";
    pub const RESTORE: &str = "\u{E895}";
    pub const POWER: &str = "\u{E7E8}";
    pub const MORE: &str = "\u{E712}";

    /// Battery glyph for a percentage (Battery0..10 / BatteryCharging0..10).
    pub fn battery(percent: u8, charging: bool) -> &'static str {
        const NORMAL: [&str; 11] = ["\u{E850}", "\u{E851}", "\u{E852}", "\u{E853}", "\u{E854}", "\u{E855}", "\u{E856}", "\u{E857}", "\u{E858}", "\u{E859}", "\u{E83F}"];
        const CHARGING: [&str; 11] = ["\u{E85A}", "\u{E85B}", "\u{E85C}", "\u{E85D}", "\u{E85E}", "\u{E85F}", "\u{E860}", "\u{E861}", "\u{E862}", "\u{E83E}", "\u{EA93}"];
        let i = ((percent as usize + 5) / 10).min(10);
        if charging { CHARGING[i] } else { NORMAL[i] }
    }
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
    // the battery's numbers: Segoe UI Variable at medium weight (Segoe UI itself where that is missing)
    let mut medium = Vec::new();
    if let Some(b) = read("SegUIVar.ttf") {
        let coords = egui::epaint::text::VariationCoords::new([(b"wght", 500.0)]);
        fonts.font_data.insert("segoe-medium".into(), egui::FontData::from_owned(b).tweak(egui::FontTweak { coords, ..Default::default() }).into());
        medium.push("segoe-medium".to_string());
    }
    medium.extend(fonts.families[&egui::FontFamily::Proportional].clone());
    fonts.families.insert(egui::FontFamily::Name("medium".into()), medium);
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
    // hints and drop-down lists lie over text: never see-through, also on the glass
    v.window_fill = Color32::from_rgb(0x24, 0x24, 0x28);
    v.extreme_bg_color = p.bar;
    v.override_text_color = Some(p.text);
    v.selection.bg_fill = p.accent.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(12);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    v.widgets.inactive.bg_fill = p.item;
    v.widgets.inactive.weak_bg_fill = p.item;
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = p.line;
    v.widgets.active.weak_bg_fill = p.line;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        // token scale 4/8/12/16/24/32
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 32.0; // touch-friendly on the 13.3" touchscreen
        s.interaction.tooltip_delay = 0.3;
        // One UI 9 type: body 15, secondary 13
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
    let (rect, mut resp) = ui.allocate_exact_size(vec2(46.0, 26.0), egui::Sense::click());
    if resp.clicked() { *on = !*on; resp.mark_changed(); }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.15);
    let off_track = if accent_white() { Color32::from_white_alpha(36) } else { p.line };
    ui.painter().rect_filled(rect, 13.0, off_track.lerp_to_gamma(p.accent, t));
    let x = egui::lerp(rect.left() + 13.0..=rect.right() - 13.0, t);
    // the knob is dark on a white track
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 9.5, Color32::WHITE.lerp_to_gamma(p.on_accent, if accent_white() { t } else { 0.0 }));
    resp
}

/// Segmented pill selector (One UI): returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let p = pal();
    let mut changed = false;
    egui::Frame::new().fill(p.bar).corner_radius(255).inner_margin(3).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        // compact options so a three-way choice still fits next to its label in Settings
        ui.spacing_mut().button_padding = vec2(12.0, 4.0);
        ui.horizontal(|ui| {
            for (v, label) in options {
                let sel = *value == *v;
                let (fill, col) = if sel { (p.accent, p.on_accent) } else { (Color32::TRANSPARENT, p.muted) };
                let b = egui::Button::new(RichText::new(*label).color(col).size(13.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 28.0));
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

/// One line of text cut to `w` points with an ellipsis (never past its card's edge).
pub fn line_trunc(ctx: &egui::Context, text: &str, font: egui::FontId, col: Color32, w: f32) -> std::sync::Arc<egui::Galley> {
    ctx.fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), font, col);
        job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(8.0));
        f.layout_job(job)
    })
}

/// "Title · Artist" on one line within `w` points, left-centred at `at`: the artist is cut first,
/// the title only when it alone doesn't fit.
pub fn title_artist(p: &egui::Painter, ctx: &egui::Context, at: egui::Pos2, w: f32, title: &str, artist: &str, size: f32, col: Color32, dim: Color32) {
    let font = egui::FontId::proportional(size);
    let full_t = ctx.fonts_mut(|f| f.layout_no_wrap(title.to_string(), font.clone(), col)).size().x;
    let sep = if artist.is_empty() { String::new() } else { format!(" · {artist}") };
    let tw = if sep.is_empty() { w } else { full_t.min(w * 0.75).min(w) };
    let t = line_trunc(ctx, title, font.clone(), col, tw);
    let used = t.size().x;
    p.galley(egui::pos2(at.x, at.y - t.size().y / 2.0), t, col);
    if !sep.is_empty() && w - used > 24.0 {
        let a = line_trunc(ctx, &sep, font, dim, w - used);
        p.galley(egui::pos2(at.x + used, at.y - a.size().y / 2.0), a, dim);
    }
}
