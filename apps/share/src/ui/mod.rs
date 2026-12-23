//! Look and feel: Windows 11 × One UI, TRUE BLACK + BLUE (SUITE.md palette), Segoe UI + Segoe
//! Fluent Icons from Windows, touch-sized controls, One UI rounded cards and switches.

pub mod main_view;
pub mod qr;
pub mod toast;

use egui::{Color32, CornerRadius, RichText, Stroke, Ui, vec2};

use crate::settings::Backdrop;

// One UI 9 dark tokens (SUITE.md) with Quick Share's accent #1FA8FF
// (accent-bg = accent at 18 % over #171717, accent text = accent lightened ~35 %).
pub const WINDOW: Color32 = Color32::from_rgb(0, 0, 0);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
/// Raised items inside cards.
pub const ITEM: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
pub const LINE: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x2E);
pub const ACCENT: Color32 = Color32::from_rgb(0x1F, 0xA8, 0xFF);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x4C, 0xBA, 0xFF);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x6D, 0xC6, 0xFF);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x18, 0x31, 0x41);
pub const ON_ACCENT: Color32 = Color32::WHITE;
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
/// Tinted backgrounds for error / warning cards (colour at 18 % over the card).
pub const DANGER_BG: Color32 = Color32::from_rgb(0x42, 0x23, 0x22);
pub const WARNING: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x24);
pub const WARNING_BG: Color32 = Color32::from_rgb(0x42, 0x33, 0x19);
pub const OK: Color32 = Color32::from_rgb(0x3D, 0xDC, 0x84);
/// Radii and the widest a content column gets (SUITE.md layout width).
pub const R_CARD: u8 = 26;
pub const MAX_W: f32 = 720.0;

/// Segoe Fluent Icons code points.
pub mod ic {
    pub const SHARE: &str = "\u{E72D}";
    pub const PHONE: &str = "\u{E8EA}";
    pub const LAPTOP: &str = "\u{E7F8}";
    pub const TABLET: &str = "\u{E70A}";
    pub const HISTORY: &str = "\u{E81C}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const UPLOAD: &str = "\u{E898}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const OPEN: &str = "\u{E8A7}";
    pub const PHOTO: &str = "\u{EB9F}";
    pub const CLOSE: &str = "\u{E711}";
    pub const CHECK: &str = "\u{E73E}";
    pub const ADD: &str = "\u{E710}";
    pub const WIFI: &str = "\u{E701}";
    pub const HOTSPOT: &str = "\u{E88A}";
    pub const SHIELD: &str = "\u{E83D}";
    pub const LINK: &str = "\u{E71B}";
    pub const BELL: &str = "\u{EA8F}";
    pub const RING: &str = "\u{E7F3}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const CALENDAR: &str = "\u{E787}";
    pub const QR: &str = "\u{ED14}";
    pub const BATTERY: &str = "\u{E83F}";
    pub const CHARGING: &str = "\u{E83E}";
    pub const WARN: &str = "\u{E7BA}";
    pub const SEND: &str = "\u{E724}";
    pub const MORE: &str = "\u{E712}";
    pub const BACK: &str = "\u{E72B}";
    pub const INFO: &str = "\u{E946}";
    pub const DELETE: &str = "\u{E74D}";
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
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
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().push("icons".into());
        bold_fam.push("icons".into());
    }
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_fam);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.global_style_mut(style);
}

/// Colours, shapes, spacing and text sizes (also inside a host's panel, where fonts are its own).
pub fn style(s: &mut egui::Style) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = WINDOW;
    v.window_fill = CARD;
    v.extreme_bg_color = ITEM;
    v.faint_bg_color = ITEM;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT_TEXT;
    // pills for everything you can press; frames set their own radius
    v.widgets.noninteractive.corner_radius = CornerRadius::same(12);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(255);
    }
    v.menu_corner_radius = CornerRadius::same(16);
    v.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(20));
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.bg_fill = ITEM;
    v.widgets.inactive.weak_bg_fill = ITEM;
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = Stroke::NONE;
    v.widgets.active.bg_fill = HOVER;
    v.widgets.active.weak_bg_fill = HOVER;
    s.visuals = v;
    s.spacing.item_spacing = vec2(8.0, 8.0);
    s.spacing.button_padding = vec2(16.0, 8.0);
    s.spacing.interact_size.y = 44.0; // touch-friendly on the 13.3" touchscreen
    s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    s.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(20.0, egui::FontFamily::Name("bold".into())));
}

