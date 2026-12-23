//! Composition viewer: GPU-rendered frame, zoom/pan, resolution, transparency grid, guides,
//! region of interest, and the on-canvas tools — move/scale/rotate handles, Pan Behind
//! (anchor point), editable motion paths, mask vertices, shape, pen and text tools.

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};

use super::*;
use crate::app::{App, Res, Tool};
use crate::model::*;

#[derive(Clone)]
enum VDrag {
    Pan { pan0: Vec2, p0: Pos2 },
    Move { orig: Vec<(u64, V4, Affine)>, c0: [f32; 2] },
    Scale { id: u64, hv: [f32; 2], orig: V4, mask: [bool; 2] },
    Rotate { id: u64, a0: f32, orig: f32 },
    Anchor { id: u64 },
    PathKey { id: u64, key: u32, orig: V4, c0: [f32; 2] },
    Tangent { id: u64, key: u32, out: bool },
    MaskVtx { id: u64, mask: usize, vtx: usize, l0: [f32; 2], orig: [f32; 2] },
    NewShape { c0: [f32; 2] },
    PenTangent { idx: usize },
    Roi { c0: [f32; 2] },
}

/// Screen ↔ composition mapping.
#[derive(Clone, Copy)]
struct View { origin: Pos2, s: f32 }
impl View {
    fn to_screen(self, p: [f32; 2]) -> Pos2 { pos2(self.origin.x + p[0] * self.s, self.origin.y + p[1] * self.s) }
    fn to_comp(self, p: Pos2) -> [f32; 2] { [(p.x - self.origin.x) / self.s, (p.y - self.origin.y) / self.s] }
}

fn vdrag_id() -> egui::Id { egui::Id::unique("viewer_drag") }

