//! The tablet UI (egui): finding / pairing the laptop, the auto-hiding One UI control bar over
//! the stream, the cursor overlay, the status line and the debug "Battery & memory" screen.
//! One UI 9 dark tokens like the rest of Cosmos Suite (Display's accent: system blue #3E91FF).

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use egui::{vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Ui};
use galaxy_display_proto::{Link, Mode, Transport};

use crate::{jvm, net, stats, App, Screen};

pub const BG: Color32 = Color32::from_rgb(0, 0, 0);
pub const CARD: Color32 = Color32::from_rgb(0x17, 0x17, 0x17);
pub const ITEM: Color32 = Color32::from_rgb(0x1F, 0x1F, 0x1F);
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x2A);
pub const LINE: Color32 = Color32::from_rgb(0x2E, 0x2E, 0x2E);
pub const ACCENT: Color32 = Color32::from_rgb(0x3E, 0x91, 0xFF);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x82, 0xB7, 0xFF);
pub const ACCENT_BG: Color32 = Color32::from_rgb(0x1E, 0x2D, 0x41);
pub const TEXT: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFA);
pub const MUTED: Color32 = Color32::from_rgb(0xA6, 0xA6, 0xAB);
pub const DISABLED: Color32 = Color32::from_rgb(0x5C, 0x5C, 0x60);
pub const DANGER: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x52);
/// Frosted control bar over the stream: the suite's #0B0B0F tint, 1 px white 8 % edge.
const GLASS: Color32 = Color32::from_rgba_premultiplied(10, 10, 13, 225);
const GLASS_EDGE: Color32 = Color32::from_rgba_premultiplied(20, 20, 20, 20);

/// System fonts (egui's bundled fonts are left out to keep the APK small).
pub fn theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::empty();
    // One UI's own font first (Samsung devices), then Roboto and the usual fallbacks
    for f in ["/system/fonts/SamsungOneUI-Regular.ttf", "/system/fonts/SECRobotoLight-Regular.ttf", "/system/fonts/Roboto-Regular.ttf", "/system/fonts/RobotoStatic-Regular.ttf", "/system/fonts/SECRobotoLight-Regular.ttf", "/system/fonts/DroidSans.ttf", "/system/fonts/NotoSans-Regular.ttf"] {
        if let Ok(b) = std::fs::read(f) {
            fonts.font_data.insert("sys".into(), egui::FontData::from_owned(b).into());
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] { fonts.families.entry(fam).or_default().push("sys".into()); }
            break;
        }
    }
    ctx.set_fonts(fonts);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = ITEM;
    v.override_text_color = Some(TEXT);
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = ACCENT.gamma_multiply(0.45);
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(255);
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.weak_bg_fill = ITEM;
    v.widgets.inactive.bg_fill = ITEM;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.active.weak_bg_fill = HOVER;
    v.widgets.active.bg_fill = HOVER;
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.interact_size.y = 44.0; // finger-sized
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(16.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(16.0));
        s.text_styles.insert(egui::TextStyle::Heading, FontId::proportional(26.0));
    });
}

fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(14.0) }

/// One UI card: #171717, 26 px corners, 24/20 padding.
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = egui::Frame::new().fill(CARD).corner_radius(26).inner_margin(egui::Margin::symmetric(24, 20))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner;
    ui.add_space(16.0);
    r
}

fn card_title(ui: &mut Ui, t: &str) { ui.label(RichText::new(t).size(18.0).strong()); ui.add_space(4.0); }

fn accent(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(Color32::WHITE).size(16.0)).fill(ACCENT).corner_radius(255).min_size(vec2(0.0, 48.0)))
}

fn soft(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(ACCENT_TEXT).size(16.0)).fill(ITEM).corner_radius(255).min_size(vec2(0.0, 48.0)))
}

/// Borderless accent text button (One UI "More options").
fn text_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(ACCENT_TEXT).size(16.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).min_size(vec2(0.0, 48.0)))
}

/// One UI switch (52 × 30).
fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 30.0), egui::Sense::click());
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    ui.painter().rect_filled(rect, 15.0, if *on { ACCENT } else { HOVER });
    if !*on { ui.painter().rect_stroke(rect, 15.0, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 15.0..=rect.right() - 15.0, t);
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 10.5, if *on { Color32::WHITE } else { Color32::from_gray(0xC8) });
    if resp.clicked() { *on = !*on; true } else { false }
}

