//! Cosmos Play UI (One UI × Windows 11, true black, touch-first, controller-navigable):
//! hosts → apps → stream, pairing, settings, about, and the in-stream overlay.

mod about;
mod apps;
mod hosts;
pub mod overlay;
mod pair;
mod settings;
mod theme;

pub use theme::*;

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

use crate::app::{App, Dialog, Screen};

pub mod ic {
    pub const ADD: &str = "\u{E710}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const INFO: &str = "\u{E946}";
    pub const BACK: &str = "\u{E72B}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const PC: &str = "\u{E7F4}";
    pub const GAME: &str = "\u{E7FC}";
    pub const PLAY: &str = "\u{E768}";
    pub const POWER: &str = "\u{E7E8}";
    pub const LOCK: &str = "\u{E72E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const CLOSE: &str = "\u{E711}";
    pub const PASTE: &str = "\u{E77F}";
    pub const KEYBOARD: &str = "\u{E765}";
    pub const MOUSE: &str = "\u{E962}";
    pub const FULLSCREEN: &str = "\u{E740}";
    pub const WINDOW: &str = "\u{E73F}";
    pub const RECORD: &str = "\u{E7C8}";
    pub const CAMERA: &str = "\u{E722}";
    pub const WIFI: &str = "\u{E701}";
    pub const BATTERY: &str = "\u{E83F}";
    pub const STOP: &str = "\u{E71A}";
    pub const WARN: &str = "\u{E7BA}";
    pub const KEY: &str = "\u{E8D7}";
}

pub fn bold(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).family(egui::FontFamily::Name("bold".into())).size(size) }
/// Secondary text (One UI 13/400).
pub fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(13.0) }

/// One UI card: #171717, 26 px corners, 16/24 padding.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(bg(2)).corner_radius(R_CARD).inner_margin(egui::Margin::symmetric(24, 16))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// Section title above a card (One UI: 13/600, secondary colour, aligned with the card's text).
pub fn header(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.horizontal(|ui| { ui.add_space(24.0); ui.label(bold(title, 13.0).color(MUTED)); });
    ui.add_space(4.0);
}

/// A column of at most `max` points, centred in the available width (forms, settings, home).
pub fn column<R>(ui: &mut Ui, max: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width().min(max);
    let pad = ((ui.available_width() - w) / 2.0).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| { ui.set_width(w); add(ui) }).inner
    }).inner
}

pub fn pill(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, col) = if primary { (accent(), pal().on_accent) } else { (bg(3), TEXT) };
    ui.add(egui::Button::new(RichText::new(label).size(15.0).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(0.0, 44.0)))
}

/// A destructive pill (One UI red text on the raised surface; filled red only in confirmations).
pub fn danger_pill(ui: &mut Ui, label: &str, filled: bool) -> egui::Response {
    let (fill, col) = if filled { (DANGER, Color32::WHITE) } else { (bg(3), DANGER) };
    ui.add(egui::Button::new(RichText::new(label).size(15.0).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(0.0, 44.0)))
}

/// Round icon button (44 px, touch-sized).
pub fn icon_button(ui: &mut Ui, icon: &str, tip: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(icon).size(18.0)).fill(bg(2)).corner_radius(PILL).min_size(vec2(44.0, 44.0))).on_hover_text(tip)
}

/// "⋯" as three painted dots, so it sits exactly on the centre line of whatever it is next to
/// (the icon font's glyph box is offset against Segoe UI's, which looked misaligned).
pub fn more_dots(ui: &mut Ui, rect: egui::Rect, id: egui::Id) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() || resp.is_pointer_button_down_on() { p.circle_filled(rect.center(), rect.width() / 2.0, bg(4)); }
    if resp.has_focus() { p.circle_stroke(rect.center(), rect.width() / 2.0, Stroke::new(2.0, accent())); }
    for dx in [-6.0, 0.0, 6.0] { p.circle_filled(rect.center() + vec2(dx, 0.0), 2.2, TEXT); }
    resp.on_hover_text("More")
}

/// One row of a One UI pop-up menu: 40 px, icon + label, hover pill in the accent tint.
pub fn menu_item(ui: &mut Ui, icon: &str, label: &str, danger: bool) -> bool {
    let w = ui.available_width().max(200.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
    let hot = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    if hot { p.rect_filled(rect, 12, if danger { Color32::from_rgb(0x3A, 0x17, 0x15) } else { pal().accent_bg }); }
    let fg = if danger { DANGER } else if hot { pal().accent_text } else { TEXT };
    p.text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(16.0), fg);
    p.text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(15.0), fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

pub fn chip(ui: &mut Ui, text: &str, fg: Color32, fill: Color32) -> egui::Response {
    egui::Frame::new().fill(fill).corner_radius(PILL).inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| ui.label(RichText::new(text).size(13.0).color(fg))).response
}

