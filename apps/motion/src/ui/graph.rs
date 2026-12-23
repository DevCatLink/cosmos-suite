//! Graph editor: value graph (each dimension's curve) or speed graph, with draggable keys and
//! bezier influence/speed handles. Shows the properties picked in the timeline (click a
//! property name; Ctrl/Shift adds) or, if none, every animated property of the selected layers.

use std::collections::HashSet;

use egui::{Color32, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::timeline::TimeMap;
use super::*;
use crate::app::{App, KeySel};
use crate::model::*;

const DIM_COLORS: [Color32; 4] = [Color32::from_rgb(255, 99, 99), Color32::from_rgb(110, 220, 120), Color32::from_rgb(100, 170, 255), Color32::from_rgb(230, 230, 230)];

#[derive(Clone, Copy)]
enum GDrag { Key { ks: KeySel, dim: usize }, Out { ks: KeySel, dim: usize }, In { ks: KeySel, dim: usize } }

fn props(app: &App) -> Vec<(u64, PropRef)> {
    let picked: Vec<(u64, PropRef)> = app.sel_props.iter().copied()
        .filter(|(l, r)| app.layer(*l).and_then(|l| l.prop(*r)).is_some_and(|p| p.animated())).collect();
    if !picked.is_empty() { return picked; }
    let mut v = Vec::new();
    for l in app.comp().layers.iter().filter(|l| app.sel.contains(&l.id)) {
        for r in l.all_props() { if l.prop(r).is_some_and(|p| p.animated()) { v.push((l.id, r)); } }
    }
    v.truncate(6);
    v
}

fn dims(kind: PKind) -> usize { match kind { PKind::Color => 0, k => k.dims() } }

pub fn ui(ui: &mut Ui, app: &mut App, tm: &TimeMap, rect: Rect) {
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 12.0, bg(1));
    let list = props(app);
    if list.is_empty() {
        p.text(rect.center(), egui::Align2::CENTER_CENTER, "Select a layer with keyframes, or click an animated property's name.", egui::FontId::proportional(13.0), MUTED);
        return;
    }
    let speed = app.tl.speed_graph;
    let t_lo = tm.t(rect.left());
    let t_hi = tm.t(rect.right());
    // vertical range: fit everything visible (kept stable while dragging)
    let range_id = egui::Id::unique("graph_range");
    let drag_id = egui::Id::unique("graph_drag");
    let dragging: Option<GDrag> = ui.ctx().data(|d| d.get_temp(drag_id));
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let samples = ((rect.width() / 3.0) as usize).clamp(16, 800);
    let mut curves: Vec<(Vec<Pos2>, Color32)> = Vec::new();
    let mut raw: Vec<(Vec<(f64, f32)>, Color32)> = Vec::new();
    for (lid, r) in &list {
        let Some(l) = app.layer(*lid) else { continue };
        let Some(pr) = l.prop(*r) else { continue }; // selection may point at a removed effect
        let n = dims(l.meta(*r).kind);
        let ds = if speed { 1 } else { n };
        for d in 0..ds {
            let mut pts = Vec::with_capacity(samples + 1);
            for i in 0..=samples {
                let t = t_lo + (t_hi - t_lo) * i as f64 / samples as f64;
                let lt = t - l.start;
                let v = if speed { pr.speed(lt, n.max(1)) } else { pr.at(lt)[d] };
                lo = lo.min(v);
                hi = hi.max(v);
                pts.push((t, v));
            }
            for k in &pr.keys { let v = if speed { 0.0 } else { k.v[d] }; lo = lo.min(v); hi = hi.max(v); }
            raw.push((pts, if speed { accent() } else { DIM_COLORS[d % 4] }));
        }
    }
    if speed { lo = 0.0; }
    if hi - lo < 1e-3 { hi = lo + 1.0; }
    let pad = (hi - lo) * 0.12;
    let fit = (lo - pad, hi + pad);
    let (lo, hi) = if dragging.is_some() { ui.ctx().data(|d| d.get_temp(range_id)).unwrap_or(fit) } else { ui.ctx().data_mut(|d| d.insert_temp(range_id, fit)); fit };
    let y = |v: f32| rect.bottom() - 10.0 - (v - lo) / (hi - lo) * (rect.height() - 20.0);
    let val = |py: f32| lo + (rect.bottom() - 10.0 - py) / (rect.height() - 20.0) * (hi - lo);
    // grid
    for i in 0..=4 {
        let v = lo + (hi - lo) * i as f32 / 4.0;
        let yy = y(v);
        p.line_segment([pos2(rect.left(), yy), pos2(rect.right(), yy)], Stroke::new(1.0, Color32::from_white_alpha(14)));
        p.text(pos2(rect.left() + 4.0, yy - 2.0), egui::Align2::LEFT_BOTTOM, format!("{v:.1}"), egui::FontId::proportional(10.0), MUTED);
    }
    for (pts, c) in raw {
        curves.push((pts.iter().map(|(t, v)| pos2(tm.x(*t), y(*v))).collect(), c));
    }
    for (pts, c) in &curves { p.add(egui::Shape::line(pts.clone(), Stroke::new(1.8, *c))); }

    // keys and handles
    let mut targets: Vec<(Pos2, GDrag)> = Vec::new();
    for (lid, r) in &list {
        let Some(l) = app.layer(*lid) else { continue };
        let Some(pr) = l.prop(*r) else { continue }; // selection may point at a removed effect
        let n = dims(l.meta(*r).kind).max(1);
        let ds = if speed { 1 } else { n };
        for d in 0..ds {
            for (i, k) in pr.keys.iter().enumerate() {
                let ks = KeySel { layer: *lid, prop: *r, key: k.id };
                let kv = if speed { pr.speed(k.t + 1e-4, n) } else { k.v[d] };
                let c = pos2(tm.x(l.start + k.t), y(kv));
                let sel = app.keysel.contains(&ks);
                p.rect(Rect::from_center_size(c, vec2(9.0, 9.0)), 2.0, if sel { KEY } else { KEY.gamma_multiply(0.5) }, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Middle);
                targets.push((c, GDrag::Key { ks, dim: d }));
                if !sel { continue; }
                // handles of the segments touching this key
                if let Some(b) = pr.keys.get(i + 1).filter(|_| k.i_out != Interp::Hold) {
                    let (x1, y1, _, _) = anim::ease_curve(k, b);
                    let dt = b.t - k.t;
                    let h = if speed {
                        let avg = seg_speed(k, b, n);
                        pos2(tm.x(l.start + k.t + x1 as f64 * dt), y(k.e_out.speed * avg))
                    } else {
                        pos2(tm.x(l.start + k.t + x1 as f64 * dt), y(k.v[d] + y1 * (b.v[d] - k.v[d])))
                    };
                    p.line_segment([c, h], Stroke::new(1.0, accent()));
                    p.circle(h, 5.0, bg(1), Stroke::new(1.5, accent()));
                    targets.push((h, GDrag::Out { ks, dim: d }));
                }
                if i > 0 {
                    let a = &pr.keys[i - 1];
                    if a.i_out != Interp::Hold {
                        let (_, _, x2, y2) = anim::ease_curve(a, k);
                        let dt = k.t - a.t;
                        let h = if speed {
                            let avg = seg_speed(a, k, n);
                            pos2(tm.x(l.start + a.t + x2 as f64 * dt), y(k.e_in.speed * avg))
                        } else {
                            pos2(tm.x(l.start + a.t + x2 as f64 * dt), y(a.v[d] + y2 * (k.v[d] - a.v[d])))
                        };
                        p.line_segment([c, h], Stroke::new(1.0, accent()));
                        p.circle(h, 5.0, bg(1), Stroke::new(1.5, accent()));
                        targets.push((h, GDrag::In { ks, dim: d }));
                    }
                }
            }
        }
    }
    // legend
    let mut ly = rect.top() + 8.0;
    for (lid, r) in &list {
        let Some(l) = app.layer(*lid) else { continue };
        p.text(pos2(rect.right() - 8.0, ly), egui::Align2::RIGHT_TOP, format!("{} · {}", l.name, l.meta(*r).name), egui::FontId::proportional(11.0), SUBTLE);
        ly += 15.0;
    }

    // interaction
    let resp = ui.interact(rect, egui::Id::unique("graph_area"), Sense::click_and_drag());
    let Some(pos) = resp.interact_pointer_pos() else { return };
    if resp.drag_started() { ui.ctx().data_mut(|d| d.remove::<GDrag>(drag_id)); }
    if resp.drag_started() || resp.clicked() {
        let hit = targets.iter().filter(|(c, _)| c.distance(pos) < 12.0).min_by(|a, b| a.0.distance(pos).total_cmp(&b.0.distance(pos))).map(|x| x.1);
        match hit {
            Some(g) => {
                if let GDrag::Key { ks, .. } = g {
                    if !ui.input(|i| i.modifiers.shift) && !app.keysel.contains(&ks) { app.keysel.clear(); }
                    app.keysel.insert(ks);
                }
                if resp.drag_started() { ui.ctx().data_mut(|d| d.insert_temp(drag_id, g)); }
            }
            None => { app.keysel.clear(); }
        }
    }
    if (resp.dragged() && !resp.drag_started()) || resp.drag_stopped() {
        if let Some(g) = dragging { drag(app, g, tm, pos, val(pos.y), speed); }
    }
    if resp.drag_stopped() {
        ui.ctx().data_mut(|d| d.remove::<GDrag>(drag_id));
        let fr = app.frame();
        let moved: HashSet<u32> = app.keysel.iter().map(|k| k.key).collect();
        for (l, r) in list { if let Some(p) = app.comp_mut().layer_mut(l).and_then(|l| l.prop_mut(r)) { p.dedup(fr, &moved); } }
    }
}