/// A list row (≥ 56 px): label on the left, a control laid out first on the right.
fn list_row(ui: &mut Ui, title: &str, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 56.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(56.0);
        control(ui);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| { ui.add(egui::Label::new(RichText::new(title).size(16.0)).wrap()); });
    });
}

fn divider(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, LINE));
    ui.add_space(1.0);
}

// ------------------------------------------------------------------ hit testing over the stream

fn pill_rect(screen: Rect) -> Rect { Rect::from_center_size(Pos2::new(screen.center().x, 18.0), vec2(120.0, 36.0)) }
fn bar_rect(screen: Rect) -> Rect {
    let w = (screen.width() - 24.0).min(520.0);
    Rect::from_min_size(Pos2::new(screen.center().x - w / 2.0, 12.0), vec2(w, 64.0))
}

/// Does a touch at (x, y) points belong to the on-screen controls (not the laptop)?
pub fn hit(app: &App, x: f32, y: f32) -> bool {
    let (w, h) = app.gfx.as_ref().map(|g| (g.size.0 as f32 / app.ppp, g.size.1 as f32 / app.ppp)).unwrap_or((1.0, 1.0));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(w, h));
    let p = Pos2::new(x, y);
    pill_rect(screen).contains(p) || (app.bar_until.is_some() && bar_rect(screen).contains(p))
}

// ------------------------------------------------------------------ drawing

pub fn draw(ui: &mut Ui, app: &mut App) {
    if app.streaming() { overlay(ui, app); return; }
    egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(24, 24)).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // a centred column of at most 640 dp (the S6 Lite is 1200 dp wide in landscape)
            let w = ui.available_width().min(640.0);
            let pad = ((ui.available_width() - w) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    match app.screen {
                        Screen::Home => home(ui, app),
                        Screen::Pair => pair(ui, app),
                        Screen::Manual => manual(ui, app),
                        Screen::Debug => debug(ui, app),
                    }
                });
            });
        });
    });
}

fn big(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(label).color(Color32::WHITE).size(19.0)).fill(ACCENT).corner_radius(255).min_size(vec2(280.0, 56.0)))
}

