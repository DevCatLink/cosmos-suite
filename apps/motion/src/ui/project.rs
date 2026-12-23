//! Project panel: compositions and imported footage.

use egui::{RichText, Sense, Ui, vec2};

use super::effects::DragItem;
use super::*;
use crate::app::App;

pub fn ui(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        if primary(ui, &format!("{}  Import", ic::ADD)).on_hover_text("Add photos and videos (Ctrl+I)").clicked() { shortcuts::run("import", app); }
        if cmd(ui, "New composition").on_hover_text("Ctrl+N").clicked() { app.dialog = Some(super::dialogs::comp_dialog(app, None)); }
    });
    ui.add_space(10.0);
    title(ui, "Compositions");
    ui.add_space(4.0);
    let comps: Vec<(u64, String, String)> = app.proj.comps.iter()
        .map(|c| (c.id, c.name.clone(), format!("{}×{} · {} fps · {:.1} s · {} layers", c.w, c.h, fmt_fps(c.fps), c.duration, c.layers.len()))).collect();
    for (id, name, info) in comps {
        let active = id == app.comp_id;
        let fr = egui::Frame::new().fill(if active { accent_bg() } else { bg(3) }).corner_radius(14).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&name).size(14.0).color(if active { accent_text() } else { TEXT }));
                    ui.label(RichText::new(&info).size(11.5).color(MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let b = |ui: &mut Ui, s: &str, tip: &str| ui.add(egui::Button::new(RichText::new(s).size(12.0)).frame(false).min_size(vec2(30.0, 30.0))).on_hover_text(tip);
                    if b(ui, ic::DELETE, "Delete composition").clicked() { app.delete_comp(id); }
                    if b(ui, ic::SETTINGS, "Composition settings").clicked() { app.dialog = Some(super::dialogs::comp_dialog(app, Some(id))); }
                    if id != app.comp_id && b(ui, ic::ADD, "Add to the open composition as a layer").clicked() { app.add_precomp_layer(id); }
                });
            });
        }).response;
        let r = ui.interact(fr.rect, egui::Id::unique(("comp_row", id)), Sense::click_and_drag());
        r.dnd_set_drag_payload(DragItem::Comp(id));
        if r.clicked() && !active { app.open_comp(id, false); }
        ui.add_space(4.0);
    }
    ui.add_space(10.0);
    title(ui, "Footage");
    ui.add_space(4.0);
    if app.media.items.is_empty() {
        ui.label(RichText::new("Import photos or videos, or drop files onto the window.").color(MUTED).size(12.5));
    }
    let items: Vec<(u64, String, Option<egui::TextureHandle>, String, bool)> = app.media.items.iter().map(|f| {
        let info = match (&f.error, f.ready) {
            (Some(e), _) => format!("Couldn't import: {e}"),
            (None, false) => "Importing…".into(),
            (None, true) if f.duration > 0.0 => format!("{}×{} · {:.1} s · {} fps", f.w, f.h, f.duration, fmt_fps(f.fps)),
            (None, true) => format!("{}×{} still", f.w, f.h),
        };
        (f.id, f.name.clone(), f.thumb.clone(), info, f.ready)
    }).collect();
    for (id, name, thumb, info, ready) in items {
        let fr = egui::Frame::new().fill(bg(3)).corner_radius(14).inner_margin(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(64.0, 40.0), Sense::hover());
                match &thumb {
                    Some(t) => {
                        let s = t.resolution_vec2();
                        let k = (r.width() / s.x).min(r.height() / s.y);
                        let rr = egui::Rect::from_center_size(r.center(), s * k);
                        ui.painter().image(t.id(), rr, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                    }
                    None => { ui.painter().rect_filled(r, 8.0, bg(4)); }
                }
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(&name).size(13.0)).truncate());
                    ui.label(RichText::new(&info).size(11.0).color(MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ready && ui.add(egui::Button::new(RichText::new(ic::ADD).size(12.0)).frame(false).min_size(vec2(30.0, 30.0))).on_hover_text("Add to the composition at the playhead").clicked() {
                        app.add_footage_layer(id);
                    }
                });
            });
        }).response;
        let r = ui.interact(fr.rect, egui::Id::unique(("foot_row", id)), Sense::click_and_drag());
        if ready { r.dnd_set_drag_payload(DragItem::Footage(id)); }
        if r.double_clicked() && ready { app.add_footage_layer(id); }
        ui.add_space(4.0);
    }
}
