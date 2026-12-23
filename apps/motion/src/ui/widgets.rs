//! Property editors shared by the timeline and Effect Controls: value fields, colour swatches,
//! the stopwatch and the keyframe navigator (◀ ◆ ▶).

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::app::App;
use crate::model::*;

pub fn to_c32(c: V4) -> Color32 {
    Color32::from_rgba_unmultiplied((c[0].clamp(0.0, 1.0) * 255.0) as u8, (c[1].clamp(0.0, 1.0) * 255.0) as u8, (c[2].clamp(0.0, 1.0) * 255.0) as u8, (c[3].clamp(0.0, 1.0) * 255.0) as u8)
}
pub fn from_c32(c: Color32) -> V4 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]
}

/// Colour swatch with the egui picker (sRGB values, straight alpha).
pub fn color_button(ui: &mut Ui, v: &mut V4) -> bool {
    let mut c = to_c32(*v);
    let r = egui::widgets::color_picker::color_edit_button_srgba(ui, &mut c, egui::widgets::color_picker::Alpha::OnlyBlend);
    if r.changed() { *v = from_c32(c); true } else { false }
}

fn drag(ui: &mut Ui, v: &mut f32, speed: f64, suffix: &str, range: Option<(f32, f32)>) -> bool {
    let mut d = egui::DragValue::new(v).speed(speed).max_decimals(2);
    if !suffix.is_empty() { d = d.suffix(suffix); }
    if let Some((a, b)) = range { d = d.range(a..=b); }
    ui.add_sized(vec2(64.0, 26.0), d).changed()
}

/// Inline value editor for a property; returns the new value when it was changed.
pub fn value_editor(ui: &mut Ui, kind: PKind, mut v: V4, id: egui::Id) -> Option<V4> {
    let mut changed = false;
    match kind {
        PKind::Num { min, max, unit } => {
            let sp = ((max - min) / 400.0).max(0.01) as f64;
            changed |= drag(ui, &mut v[0], sp, &unit_suffix(unit), None);
        }
        PKind::Percent => changed |= drag(ui, &mut v[0], 0.5, " %", None),
        PKind::Angle => changed |= drag(ui, &mut v[0], 0.5, "°", None),
        PKind::Point => {
            changed |= drag(ui, &mut v[0], 1.0, "", None);
            changed |= drag(ui, &mut v[1], 1.0, "", None);
        }
        PKind::Pair { unit } => {
            // linked by default (constrain proportions); the chain toggles it
            let linked_id = id.with("linked");
            let mut linked = ui.ctx().data(|d| d.get_temp::<bool>(linked_id)).unwrap_or(true);
            let (old0, old1) = (v[0], v[1]);
            let c0 = drag(ui, &mut v[0], 0.5, &unit_suffix(unit), None);
            let c1 = drag(ui, &mut v[1], 0.5, &unit_suffix(unit), None);
            if linked {
                if c0 && old0.abs() > 1e-6 { v[1] = old1 * v[0] / old0; }
                if c1 && old1.abs() > 1e-6 { v[0] = old0 * v[1] / old1; }
            }
            changed |= c0 || c1;
            let b = egui::Button::new(RichText::new(ic::LINK).size(12.0).color(if linked { accent_text() } else { MUTED })).frame(false);
            if ui.add(b).on_hover_text("Constrain proportions").clicked() {
                linked = !linked;
                ui.ctx().data_mut(|d| d.insert_temp(linked_id, linked));
            }
        }
        PKind::Color => changed |= color_button(ui, &mut v),
        PKind::Check => {
            let mut b = v[0] > 0.5;
            if ui.checkbox(&mut b, "").changed() { v[0] = b as i32 as f32; changed = true; }
        }
        PKind::Choice(opts) => {
            let mut i = (v[0].round().max(0.0) as usize).min(opts.len() - 1);
            egui::ComboBox::from_id_salt(id.with("choice")).selected_text(opts[i]).width(150.0).show_ui(ui, |ui| {
                for (k, o) in opts.iter().enumerate() { if ui.selectable_value(&mut i, k, *o).changed() { changed = true; } }
            });
            v[0] = i as f32;
        }
    }
    changed.then_some(v)
}

fn unit_suffix(u: &str) -> String { if u.is_empty() { String::new() } else { format!(" {u}") } }

/// Stopwatch: animation on/off for a property.
pub fn stopwatch(ui: &mut Ui, on: bool) -> egui::Response {
    let col = if on { accent() } else { MUTED };
    ui.add(egui::Button::new(RichText::new(ic::STOPWATCH).size(13.0).color(col)).frame(false).min_size(vec2(24.0, 24.0)))
        .on_hover_text(if on { "Animation on: click to remove all keyframes" } else { "Animate this property (adds a keyframe at the playhead)" })
}