fn home(ui: &mut Ui, app: &mut App) {
    let paired = app.store.lock().unwrap().trust.peers.clone();
    // vertically: the card sits a little above the middle when there is room (calm, not top-hugging)
    if !app.more {
        let free = ui.available_height() - 420.0;
        if free > 0.0 { ui.add_space(free * 0.35); }
    }
    ui.vertical_centered(|ui| { ui.label(RichText::new("Cosmos Display").size(28.0).strong()); });
    ui.add_space(16.0);
    card(ui, |ui| {
        ui.vertical_centered(|ui| {
            let connected = app.laptop.is_some();
            let (r, _) = ui.allocate_exact_size(vec2(96.0, 96.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 48.0, if connected { ACCENT_BG } else { ITEM });
            // a laptop outline (no icon font on Android)
            let c = if connected { ACCENT_TEXT } else { MUTED };
            let screen_r = Rect::from_center_size(r.center() - vec2(0.0, 5.0), vec2(44.0, 28.0));
            ui.painter().rect_stroke(screen_r, 4.0, Stroke::new(3.0, c), egui::StrokeKind::Middle);
            ui.painter().line_segment([Pos2::new(r.center().x - 28.0, r.center().y + 15.0), Pos2::new(r.center().x + 28.0, r.center().y + 15.0)], Stroke::new(3.0, c));
            ui.add_space(12.0);
            if let Some(m) = app.message.clone() {
                ui.add(egui::Label::new(RichText::new(m).color(DANGER)).wrap());
                if soft(ui, "OK").clicked() { app.message = None; }
                ui.add_space(8.0);
            }
            // one status line under one title (no separate status pill)
            if let Some(pc) = app.wireless_ask.clone() {
                ui.add(egui::Label::new(RichText::new(format!("{pc} wants to use this tablet as a second screen")).size(20.0)).wrap());
                ui.add(egui::Label::new(muted("Only allow it if you just chose this tablet there. It won't ask again for this PC.")).wrap());
                ui.add_space(16.0);
                if big(ui, "Allow").clicked() { app.wireless_answer(true); }
                ui.add_space(8.0);
                if soft(ui, "Not now").clicked() { app.wireless_answer(false); }
            } else if let Some(pc) = app.wireless_pc.clone() {
                ui.label(RichText::new(format!("Connected to {pc}")).size(20.0));
                ui.label(muted("Waiting for the picture…"));
                ui.add_space(16.0);
                if big(ui, "Disconnect").clicked() { app.disconnect(); }
            } else if let Some(c) = app.connecting.clone() {
                ui.label(RichText::new("Connecting").size(20.0));
                ui.label(muted(format!("to {c}…")));
                ui.add_space(8.0);
                ui.spinner();
            } else if let Some((name, link)) = app.laptop.clone() {
                ui.label(RichText::new(format!("Connected to {name}")).size(20.0));
                ui.add(egui::Label::new(muted(format!("Over {}. Click Connect on the laptop to start.", link.label()))).wrap());
                ui.add_space(16.0);
                if big(ui, "Disconnect").clicked() { app.disconnect(); }
            } else if app.searching {
                ui.label(RichText::new("Looking for your laptop").size(20.0));
                ui.spinner();
            } else {
                ui.label(RichText::new(if paired.is_empty() { "Use this tablet as a second screen" } else { "Not connected" }).size(20.0));
                ui.add(egui::Label::new(muted(if paired.is_empty() { "For your Galaxy Book. Pair once, then it connects by itself." } else { "Your laptop wasn't found yet." })).wrap());
                ui.add_space(16.0);
                if big(ui, if paired.is_empty() { "Pair with laptop" } else { "Connect" }).clicked() { app.search(); }
                // laptops that answered but aren't paired: pick one to pair
                let fps: Vec<String> = paired.iter().map(|p| p.fp.to_lowercase()).collect();
                for f in app.found.clone().into_iter().filter(|f| f.here.as_ref().is_some_and(|h| !fps.contains(&h.fp.to_lowercase()))) {
                    ui.add_space(8.0);
                    if soft(ui, &format!("Pair with {}", f.name())).clicked() {
                        app.pair_target = Some(f.clone());
                        app.digits.clear();
                        app.screen = Screen::Pair;
                    }
                }
            }
            ui.add_space(8.0);
            if text_button(ui, if app.more { "Fewer options" } else { "More options" }).clicked() { app.more = !app.more; }
        });
    });
    if app.wireless && app.wireless_pc.is_none() {
        card(ui, |ui| {
            card_title(ui, "Real second screen");
            ui.add(egui::Label::new(muted(format!("On the laptop, press Windows + K and choose {}. Then press Windows + P and choose Extend. Touch and pen don't work in this mode yet.", app.label()))).wrap());
        });
    }
    if !app.more { return; }
    let pcs = app.store.lock().unwrap().prefs.display_pcs.clone();
    if !pcs.is_empty() {
        card(ui, |ui| {
            card_title(ui, "Allowed to use this tablet as a second screen");
            for pc in pcs {
                list_row(ui, &pc, |ui| {
                    if ui.add(egui::Button::new(RichText::new("Forget").color(DANGER).size(15.0)).fill(ITEM).min_size(vec2(0.0, 44.0))).clicked() { app.wireless_forget(&pc); }
                });
                divider(ui);
            }
        });
    }
    card(ui, |ui| {
        card_title(ui, "Laptops");
        if paired.is_empty() { ui.label(muted("None paired yet.")); }
        for p in &paired {
            list_row(ui, &p.name, |ui| {
                if ui.add(egui::Button::new(RichText::new("Forget").color(DANGER).size(15.0)).fill(ITEM).min_size(vec2(0.0, 44.0))).clicked() {
                    app.store.lock().unwrap().unpair(&p.id);
                }
            });
            divider(ui);
        }
        ui.add_space(8.0);
        if soft(ui, "Enter the laptop's address").clicked() { app.manual.clear(); app.screen = Screen::Manual; }
    });
    card(ui, |ui| {
        card_title(ui, "Fastest: USB cable");
        ui.add(egui::Label::new(muted("Plug the tablet into the laptop, then turn on Settings → Connections → Mobile Hotspot and Tethering → USB tethering (or run adb reverse tcp:47830 tcp:47830 on the laptop). Then tap Connect.")).wrap());
    });
    card(ui, |ui| {
        let mut hud = app.store.lock().unwrap().prefs.hud;
        list_row(ui, "Show speed and delay while streaming", |ui| {
            if switch(ui, &mut hud) { let mut s = app.store.lock().unwrap(); s.prefs.hud = hud; s.save(); }
        });
        divider(ui);
        ui.add_space(8.0);
        if soft(ui, "Battery & memory").clicked() { app.screen = Screen::Debug; }
    });
}

/// Big touch keypad (no soft keyboard needed for codes and addresses).
fn keypad(ui: &mut Ui, keys: &[&str]) -> Option<String> {
    let mut pressed = None;
    let w = ((ui.available_width().min(420.0)) - 20.0) / 3.0;
    egui::Grid::new(keys.join("")).spacing(vec2(10.0, 10.0)).show(ui, |ui| {
        for (i, k) in keys.iter().enumerate() {
            let b = egui::Button::new(RichText::new(*k).size(26.0)).fill(ITEM).corner_radius(20).min_size(vec2(w, 64.0));
            if ui.add(b).clicked() { pressed = Some(k.to_string()); }
            if i % 3 == 2 { ui.end_row(); }
        }
    });
    pressed
}

fn pair(ui: &mut Ui, app: &mut App) {
    let name = app.pair_target.as_ref().map(|f| f.name()).unwrap_or_else(|| "the laptop".into());
    ui.label(RichText::new("Pair with the laptop").size(28.0).strong());
    ui.add(egui::Label::new(muted(format!("On {name}: Cosmos Display → Pair a tablet. Type the 6-digit code it shows."))).wrap());
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for i in 0..6 {
            let c = app.digits.chars().nth(i).map(|c| c.to_string()).unwrap_or_default();
            let (r, _) = ui.allocate_exact_size(vec2(54.0, 66.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 16.0, if i == app.digits.len() { ACCENT_BG } else { ITEM });
            if i == app.digits.len() { ui.painter().rect_stroke(r, 16.0, Stroke::new(2.0, ACCENT), egui::StrokeKind::Inside); }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, c, FontId::proportional(32.0), TEXT);
        }
    });
    ui.add_space(16.0);
    match keypad(ui, &["1", "2", "3", "4", "5", "6", "7", "8", "9", "Del", "0", "Back"]).as_deref() {
        Some("Del") => { app.digits.pop(); }
        Some("Back") => { app.screen = Screen::Home; }
        Some(d) if app.digits.len() < 6 => app.digits.push_str(d),
        _ => {}
    }
    if app.digits.len() == 6 {
        if let Some(f) = app.pair_target.clone() {
            let code = std::mem::take(&mut app.digits);
            app.screen = Screen::Home;
            app.connect(f.addr, f.here.as_ref().map(|h| h.fp.clone()), Some(code), f.name());
        }
    }
}