pub fn ui(ui: &mut Ui, app: &mut App) {
    toolbar(ui, app);
    ui.add_space(4.0);
    let avail = ui.available_rect_before_wrap();
    let (rect, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    app.viewer_rect = rect;
    let c = app.comp();
    let (cw, ch) = (c.w as f32, c.h as f32);
    let fit = ((rect.width() - 24.0) / cw).min((rect.height() - 24.0) / ch).max(0.01);
    let s = app.view.zoom.unwrap_or(fit);
    let center = rect.center() + app.view.pan;
    let v = View { origin: center - vec2(cw, ch) * s * 0.5, s };
    let comp_rect = Rect::from_min_size(v.origin, vec2(cw, ch) * s);

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, GROUP_R as f32, bg(1));
    match app.viewer_tex {
        Some(tex) => { painter.image(tex, comp_rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => { painter.rect_filled(comp_rect, 0.0, bg(3)); }
    }
    painter.rect_stroke(comp_rect, 0.0, Stroke::new(1.0, line()), egui::StrokeKind::Outside);
    if let Some(r) = app.view.roi {
        let rr = Rect::from_two_pos(v.to_screen([r[0], r[1]]), v.to_screen([r[2], r[3]]));
        let dim = Color32::from_black_alpha(150);
        for band in [Rect::from_min_max(comp_rect.min, pos2(comp_rect.right(), rr.top())), Rect::from_min_max(pos2(comp_rect.left(), rr.bottom()), comp_rect.max),
                     Rect::from_min_max(pos2(comp_rect.left(), rr.top()), pos2(rr.left(), rr.bottom())), Rect::from_min_max(pos2(rr.right(), rr.top()), pos2(comp_rect.right(), rr.bottom()))] {
            let b = band.intersect(comp_rect);
            if b.is_positive() { painter.rect_filled(b, 0.0, dim); }
        }
        painter.rect_stroke(rr, 0.0, Stroke::new(1.0, accent()), egui::StrokeKind::Outside);
    }
    if app.view.guides { guides(&painter, comp_rect); }
    overlays(&painter, app, &v);
    interact(ui, app, &v, rect, &resp);
    text_editor(ui, app, &v);
    // zoom with the wheel or a pinch, around the pointer
    if ui.rect_contains_pointer(rect) {
        let (zoom, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
        let factor = if zoom != 1.0 { zoom } else if scroll != 0.0 { (scroll * 0.0025).exp() } else { 1.0 };
        if factor != 1.0 {
            let ptr = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
            let ns = (s * factor).clamp(0.02, 16.0);
            let cpt = v.to_comp(ptr);
            let new_origin = ptr - vec2(cpt[0], cpt[1]) * ns;
            app.view.pan = new_origin + vec2(cw, ch) * ns * 0.5 - rect.center();
            app.view.zoom = Some(ns);
        }
    }
    // the toolbar's zoom pill shows this next frame (it is drawn before the size is known)
    ui.data_mut(|d| d.insert_temp(scale_id(), s));
}

fn scale_id() -> egui::Id { egui::Id::unique("viewer_scale") }

fn toolbar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        // one zoom control: the pill shows the zoom, its menu has the presets and the preview resolution
        let s: f32 = ui.data(|d| d.get_temp(scale_id())).unwrap_or(1.0);
        let label = match app.view.zoom { None => format!("Fit · {:.0} %", s * 100.0), Some(z) => format!("{:.0} %", z * 100.0) };
        let res = if app.view.res == Res::Auto { String::new() } else { format!(" · {}", app.view.res.name()) };
        let zoom = cmd(ui, RichText::new(format!("{label}{res}  {}", ic::DOWN)).size(13.5))
            .on_hover_text("Zoom and preview resolution · Shift+/ fits · wheel or pinch zooms");
        egui::Popup::menu(&zoom).show(|ui| {
            ui.set_min_width(240.0);
            ui.label(bold("Zoom", 13.0).color(MUTED));
            if menu_item(ui, "Fit", "Shift+/").clicked() { app.view.zoom = None; app.view.pan = Vec2::ZERO; ui.close(); }
            for z in [0.25f32, 0.5, 1.0, 2.0] {
                if menu_item(ui, &format!("{:.0} %", z * 100.0), "").clicked() { app.view.zoom = Some(z); app.view.pan = Vec2::ZERO; ui.close(); }
            }
            ui.separator();
            ui.label(bold("Preview resolution", 13.0).color(MUTED)).on_hover_text("Auto matches the viewer size. Ctrl+J full, Ctrl+Shift+J half, Ctrl+Alt+Shift+J quarter.");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for r in Res::ALL { if chip(ui, r.name(), app.view.res == r).clicked() && app.view.res != r { app.view.res = r; app.frame_dirty = true; } }
            });
        });
        let more = icon(ui, ic::MORE, "View options: transparency grid, guides, motion paths, render region");
        egui::Popup::menu(&more).show(|ui| {
            ui.set_min_width(300.0);
            if ui.checkbox(&mut app.view.checker, "Transparency grid").on_hover_text("Ctrl+Shift+G").changed() { app.frame_dirty = true; }
            ui.checkbox(&mut app.view.guides, "Guides (thirds, safe areas)").on_hover_text("Ctrl+'");
            ui.checkbox(&mut app.view.show_paths, "Motion paths");
            let roi_on = app.view.roi.is_some() || app.view.roi_edit;
            if menu_item(ui, if roi_on { "Clear render region" } else { "Render only a region (drag a box)" }, "").clicked() {
                if roi_on { app.view.roi = None; app.view.roi_edit = false; } else { app.view.roi_edit = true; }
                app.frame_dirty = true;
                ui.close();
            }
        });
        match app.tool {
            Tool::Shape => {
                let names: Vec<&str> = ShapeKind::ALL.iter().map(|k| k.name()).collect();
                let cur = ShapeKind::ALL.iter().position(|k| *k == app.shape_kind).unwrap_or(0);
                if let Some(i) = segmented(ui, &names, cur) { app.shape_kind = ShapeKind::ALL[i]; }
                if chip(ui, "Draws mask", app.shape_mask).on_hover_text("On: Rectangle/Ellipse draw a mask on the selected layer. Off: a new shape layer.").clicked() { app.shape_mask = !app.shape_mask; }
            }
            Tool::Pen => { ui.label(RichText::new("Tap to add points (drag to curve) · tap the first point or Enter to close · Esc cancels").color(MUTED).size(12.5)); }
            Tool::Text => { ui.label(RichText::new("Tap in the frame to type a new title").color(MUTED).size(12.5)); }
            Tool::Anchor => { ui.label(RichText::new("Drag to move the anchor point; the layer stays in place").color(MUTED).size(12.5)); }
            Tool::Hand => { ui.label(RichText::new("Drag to pan · wheel or pinch to zoom").color(MUTED).size(12.5)); }
            Tool::Select => {}
        }
    });
}