/// Paint a keyframe diamond (shape shows the interpolation).
pub fn diamond(p: &egui::Painter, c: egui::Pos2, r: f32, k: &Key, selected: bool) {
    let fill = if selected { KEY } else { KEY.gamma_multiply(0.55) };
    let stroke = Stroke::new(if selected { 1.5 } else { 1.0 }, if selected { Color32::WHITE } else { Color32::from_black_alpha(160) });
    let hold = k.i_out == Interp::Hold;
    let eased = k.i_in == Interp::Bezier || k.i_out == Interp::Bezier;
    if hold {
        p.rect(egui::Rect::from_center_size(c, vec2(r * 1.6, r * 1.6)), 2.0, fill, stroke, egui::StrokeKind::Middle);
    } else if eased {
        p.circle(c, r * 0.95, fill, stroke);
    } else {
        p.add(egui::Shape::convex_polygon(vec![c + vec2(0.0, -r), c + vec2(r, 0.0), c + vec2(0.0, r), c + vec2(-r, 0.0)], fill, stroke));
    }
}

/// ◀ ◆ ▶ next to an animated property: jump between its keys, add/remove a key at the playhead.
pub fn key_nav(ui: &mut Ui, app: &mut App, layer: u64, r: PropRef) {
    let Some(l) = app.layer(layer) else { return };
    let Some(p) = l.prop(r) else { return };
    if !p.animated() { ui.add_space(72.0); return; }
    let lt = app.time - l.start;
    let tol = app.frame() * 0.5;
    let on_key = p.key_at(lt, tol).is_some();
    let prev = p.keys.iter().rev().find(|k| k.t < lt - tol).map(|k| k.t + l.start);
    let next = p.keys.iter().find(|k| k.t > lt + tol).map(|k| k.t + l.start);
    ui.spacing_mut().item_spacing.x = 0.0;
    let small = |ui: &mut Ui, s: &str, en: bool| ui.add_enabled(en, egui::Button::new(RichText::new(s).size(10.0)).frame(false).min_size(vec2(24.0, 24.0)));
    if small(ui, ic::LEFT, prev.is_some()).on_hover_text("Previous keyframe").clicked() { if let Some(t) = prev { app.stop(); app.seek(t); } }
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let k = Key::new(0.0, [0.0; 4]);
    if on_key { diamond(ui.painter(), rect.center(), 6.0, &k, true); } else {
        ui.painter().add(egui::Shape::convex_polygon(vec![rect.center() + vec2(0.0, -6.0), rect.center() + vec2(6.0, 0.0), rect.center() + vec2(0.0, 6.0), rect.center() + vec2(-6.0, 0.0)], Color32::TRANSPARENT, Stroke::new(1.2, MUTED)));
    }
    if resp.on_hover_text(if on_key { "Remove the keyframe at the playhead" } else { "Add a keyframe at the playhead" }).clicked() { app.toggle_key_here(layer, r); }
    if small(ui, ic::RIGHT, next.is_some()).on_hover_text("Next keyframe").clicked() { if let Some(t) = next { app.stop(); app.seek(t); } }
}

/// A full property row: stopwatch, name, value editor, key navigator.
pub fn prop_row(ui: &mut Ui, app: &mut App, layer: u64, r: PropRef, name_w: f32) {
    let Some(l) = app.layer(layer) else { return };
    let meta = l.meta(r);
    let Some(p) = l.prop(r) else { return };
    let animated = p.animated();
    let v = p.at(app.time - l.start);
    let selected = app.sel_props.contains(&(layer, r));
    ui.horizontal(|ui| {
        if stopwatch(ui, animated).clicked() { app.toggle_stopwatch(layer, r); }
        let name = RichText::new(meta.name).size(13.0).color(if selected { accent_text() } else { SUBTLE });
        let resp = ui.add_sized(vec2(name_w, 24.0), egui::Label::new(name).sense(Sense::click()).truncate());
        if resp.clicked() {
            let add = ui.input(|i| i.modifiers.ctrl || i.modifiers.shift);
            if !add { app.sel_props.clear(); }
            if !app.sel_props.contains(&(layer, r)) { app.sel_props.push((layer, r)); }
        }
        if let Some(nv) = value_editor(ui, meta.kind, v, egui::Id::unique(("prop", layer, r))) { app.set_prop(layer, r, nv); }
        if animated { key_nav(ui, app, layer, r); }
    });
}