fn manual(ui: &mut Ui, app: &mut App) {
    ui.label(RichText::new("Laptop address").size(28.0).strong());
    ui.add(egui::Label::new(muted("Shown on the laptop under Pair a tablet (e.g. 192.168.1.20). Port 47830 is added.")).wrap());
    ui.add_space(16.0);
    card(ui, |ui| { ui.label(RichText::new(if app.manual.is_empty() { " " } else { &app.manual }).size(30.0)); });
    match keypad(ui, &["1", "2", "3", "4", "5", "6", "7", "8", "9", ".", "0", "Del"]).as_deref() {
        Some("Del") => { app.manual.pop(); }
        Some(k) if app.manual.len() < 21 => app.manual.push_str(k),
        _ => {}
    }
    ui.horizontal(|ui| {
        let addr = if app.manual.contains(':') { app.manual.clone() } else { format!("{}:{}", app.manual, galaxy_display_proto::TCP_PORT) };
        if accent(ui, "Connect").clicked() {
            if let Ok(a) = addr.parse() {
                app.pair_target = Some(net::Found { addr: a, here: None, link: Link::Wifi });
                app.screen = Screen::Home;
                app.connect(a, None, None, addr.clone());
            } else { app.message = Some("That isn't an IP address.".into()); app.screen = Screen::Home; }
        }
        if soft(ui, "Back").clicked() { app.screen = Screen::Home; }
    });
}