fn guides(p: &egui::Painter, r: Rect) {
    let st = Stroke::new(1.0, Color32::from_white_alpha(70));
    for k in [1.0 / 3.0, 2.0 / 3.0] {
        p.line_segment([pos2(r.left() + r.width() * k, r.top()), pos2(r.left() + r.width() * k, r.bottom())], st);
        p.line_segment([pos2(r.left(), r.top() + r.height() * k), pos2(r.right(), r.top() + r.height() * k)], st);
    }
    for (k, a) in [(0.9, 90u8), (0.8, 60u8)] {
        p.rect_stroke(Rect::from_center_size(r.center(), r.size() * k), 0.0, Stroke::new(1.0, Color32::from_white_alpha(a)), egui::StrokeKind::Middle);
    }
    let c = r.center();
    p.line_segment([c - vec2(10.0, 0.0), c + vec2(10.0, 0.0)], st);
    p.line_segment([c - vec2(0.0, 10.0), c + vec2(0.0, 10.0)], st);
}

/// Layer space → screen.
fn layer_to_screen(app: &App, v: &View, id: u64) -> Affine {
    Affine::translate(v.origin.x, v.origin.y).mul(&Affine::scale(v.s, v.s)).mul(&app.comp().world(id, app.time))
}
fn parent_to_screen(app: &App, v: &View, id: u64) -> Affine {
    Affine::translate(v.origin.x, v.origin.y).mul(&Affine::scale(v.s, v.s)).mul(&app.comp().parent_world(id, app.time))
}

fn ap(m: &Affine, p: [f32; 2]) -> Pos2 { let q = m.apply(p); pos2(q[0], q[1]) }