/// Cards in a host's panel (its grey, over glass) and what lies on them, one step lighter each.
pub const PANEL_CARD: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
const PANEL_ITEM: Color32 = Color32::from_rgb(0x38, 0x38, 0x38);
const PANEL_HOVER: Color32 = Color32::from_rgb(0x44, 0x44, 0x44);

pub fn panel_style(s: &mut egui::Style) {
    let v = &mut s.visuals;
    v.window_fill = PANEL_CARD;
    v.extreme_bg_color = PANEL_ITEM;
    v.faint_bg_color = PANEL_ITEM;
    v.widgets.inactive.bg_fill = PANEL_ITEM;
    v.widgets.inactive.weak_bg_fill = PANEL_ITEM;
    for w in [&mut v.widgets.hovered, &mut v.widgets.active] { w.bg_fill = PANEL_HOVER; w.weak_bg_fill = PANEL_HOVER; }
}

/// One step lighter than `item`: pointed at, switched off, empty part of a bar.
pub fn hover(ui: &Ui) -> Color32 { ui.visuals().widgets.hovered.weak_bg_fill }

/// Fill of chips and secondary buttons.
pub fn item(ui: &Ui) -> Color32 { ui.visuals().widgets.inactive.weak_bg_fill }

pub fn bold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).family(egui::FontFamily::Name("bold".into())).size(size)
}

pub fn muted(text: impl Into<String>) -> RichText { RichText::new(text).color(MUTED).size(13.0) }

/// Panel colour over the window backdrop: opaque for Solid, see-through for Mica/Acrylic.
pub fn glass(c: Color32, b: Backdrop, translucent: bool) -> Color32 {
    let a = if translucent { b.panel_alpha() } else { 1.0 };
    if a >= 1.0 { c } else { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8) }
}

/// One UI card: #171717, 26 px radius, 24/16 padding.
pub fn card<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(fill).corner_radius(R_CARD).inner_margin(egui::Margin::symmetric(24, 16))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

pub fn accent_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(bold(label, 14.0).color(ON_ACCENT)).fill(ACCENT).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

pub fn soft_button(ui: &mut Ui, label: &str) -> egui::Response {
    let fill = item(ui);
    ui.add(egui::Button::new(RichText::new(label).color(ACCENT_TEXT).size(14.0)).fill(fill).corner_radius(255).min_size(vec2(0.0, 44.0)))
}

pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    let fill = item(ui);
    let resp = ui.add(egui::Button::new(RichText::new(icon).size(16.0)).fill(fill).corner_radius(255).min_size(vec2(44.0, 44.0)));
    self::tip(ui, resp, tip)
}

/// The style of pop-ups opened from `ui`. egui draws them with the context's style, which in a
/// host's panel is the host's own (Cosmos Taskbar: a see-through background).
fn popup_style(ui: &Ui) -> impl Fn(&mut egui::Style) + Send + Sync + 'static {
    let mut own = (**ui.style()).clone();
    if own.visuals.window_fill == PANEL_CARD {
        // one step lighter than the card under it, with text fields one step darker
        own.visuals.window_fill = PANEL_ITEM;
        own.visuals.extreme_bg_color = PANEL_CARD;
    }
    move |s| *s = own.clone()
}

/// The ⋯ button with its menu.
pub fn more_menu<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    let style = popup_style(ui);
    let config = egui::containers::menu::MenuConfig::new()
        .style(move |s: &mut egui::Style| { style(s); egui::containers::menu::menu_style(s); });
    egui::containers::menu::MenuButton::new(RichText::new(ic::MORE).size(18.0)).config(config).ui(ui, add);
}

