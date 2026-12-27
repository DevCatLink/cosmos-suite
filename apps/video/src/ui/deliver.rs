//! Deliver page: one-click presets, simple settings, render with progress.

use egui::{RichText, Ui, vec2};

use super::*;
use crate::app::{App, PRESETS};
use crate::export::Codec;

pub fn ui(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 16 }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = sp::S;
        section_label(ui, "Presets");
        for i in 0..PRESETS.len() {
            let p = &PRESETS[i];
            let on = app.deliver.preset == i;
            let r = egui::Frame::new().fill(if on { accent_bg() } else { bg(3) })
                .stroke(egui::Stroke::new(1.5, if on { accent() } else { line() }))
                .corner_radius(R_GROUP).inner_margin(egui::Margin::symmetric(16, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(bold(p.name, 14.0));
                    ui.label(RichText::new(p.detail).color(MUTED).size(12.0));
                }).response.interact(egui::Sense::click());
            if r.clicked() { app.apply_preset(i); }
        }

        ui.add_space(sp::M);
        section_label(ui, "Settings");
        ui.label(RichText::new("File name").color(MUTED).size(12.0));
        ui.add(egui::TextEdit::singleline(&mut app.deliver.name).desired_width(f32::INFINITY));
        ui.label(RichText::new("Location").color(MUTED).size(12.0));
        ui.horizontal(|ui| {
            let mut f = app.deliver.folder.display().to_string();
            ui.add(egui::TextEdit::singleline(&mut f).desired_width(ui.available_width() - 80.0).interactive(false));
            if ui.button("Browse").clicked() && let Some(p) = super::shortcuts::pick_folder() { app.deliver.folder = p; }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Codec").color(MUTED).size(12.0));
            segmented(ui, |ui| {
                if pill(ui, "H.264", app.deliver.codec == Codec::H264).clicked() { app.deliver.codec = Codec::H264; }
                if pill(ui, "H.265 (HEVC)", app.deliver.codec == Codec::Hevc).clicked() { app.deliver.codec = Codec::Hevc; }
                // smaller files at the same quality; only with a GPU that encodes AV1 (Radeon, Snapdragon X)
                if crate::export::av1_available() && pill(ui, "AV1", app.deliver.codec == Codec::Av1).clicked() { app.deliver.codec = Codec::Av1; }
            });
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Resolution").color(MUTED).size(12.0));
            ui.add(egui::DragValue::new(&mut app.deliver.width).range(16..=4096).suffix(" w"));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut app.deliver.height).range(16..=4096).suffix(" h"));
            if ui.small_button("Project").clicked() { app.deliver.width = app.proj.width; app.deliver.height = app.proj.height; }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Frame rate").color(MUTED).size(12.0));
            let project = format!("Project ({} fps)", fps_label(app.proj.fps));
            let shown = app.deliver.fps.map_or(project.clone(), |f| format!("{} fps", fps_label(f)));
            egui::ComboBox::from_id_salt("export-fps").width(150.0).height(420.0).selected_text(shown).show_ui(ui, |ui| {
                if ui.selectable_label(app.deliver.fps.is_none(), project).clicked() { app.deliver.fps = None; }
                for f in FRAME_RATES.into_iter().chain([120.0]) {
                    if ui.selectable_label(app.deliver.fps == Some(f), format!("{} fps", fps_label(f))).clicked() { app.deliver.fps = Some(f); }
                }
            });
        });
        // a higher rate alone only repeats pictures: offer to draw new ones
        if let Some(f) = app.deliver.fps.filter(|f| *f > app.proj.fps * 1.01) {
            let ids = app.repeating(f);
            if !ids.is_empty() {
                ui.label(RichText::new(if ids.len() == 1 { "One clip has fewer pictures than that and will repeat them.".to_string() }
                    else { format!("{} clips have fewer pictures than that and will repeat them.", ids.len()) }).color(MUTED).size(12.0));
                if ui.button("Turn on Smooth motion for them").on_hover_text("Draws new pictures in between. You can undo it").clicked() { app.smooth_clips(&ids); }
            }
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Quality").color(MUTED).size(12.0));
            ui.add(egui::Slider::new(&mut app.deliver.bitrate_mbps, 2.0..=80.0).suffix(" Mbit/s").max_decimals(0));
        });
        egui::Frame::new().fill(bg(3)).corner_radius(R_GROUP).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.checkbox(&mut app.deliver.hardware, bold("Hardware encoder (graphics chip)", 13.0));
            ui.label(RichText::new(if cfg!(target_arch = "aarch64") { "Fast export, low battery use. Turn off only if an export fails." } else { "Fast export. Turn off only if an export fails." }).color(MUTED).size(12.0));
        });
        ui.label(RichText::new("Audio: AAC · 48 kHz · 192 kbit/s").color(MUTED).size(12.0));
        if cfg!(target_arch = "aarch64") && (app.deliver.width > 3840 || app.deliver.height > 3840) {
            ui.label(RichText::new("The hardware encoder handles up to 4K.").color(WARNING).size(12.0));
        }
        ui.add_space(sp::M);

        if let Some((p, eta, speed)) = app.export_progress {
            ui.label(bold(format!("Rendering… {:.0}%", p * 100.0), 14.0));
            ui.add(egui::ProgressBar::new(p).fill(accent()));
            let eta = if eta.is_finite() { format!("about {}:{:02} left", eta as u64 / 60, eta as u64 % 60) } else { "estimating…".into() };
            ui.label(RichText::new(format!("{eta} · {speed:.1}× real time")).color(MUTED).size(12.0));
            if ui.add_sized(vec2(ui.available_width(), CTRL_H), egui::Button::new("Cancel")).clicked() { app.cancel_export = true; }
        } else {
            if accent_button(ui, "Render", vec2(ui.available_width(), 46.0)).clicked() { app.request_export(false); }
            if !app.deliver.missing.is_empty() {
                let m = &app.deliver.missing;
                let names = m.iter().take(3).map(|n| format!("\u{201C}{n}\u{201D}")).collect::<Vec<_>>().join(", ") + if m.len() > 3 { "\u{2026}" } else { "" };
                let text = if m.len() == 1 { format!("{names} can't be opened. Its clips would be black or silent. Click the file in the Library to say where it is now.") }
                    else { format!("{} files can't be opened: {names}. Their clips would be black or silent. Click a file in the Library to say where it is now.", m.len()) };
                ui.label(RichText::new(text).color(WARNING).size(12.0));
                ui.horizontal(|ui| {
                    if ui.button("Show the Library").clicked() { app.lib_tab = crate::app::LibTab::Media; app.focus_tab(Tab::Library); }
                    if ui.button("Render anyway").clicked() { app.request_export(true); }
                });
            }
            if let Some(out) = app.deliver.last_output.clone().filter(|p| p.exists()) {
                // after an export: show / share / email it with the sibling apps (hidden when not installed)
                let share = sibling("GalaxyShare");
                let mail = sibling("GalaxyMail");
                let n = 1 + share.is_some() as usize + mail.is_some() as usize;
                let w = (ui.available_width() - sp::S * (n as f32 - 1.0)) / n as f32;
                ui.horizontal(|ui| {
                    if ui.add_sized(vec2(w, CTRL_H), egui::Button::new(format!("{}  Show", ic::FOLDER))).on_hover_text("Show the video in Cosmos Files").clicked() { reveal(&out); }
                    if let Some(exe) = share
                        && ui.add_sized(vec2(w, CTRL_H), egui::Button::new("\u{E72D}  Share")).on_hover_text("Send with Cosmos Share").clicked() {
                            let _ = std::process::Command::new(exe).arg("--send").arg(&out).spawn();
                        }
                    if let Some(exe) = mail
                        && ui.add_sized(vec2(w, CTRL_H), egui::Button::new("\u{E715}  Email")).on_hover_text("Attach to a new email in Cosmos Mail").clicked() {
                            let _ = std::process::Command::new(exe).args(["--compose", "--attach"]).arg(&out).spawn();
                        }
                });
            }
        }
        if !app.deliver.message.is_empty() {
            ui.label(RichText::new(&app.deliver.message).color(MUTED).size(12.0));
        }
        if std::mem::take(&mut app.deliver.reveal) { ui.scroll_to_cursor(Some(egui::Align::BOTTOM)); }
    });
}
