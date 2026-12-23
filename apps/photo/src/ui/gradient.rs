//! Gradient tool: linear and radial gradients in a layer's mask, with handles on the photo.
//! Everything is stored in source pixels, so gradients follow crops, turns and any zoom.

use egui::{Color32, CursorIcon, Painter, Pos2, Stroke, Ui};

use super::canvas::{ViewGeo, mini_slider, shape_outline};
use super::*;
use crate::app::{App, Tool};
use crate::doc::*;

/// How close (points) a tap has to be to a handle.
const REACH: f32 = 26.0;
/// Distance of the rotation handle from the ellipse (points).
const STALK: f32 = 30.0;

type V = (f64, f64);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    /// Draw a new gradient from here.
    New,
    /// Linear: the full end, the empty end.
    From, To,
    Whole,
    /// Radial: the handle on local axis 0 or 1.
    Edge(usize),
    Turn,
}

#[derive(Clone)]
struct Drag { grab: Grab, start: V, geom0: Option<Geom>, layer: u32, index: usize }

fn v(p: [f32; 2]) -> V { (p[0] as f64, p[1] as f64) }
fn f(p: V) -> [f32; 2] { [p.0 as f32, p.1 as f32] }
fn len(p: V) -> f64 { p.0.hypot(p.1) }

/// Layers > Add: the next drag makes a new adjustment with this kind of gradient.
pub fn start(app: &mut App, radial: bool) {
    app.sel_layer = None;
    app.sel_gradient = None;
    app.radial = radial;
    app.tool = Tool::Gradient;
}

/// Handles of a gradient: position on screen and what they do. The first one marks the gradient.
fn handles(g: &Geom, geo: &ViewGeo, ppp: f32) -> Vec<(Pos2, Grab)> {
    match g {
        Geom::Linear { a, b } => {
            let (a, b) = (geo.to_screen(v(*a), ppp), geo.to_screen(v(*b), ppp));
            vec![(a.lerp(b, 0.5), Grab::Whole), (a, Grab::From), (b, Grab::To)]
        }
        Geom::Shape(s) => {
            let (sn, cs) = (s.angle as f64).sin_cos();
            let at = |x: f64, y: f64| geo.to_screen((s.center[0] as f64 + cs * x - sn * y, s.center[1] as f64 + sn * x + cs * y), ppp);
            let (w, h) = (s.half[0] as f64, s.half[1] as f64);
            let turn = h + STALK as f64 * geo.s_per_point(ppp);
            vec![(at(0.0, 0.0), Grab::Whole), (at(w, 0.0), Grab::Edge(0)), (at(-w, 0.0), Grab::Edge(0)), (at(0.0, h), Grab::Edge(1)), (at(0.0, -h), Grab::Edge(1)), (at(0.0, -turn), Grab::Turn)]
        }
        Geom::Dabs(_) => vec![],
    }
}

fn mask_ops(app: &App) -> &[Op] { app.sel_layer.and_then(|id| app.doc.layer(id)).and_then(|l| l.mask.as_ref()).map(|m| m.ops.as_slice()).unwrap_or(&[]) }

/// The handle under `p`: those of the selected gradient first, then the centres of the others.
fn hit(app: &App, geo: &ViewGeo, p: Pos2) -> Option<(usize, Grab)> {
    let ops = mask_ops(app);
    let nearest = |hs: Vec<(Pos2, Grab)>| hs.into_iter().map(|(q, g)| (q.distance(p), g)).filter(|h| h.0 < REACH).min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, i)) = app.gradient() {
        if let Some((_, g)) = nearest(handles(&ops[i].geom, geo, app.ppp)) { return Some((i, g)); }
    }
    ops.iter().enumerate().filter(|(_, o)| o.is_gradient())
        .filter_map(|(i, o)| nearest(handles(&o.geom, geo, app.ppp).into_iter().take(1).collect()).map(|(d, g)| (d, i, g)))
        .min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, i, g)| (i, g))
}

