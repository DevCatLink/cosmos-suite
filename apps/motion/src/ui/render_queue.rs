//! Render queue: MP4 (hardware H.264/HEVC) and PNG sequences, with "Render → Cosmos Studio" and share/email of finished renders.

use egui::{RichText, Ui, vec2};

use super::*;
use crate::app::{App, RqStatus};
use crate::export::Format;

pub fn ui(ui: &mut Ui, app: &mut App) {
    ui.horizontal_wrapped(|ui| {
        if cmd(ui, format!("{}  Add current composition", ic::ADD)).on_hover_text("Ctrl+M").clicked() { app.add_to_queue(false); }
        let queued = app.rq.iter().any(|i| i.status == RqStatus::Queued);
        if app.rq_active {
            if cmd(ui, "Stop").clicked() { app.rq_cancel = true; }
        } else if ui.add_enabled(queued, egui::Button::new(bold("Render", 14.5).color(pal().on_accent)).fill(accent()).corner_radius(255).min_size(vec2(88.0, BTN_H))).clicked() {
            app.rq_active = true;
        }
        if app.rq.iter().any(|i| matches!(i.status, RqStatus::Done(_) | RqStatus::Failed(_))) && cmd(ui, "Clear finished").clicked() {
            app.rq.retain(|i| matches!(i.status, RqStatus::Queued | RqStatus::Rendering));
        }
    });
    ui.add_space(12.0);
    if app.rq.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.label(bold("Nothing queued", 16.0));
            ui.label(RichText::new("Add the current composition, pick a format, then Render.").color(MUTED).size(13.5));
            ui.label(RichText::new("PNG sequence + alpha keeps transparency.").color(MUTED).size(12.5));
        });
        return;
    }
    let mut remove = None;
    let n = app.rq.len();
    let comps: Vec<(u64, String)> = app.proj.comps.iter().map(|c| (c.id, c.name.clone())).collect();
    for i in 0..n {
        let progress = app.rq_progress;
        let mut it = app.rq[i].clone();
        let item = &mut it;
        let editable = item.status == RqStatus::Queued;
        egui::Frame::new().fill(bg(3)).corner_radius(GROUP_R).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
            let width = ui.available_width();
            ui.set_width(width);
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(editable, |ui| {
                    let cname = comps.iter().find(|c| c.0 == item.comp).map(|c| c.1.clone()).unwrap_or_default();
                    egui::ComboBox::from_id_salt(("rq_comp", i)).selected_text(cname).width(150.0).show_ui(ui, |ui| {
                        for (id, n) in &comps { ui.selectable_value(&mut item.comp, *id, n); }
                    });
                    egui::ComboBox::from_id_salt(("rq_fmt", i)).selected_text(item.format.name()).width(170.0).show_ui(ui, |ui| {
                        for f in Format::ALL.into_iter().filter(|f| f.offered()) { ui.selectable_value(&mut item.format, f, f.name()); }
                    });
                    egui::ComboBox::from_id_salt(("rq_res", i)).selected_text(if item.scale >= 1.0 { "Full size" } else { "Half size" }).width(100.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut item.scale, 1.0, "Full size");
                        ui.selectable_value(&mut item.scale, 0.5, "Half size");
                    });
                    egui::ComboBox::from_id_salt(("rq_rng", i)).selected_text(if item.work_area { "Work area" } else { "Whole comp" }).width(110.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut item.work_area, true, "Work area");
                        ui.selectable_value(&mut item.work_area, false, "Whole comp");
                    });
                    if item.format.is_video() {
                        ui.add(egui::Slider::new(&mut item.mbps, 2.0..=80.0).clamping(egui::SliderClamping::Edits).suffix(" Mbit/s").integer());
                        ui.checkbox(&mut item.send_to_video, "Open in Studio when done");
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Output").color(SUBTLE).size(13.0));
                ui.add_enabled(editable, egui::TextEdit::singleline(&mut item.name).desired_width(160.0));
                ui.label(RichText::new(format!("in {}", item.folder.display())).color(MUTED).size(12.0));
                if editable && ui.add(egui::Button::new(RichText::new(ic::FOLDER).size(13.0)).frame(false)).on_hover_text("Choose folder").clicked() {
                    if let Some(f) = shortcuts::pick_folder() { item.folder = f; }
                }
            });
            match &item.status {
                RqStatus::Queued => { ui.label(RichText::new("Queued").color(MUTED).size(12.5)); }
                RqStatus::Rendering => {
                    let p = progress.map(|x| x.0).unwrap_or(0.0);
                    ui.add(egui::ProgressBar::new(p).show_percentage().corner_radius(255));
                }
                RqStatus::Done(path) => {
                    let path = path.clone();
                    ui.label(RichText::new(format!("Done: {}", path.display())).color(accent_text()).size(12.5));
                    ui.horizontal_wrapped(|ui| {
                        use crate::assoc::*;
                        if cmd(ui, if has(FILES) { "Show in Cosmos Files" } else { "Show in Explorer" }).clicked() { reveal(&path); }
                        let mut r = None;
                        if path.is_file() && has(VIDEO) && cmd(ui, "Open in Cosmos Studio").clicked() { r = Some(open_video(&path)); }
                        if path.is_file() && has(SHARE) && cmd(ui, "Share").clicked() { r = Some(share(&path)); }
                        if path.is_file() && has(MAIL) && cmd(ui, "Email").clicked() { r = Some(email(&path)); }
                        if let Some(Err(e)) = r { app.status = e; }
                    });
                }
                RqStatus::Failed(e) => {
                    // the controls above can be wider than a narrow panel, the reason has to be readable
                    ui.scope(|ui| { ui.set_max_width(width); ui.label(RichText::new(format!("Failed: {e}")).color(DANGER).size(12.5)); });
                }
            }
            if !matches!(item.status, RqStatus::Rendering) && ui.add(egui::Button::new(RichText::new(format!("{}  Remove", ic::DELETE)).size(12.5).color(DANGER)).fill(egui::Color32::TRANSPARENT).corner_radius(255)).clicked() {
                remove = Some(i);
            }
        });
        if app.rq.get(i).is_some_and(|x| x.status == it.status) { app.rq[i] = it; }
        ui.add_space(8.0);
    }
    if let Some(i) = remove { app.rq.remove(i); }
}