/// Corner and edge handles in layer space: (point, which scale axes it changes).
fn handles(b: [f32; 4]) -> [([f32; 2], [bool; 2]); 8] {
    let (cx, cy) = ((b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5);
    [([b[0], b[1]], [true, true]), ([b[2], b[1]], [true, true]), ([b[2], b[3]], [true, true]), ([b[0], b[3]], [true, true]),
     ([cx, b[1]], [false, true]), ([b[2], cy], [true, false]), ([cx, b[3]], [false, true]), ([b[0], cy], [true, false])]
}

/// Rotation knob above the top edge (touch-friendly), in screen space: (top edge centre, knob).
fn rot_knob(m: &Affine, b: [f32; 4]) -> (Pos2, Pos2) {
    let top = ap(m, [(b[0] + b[2]) * 0.5, b[1]]);
    let mid = ap(m, [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5]);
    let d = top - mid;
    let dir = if d.length() > 0.5 { d.normalized() } else { vec2(0.0, -1.0) };
    (top, top + dir * 34.0)
}

fn overlays(p: &egui::Painter, app: &App, v: &View) {
    let c = app.comp();
    let mask_col = Color32::from_rgb(255, 210, 90);
    for &id in &app.sel {
        let Some(l) = c.layer(id) else { continue };
        let m = layer_to_screen(app, v, id);
        let lt = app.time - l.start;
        if let Some(b) = app.layer_bounds(l) {
            let pts = [ap(&m, [b[0], b[1]]), ap(&m, [b[2], b[1]]), ap(&m, [b[2], b[3]]), ap(&m, [b[0], b[3]])];
            let col = if l.locked { MUTED } else { accent() };
            p.add(egui::Shape::closed_line(pts.to_vec(), Stroke::new(1.2, col)));
            if !l.locked {
                for (h, _) in handles(b) { p.rect(Rect::from_center_size(ap(&m, h), vec2(10.0, 10.0)), 2.0, Color32::WHITE, Stroke::new(1.0, col), egui::StrokeKind::Middle); }
                let (top, knob) = rot_knob(&m, b);
                p.line_segment([top, knob], Stroke::new(1.0, col));
                p.circle(knob, 8.0, bg(2), Stroke::new(1.5, col));
            }
        }
        let ac = ap(&m, l.tf.anchor.at2(lt));
        p.circle_stroke(ac, 6.0, Stroke::new(1.5, Color32::WHITE));
        p.line_segment([ac - vec2(10.0, 0.0), ac + vec2(10.0, 0.0)], Stroke::new(1.0, Color32::WHITE));
        p.line_segment([ac - vec2(0.0, 10.0), ac + vec2(0.0, 10.0)], Stroke::new(1.0, Color32::WHITE));
        for mk in &l.masks {
            if mk.verts.is_empty() { continue; }
            p.add(egui::Shape::line(mask_polyline(&mk.verts, mk.closed, &m), Stroke::new(1.3, mask_col)));
            for vx in &mk.verts { p.rect_filled(Rect::from_center_size(ap(&m, vx.p), vec2(9.0, 9.0)), 1.0, mask_col); }
        }
        if app.view.show_paths && l.tf.pos.keys.len() > 1 { motion_path(p, app, v, l); }
    }
    if let Some((id, verts)) = &app.pen {
        if c.layer(*id).is_some() && !verts.is_empty() {
            let m = layer_to_screen(app, v, *id);
            p.add(egui::Shape::line(mask_polyline(verts, false, &m), Stroke::new(1.5, accent())));
            for (i, vx) in verts.iter().enumerate() {
                let c0 = ap(&m, vx.p);
                let sz = if i == 0 { 13.0 } else { 9.0 };
                p.rect_filled(Rect::from_center_size(c0, vec2(sz, sz)), 2.0, accent());
                if vx.o != [0.0, 0.0] {
                    let (a, b) = (ap(&m, [vx.p[0] + vx.i[0], vx.p[1] + vx.i[1]]), ap(&m, [vx.p[0] + vx.o[0], vx.p[1] + vx.o[1]]));
                    p.line_segment([a, b], Stroke::new(1.0, accent()));
                    p.circle_filled(a, 4.0, accent());
                    p.circle_filled(b, 4.0, accent());
                }
            }
        }
    }
}

fn mask_polyline(v: &[Vtx], closed: bool, m: &Affine) -> Vec<Pos2> {
    let n = v.len();
    if n == 1 { return vec![ap(m, v[0].p)]; }
    let segs = if closed { n } else { n - 1 };
    let mut pts = Vec::new();
    for i in 0..segs {
        let (a, b) = (&v[i], &v[(i + 1) % n]);
        let p1 = [a.p[0] + a.o[0], a.p[1] + a.o[1]];
        let p2 = [b.p[0] + b.i[0], b.p[1] + b.i[1]];
        for k in 0..=16 { pts.push(ap(m, anim::bez2(a.p, p1, p2, b.p, k as f32 / 16.0))); }
    }
    pts
}

fn motion_path(p: &egui::Painter, app: &App, v: &View, l: &Layer) {
    let pm = parent_to_screen(app, v, l.id);
    let keys = &l.tf.pos.keys;
    let (t0, t1) = (keys[0].t, keys[keys.len() - 1].t);
    let fr = app.frame();
    let n = (((t1 - t0) / fr).ceil() as usize).clamp(2, 2000);
    let pts: Vec<Pos2> = (0..=n).map(|i| ap(&pm, l.tf.pos.at2(t0 + (t1 - t0) * i as f64 / n as f64))).collect();
    p.add(egui::Shape::line(pts.clone(), Stroke::new(1.0, accent().gamma_multiply(0.6))));
    for q in &pts { p.circle_filled(*q, 1.6, accent()); }
    for k in keys {
        let c0 = ap(&pm, [k.v[0], k.v[1]]);
        let sel = app.keysel.iter().any(|s| s.layer == l.id && s.prop == PropRef::Position && s.key == k.id);
        for tan in [k.tan_in, k.tan_out] {
            if tan == [0.0, 0.0] && !sel { continue; }
            let h = ap(&pm, [k.v[0] + tan[0], k.v[1] + tan[1]]);
            p.line_segment([c0, h], Stroke::new(1.0, accent().gamma_multiply(0.7)));
            p.circle(h, 5.0, bg(1), Stroke::new(1.2, accent()));
        }
        p.rect(Rect::from_center_size(c0, vec2(10.0, 10.0)), 2.0, if sel { KEY } else { bg(1) }, Stroke::new(1.5, accent()), egui::StrokeKind::Middle);
    }
}

/// Topmost layer under a screen point.
fn hit_layer(app: &App, v: &View, p: Pos2) -> Option<u64> {
    for l in &app.comp().layers {
        if !l.visible || !l.active(app.time) { continue; }
        if matches!(l.kind, LayerKind::Adjustment { .. } | LayerKind::Null) && !app.sel.contains(&l.id) { continue; }
        let Some(b) = app.layer_bounds(l) else { continue };
        let q = layer_to_screen(app, v, l.id).inverse().apply([p.x, p.y]);
        if q[0] >= b[0].min(b[2]) && q[0] <= b[0].max(b[2]) && q[1] >= b[1].min(b[3]) && q[1] <= b[1].max(b[3]) { return Some(l.id); }
    }
    None
}

fn interact(ui: &mut Ui, app: &mut App, v: &View, rect: Rect, resp: &egui::Response) {
    let ctx = ui.ctx().clone();
    let get = || ctx.data(|d| d.get_temp::<Option<VDrag>>(vdrag_id())).flatten();
    let set = |d: Option<VDrag>| ctx.data_mut(|m| m.insert_temp(vdrag_id(), d));
    if app.tool == Tool::Pen && app.text_edit.is_none() {
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) { app.pen = None; }
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) { finish_pen(app); }
    }
    let Some(pos) = resp.interact_pointer_pos().or(resp.hover_pos()) else { return };
    let t = app.time;
    let middle = ui.input(|i| i.pointer.middle_down() || i.key_down(egui::Key::Space));

    if resp.drag_started() || resp.clicked() {
        let start = resp.drag_started();
        let cpt = v.to_comp(pos);
        let mut d: Option<VDrag> = None;
        if middle || app.tool == Tool::Hand {
            d = Some(VDrag::Pan { pan0: app.view.pan, p0: pos });
        } else if app.view.roi_edit {
            d = Some(VDrag::Roi { c0: cpt });
        } else {
            match app.tool {
                Tool::Select | Tool::Hand => d = select_press(app, v, pos, cpt, start),
                Tool::Anchor => {
                    let id = app.sel.first().copied().or_else(|| hit_layer(app, v, pos));
                    if let Some(id) = id { app.sel = vec![id]; d = Some(VDrag::Anchor { id }); }
                }
                Tool::Shape => if start { d = Some(VDrag::NewShape { c0: cpt }); },
                Tool::Text => if resp.clicked() {
                    let id = app.new_text(Some(cpt), "");
                    app.text_edit = Some(id);
                    app.tool = Tool::Select;
                },
                Tool::Pen => d = pen_press(app, v, pos),
            }
        }
        if start { set(d); }
        if resp.double_clicked() {
            if let Some(id) = hit_layer(app, v, pos) {
                if matches!(app.layer(id).map(|l| &l.kind), Some(LayerKind::Text(_))) { app.text_edit = Some(id); app.sel = vec![id]; }
                if let Some(LayerKind::Precomp { comp }) = app.layer(id).map(|l| l.kind.clone()) { app.open_comp(comp, true); }
            }
        }
    }
    if resp.dragged() || resp.drag_stopped() {
        let cpt = v.to_comp(pos);
        match get() {
            Some(VDrag::Pan { pan0, p0 }) => app.view.pan = pan0 + (pos - p0),
            Some(VDrag::Move { orig, c0 }) => {
                let tol = app.frame() * 0.5;
                let d = [cpt[0] - c0[0], cpt[1] - c0[1]];
                for (id, p0, pw_inv) in orig {
                    let dl = pw_inv.apply_v(d);
                    let Some(l) = app.layer_mut(id) else { continue };
                    let lt = t - l.start;
                    l.tf.pos.set(lt, [p0[0] + dl[0], p0[1] + dl[1], p0[2], p0[3]], tol);
                }
                app.frame_dirty = true;
            }
            Some(VDrag::Scale { id, hv, orig, mask }) => {
                let c = app.comp();
                let Some(l) = c.layer(id) else { return };
                let lt = t - l.start;
                let pv = l.tf.pos.at2(lt);
                let q = c.parent_world(id, t).mul(&Affine::translate(pv[0], pv[1])).mul(&Affine::rotate_deg(l.tf.rot.at1(lt)));
                let local = q.inverse().apply(cpt);
                let mut sx = if mask[0] && hv[0].abs() > 1e-3 { local[0] / hv[0] * orig[0] } else { orig[0] };
                let mut sy = if mask[1] && hv[1].abs() > 1e-3 { local[1] / hv[1] * orig[1] } else { orig[1] };
                // corners keep proportions; hold Shift for free scaling
                if mask[0] && mask[1] && !ui.input(|i| i.modifiers.shift) {
                    let k = 0.5 * (sx / orig[0].abs().max(1e-3) * orig[0].signum() + sy / orig[1].abs().max(1e-3) * orig[1].signum());
                    sx = orig[0] * k;
                    sy = orig[1] * k;
                }
                app.set_prop(id, PropRef::Scale, [sx, sy, 0.0, 0.0]);
            }
            Some(VDrag::Rotate { id, a0, orig }) => {
                let Some(l) = app.layer(id) else { return };
                let ac = app.comp().world(id, t).apply(l.tf.anchor.at2(t - l.start));
                let a = (cpt[1] - ac[1]).atan2(cpt[0] - ac[0]).to_degrees();
                let mut r = orig + (a - a0);
                if ui.input(|i| i.modifiers.shift) { r = (r / 15.0).round() * 15.0; }
                app.set_prop(id, PropRef::Rotation, [r, 0.0, 0.0, 0.0]);
            }
            Some(VDrag::Anchor { id }) => {
                // move the anchor under the pointer and shift Position by the same on-screen amount
                let c = app.comp();
                let w = c.world(id, t);
                let Some(l) = c.layer(id) else { return };
                let lt = t - l.start;
                let cur_a = w.apply(l.tf.anchor.at2(lt));
                let new_a = w.inverse().apply(cpt);
                let dp = c.parent_world(id, t).inverse().apply_v([cpt[0] - cur_a[0], cpt[1] - cur_a[1]]);
                let cur_p = l.tf.pos.at(lt);
                app.set_prop(id, PropRef::Anchor, [new_a[0], new_a[1], 0.0, 0.0]);
                app.set_prop(id, PropRef::Position, [cur_p[0] + dp[0], cur_p[1] + dp[1], cur_p[2], cur_p[3]]);
            }
            Some(VDrag::PathKey { id, key, orig, c0 }) => {
                let d = app.comp().parent_world(id, t).inverse().apply_v([cpt[0] - c0[0], cpt[1] - c0[1]]);
                if let Some(k) = app.layer_mut(id).and_then(|l| l.tf.pos.keys.iter_mut().find(|k| k.id == key)) { k.v = [orig[0] + d[0], orig[1] + d[1], orig[2], orig[3]]; }
                app.frame_dirty = true;
            }
            Some(VDrag::Tangent { id, key, out }) => {
                let lp = app.comp().parent_world(id, t).inverse().apply(cpt);
                let mirror = !ui.input(|i| i.modifiers.alt);
                if let Some(k) = app.layer_mut(id).and_then(|l| l.tf.pos.keys.iter_mut().find(|k| k.id == key)) {
                    let tv = [lp[0] - k.v[0], lp[1] - k.v[1]];
                    if out { k.tan_out = tv; if mirror { k.tan_in = [-tv[0], -tv[1]]; } } else { k.tan_in = tv; if mirror { k.tan_out = [-tv[0], -tv[1]]; } }
                }
                app.frame_dirty = true;
            }
            Some(VDrag::MaskVtx { id, mask, vtx, l0, orig }) => {
                let lp = app.comp().world(id, t).inverse().apply(cpt);
                if let Some(vx) = app.layer_mut(id).and_then(|l| l.masks.get_mut(mask)).and_then(|m| m.verts.get_mut(vtx)) {
                    vx.p = [orig[0] + lp[0] - l0[0], orig[1] + lp[1] - l0[1]];
                }
                app.frame_dirty = true;
            }
            Some(VDrag::NewShape { c0 }) => {
                let r = Rect::from_two_pos(v.to_screen(c0), pos);
                let p = ui.painter_at(rect);
                if app.shape_kind == ShapeKind::Ellipse { p.add(egui::Shape::ellipse_stroke(r.center(), r.size() * 0.5, Stroke::new(1.5, accent()))); }
                else { p.rect_stroke(r, 0.0, Stroke::new(1.5, accent()), egui::StrokeKind::Middle); }
            }
            Some(VDrag::PenTangent { idx }) => {
                if let Some(id) = app.pen.as_ref().map(|p| p.0) {
                    let lp = app.comp().world(id, t).inverse().apply(cpt);
                    if let Some(vx) = app.pen.as_mut().and_then(|p| p.1.get_mut(idx)) { vx.o = [lp[0] - vx.p[0], lp[1] - vx.p[1]]; vx.i = [-vx.o[0], -vx.o[1]]; }
                }
            }
            Some(VDrag::Roi { c0 }) => app.view.roi = Some([c0[0].min(cpt[0]), c0[1].min(cpt[1]), c0[0].max(cpt[0]), c0[1].max(cpt[1])]),
            None => {}
        }
    }
    if resp.drag_stopped() {
        let cpt = v.to_comp(pos);
        match get() {
            Some(VDrag::NewShape { c0 }) => {
                let r = [c0[0].min(cpt[0]), c0[1].min(cpt[1]), c0[0].max(cpt[0]), c0[1].max(cpt[1])];
                if r[2] - r[0] > 3.0 && r[3] - r[1] > 3.0 { new_shape_or_mask(app, r); }
            }
            Some(VDrag::Roi { .. }) => { app.view.roi_edit = false; app.frame_dirty = true; }
            _ => {}
        }
        set(None);
    }
}