fn select(app: &mut App, i: usize) {
    app.radial = matches!(mask_ops(app)[i].geom, Geom::Shape(_));
    app.sel_gradient = Some(i);
    app.edit_mask = true;
}

/// Turn `d` to the nearest multiple of 45° (Shift).
fn snapped(d: V) -> V {
    let step = std::f64::consts::FRAC_PI_4;
    let a = (d.1.atan2(d.0) / step).round() * step;
    (a.cos() * len(d), a.sin() * len(d))
}

/// The gradient after dragging `grab` from `start` to `s`.
fn dragged(g: &Geom, grab: Grab, start: V, s: V, shift: bool) -> Geom {
    let d = (s.0 - start.0, s.1 - start.1);
    let moved = |p: [f32; 2]| f((p[0] as f64 + d.0, p[1] as f64 + d.1));
    match g {
        Geom::Linear { a, b } => {
            // the dragged end keeps a little distance, or the gradient would have no direction
            let end = |fixed: V, old: [f32; 2]| {
                let p = moved(old);
                let mut r = (p[0] as f64 - fixed.0, p[1] as f64 - fixed.1);
                if shift { r = snapped(r); }
                if len(r) < 2.0 { return old; }
                f((fixed.0 + r.0, fixed.1 + r.1))
            };
            match grab {
                Grab::From => Geom::Linear { a: end(v(*b), *a), b: *b },
                Grab::To => Geom::Linear { a: *a, b: end(v(*a), *b) },
                _ => Geom::Linear { a: moved(*a), b: moved(*b) },
            }
        }
        Geom::Shape(sh) => {
            let mut n = *sh;
            let r = (s.0 - sh.center[0] as f64, s.1 - sh.center[1] as f64);
            match grab {
                Grab::Edge(k) => {
                    let (sn, cs) = (sh.angle as f64).sin_cos();
                    let l = if k == 0 { cs * r.0 + sn * r.1 } else { -sn * r.0 + cs * r.1 };
                    let to = (l.abs() as f32).max(2.0);
                    if shift { n.half[1 - k] = (sh.half[1 - k] * to / sh.half[k].max(1e-3)).max(2.0); }
                    n.half[k] = to;
                    n.feather = softness(sh) * full_feather(&n);
                }
                Grab::Turn => {
                    let mut a = r.1.atan2(r.0) + std::f64::consts::FRAC_PI_2;
                    if shift { let step = std::f64::consts::PI / 12.0; a = (a / step).round() * step; }
                    n.angle = a as f32;
                }
                _ => n.center = moved(sh.center),
            }
            Geom::Shape(n)
        }
        Geom::Dabs(_) => g.clone(),
    }
}

/// The widest useful soft edge: from the centre to twice the size.
fn full_feather(s: &Shape) -> f32 { 2.0 * s.half[0].min(s.half[1]) }
/// Feather as a fraction of the widest one.
fn softness(s: &Shape) -> f32 { (s.feather / full_feather(s).max(1e-3)).clamp(0.0, 1.0) }

/// A new gradient drawn from `a` to `b`.
fn drawn(radial: bool, a: V, b: V, geo: &ViewGeo, shift: bool) -> Geom {
    let mut d = (b.0 - a.0, b.1 - a.1);
    if !radial {
        if shift { d = snapped(d); }
        return Geom::Linear { a: f(a), b: f((a.0 + d.0, a.1 + d.1)) };
    }
    // from the centre outwards, upright on the screen also when the photo is turned
    let m = geo.s_from_o;
    let angle = m.d.atan2(m.a);
    let (sn, cs) = angle.sin_cos();
    let mut half = [(cs * d.0 + sn * d.1).abs().max(2.0) as f32, (-sn * d.0 + cs * d.1).abs().max(2.0) as f32];
    if shift { half = [half[0].max(half[1]); 2]; }
    let mut s = Shape { kind: ShapeKind::Ellipse, center: f(a), half, angle: angle as f32, feather: 0.0, invert: false };
    s.feather = 0.5 * full_feather(&s);
    Geom::Shape(s)
}