fn debug(ui: &mut Ui, app: &mut App) {
    ui.label(RichText::new("Battery & memory").size(28.0).strong());
    ui.add_space(16.0);
    let c = &net::COUNTERS;
    let s = stats::last();
    let (rep, lost) = stats::udp_counts();
    let (dec_name, low) = crate::decoder::with(|d| (d.name.clone(), d.low_latency));
    let up = app.started.elapsed().as_secs();
    card(ui, |ui| {
        for (k, v) in [
            ("App open for", format!("{} min {} s", up / 60, up % 60)),
            ("Memory (PSS)", format!("{:.1} MB", jvm::pss_kb(&app.android) as f32 / 1024.0)),
            ("Received", format!("{:.1} MB", c.bytes_in.load(Ordering::Relaxed) as f32 / 1048576.0)),
            ("Sent", format!("{:.1} KB", c.bytes_out.load(Ordering::Relaxed) as f32 / 1024.0)),
            ("Frames received", c.frames_in.load(Ordering::Relaxed).to_string()),
            ("Wake-ups", stats::WAKEUPS.load(Ordering::Relaxed).to_string()),
            ("Decoder", if dec_name.is_empty() { "not started".into() } else { format!("{dec_name}{}", if low { " · low-latency" } else { "" }) }),
            ("Last second", format!("{:.0} fps · decode {:.1} ms · on screen {:.0} ms · dropped {}", s.fps, s.dec_ms, s.lat_ms, s.dropped)),
            ("UDP repaired / lost", format!("{rep} / {lost}")),
            ("Background work", "none: disconnects and stops decoding when the app is closed or the screen is off".into()),
        ] {
            ui.horizontal_wrapped(|ui| { ui.add_sized([170.0, 24.0], egui::Label::new(muted(k))); ui.label(v); });
        }
    });
    if soft(ui, "Back").clicked() { app.screen = Screen::Home; }
}

