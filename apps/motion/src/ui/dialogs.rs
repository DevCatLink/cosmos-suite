//! Modal dialogs: composition settings, new solid, about, unsaved changes.

use egui::{RichText, vec2};

use super::*;
use crate::app::{AfterSave, App, Dialog};
use crate::model::MAX_SHUTTER;

pub fn comp_dialog(app: &App, id: Option<u64>) -> Dialog {
    match id.and_then(|i| app.proj.comp(i)) {
        Some(c) => Dialog::Comp { id: Some(c.id), name: c.name.clone(), w: c.w, h: c.h, fps: c.fps, dur: c.duration, bg: c.bg, shutter: c.shutter },
        None => {
            let base = app.comp();
            Dialog::Comp { id: None, name: format!("Comp {}", app.proj.comps.len() + 1), w: base.w, h: base.h, fps: base.fps, dur: base.duration, bg: [0.0, 0.0, 0.0, 1.0], shutter: base.shutter }
        }
    }
}

const SIZES: &[(&str, u32, u32)] = &[
    ("HD 1080p", 1920, 1080), ("4K UHD", 3840, 2160), ("HD 720p", 1280, 720), ("Vertical 1080×1920", 1080, 1920), ("Square 1080", 1080, 1080), ("Instagram 4:5", 1080, 1350),
];
const RATES: &[f64] = &[23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 60.0];

/// Leaving the project was called off: forget what was going to happen next.
fn stay(app: &mut App, after: AfterSave) {
    app.pending_open = None;
    app.pending_copy = false;
    if after == AfterSave::Update { app.upd.cancel_exit(); }
}