fn select_press(app: &mut App, v: &View, pos: Pos2, cpt: [f32; 2], start: bool) -> Option<VDrag> {
    let t = app.time;
    let c = app.comp().clone();
    // handles of selected layers first: motion path, mask vertices, rotation knob, scale handles
    for &id in &app.sel {
        let Some(l) = c.layer(id) else { continue };
        if l.locked { continue; }
        let m = layer_to_screen(app, v, id);
        let lt = t - l.start;
        if app.view.show_paths && l.tf.pos.keys.len() > 1 {
            let pm = parent_to_screen(app, v, id);
            for k in &l.tf.pos.keys {
                let sel = app.keysel.iter().any(|s| s.layer == id && s.prop == PropRef::Position && s.key == k.id);
                for (tan, out) in [(k.tan_out, true), (k.tan_in, false)] {
                    if tan == [0.0, 0.0] && !sel { continue; }
                    if ap(&pm, [k.v[0] + tan[0], k.v[1] + tan[1]]).distance(pos) < 11.0 { return Some(VDrag::Tangent { id, key: k.id, out }); }
                }
                if ap(&pm, [k.v[0], k.v[1]]).distance(pos) < 11.0 {
                    let ks = crate::app::KeySel { layer: id, prop: PropRef::Position, key: k.id };
                    app.keysel.clear();
                    app.keysel.insert(ks);
                    return Some(VDrag::PathKey { id, key: k.id, orig: k.v, c0: cpt });
                }
            }
        }
        for (mi, mk) in l.masks.iter().enumerate() {
            for (vi, vx) in mk.verts.iter().enumerate() {
                if ap(&m, vx.p).distance(pos) < 11.0 {
                    let l0 = m.inverse().apply([pos.x, pos.y]);
                    return Some(VDrag::MaskVtx { id, mask: mi, vtx: vi, l0, orig: vx.p });
                }
            }
        }
        if let Some(b) = app.layer_bounds(l) {
            let (_, knob) = rot_knob(&m, b);
            if knob.distance(pos) < 16.0 {
                let ac = c.world(id, t).apply(l.tf.anchor.at2(lt));
                return Some(VDrag::Rotate { id, a0: (cpt[1] - ac[1]).atan2(cpt[0] - ac[0]).to_degrees(), orig: l.tf.rot.at1(lt) });
            }
            let a = l.tf.anchor.at2(lt);
            for (h, mask) in handles(b) {
                if ap(&m, h).distance(pos) < 13.0 {
                    let s = l.tf.scale.at(lt);
                    // the handle relative to the anchor, in scaled layer units
                    let hv = [(h[0] - a[0]) * s[0] / 100.0, (h[1] - a[1]) * s[1] / 100.0];
                    return Some(VDrag::Scale { id, hv, orig: s, mask });
                }
            }
        }
    }
    match hit_layer(app, v, pos) {
        Some(id) => {
            if !app.sel.contains(&id) { app.sel = vec![id]; app.keysel.clear(); }
            if !start { return None; }
            let c = app.comp();
            let orig = app.sel.iter().filter_map(|&sid| {
                let l = c.layer(sid)?;
                if l.locked { return None; }
                Some((sid, l.tf.pos.at(t - l.start), c.parent_world(sid, t).inverse()))
            }).collect();
            Some(VDrag::Move { orig, c0: cpt })
        }
        None => {
            app.sel.clear();
            app.keysel.clear();
            app.text_edit = None;
            None
        }
    }
}