/// Average speed of a segment (units per second over `n` dimensions).
fn seg_speed(a: &Key, b: &Key, n: usize) -> f32 {
    let mut s = 0.0;
    for d in 0..n.min(4) { s += (b.v[d] - a.v[d]).powi(2); }
    s.sqrt() / (b.t - a.t).max(1e-6) as f32
}

fn drag(app: &mut App, g: GDrag, tm: &TimeMap, pos: Pos2, v: f32, speed: bool) {
    let (ks, dim) = match g { GDrag::Key { ks, dim } | GDrag::Out { ks, dim } | GDrag::In { ks, dim } => (ks, dim) };
    let Some(l) = app.layer(ks.layer) else { return };
    let start = l.start;
    let n = dims(l.meta(ks.prop).kind).max(1);
    let fps = app.comp().fps;
    let Some(pr) = app.comp_mut().layer_mut(ks.layer).and_then(|l| l.prop_mut(ks.prop)) else { return };
    let Some(i) = pr.keys.iter().position(|k| k.id == ks.key) else { return };
    match g {
        GDrag::Key { .. } => {
            let t = ((tm.t(pos.x) - start) * fps).round() / fps;
            pr.keys[i].t = t;
            if !speed { pr.keys[i].v[dim] = v; }
            pr.sort();
        }
        GDrag::Out { .. } => {
            let Some(b) = pr.keys.get(i + 1).cloned() else { return };
            let a = &mut pr.keys[i];
            let dt = (b.t - a.t).max(1e-6);
            let x1 = (((tm.t(pos.x) - start - a.t) / dt) as f32).clamp(0.01, 1.0);
            let sp = if speed {
                v / seg_speed(a, &b, n).max(1e-6)
            } else {
                let dv = b.v[dim] - a.v[dim];
                if dv.abs() < 1e-6 { a.e_out.speed } else { ((v - a.v[dim]) / dv) / x1 }
            };
            a.i_out = Interp::Bezier;
            a.e_out = Ease { infl: x1, speed: sp.clamp(-20.0, 20.0) };
        }
        GDrag::In { .. } => {
            if i == 0 { return; }
            let a = pr.keys[i - 1].clone();
            let k = &mut pr.keys[i];
            let dt = (k.t - a.t).max(1e-6);
            let x2 = (((tm.t(pos.x) - start - a.t) / dt) as f32).clamp(0.0, 0.99);
            let infl = (1.0 - x2).clamp(0.01, 1.0);
            let sp = if speed {
                v / seg_speed(&a, k, n).max(1e-6)
            } else {
                let dv = k.v[dim] - a.v[dim];
                if dv.abs() < 1e-6 { k.e_in.speed } else { (1.0 - (v - a.v[dim]) / dv) / infl }
            };
            k.i_in = Interp::Bezier;
            k.e_in = Ease { infl, speed: sp.clamp(-20.0, 20.0) };
        }
    }
    app.frame_dirty = true;
}