/// One UI switch. Returns true when tapped.
pub fn switch(ui: &mut Ui, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 30.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    p.rect_filled(rect, PILL, if on { accent() } else { bg(4) });
    if !on { p.rect_stroke(rect, PILL, Stroke::new(1.5, Color32::from_gray(0x5C)), egui::StrokeKind::Inside); }
    if resp.has_focus() { p.rect_stroke(rect.expand(3.0), PILL, Stroke::new(2.0, pal().accent_text), egui::StrokeKind::Outside); }
    let x = egui::lerp(rect.left() + 15.0..=rect.right() - 15.0, t);
    p.circle_filled(egui::pos2(x, rect.center().y), 10.5, if on { Color32::WHITE } else { Color32::from_gray(0xC8) });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Segmented pills. Returns the tapped index.
pub fn segmented(ui: &mut Ui, items: &[&str], selected: Option<usize>) -> Option<usize> {
    let mut out = None;
    egui::Frame::new().fill(bg(3)).corner_radius(PILL).inner_margin(4).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, it) in items.iter().enumerate() {
                let on = selected == Some(i);
                let b = egui::Button::new(RichText::new(*it).size(14.0).color(if on { pal().on_accent } else { TEXT }))
                    .fill(if on { accent() } else { Color32::TRANSPARENT }).corner_radius(PILL).min_size(vec2(0.0, 36.0));
                if ui.add(b).clicked() { out = Some(i); }
            }
        });
    });
    out
}

/// Thin divider between rows of a list group.
pub fn divider(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, line()));
    ui.add_space(1.0);
}

/// Settings row (≥ 56 px): title + one-line hint on the left, a compact control (switch) on the
/// right. The control is laid out first, so long hints wrap instead of pushing it off the card.
pub fn row(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 56.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(56.0);
        control(ui);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap());
            if !hint.is_empty() { ui.add(egui::Label::new(muted(hint)).wrap()); }
            ui.add_space(8.0);
        });
    });
}

/// Row for wide controls (segmented choices, sliders): title + hint, the control below.
pub fn row_below(ui: &mut Ui, title: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    ui.add_space(8.0);
    ui.label(RichText::new(title).size(15.0));
    if !hint.is_empty() { ui.add(egui::Label::new(muted(hint)).wrap()); }
    ui.add_space(4.0);
    control(ui);
    ui.add_space(8.0);
}