fn maskable(l: &Layer) -> bool { !matches!(l.kind, LayerKind::Null) }

fn new_shape_or_mask(app: &mut App, r: [f32; 4]) {
    let target = app.sel.first().and_then(|id| app.layer(*id)).filter(|l| maskable(l)).map(|l| l.id);
    match (app.shape_mask, target) {
        (true, Some(id)) => {
            let inv = app.comp().world(id, app.time).inverse();
            let (a, b) = (inv.apply([r[0], r[1]]), inv.apply([r[2], r[3]]));
            let ellipse = app.shape_kind == ShapeKind::Ellipse;
            let Some(l) = app.layer_mut(id) else { return };
            let name = format!("Mask {}", l.masks.len() + 1);
            let (x0, y0, x1, y1) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
            l.masks.push(if ellipse { Mask::ellipse(name, x0, y0, x1, y1) } else { Mask::rect(name, x0, y0, x1, y1) });
            app.expanded.insert((id, super::timeline::G_LAYER));
            app.frame_dirty = true;
        }
        (true, None) => app.status = "Select a layer first: with “Draws mask” on, the shape tool masks it.".into(),
        _ => { let k = app.shape_kind; app.new_shape(k, r); }
    }
}

fn pen_press(app: &mut App, v: &View, pos: Pos2) -> Option<VDrag> {
    let t = app.time;
    let id = match &app.pen {
        Some((id, _)) => *id,
        None => {
            let Some(id) = app.sel.first().copied().filter(|id| app.layer(*id).is_some_and(maskable)) else {
                app.status = "Select the layer to mask, then tap with the pen.".into();
                return None;
            };
            app.pen = Some((id, Vec::new()));
            id
        }
    };
    let first = app.pen.as_ref().and_then(|p| p.1.first().map(|v0| v0.p));
    let count = app.pen.as_ref().map(|p| p.1.len()).unwrap_or(0);
    if let Some(f) = first {
        if count >= 3 && ap(&layer_to_screen(app, v, id), f).distance(pos) < 14.0 { finish_pen(app); return None; }
    }
    let lp = app.comp().world(id, t).inverse().apply(v.to_comp(pos));
    let verts = &mut app.pen.as_mut()?.1;
    verts.push(Vtx { p: lp, i: [0.0; 2], o: [0.0; 2] });
    Some(VDrag::PenTangent { idx: verts.len() - 1 })
}