/// Hover text in the colours of `ui`.
pub fn tip(ui: &Ui, resp: egui::Response, text: impl Into<String>) -> egui::Response {
    let text = text.into();
    let mut t = egui::Tooltip::for_enabled(&resp);
    t.popup = t.popup.style(popup_style(ui));
    t.show(|ui| { ui.set_max_width(ui.spacing().tooltip_width); ui.label(text); });
    resp
}

/// One UI switch. Returns true when toggled.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    // 52×44 hit area around a 48×28 track (touch target ≥ 44 px)
    let (hit, resp) = ui.allocate_exact_size(vec2(52.0, 44.0), egui::Sense::click());
    let rect = egui::Rect::from_center_size(hit.center(), vec2(48.0, 28.0));
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let track = if *on { ACCENT } else { DISABLED };
    ui.painter().rect_filled(rect, 14.0, track);
    let x = egui::lerp(rect.left() + 14.0..=rect.right() - 14.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 10.0, Color32::WHITE);
    if resp.clicked() { *on = !*on; true } else { false }
}

/// A settings row: title + optional subtitle on the left, a switch on the right.
pub fn switch_row(ui: &mut Ui, title: &str, sub: &str, on: &mut bool) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.set_min_height(56.0); // One UI list row
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 60.0);
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { ui.label(muted(sub)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { changed = switch(ui, on); });
    });
    changed
}

/// A tappable One UI list row (icon, title, one-line subtitle), ≥ 56 px tall.
pub fn nav_row(ui: &mut Ui, icon: &str, title: &str, sub: &str) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 60.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() { p.rect_filled(rect, 16.0, hover(ui)); }
    let c = egui::pos2(rect.left() + 24.0, rect.center().y);
    p.text(c, egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(18.0), ACCENT_TEXT);
    p.text(egui::pos2(rect.left() + 52.0, rect.center().y - 9.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(15.0), TEXT);
    p.text(egui::pos2(rect.left() + 52.0, rect.center().y + 10.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(13.0), MUTED);
    p.text(egui::pos2(rect.right() - 16.0, rect.center().y), egui::Align2::CENTER_CENTER, "\u{E76C}", egui::FontId::proportional(12.0), MUTED);
    resp
}

/// Round avatar with an icon (nearby devices).
pub fn avatar(ui: &Ui, center: egui::Pos2, r: f32, icon: &str, fill: Color32) {
    ui.painter().circle_filled(center, r, fill);
    ui.painter().text(center, egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(r * 0.8), Color32::WHITE);
}

pub fn progress(ui: &mut Ui, p: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, hover(ui));
    let mut f = rect;
    f.set_width(rect.width() * p.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, 3.0, ACCENT);
}

pub fn size(b: u64) -> String {
    let b = b as f64;
    if b < 1024.0 { format!("{b:.0} B") } else if b < 1048576.0 { format!("{:.0} KB", b / 1024.0) }
    else if b < 1073741824.0 { format!("{:.1} MB", b / 1048576.0) } else { format!("{:.2} GB", b / 1073741824.0) }
}

/// "3 min ago", "yesterday 14:05" style times for history.
pub fn when(ms: i64) -> String {
    let secs = (crate::hub::now_ms() - ms) / 1000;
    if secs < 60 { "just now".into() } else if secs < 3600 { format!("{} min ago", secs / 60) }
    else if secs < 86400 { format!("{} h ago", secs / 3600) } else if secs < 2 * 86400 { "yesterday".into() } else { format!("{} days ago", secs / 86400) }
}

/// Decode a PNG (notification icons) into an egui image.
pub fn png_image(data: &[u8]) -> Option<egui::ColorImage> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w > 512 || h > 512 { return None; }
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
        png::ColorType::Rgb => buf[..w * h * 3].chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf[..w * h * 2].chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => buf[..w * h].iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}
