//! Settings: the key for US shares, the account, the look, updates.

use super::*;
use crate::app::{Backdrop, Mode, save_look};
use cosmos_trade_core::money::{Fx, cash};

fn group(ui: &mut Ui, app: &mut App, title: &str, add: impl FnOnce(&mut Ui, &mut App)) {
    ui.label(bold(title, 13.0).color(MUTED));
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 8 }).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui, app); });
    ui.add_space(16.0);
}

fn field(ui: &mut Ui, text: &mut String, hint: &str, hide: bool) { ui.add(egui::TextEdit::singleline(text).hint_text(hint).password(hide).char_limit(120).desired_width(f32::INFINITY).margin(vec2(14.0, 10.0))); }

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "settings", 720.0, |ui| {
        ui.label(bold("Settings", 28.0));
        ui.add_space(8.0);
        group(ui, app, "Prices of US shares", key);
        let real = app.s.mode == Mode::Real;
        group(ui, app, if real { "Account with real prices" } else { "Account in the practice market" }, |ui, app| {
            let a = &app.book().acc;
            let text = format!("Opened {} with {}. {}", crate::sys::day(a.started), cash(a.start_cash.f64()), if a.fee.positive() { format!("Every trade costs {}.", cash(a.fee.f64())) } else { "Trades cost nothing.".into() });
            let (c, f) = (a.start_cash, a.fee);
            setting_row(ui, "Start over", &text, |ui| if chip(ui, "New account", false).clicked() { app.reset_text = (c.plain(), if f.positive() { f.plain() } else { String::new() }); app.ask_reset = Some((c, f)); });
        });
        group(ui, app, "Appearance of all Cosmos apps", |ui, app| {
            ui.horizontal(|ui| for b in Backdrop::ALL { ui.add_enabled_ui(b == Backdrop::Solid || app.translucent_ok, |ui| if chip(ui, b.name(), app.backdrop == b).clicked() { app.backdrop = b; save_look(b); }); });
            note(ui, "Solid black uses the least power.");
            ui.add_space(4.0);
        });
        if app.upd.settings_card(ui) { app.quit = true; }
        ui.add_space(16.0);
        group(ui, app, "About", |ui, _| {
            ui.label(RichText::new(concat!("Cosmos Trade ", env!("CARGO_PKG_VERSION"), ", part of the Cosmos Suite")).size(15.0));
            note(ui, "Prices come from Alpaca. This app isn't made by or connected to Alpaca. It is for practising and not advice on what to buy. Real trading also has taxes, currency costs and prices that move because of your own order.");
            ui.add_space(4.0);
        });
    });
}

fn key(ui: &mut Ui, app: &mut App) {
    if app.has_key {
        let (title, text) = match &app.trouble[0] { Some(f) => ("Problem with the prices", f.text()), None => ("Connected to Alpaca", "The key is stored encrypted on this PC and is only used to read prices.".to_string()) };
        setting_row(ui, title, &text, |ui| if chip(ui, "Remove key", false).clicked() { app.forget_key(); });
        if let Some(Err(e)) = &app.key_state { note(ui, e); }
        return;
    }
    note(ui, "1. Make a free account at Alpaca. An email address is enough; you don't have to open an account for real money.");
    note(ui, "2. There, switch to the paper account and choose Generate under API Keys.");
    note(ui, "3. Paste the key and its secret here.");
    ui.add_space(4.0);
    if grey_pill(ui, "Open Alpaca's website").clicked() { crate::sys::open_uri("https://app.alpaca.markets/signup"); }
    ui.add_space(4.0);
    field(ui, &mut app.key_id, "Key (begins with PK)", false);
    field(ui, &mut app.key_secret, "Secret", true);
    if let Some(Err(e)) = &app.key_state { ui.add(egui::Label::new(RichText::new(e).size(13.0).color(DANGER)).wrap()); }
    ui.add_enabled_ui(!app.key_busy && !app.key_id.is_empty() && !app.key_secret.is_empty(), |ui| if accent_pill(ui, if app.key_busy { "Checking\u{2026}" } else { "Connect" }).clicked() { app.try_key(); });
    ui.add_space(8.0);
}

pub fn reset_dialog(ctx: &egui::Context, app: &mut App) {
    if app.ask_reset.is_none() { return; }
    let mut done = None;
    let m = egui::Modal::new(egui::Id::unique("reset")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(bold("Start over?", 20.0));
        note(ui, if app.s.mode == Mode::Real { "The account with real prices is closed and a new one opened. The practice account stays as it is." } else { "The practice account is closed and a new one opened. The account with real prices stays as it is." });
        ui.add_space(8.0);
        ui.label(RichText::new("Play money").size(13.0).color(MUTED));
        field(ui, &mut app.reset_text.0, "100000", false);
        ui.label(RichText::new("Fee for every trade").size(13.0).color(MUTED));
        field(ui, &mut app.reset_text.1, "0", false);
        let sum = Fx::parse(&app.reset_text.0).filter(|s| *s >= Fx::whole(1) && *s <= Fx::whole(1_000_000_000)).map(Fx::cents);
        let fee = if app.reset_text.1.trim().is_empty() { Some(Fx::ZERO) } else { Fx::parse(&app.reset_text.1).filter(|f| *f <= Fx::whole(1000)).map(Fx::cents) };
        if sum.is_none() || fee.is_none() { note(ui, "Play money: $1 to $1,000,000,000. Fee: up to $1,000."); }
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled_ui(sum.is_some() && fee.is_some(), |ui| accent_pill(ui, "Start over")).inner.clicked() { done = Some(sum.zip(fee)); }
            if grey_pill(ui, "Keep it").clicked() { done = Some(None); }
        });
    });
    match done { Some(Some((s, f))) => { app.reset(s, f); app.ask_reset = None; } Some(None) => app.ask_reset = None, None if m.should_close() => app.ask_reset = None, None => {} }
}
