//! Export window: format, quality, size preset, destination; single photo or a batch of the
//! photos ticked in the filmstrip.

use egui::{RichText, Stroke, vec2};

use super::*;
use crate::app::{App, ExportRequest, Leaving};
use crate::render::export::{Format, SIZES};

/// Section label inside a dialog (One UI: 13/600, secondary colour).
fn section(ui: &mut egui::Ui, t: &str) {
    ui.add_space(8.0);
    ui.label(bold(t, 13.0).color(MUTED));
}

pub fn window(ctx: &egui::Context, app: &mut App) {
    if !app.export.open { return; }
    let mut open = true;
    egui::Window::new(bold("Export", 20.0)).id(egui::Id::unique("export_window")).open(&mut open).collapsible(false).resizable(false)
        .default_width(440.0).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(bg(2)).corner_radius(CARD_R).inner_margin(24))
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let before = app.export.settings.clone();
            let s = &mut app.export.settings;
            section(ui, "Format");
            ui.horizontal(|ui| { for f in Format::ALL { if chip(ui, f.name(), s.format == f).clicked() { s.format = f; } } });
            if s.format == Format::Jpeg {
                let mut q = s.quality;
                if slider(ui, "Quality", &mut q, 0.3..=1.0, 0.92, Unit::Percent) { s.quality = q; }
            }
            if s.format == Format::Tiff16 { ui.label(RichText::new("16 bits per channel: best for further editing or printing.").color(MUTED).size(12.5)); }
            section(ui, "Size");
            ui.horizontal_wrapped(|ui| { for (i, (n, _)) in SIZES.iter().enumerate() { if chip(ui, n, s.size == i).clicked() { s.size = i; } } });
            section(ui, "Save to");
            ui.horizontal(|ui| {
                if chip(ui, "Next to the photo", s.folder.is_empty()).clicked() { s.folder.clear(); }
                let label = if s.folder.is_empty() { "Choose folder…".to_string() } else { short(&s.folder) };
                if chip(ui, &label, !s.folder.is_empty()).on_hover_text(&s.folder).clicked() {
                    if let Some(f) = crate::system::pick_folder() { s.folder = f.display().to_string(); }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name ending").size(13.5));
                ui.add(egui::TextEdit::singleline(&mut s.suffix).desired_width(140.0).margin(vec2(12.0, 6.0)));
                if let Some(p) = &app.path {
                    let name = s.out_path(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    ui.add(egui::Label::new(RichText::new(name).color(MUTED).size(12.5)).truncate());
                }
            });
            if app.export.settings != before { app.save_settings(); }

            ui.add_space(16.0);
            let busy = app.export_progress.is_some();
            let checked: Vec<std::path::PathBuf> = if app.session.len() > 1 { app.session.iter().filter(|s| s.checked).map(|s| s.path.clone()).collect() } else { Vec::new() };
            ui.horizontal(|ui| {
                if accent_button(ui, "Export", !busy && app.path.is_some()).on_hover_text("Export the photo on screen").clicked() {
                    app.export_request = Some(ExportRequest::Current(app.export.settings.clone()));
                }
                // batch only makes sense with several photos open (tick them in the filmstrip)
                if app.session.len() > 1 {
                    let b = ui.add_enabled(!busy && !checked.is_empty(), egui::Button::new(RichText::new(format!("Export {} ticked", checked.len())).size(14.0))
                        .fill(bg(3)).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0)));
                    if b.on_hover_text("Tick photos in the filmstrip (the round boxes) to export several at once").on_disabled_hover_text("Tick photos in the filmstrip first").clicked() {
                        app.export_request = Some(ExportRequest::Batch(checked, app.export.settings.clone(), app.export.batch_same_edits));
                    }
                }
            });
            if app.session.len() > 1 {
                ui.checkbox(&mut app.export.batch_same_edits, RichText::new("Give the ticked photos this photo's edits").size(13.5))
                    .on_hover_text("Off: each photo is exported with its own edits");
            }
            if let Some((p, name)) = &app.export_progress {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(egui::ProgressBar::new(*p).desired_width(300.0).desired_height(8.0).fill(accent()).corner_radius(255));
                    if ui.add(egui::Button::new("Cancel").fill(bg(3)).corner_radius(255)).clicked() { app.cancel_export = true; }
                });
                ui.label(RichText::new(name.as_str()).color(MUTED).size(12.5));
            }
            if !app.export.message.is_empty() { ui.label(RichText::new(&app.export.message).color(accent_text()).size(12.5)); }
            if let Some(last) = app.export.last.clone() {
                let name = last.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if ui.link(format!("Show {name} in Explorer")).clicked() { crate::system::reveal_in_explorer(&last); }
            }
        });
    if !open { app.export.open = false; }
}

/// Closing the app while an export runs, or while edits can't be saved.
pub fn leaving(ctx: &egui::Context, app: &mut App) {
    let Some(why) = app.leaving else { return };
    let (title, text) = match why {
        Leaving::Exporting => ("Photos are still being exported", "Close now and the photo being written is lost."),
        Leaving::Unsaved => ("Edits couldn't be saved", "Windows didn't let Cosmos Photo write them, for example because the card is full or was taken out. Close now and they are lost."),
    };
    egui::Modal::new(egui::Id::unique("leaving")).frame(egui::Frame::window(&ctx.global_style()).fill(bg(2)).corner_radius(CARD_R).inner_margin(24)).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.label(bold(title, 18.0));
        ui.add_space(8.0);
        ui.label(RichText::new(text).color(MUTED).size(13.5));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if why == Leaving::Exporting && accent_button(ui, "Close when finished", true).clicked() { app.quit_after_export = true; app.leaving = None; }
            if pill(ui, "Close now", false).clicked() { app.leaving = None; app.quit = true; }
            if pill(ui, "Stay", false).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { app.leaving = None; }
        });
    });
}

fn short(p: &str) -> String {
    let parts: Vec<&str> = p.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 { p.to_string() } else { format!("…\\{}\\{}", parts[parts.len() - 2], parts[parts.len() - 1]) }
}