pub fn tool(ui: &mut Ui, app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    let ppp = app.ppp;
    let id = ui.scope_id().with("gradient_drag");
    let shift = ui.input(|i| i.modifiers.shift);
    if let Some(p) = resp.hover_pos() {
        let icon = match hit(app, geo, p) { Some((_, Grab::Whole)) => CursorIcon::Move, Some((_, Grab::Turn)) => CursorIcon::Alias, Some(_) => CursorIcon::Grab, None => CursorIcon::Crosshair };
        ui.ctx().set_cursor_icon(if resp.dragged() && icon == CursorIcon::Grab { CursorIcon::Grabbing } else { icon });
    }
    if resp.clicked() {
        if let Some((i, _)) = resp.interact_pointer_pos().and_then(|p| hit(app, geo, p)) { select(app, i); }
        return;
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        // where the pointer went down, not where it was once the movement counted as a drag
        let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) else { return };
        let start = geo.to_s(p, ppp);
        let drag = match hit(app, geo, p) {
            Some((index, grab)) => {
                select(app, index);
                Drag { grab, start, geom0: Some(mask_ops(app)[index].geom.clone()), layer: app.sel_layer.unwrap_or(0), index }
            }
            None => Drag { grab: Grab::New, start, geom0: None, layer: 0, index: 0 },
        };
        ui.data_mut(|d| d.insert_temp(id, drag));
    }
    let Some(mut dr) = ui.data(|d| d.get_temp::<Drag>(id)) else { return };
    if resp.dragged() || resp.drag_stopped() {
        app.interacting = resp.dragged();
        if let Some(p) = resp.interact_pointer_pos() {
            let s = geo.to_s(p, ppp);
            if dr.grab == Grab::New && dr.layer == 0 {
                if len((s.0 - dr.start.0, s.1 - dr.start.1)) >= 2.0 {
                    dr.layer = app.add_gradient(drawn(app.radial, dr.start, s, geo, shift));
                    dr.index = app.sel_gradient.unwrap_or(0);
                    ui.data_mut(|d| d.insert_temp(id, dr.clone()));
                }
            } else {
                let g = match &dr.geom0 { Some(g) => dragged(g, dr.grab, dr.start, s, shift), None => drawn(app.radial, dr.start, s, geo, shift) };
                let label = if dr.grab != Grab::New { "Move gradient" } else if app.radial { "Radial gradient" } else { "Linear gradient" };
                if let Some(op) = app.doc.layer_mut(dr.layer).and_then(|l| l.mask.as_mut()).and_then(|m| m.ops.get_mut(dr.index)) {
                    if op.geom != g { op.geom = g; app.changed(label); }
                }
            }
        }
    }
    if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) { ui.data_mut(|d| d.remove::<Drag>(id)); }
}