/// Over the stream: cursor, the pill that opens the bar, the bar, the status line.
fn overlay(ui: &mut Ui, app: &mut App) {
    let screen = ui.ctx().content_rect();
    let p = ui.painter().clone();
    let r = app.video_rect();
    let k = app.ppp;
    // ---- cursor (drawn here so it stays smooth even when the picture updates slowly)
    if let (Some(s), (cx, cy, true)) = (app.stream.as_ref(), app.cursor) {
        if app.cursor_tex.is_none() {
            if let Some((w, h, hx, hy, rgba)) = &app.cursor_shape {
                if rgba.len() as u64 == *w as u64 * *h as u64 * 4 {
                    let img = egui::ColorImage::from_rgba_unmultiplied([*w as usize, *h as usize], rgba);
                    app.cursor_tex = Some((ui.ctx().load_texture("cursor", img, egui::TextureOptions::LINEAR), *hx, *hy));
                }
            }
        }
        let scale = r.w / s.w as f32 / k; // stream px -> points
        let at = Pos2::new(r.x / k + cx as f32 * scale, r.y / k + cy as f32 * scale);
        match &app.cursor_tex {
            Some((t, hx, hy)) => {
                let size = t.resolution_vec2() * scale;
                let min = at - vec2(*hx as f32, *hy as f32) * scale;
                p.image(t.id(), Rect::from_min_size(min, size), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => { p.circle_filled(at, 5.0, Color32::WHITE); p.circle_stroke(at, 5.0, Stroke::new(1.5, Color32::BLACK)); }
        }
    }
    // ---- pill (always there, faint) and the bar
    let pill = pill_rect(screen);
    let bar_open = app.bar_until.is_some();
    if !bar_open {
        p.rect_filled(Rect::from_center_size(pill.center() - vec2(0.0, 6.0), vec2(56.0, 5.0)), 3.0, Color32::from_white_alpha(70));
        let resp = ui.interact(pill, ui.scope_id().with("pill"), egui::Sense::click());
        if resp.clicked() { app.bar_until = Some(Instant::now() + Duration::from_secs(5)); }
    } else {
        let bar = bar_rect(screen);
        egui::Area::new(ui.scope_id().with("bar")).fixed_pos(bar.min).show(ui.ctx(), |ui| {
            egui::Frame::new().fill(GLASS).stroke(Stroke::new(1.0, GLASS_EDGE)).corner_radius(32).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_width(bar.width() - 16.0);
                ui.horizontal_centered(|ui| {
                    let mut keep = false;
                    let b = |ui: &mut Ui, label: &str, on: bool| ui.add(egui::Button::new(RichText::new(label).size(15.0).color(if on { Color32::WHITE } else { TEXT }))
                        .fill(if on { ACCENT } else { Color32::from_rgba_premultiplied(18, 18, 18, 18) }).corner_radius(255).min_size(vec2(0.0, 44.0)));
                    let own = app.wireless_pc.is_none();
                    if own && b(ui, "Keyboard", app.keyboard).clicked() {
                        app.keyboard = !app.keyboard;
                        if app.keyboard { app.android.show_soft_input(true); } else { app.android.hide_soft_input(false); }
                        keep = true;
                    }
                    if b(ui, "Rotate", false).clicked() {
                        let portrait = app.gfx.as_ref().is_some_and(|g| g.size.1 > g.size.0);
                        app.orient = if portrait { 1 } else { 2 };
                        jvm::set_orientation(&app.android, app.orient);
                    }
                    if own && b(ui, "Touchpad", app.input.touchpad).clicked() { app.input.touchpad = !app.input.touchpad; keep = true; }
                    if ui.add(egui::Button::new(RichText::new("Disconnect").size(15.0).color(DANGER)).fill(Color32::from_rgba_premultiplied(18, 18, 18, 18))
                        .corner_radius(255).min_size(vec2(0.0, 44.0))).clicked() { app.disconnect(); }
                    if keep { app.bar_until = Some(Instant::now() + Duration::from_secs(5)); }
                });
            });
        });
    }
    // ---- status line
    let hud = app.store.lock().unwrap().prefs.hud;
    if hud || app.stream.as_ref().is_some_and(|s| s.latency_test) {
        let s = stats::last();
        let link = net::live().map(|l| (l.link, l.rtt_ms.load(Ordering::Relaxed))).unwrap_or((Link::Unknown, 0));
        let st = app.stream.as_ref();
        let mode = match st.map(|s| s.mode) { Some(Mode::Extend) => "Second screen", Some(Mode::Window) => "Window", _ => "Mirror" };
        let tr = match st.map(|s| s.transport) { Some(Transport::Udp) => "UDP", _ => "TCP" };
        let mbit = app.info.as_ref().map(|i| i.1 as f32 / 1000.0).unwrap_or(0.0);
        let text = if app.wireless_pc.is_some() { format!("Wireless display · {:.0} fps · decode {:.1} ms", s.fps, s.dec_ms) } else { format!("{} · {tr} · {mode} · {:.0} fps · {mbit:.1} Mbit/s · decode {:.1} ms · on screen {:.0} ms · RTT {} ms{}{}",
            link.0.label(), s.fps, s.dec_ms, s.lat_ms, link.1, if s.dropped > 0 { format!(" · dropped {}", s.dropped) } else { String::new() },
            if app.input.touchpad { " · touchpad" } else { "" }) };
        let pos = Pos2::new(12.0, screen.bottom() - 26.0);
        let g = p.layout_no_wrap(text, FontId::proportional(13.0), TEXT);
        p.rect_filled(Rect::from_min_size(pos - vec2(8.0, 4.0), g.size() + vec2(16.0, 8.0)), 255.0, GLASS);
        p.galley(pos, g, TEXT);
    }
    // ---- latency test: the laptop's clock as the tablet sees it, next to the laptop's own clock window
    if app.stream.as_ref().is_some_and(|s| s.latency_test) {
        if let Some(l) = net::live() {
            let ms = (l.laptop_now() / 1000).rem_euclid(100_000);
            let text = format!("tablet now (laptop clock): {:02}.{:03}", ms / 1000, ms % 1000);
            p.text(Pos2::new(screen.right() - 16.0, screen.bottom() - 60.0), Align2::RIGHT_BOTTOM, text, FontId::proportional(30.0), Color32::YELLOW);
            ui.ctx().request_repaint();
        }
    }
    if app.stream_stopped {
        p.text(screen.center(), Align2::CENTER_CENTER, "Streaming paused on the laptop", FontId::proportional(22.0), TEXT);
    }
}