fn finish_pen(app: &mut App) {
    let Some((id, verts)) = app.pen.take() else { return };
    if verts.len() < 3 { app.status = "A mask needs at least 3 points.".into(); return; }
    if let Some(l) = app.layer_mut(id) {
        let n = l.masks.len() + 1;
        l.masks.push(Mask::new(format!("Mask {n}"), verts));
    }
    app.expanded.insert((id, super::timeline::G_LAYER));
    app.frame_dirty = true;
}

/// Inline text editing on the canvas (double-click a text layer, or the Text tool).
fn text_editor(ui: &mut Ui, app: &mut App, v: &View) {
    let Some(id) = app.text_edit else { return };
    let Some(l) = app.layer(id) else { app.text_edit = None; return };
    let LayerKind::Text(t) = &l.kind else { app.text_edit = None; return };
    let mut text = t.text.clone();
    let anchor = layer_to_screen(app, v, id).apply([0.0, 0.0]);
    let mut done = false;
    egui::Area::new(egui::Id::unique(("text_edit", id))).fixed_pos(pos2(anchor[0] - 170.0, anchor[1] + 16.0)).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).corner_radius(14).show(ui, |ui| {
            ui.label(RichText::new("Type your text").color(MUTED).size(11.5));
            let r = ui.add(egui::TextEdit::multiline(&mut text).desired_width(340.0).desired_rows(2).id(egui::Id::unique(("text_edit_box", id))));
            if ui.ctx().memory(|m| m.focused().is_none()) { r.request_focus(); }
            ui.horizontal(|ui| {
                if primary(ui, "Done").clicked() { done = true; }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) { done = true; }
            });
        });
    });
    if text != t.text {
        if let Some(l) = app.layer_mut(id) {
            if let LayerKind::Text(tt) = &mut l.kind { tt.text = text.clone(); }
            l.name = text.lines().next().unwrap_or("Text").chars().take(40).collect();
        }
        app.frame_dirty = true;
    }
    if done { app.text_edit = None; }
}