pub fn show(ctx: &egui::Context, app: &mut App) {
    let Some(mut d) = app.dialog.take() else { return };
    let mut keep = true;
    let mut apply = false;
    let mut restore = None;
    let mut then: Option<(AfterSave, bool)> = None; // (what, save first)
    let title_text = match &d {
        Dialog::Comp { id: Some(_), .. } => "Composition settings".to_string(), Dialog::Comp { .. } => "New composition".into(),
        Dialog::Solid { .. } => "New solid".into(), Dialog::About => "Cosmos Motion".into(),
        Dialog::Copies { crash: true, .. } => "Restore your unsaved work?".into(), Dialog::Copies { .. } => "Safety copies".into(),
        Dialog::Unsaved(_) if !app.is_dirty() => "Stop rendering?".into(),
        Dialog::Unsaved(_) => format!("Save changes to “{}”?", app.proj.name),
    };
    egui::Modal::new(egui::Id::unique("dialog"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(24).stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(20))))
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(bold(title_text, 20.0));
            ui.add_space(12.0);
            match &mut d {
                Dialog::Comp { name, w, h, fps, dur, bg: color, shutter, .. } => {
                    egui::Grid::new("compdlg").num_columns(2).spacing(vec2(12.0, 10.0)).show(ui, |ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(name).desired_width(260.0));
                        ui.end_row();
                        ui.label("Preset");
                        let cur = SIZES.iter().find(|s| s.1 == *w && s.2 == *h).map(|s| s.0).unwrap_or("Custom");
                        egui::ComboBox::from_id_salt("size_preset").selected_text(cur).width(260.0).show_ui(ui, |ui| {
                            for (n, sw, sh) in SIZES { if ui.selectable_label(cur == *n, *n).clicked() { *w = *sw; *h = *sh; } }
                        });
                        ui.end_row();
                        ui.label("Size");
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(w).range(16..=8192).suffix(" px"));
                            ui.label("×");
                            ui.add(egui::DragValue::new(h).range(16..=8192).suffix(" px"));
                        });
                        ui.end_row();
                        ui.label("Frame rate");
                        egui::ComboBox::from_id_salt("fps").selected_text(format!("{} fps", fmt_fps(*fps))).width(260.0).show_ui(ui, |ui| {
                            for r in RATES { ui.selectable_value(fps, *r, format!("{} fps", fmt_fps(*r))); }
                        });
                        ui.end_row();
                        ui.label("Duration");
                        ui.add(egui::DragValue::new(dur).range(0.1..=3600.0).speed(0.1).suffix(" s"));
                        ui.end_row();
                        ui.label("Background");
                        widgets::color_button(ui, color);
                        ui.end_row();
                        ui.label("Shutter angle");
                        ui.add(egui::DragValue::new(shutter).range(0.0..=MAX_SHUTTER).speed(1.0).max_decimals(0).suffix("°"))
                            .on_hover_text("Motion blur: 180° blurs over half a frame, 360° over a whole one");
                        ui.end_row();
                    });
                }
                Dialog::Solid { name, color } => {
                    egui::Grid::new("soliddlg").num_columns(2).spacing(vec2(12.0, 10.0)).show(ui, |ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(name).desired_width(260.0));
                        ui.end_row();
                        ui.label("Color");
                        widgets::color_button(ui, color);
                        ui.end_row();
                    });
                    ui.label(RichText::new("Solids are composition-sized; scale or mask them to shape them.").color(MUTED).size(12.0));
                }
                Dialog::About => {
                    ui.label(format!("Version {} · motion graphics and compositing for Cosmos Suite.", env!("CARGO_PKG_VERSION")));
                    ui.label(RichText::new(format!("{} · {} video decode", app.gpu_name, if app.hw_decode { "hardware" } else { "software" })).color(MUTED));
                    ui.label(RichText::new(if cfg!(target_arch = "x86_64") { "Native x64 · Direct3D 11 · Direct2D · Media Foundation" } else { "Native ARM64 · Direct3D 11 · Direct2D · Media Foundation" }).color(MUTED).size(12.5));
                    ui.label(RichText::new("GL Transitions © their authors (MIT, gl-transitions.com).").color(MUTED).size(12.5));
                }
                Dialog::Copies { crash, items, pick } => {
                    let text = if *crash { "Cosmos Motion didn't close properly last time. This is what it had kept:" }
                        else if items.is_empty() { "There are no copies yet. Cosmos Motion makes one a minute after a change you haven't saved." }
                        else { "States Cosmos Motion kept by itself. Your own files aren't changed until you save." };
                    ui.label(RichText::new(text).color(MUTED));
                    ui.add_space(8.0);
                    egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (i, c) in items.iter().enumerate() {
                            let on = *pick == i;
                            let label = format!("{}   {}{}", c.when, c.name, if c.crashed && !*crash { "   (not saved)" } else { "" });
                            let b = egui::Button::new(RichText::new(label).color(if on { accent_text() } else { TEXT })).truncate()
                                .fill(if on { accent_bg() } else { bg(3) }).corner_radius(MENU_R).min_size(vec2(ui.available_width(), 40.0));
                            if ui.add(b).clicked() { *pick = i; }
                        }
                    });
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if !items.is_empty() && primary(ui, "Restore").clicked() { restore = items.get(*pick).map(|c| c.file.clone()); keep = false; }
                        let no = cmd(ui, if *crash { "Not now" } else { "Close" });
                        if *crash { no.clone().on_hover_text("The copies stay under More → Safety copies"); }
                        if no.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) { keep = false; }
                    });
                    return;
                }
                Dialog::Unsaved(after) => {
                    let after = *after;
                    let dirty = app.is_dirty();
                    if dirty { ui.label(RichText::new("Your changes will be lost if you don't save them.").color(MUTED)); }
                    if app.rq_active { ui.label(RichText::new("The render in progress will stop.").color(MUTED)); }
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if dirty {
                            if primary(ui, "Save").clicked() { then = Some((after, true)); keep = false; }
                            if cmd(ui, "Don't save").clicked() { then = Some((after, false)); keep = false; }
                        } else if primary(ui, if matches!(after, AfterSave::Quit | AfterSave::Update) { "Stop and close" } else { "Stop and continue" }).clicked() { then = Some((after, false)); keep = false; }
                        if cmd(ui, "Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            keep = false;
                            stay(app, after);
                        }
                    });
                    return;
                }
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if matches!(d, Dialog::About) {
                    if primary(ui, "Close").clicked() { keep = false; }
                    return;
                }
                if primary(ui, "OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) { apply = true; keep = false; }
                if cmd(ui, "Cancel").clicked() { keep = false; }
            });
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) { keep = false; }
        });
    if apply {
        match d.clone() {
            Dialog::Comp { id: Some(id), name, w, h, fps, dur, bg, shutter } => app.apply_comp_settings(id, name, w, h, fps, dur, bg, shutter),
            Dialog::Comp { id: None, name, w, h, fps, dur, bg, shutter } => { app.create_comp(name, w, h, fps, dur, bg); app.comp_mut().shutter = shutter; }
            Dialog::Solid { name, color } => { app.new_solid(&name, color); }
            Dialog::About | Dialog::Unsaved(_) | Dialog::Copies { .. } => {}
        }
    }
    // answered: not offered again at the next start
    if !keep && matches!(d, Dialog::Copies { crash: true, .. }) { crate::autosave::answered(); }
    if let Some(copy) = restore {
        app.request_copy(copy); // may ask about unsaved changes first
        return;
    }
    if let Some((after, save_first)) = then {
        if save_first {
            super::shortcuts::save(app, false);
            // the Save dialog was cancelled or writing failed: stay
            if app.is_dirty() {
                stay(app, after);
                return;
            }
        }
        app.proceed(after);
    }
    if keep { app.dialog = Some(d); }
}