/// Page title bar: optional back button, big title (28/600), subtitle, actions on the right.
pub fn title_bar(ui: &mut Ui, back: bool, title: &str, subtitle: &str, actions: impl FnOnce(&mut Ui)) -> bool {
    let mut go_back = false;
    ui.horizontal(|ui| {
        ui.set_min_height(56.0);
        if back && icon_button(ui, ic::BACK, "Back (Esc / B)").clicked() { go_back = true; }
        if back { ui.add_space(4.0); }
        ui.vertical(|ui| {
            ui.label(bold(title, 28.0));
            if !subtitle.is_empty() { ui.label(muted(subtitle)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.spacing_mut().item_spacing.x = 8.0; actions(ui) });
    });
    ui.add_space(16.0);
    go_back
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    if app.screen == Screen::Stream { overlay::draw(ui, app); dialog(ui.ctx(), app); toast(ui.ctx(), app); return; }
    // controller / Esc "back"
    let back = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) || app.nav.contains(&crate::stream::gamepad::Nav::Back);
    egui::CentralPanel::default().frame(egui::Frame::new().fill(bg(1)).inner_margin(egui::Margin { left: 32, right: 32, top: 24, bottom: 16 }))
        .show(ui, |ui| {
            match app.screen {
                Screen::Hosts => hosts::page(ui, app),
                Screen::Apps(i) => apps::page(ui, app, i),
                Screen::Pair(i) => pair::page(ui, app, i),
                Screen::HostSettings(i) => settings::host_page(ui, app, i),
                Screen::Settings => settings::app_page(ui, app),
                Screen::About => about::page(ui, app),
                Screen::Stream => {}
            }
        });
    if back && app.dialog.is_none() {
        match app.screen {
            Screen::Apps(_) | Screen::Settings | Screen::About => app.open(Screen::Hosts),
            Screen::Pair(_) => app.cancel_pairing(),
            Screen::HostSettings(i) => app.open(Screen::Apps(i)),
            _ => {}
        }
    }
    dialog(ui.ctx(), app);
    toast(ui.ctx(), app);
}

fn modal_frame() -> egui::Frame { egui::Frame::new().fill(bg(2)).corner_radius(R_CARD).inner_margin(24).stroke(Stroke::new(1.0, line())) }

fn dialog(ctx: &egui::Context, app: &mut App) {
    let Some(d) = app.dialog.take() else { return };
    let mut keep = true;
    let mut then: Option<Box<dyn FnOnce(&mut App)>> = None;
    let m = egui::Modal::new(egui::Id::unique("dialog")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(460.0);
        match &d {
            Dialog::AddHost(text) => {
                let mut t = text.clone();
                ui.label(bold("Add a PC", 20.0));
                ui.add_space(8.0);
                ui.add(egui::Label::new(muted("The IP address or name of the PC running Sunshine (or GeForce Experience), e.g. 192.168.1.20.")).wrap());
                ui.add_space(12.0);
                let r = ui.add(egui::TextEdit::singleline(&mut t).hint_text("192.168.1.20").desired_width(f32::INFINITY).font(egui::FontId::proportional(17.0)).margin(vec2(12.0, 10.0)));
                if !r.has_focus() && t.is_empty() { r.request_focus(); }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill(ui, "Add", true).clicked() || enter {
                        let a = t.clone();
                        then = Some(Box::new(move |app: &mut App| app.add_host(&a)));
                        keep = false;
                    }
                    if pill(ui, "Cancel", false).clicked() { keep = false; }
                });
                if keep { app.dialog = Some(Dialog::AddHost(t)); }
            }
            Dialog::Metered(req) => {
                ui.label(bold(format!("{}  Using phone data?", ic::WIFI), 20.0));
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(format!(
                    "This network is metered (probably your phone's hotspot). Streaming at {:.0} Mbit/s uses about {:.1} GB per hour.",
                    req.s.bitrate_kbps as f32 / 1000.0, req.s.gb_per_hour())).size(14.5)).wrap());
                ui.add_space(4.0);
                ui.add(egui::Label::new(muted("The Battery preset (720p, 10 Mbit/s) uses about 4.5 GB per hour.")).wrap());
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    if pill(ui, "Use Battery preset", true).clicked() {
                        let mut r = (**req).clone();
                        r.s.apply_preset(0);
                        then = Some(Box::new(move |app: &mut App| app.start_stream(r)));
                        keep = false;
                    }
                    if pill(ui, "Stream as set", false).clicked() {
                        let r = (**req).clone();
                        then = Some(Box::new(move |app: &mut App| app.start_stream(r)));
                        keep = false;
                    }
                    if pill(ui, "Cancel", false).clicked() { keep = false; }
                });
            }
            Dialog::QuitApp(i) => {
                let i = *i;
                let running = app.rt.get(i).and_then(|r| r.info.as_ref().map(|s| s.current_game)).and_then(|id| app.rt[i].apps.iter().find(|a| a.id == id).map(|a| a.title.clone()));
                ui.label(bold("Quit the running app?", 20.0));
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(format!("{} will close on the host. Unsaved progress in it may be lost.", running.unwrap_or_else(|| "The app".into()))).size(14.5)).wrap());
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_pill(ui, "Quit app", true).clicked() {
                        then = Some(Box::new(move |app: &mut App| app.quit_app(i)));
                        keep = false;
                    }
                    if pill(ui, "Cancel", false).clicked() { keep = false; }
                });
            }
            Dialog::RemoveHost(i) => {
                let i = *i;
                let name = app.hosts.get(i).map(|h| h.name.clone()).unwrap_or_default();
                ui.label(bold(format!("Remove {name}?"), 20.0));
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new("Cosmos Play forgets this PC and its pairing. To also remove Cosmos Play from the PC, delete it under Sunshine → Clients.").size(14.5)).wrap());
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if danger_pill(ui, "Remove", true).clicked() {
                        then = Some(Box::new(move |app: &mut App| app.remove_host(i)));
                        keep = false;
                    }
                    if pill(ui, "Cancel", false).clicked() { keep = false; }
                });
            }
            Dialog::Message(title, lines) => {
                ui.label(bold(title.as_str(), 20.0));
                ui.add_space(8.0);
                egui::ScrollArea::vertical().id_salt("message").max_height(360.0).show(ui, |ui| {
                    for (k, l) in lines.iter().enumerate() {
                        let rt = if k == 0 { RichText::new(l.as_str()).size(14.5) } else { muted(l.as_str()) };
                        ui.add(egui::Label::new(rt).wrap());
                    }
                });
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if pill(ui, "OK", true).clicked() { keep = false; }
                });
            }
        }
    });
    if m.should_close() { keep = false; }
    if keep && app.dialog.is_none() { app.dialog = Some(d); }
    if !keep { app.dialog = None; }
    if let Some(f) = then { f(app); }
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((msg, at)) = &app.toast else { return };
    let age = at.elapsed().as_secs_f32();
    if age > 3.0 + msg.len() as f32 / 40.0 { app.toast = None; return; }
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(egui::pos2(screen.center().x, screen.bottom() - 32.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            egui::Frame::new().fill(bg(4)).stroke(Stroke::new(1.0, GLASS_EDGE)).corner_radius(PILL).inner_margin(egui::Margin::symmetric(24, 12))
                .show(ui, |ui| { ui.set_max_width(620.0); ui.label(RichText::new(msg.as_str()).size(14.5)); });
        });
}
