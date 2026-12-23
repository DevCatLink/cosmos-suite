//! First start: the Client ID (once), then the sign-in in the user's own browser.

use egui::{RichText, Ui, vec2};

use super::*;
use crate::auth;

pub fn draw(ui: &mut Ui, app: &mut App) {
    let fill = glass(bg(1), app);
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("welcome").auto_shrink([false, false]).show(ui, |ui| {
            let avail = ui.available_width();
            let w = (avail - 40.0).min(560.0);
            ui.add_space((ui.available_height() * 0.1).clamp(24.0, 88.0));
            ui.horizontal(|ui| {
                ui.add_space((avail - w) / 2.0);
                ui.vertical(|ui| { ui.set_width(w); content(ui, app); });
            });
        });
    });
}

fn content(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing.y = 8.0;
    ui.label(bold("Cosmos Music", 32.0));
    ui.label(RichText::new("A fast player for your Spotify music. You need Spotify Premium.").size(15.0).color(MUTED));
    ui.add_space(16.0);
    if app.api.signing_in() {
        return card(app).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| { ui.add(egui::Spinner::new().size(22.0).color(accent())); ui.label(bold("Finish in your browser", 17.0)); });
            ui.label(RichText::new("Sign in to Spotify there and allow Cosmos Music. This page goes on by itself.").size(14.0).color(MUTED));
            ui.add_space(8.0);
            if chip(ui, "Cancel", false).clicked() { app.api.cancel_sign_in(); }
        }).inner;
    }
    let id = app.client_id_edit.trim().to_string();
    let ok = auth::valid_client_id(&id);
    let known = ok && id == app.s.client_id;
    if !known {
        card(app).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(bold("Your own key for Spotify", 17.0));
            ui.label(RichText::new("Spotify gives every private app its own key, the Client ID. You create it once and it's free.").size(14.0).color(MUTED));
            ui.add_space(8.0);
            step(ui, 1, "Open Spotify's page for developers, sign in and choose “Create app”. Any name works.");
            if chip(ui, "Open the page", false).clicked() { crate::sys::open_uri("https://developer.spotify.com/dashboard"); }
            ui.add_space(8.0);
            step(ui, 2, "Paste this as the Redirect URI, and tick “Web API” and “Web Playback SDK”.");
            ui.horizontal(|ui| {
                ui.label(RichText::new(auth::REDIRECT_URI).size(14.0).color(accent_text()));
                if chip(ui, "Copy", false).clicked() { ui.ctx().copy_text(auth::REDIRECT_URI.into()); app.toast("Copied"); }
            });
            ui.add_space(8.0);
            step(ui, 3, "Save, copy the Client ID and paste it here.");
            ui.add(egui::TextEdit::singleline(&mut app.client_id_edit).hint_text("Client ID, 32 letters and digits").desired_width(f32::INFINITY).margin(vec2(14.0, 11.0)));
            if !id.is_empty() && !ok { ui.label(RichText::new("That isn't a Client ID yet: it has exactly 32 letters and digits.").size(13.0).color(DANGER)); }
        });
        ui.add_space(8.0);
    } else {
        ui.label(RichText::new("Your Client ID is already set up.").size(14.0).color(MUTED));
    }
    ui.horizontal(|ui| {
        if ui.add_enabled_ui(ok, |ui| accent_pill(ui, "Sign in with Spotify")).inner.clicked() { app.sign_in_error.clear(); app.api.sign_in(id.clone()); }
        if known && chip(ui, "Use another Client ID", false).clicked() { app.s.client_id.clear(); }
    });
    if !app.sign_in_error.is_empty() { ui.label(RichText::new(&app.sign_in_error).size(14.0).color(DANGER)); }
    ui.add_space(16.0);
    ui.label(RichText::new("The sign-in happens in your browser; this app never sees your password. Not made by or connected to Spotify.").size(13.0).color(MUTED));
}

fn step(ui: &mut Ui, n: u32, text: &str) {
    ui.horizontal_top(|ui| { ui.label(bold(format!("{n}."), 14.0).color(accent_text())); ui.add(egui::Label::new(RichText::new(text).size(14.0)).wrap()); });
}