pub fn overlay(p: &Painter, app: &App, geo: &ViewGeo) {
    let ppp = app.ppp;
    let line = |a: Pos2, b: Pos2, w: f32| {
        p.line_segment([a, b], Stroke::new(w + 1.5, Color32::from_black_alpha(120)));
        p.line_segment([a, b], Stroke::new(w, Color32::WHITE));
    };
    let closed = |pts: Vec<Pos2>, w: f32| {
        p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(w + 1.5, Color32::from_black_alpha(120))));
        p.add(egui::Shape::closed_line(pts, Stroke::new(w, Color32::WHITE)));
    };
    let knob = |c: Pos2, r: f32, fill: Color32| {
        p.circle_filled(c, r + 1.5, Color32::from_black_alpha(130));
        p.circle_filled(c, r, fill);
    };
    let sel = app.gradient().map(|g| g.1);
    for (i, op) in mask_ops(app).iter().enumerate().filter(|(_, o)| o.is_gradient()) {
        let hs = handles(&op.geom, geo, ppp);
        if sel != Some(i) { knob(hs[0].0, 6.0, Color32::from_white_alpha(170)); continue; }
        match &op.geom {
            Geom::Linear { .. } => {
                let (a, b) = (hs[1].0, hs[2].0);
                let across = (b - a).normalized().rot90() * 4000.0;
                // full from the thick line on, nothing beyond the thin one
                line(a - across, a + across, 2.0);
                line(hs[0].0 - across, hs[0].0 + across, 0.75);
                line(b - across, b + across, 1.0);
                line(a, b, 1.0);
            }
            Geom::Shape(s) => {
                let ring = |k: f32| {
                    let r = Shape { half: [s.half[0] * k, s.half[1] * k], ..*s };
                    closed(shape_outline(&r).into_iter().map(|q| geo.to_screen(q, ppp)).collect(), if k == 1.0 { 1.75 } else { 0.75 });
                };
                ring(1.0);
                let soft = softness(s);
                if soft > 0.03 {
                    ring(1.0 + soft);
                    if soft < 0.97 { ring(1.0 - soft); }
                }
                line(hs[4].0, hs[5].0, 1.0);
            }
            Geom::Dabs(_) => {}
        }
        for (k, (q, g)) in hs.iter().enumerate() {
            knob(*q, if k == 0 { 7.5 } else { 7.0 }, match g { Grab::Whole => accent(), Grab::Turn => Color32::from_gray(200), _ => Color32::WHITE });
        }
    }
}

pub fn bar(ui: &mut Ui, app: &mut App) {
    let cur = app.gradient();
    let geom = cur.map(|(_, i)| mask_ops(app)[i].clone());
    if chip(ui, "Linear", !app.radial).on_hover_text("The next gradient fades along a line (sky, foreground)").clicked() { app.radial = false; }
    if chip(ui, "Radial", app.radial).on_hover_text("The next gradient is an ellipse (face, vignette)").clicked() { app.radial = true; }
    let (Some((id, i)), Some(mut op)) = (cur, geom) else {
        ui.label(RichText::new(if app.radial { "Drag from the centre outwards" } else { "Drag from where it's full to where it ends" }).color(MUTED).size(12.5));
        if app.sel_layer.is_some() && pill(ui, "New adjustment", false).on_hover_text("The next gradient gets its own adjustment layer").clicked() { start(app, app.radial); }
        return;
    };
    let mut label = None;
    let sub = op.subtracts();
    if chip(ui, "Subtract", sub).on_hover_text("Take this area away from the mask instead of adding it").clicked() {
        let x = if sub { 1.0 } else { 0.0 };
        op.erase = false;
        op.color = [x, x, x, op.color[3]];
        label = Some("Subtract gradient");
    }
    let inverted = matches!(&op.geom, Geom::Shape(s) if s.invert);
    if chip(ui, "Invert", inverted).on_hover_text("Swap the inside and the outside (the two ends of a linear gradient)").clicked() {
        match &mut op.geom { Geom::Linear { a, b } => std::mem::swap(a, b), Geom::Shape(s) => s.invert = !s.invert, Geom::Dabs(_) => {} }
        label = Some("Invert gradient");
    }
    if let Geom::Shape(s) = &mut op.geom {
        let mut soft = softness(s);
        if mini_slider(ui, "Feather", &mut soft, 0.0..=1.0, |v| format!("{:.0} %", v * 100.0)) { s.feather = soft * full_feather(s); label = Some("Feather"); }
    }
    if let Some(l) = label {
        if let Some(o) = app.doc.layer_mut(id).and_then(|l| l.mask.as_mut()).and_then(|m| m.ops.get_mut(i)) { *o = op; }
        app.changed(l);
    }
    if icon_button(ui, ic::DELETE, "Delete this gradient (Del)", true).clicked() { app.delete_gradient(); }
    if pill(ui, "New adjustment", false).on_hover_text("The next gradient gets its own adjustment layer").clicked() { start(app, app.radial); }
}
