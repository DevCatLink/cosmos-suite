//! Layers card: the stack (top first, the photo at the bottom), selection, visibility, renaming,
//! opacity, blend mode, order and masks.

use egui::{Color32, RichText, Stroke, Ui, vec2};

use super::*;
use crate::app::App;
use crate::doc::*;
use crate::render::Engine;

pub fn ui(ui: &mut Ui, app: &mut App, _engine: &mut Engine) {
    ui.horizontal(|ui| {
        title(ui, "Layers");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let enabled = app.path.is_some();
            let r = ui.add_enabled(enabled, egui::Button::new(RichText::new(format!("{}  Add", ic::ADD)).size(13.0)).fill(bg(3)).corner_radius(255).min_size(vec2(0.0, 32.0)));
            egui::Popup::menu(&r).show(|ui| {
                ui.set_min_width(230.0);
                if ui.button("Adjustment layer").on_hover_text("The Develop controls as a layer (Ctrl+Shift+A). Uses the selection as its mask if there is one.").clicked() { app.add_adjustment(false); ui.close(); }
                if ui.button("Brush adjustment").on_hover_text("An adjustment you paint onto parts of the photo").clicked() { app.add_adjustment(true); ui.close(); }
                for (label, radial) in [("Linear gradient", false), ("Radial gradient", true)] {
                    if ui.button(label).on_hover_text(if radial { "An adjustment inside or outside an ellipse, for example to brighten a face" } else { "An adjustment that fades out, for example to darken a sky" }).clicked() {
                        gradient::start(app, radial);
                        ui.close();
                    }
                }
                if ui.button("Text").on_hover_text("Tap the photo where the text should go (T)").clicked() { app.sel_layer = None; app.tool = crate::app::Tool::Text; ui.close(); }
                if ui.button("Pixel layer").on_hover_text("Paint with the brush (Ctrl+Shift+N)").clicked() { app.add_pixel_layer(); app.tool = crate::app::Tool::Brush; ui.close(); }
                if ui.button("Place image…").on_hover_text("Put another picture on top (logo, texture, sky…)").clicked() {
                    ui.close();
                    shortcuts::run_simple("place_image", app);
                }
            });
        });
    });
    let rename_id = egui::Id::unique("layer_rename");
    let mut renaming: Option<(u32, String)> = ui.data(|d| d.get_temp(rename_id));
    let mut select: Option<(Option<u32>, bool)> = None;
    let mut toggle_vis = None;
    let list_h = (ui.available_height() - 112.0).max(80.0);
    egui::ScrollArea::vertical().id_salt("layers").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for l in app.doc.layers.iter().rev() {
            let sel = app.sel_layer == Some(l.id);
            row(ui, sel, |ui| {
                let icon = match &l.kind { LayerKind::Adjust(_) => super::icons::Icon::Adjust, LayerKind::Pixel(_) => super::icons::Icon::Pixel, LayerKind::Image { .. } => super::icons::Icon::Image, LayerKind::Text(_) => super::icons::Icon::Tool(crate::app::Tool::Text) };
                let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                ui.painter().rect_filled(r, 10.0, bg(4));
                super::icons::paint(ui.painter(), r.shrink(7.0), icon, if l.visible { TEXT } else { MUTED });
                if sel && !app.edit_mask { ui.painter().rect_stroke(r, 10.0, Stroke::new(2.0, accent()), egui::StrokeKind::Outside); }
                if resp.on_hover_text("Edit the layer").clicked() { select = Some((Some(l.id), false)); }
                if let Some(m) = &l.mask {
                    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                    let v = (m.base * 255.0) as u8;
                    ui.painter().rect_filled(r, 10.0, Color32::from_gray(if m.inverted { 255 - v } else { v }.clamp(40, 230)));
                    ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, line()), egui::StrokeKind::Inside);
                    if !m.enabled { ui.painter().line_segment([r.left_bottom(), r.right_top()], Stroke::new(2.0, DANGER)); }
                    if sel && app.edit_mask { ui.painter().rect_stroke(r, 10.0, Stroke::new(2.0, accent()), egui::StrokeKind::Outside); }
                    if resp.on_hover_text("Edit the mask (Brush shows, Eraser hides)").clicked() { select = Some((Some(l.id), true)); }
                }
                match &mut renaming {
                    Some((id, text)) if *id == l.id => {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0));
                        r.request_focus();
                    }
                    _ => {
                        let r = ui.add(egui::Label::new(RichText::new(&l.name).size(13.0).color(if l.visible { TEXT } else { MUTED })).truncate().sense(egui::Sense::click()));
                        if r.double_clicked() { renaming = Some((l.id, l.name.clone())); } else if r.clicked() { select = Some((Some(l.id), false)); }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let eye = egui::Button::new(RichText::new(if l.visible { ic::EYE } else { ic::HIDDEN }).size(14.0).color(if l.visible { TEXT } else { DISABLED }))
                        .fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(32.0, 32.0));
                    if ui.add(eye).on_hover_text(if l.visible { "Hide layer" } else { "Show layer" }).clicked() { toggle_vis = Some(l.id); }
                    if l.blend != Blend::Normal { ui.label(RichText::new(l.blend.name()).color(MUTED).size(12.0)); }
                });
            });
        }
        // the photo itself, at the bottom of the stack
        let sel = app.sel_layer.is_none();
        row(ui, sel, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
            let thumb = app.path.as_ref().and_then(|p| app.session.iter().find(|s| &s.path == p)).and_then(|s| s.thumb.as_ref());
            match thumb {
                Some(t) => { ui.painter().add(egui::epaint::RectShape::filled(r, 10.0, Color32::WHITE).with_texture(t.id(), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)))); }
                None => { ui.painter().rect_filled(r, 10.0, bg(4)); super::icons::paint(ui.painter(), r.shrink(7.0), super::icons::Icon::Photo, TEXT); }
            }
            if sel { ui.painter().rect_stroke(r, 10.0, Stroke::new(2.0, accent()), egui::StrokeKind::Outside); }
            let lr = ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(RichText::new(app.photo_name()).size(13.5)).truncate().selectable(false));
                ui.label(RichText::new(if app.is_raw { "Raw photo · Develop" } else { "Photo · Develop" }).color(MUTED).size(12.0));
            }).response.interact(egui::Sense::click());
            if resp.clicked() || lr.clicked() { select = Some((None, false)); }
        });
    });
    // finish renaming on Enter / click elsewhere
    if let Some((id, text)) = &renaming {
        let done = ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape)) || (ui.input(|i| i.pointer.any_pressed()) && !ui.ctx().egui_wants_keyboard_input());
        if done {
            let t = text.trim().to_string();
            if !t.is_empty() && app.doc.layer(*id).is_some_and(|l| l.name != t) {
                if let Some(l) = app.doc.layer_mut(*id) { l.name = t; }
                app.changed("Rename layer");
            }
            renaming = None;
        }
    }
    match renaming { Some(r) => { ui.data_mut(|d| d.insert_temp(rename_id, r)); } None => ui.data_mut(|d| { d.remove::<(u32, String)>(rename_id); }) }
    if let Some((id, mask)) = select { if app.sel_layer != id { app.sel_gradient = None; } app.sel_layer = id; app.edit_mask = mask; }
    if let Some(id) = toggle_vis {
        if let Some(l) = app.doc.layer_mut(id) { l.visible = !l.visible; }
        app.changed("Show/hide layer");
    }

    // options of the selected layer
    let Some(id) = app.sel_layer else {
        if app.doc.layers.is_empty() { ui.label(RichText::new("Add a layer to edit only part of the photo.").color(MUTED).size(12.5)); }
        return;
    };
    let Some(layer) = app.doc.layer(id).cloned() else { return };
    let mut label: Option<&'static str> = None;
    let mut op = layer.opacity;
    ui.add_space(2.0);
    if slider(ui, "Opacity", &mut op, 0.0..=1.0, 1.0, Unit::Percent) {
        if let Some(l) = app.doc.layer_mut(id) { l.opacity = op; }
        label = Some("Layer opacity");
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let mut blend = layer.blend;
        egui::ComboBox::from_id_salt("blend").selected_text(blend.name()).width(112.0).show_ui(ui, |ui| {
            for b in Blend::ALL { ui.selectable_value(&mut blend, b, b.name()); }
        });
        if blend != layer.blend { if let Some(l) = app.doc.layer_mut(id) { l.blend = blend; } label = Some("Blend mode"); }
        let small = |ui: &mut Ui, t: &str, tip: &str| icon_button(ui, t, tip, true).clicked();
        if small(ui, ic::UP, "Move up") { app.move_layer(id, true); }
        if small(ui, ic::DOWN, "Move down") { app.move_layer(id, false); }
        if small(ui, ic::COPY, "Duplicate") { app.duplicate_layer(id); }
        if small(ui, ic::DELETE, "Delete layer") { app.delete_layer(id); }
    });
    if app.doc.layer(id).is_none() { return; }
    // mask controls
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        let has_mask = layer.mask.is_some();
        if has_mask {
            let m = layer.mask.clone().unwrap();
            if chip(ui, "Mask", m.enabled).on_hover_text("Turn the mask off/on").clicked() { if let Some(Some(mm)) = app.doc.layer_mut(id).map(|l| l.mask.as_mut()) { mm.enabled = !mm.enabled; } label = Some("Mask on/off"); }
            if chip(ui, "View", app.show_mask).on_hover_text("Show the mask as a red overlay").clicked() { app.show_mask = !app.show_mask; app.rev += 1; }
            let set = |app: &mut App, f: &dyn Fn(&mut Mask)| { if let Some(Some(mm)) = app.doc.layer_mut(id).map(|l| l.mask.as_mut()) { f(mm); } };
            if chip(ui, "Show all", false).clicked() { set(app, &|m| { m.ops.clear(); m.base = 1.0; m.inverted = false; }); label = Some("Mask: show all"); }
            if chip(ui, "Hide all", false).clicked() { set(app, &|m| { m.ops.clear(); m.base = 0.0; m.inverted = false; }); label = Some("Mask: hide all"); }
            if chip(ui, "Invert", m.inverted).clicked() { set(app, &|m| m.inverted = !m.inverted); label = Some("Invert mask"); }
            if app.selection.is_some() && chip(ui, "From selection", false).clicked() { app.mask_from_selection(id); }
            if chip(ui, "Remove", false).on_hover_text("Delete the mask").clicked() { if let Some(l) = app.doc.layer_mut(id) { l.mask = None; } app.edit_mask = false; label = Some("Remove mask"); }
        } else {
            if chip(ui, "Add mask", false).clicked() {
                if let Some(l) = app.doc.layer_mut(id) { l.mask = Some(Mask { base: 1.0, ops: vec![], enabled: true, inverted: false }); }
                app.edit_mask = true;
                label = Some("Add mask");
            }
            if app.selection.is_some() && chip(ui, "Mask from selection", false).clicked() { app.mask_from_selection(id); }
        }
    });
    if let Some(l) = label { app.changed(l); }
}

fn row(ui: &mut Ui, selected: bool, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(if selected { bg(3) } else { Color32::TRANSPARENT }).corner_radius(14).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| add(ui));
    });
}
