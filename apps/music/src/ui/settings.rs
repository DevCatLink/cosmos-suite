//! Settings: a short page of switches.

use egui::{RichText, Ui};

use super::*;
use crate::app::{Backdrop, save_look};

fn group(ui: &mut Ui, app: &mut App, title: &str, add: impl FnOnce(&mut Ui, &mut App)) {
    ui.label(bold(title, 13.0).color(MUTED));
    ui.add_space(8.0);
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(egui::Margin { left: 20, right: 20, top: 16, bottom: 4 }).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui, app); });
    ui.add_space(24.0);
}

pub fn draw(ui: &mut Ui, app: &mut App) {
    egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| {
        let avail = ui.available_width();
        let w = (avail - 40.0).min(720.0);
        ui.horizontal(|ui| {
            ui.add_space((avail - w) / 2.0);
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(24.0);
                ui.label(bold("Settings", 28.0));
                ui.add_space(20.0);
                page(ui, app);
            });
        });
    });
}

fn page(ui: &mut Ui, app: &mut App) {
    group(ui, app, "Playing", |ui, app| {
        let before = (app.s.play_closed, app.s.keep_ready);
        setting_row(ui, "Keep playing when closed", "The music goes on when you close the window. An icon by the clock brings it back.", |ui| { switch(ui, &mut app.s.play_closed); });
        setting_row(ui, "Always ready", "The first song starts faster, but the player keeps using memory. Otherwise it closes after ten minutes without music.", |ui| { switch(ui, &mut app.s.keep_ready); });
        if before != (app.s.play_closed, app.s.keep_ready) { app.s.save(); if app.s.keep_ready { app.start_player(); } }
    });
    group(ui, app, "Appearance of all Cosmos apps", |ui, app| {
        ui.horizontal(|ui| for b in Backdrop::ALL {
            ui.add_enabled_ui(b == Backdrop::Solid || app.translucent_ok, |ui| if chip(ui, b.name(), app.backdrop == b).clicked() { app.backdrop = b; save_look(b); });
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Solid black uses the least power.").size(13.0).color(MUTED));
        ui.add_space(12.0);
    });
    group(ui, app, "Account", |ui, app| {
        let name = if app.lib.name.is_empty() { "Signed in".to_string() } else { app.lib.name.clone() };
        setting_row(ui, &name, "Signing out also removes the saved covers and lists from this PC.", |ui| { if chip(ui, "Sign out", false).clicked() { app.sign_out(); } });
    });
    if app.upd.settings_card(ui) { app.quit = true; }
    ui.add_space(24.0);
    group(ui, app, "About", |ui, _| {
        ui.label(RichText::new(concat!("Cosmos Music ", env!("CARGO_PKG_VERSION"), ", part of the Cosmos Suite")).size(15.0));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            spotify_mark(ui, r);
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("Music, covers and names come from Spotify. This app isn't made by or connected to Spotify.").size(13.0).color(MUTED)).wrap());
        });
        ui.add_space(12.0);
    });
}
