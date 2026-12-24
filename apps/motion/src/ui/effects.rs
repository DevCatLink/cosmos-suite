//! Effects & Presets: searchable GPU effects, one-tap animation presets and GL Transitions.
//! Tap to apply to the selected layers, or drag onto a layer in the timeline.

use egui::{RichText, Ui};

use super::*;
use crate::app::App;
use crate::model::*;

/// What can be dragged onto timeline layers.
#[derive(Clone, Debug)]
pub enum DragItem { Effect(FxKind), Preset(usize), Transition(String), Footage(u64), Comp(u64) }

pub const PRESETS: &[(&str, &str)] = &[
    ("Fade in", "Opacity 0 → 100 % with easy ease"),
    ("Fade out", "Opacity 100 → 0 % ending at the playhead + 0.5 s"),
    ("Fly in from left", "Slides in from off-screen, easy ease"),
    ("Fly in from bottom", "Rises in from below, easy ease"),
    ("Pop in", "Scale 0 → 110 → 100 % overshoot"),
    ("Spin in", "Rotates and scales in"),
    ("Drop and bounce", "Falls in and bounces twice"),
    ("Typewriter (text)", "Characters appear one by one"),
    ("Cascade up (text)", "Characters rise in one after another"),
    ("Shake", "Short camera-shake style jitter"),
    ("Glow pulse", "Adds a Glow that swells and fades"),
];

/// One tappable preset/effect card: 16 px corners, 12/8 padding, hover = pressed surface.
fn item(ui: &mut Ui, title: &str, sub: &str) -> egui::Response {
    let id = ui.next_auto_id().with("fx_item");
    let hovered = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let r = egui::Frame::new().fill(if hovered { bg(4) } else { bg(3) }).corner_radius(16).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add(egui::Label::new(RichText::new(title).size(14.0)).selectable(false));
        if !sub.is_empty() { ui.add(egui::Label::new(RichText::new(sub).size(12.5).color(MUTED)).selectable(false)); }
    }).response;
    let resp = ui.interact(r.rect, id, egui::Sense::click_and_drag());
    if resp.hovered() != hovered { ui.ctx().data_mut(|d| d.insert_temp(id, resp.hovered())); ui.ctx().request_repaint(); }
    resp
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().fill(bg(3)).corner_radius(255).inner_margin(egui::Margin::symmetric(12, 2)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(ic::SEARCH).color(MUTED));
            ui.add(egui::TextEdit::singleline(&mut app.fx_search).hint_text("Search effects, presets, transitions").frame(egui::Frame::NONE).desired_width(f32::INFINITY));
        });
    });
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    let q = app.fx_search.to_lowercase();
    // case-insensitive match without allocating a lowercase copy of every name each frame
    let hit = |s: &str| q.is_empty() || s.as_bytes().windows(q.len()).any(|w| w.eq_ignore_ascii_case(q.as_bytes()));
    let target = if app.sel.is_empty() { "Select a layer first" } else { "Tap to apply to the selected layer, or drag onto a layer" };

    egui::CollapsingHeader::new(bold("Animation presets", 14.0)).default_open(true).show(ui, |ui| {
        for (i, (n, d)) in PRESETS.iter().enumerate().filter(|(_, p)| hit(p.0)) {
            let r = item(ui, n, d).on_hover_text(target);
            r.dnd_set_drag_payload(DragItem::Preset(i));
            if r.clicked() { let ids = app.sel.clone(); for id in ids { apply_preset(app, id, i); } }
        }
    });
    let mut cats: Vec<&str> = FxKind::ALL.iter().map(|k| k.category()).collect();
    cats.dedup();
    let mut seen = Vec::new();
    for c in cats {
        if seen.contains(&c) { continue; }
        seen.push(c);
        let list: Vec<FxKind> = FxKind::ALL.iter().copied().filter(|k| k.category() == c && (hit(k.name()) || hit(c))).collect();
        if list.is_empty() { continue; }
        egui::CollapsingHeader::new(bold(c, 14.0)).default_open(!q.is_empty()).show(ui, |ui| {
            for k in list {
                let r = item(ui, k.name(), "").on_hover_text(target);
                r.dnd_set_drag_payload(DragItem::Effect(k));
                if r.clicked() { let ids = app.sel.clone(); for id in ids { add_effect(app, id, k); } }
            }
        });
    }
    let all = galaxy_transitions::all();
    let gl: Vec<_> = all.iter().filter(|e| hit(&e.meta.name) || hit("transition")).collect();
    egui::CollapsingHeader::new(bold(format!("GL Transitions ({})", all.len()), 14.0)).default_open(false).show(ui, |ui| {
        ui.label(RichText::new("Plays at the layer's in point, from the layers below into this one.").color(MUTED).size(12.0));
        ui.horizontal_wrapped(|ui| {
            for e in gl {
                let r = chip(ui, &galaxy_transitions::pretty(&e.meta.name), false).on_hover_text(if e.meta.author.is_empty() { String::new() } else { format!("by {}", e.meta.author) });
                r.dnd_set_drag_payload(DragItem::Transition(e.meta.name.clone()));
                if r.clicked() {
                    for id in app.sel.clone() {
                        if let Some(l) = app.layer_mut(id) { l.transition = Some(Transition { name: e.meta.name.clone(), dur: 1.0 }); }
                    }
                    app.frame_dirty = true;
                }
            }
        });
    });
    ui.add_space(8.0);
}

pub fn add_effect(app: &mut App, layer: u64, k: FxKind) {
    let (w, h) = (app.comp().w, app.comp().h);
    if let Some(l) = app.layer_mut(layer) {
        if matches!(l.kind, LayerKind::Null) { app.status = "Null objects are invisible: add effects to another layer.".into(); return; }
        l.fx.push(Effect::new(k, (w, h)));
    }
    app.sel = vec![layer];
    app.focus_tab(crate::app::Tab::Controls);
    app.frame_dirty = true;
}

/// Keys at playhead-relative times on one property, eased.
fn keys(app: &mut App, layer: u64, r: PropRef, pts: &[(f64, V4)], ease: bool) {
    let t0 = app.time;
    let Some(l) = app.layer_mut(layer) else { return };
    let start = l.start;
    let Some(p) = l.prop_mut(r) else { return };
    for (dt, v) in pts {
        let lt = t0 + dt - start;
        if let Some(i) = p.key_at(lt, 1e-3) { p.keys.remove(i); }
        let id = p.add_key(lt, *v);
        if ease { if let Some(k) = p.keys.iter_mut().find(|k| k.id == id) { k.easy_ease(true, true); } }
    }
}

pub fn apply_preset(app: &mut App, layer: u64, i: usize) {
    let Some(l) = app.layer(layer) else { return };
    let lt = app.time - l.start;
    let pos = l.tf.pos.at(lt);
    let scale = l.tf.scale.at(lt);
    let rot = l.tf.rot.at(lt);
    let cw = app.comp().w as f32;
    let ch = app.comp().h as f32;
    let is_text = matches!(l.kind, LayerKind::Text(_));
    let v1 = |x: f32| [x, 0.0, 0.0, 0.0];
    match i {
        0 => keys(app, layer, PropRef::Opacity, &[(0.0, v1(0.0)), (0.5, v1(100.0))], true),
        1 => keys(app, layer, PropRef::Opacity, &[(0.0, v1(100.0)), (0.5, v1(0.0))], true),
        2 => keys(app, layer, PropRef::Position, &[(0.0, [pos[0] - cw * 0.75, pos[1], 0.0, 0.0]), (0.8, pos)], true),
        3 => keys(app, layer, PropRef::Position, &[(0.0, [pos[0], pos[1] + ch * 0.75, 0.0, 0.0]), (0.8, pos)], true),
        4 => {
            let s = |k: f32| [scale[0] * k, scale[1] * k, 0.0, 0.0];
            keys(app, layer, PropRef::Scale, &[(0.0, s(0.0)), (0.25, s(1.1)), (0.4, s(1.0))], true);
        }
        5 => {
            keys(app, layer, PropRef::Rotation, &[(0.0, [rot[0] - 180.0, 0.0, 0.0, 0.0]), (0.7, rot)], true);
            keys(app, layer, PropRef::Scale, &[(0.0, [0.0, 0.0, 0.0, 0.0]), (0.7, scale)], true);
        }
        6 => {
            let y = |d: f32| [pos[0], pos[1] - d, 0.0, 0.0];
            keys(app, layer, PropRef::Position, &[(0.0, y(ch * 0.6)), (0.45, y(0.0)), (0.6, y(ch * 0.06)), (0.75, y(0.0)), (0.85, y(ch * 0.015)), (0.95, y(0.0))], false);
            // gravity: ease into each peak, accelerate into each landing
            if let Some(p) = app.layer_mut(layer).and_then(|l| l.prop_mut(PropRef::Position)) {
                let n = p.keys.len();
                for (k, key) in p.keys.iter_mut().enumerate().skip(n.saturating_sub(6)) {
                    if k % 2 == 0 && k + 6 != n { key.i_in = Interp::Bezier; key.e_in = Ease { infl: 0.5, speed: 0.0 }; key.i_out = Interp::Bezier; key.e_out = Ease { infl: 0.5, speed: 0.0 }; }
                }
            }
        }
        7 | 8 if is_text => {
            if let Some(LayerKind::Text(t)) = app.layer_mut(layer).map(|l| &mut l.kind) {
                let mut a = TextAnimator::new();
                a.opacity.v[0] = 0.0;
                if i == 8 { a.pos.v = [0.0, 60.0, 0.0, 0.0]; }
                t.animator = Some(a);
            }
            let dur = if i == 7 { 1.5 } else { 1.0 };
            keys(app, layer, PropRef::Anim(0), &[(0.0, v1(0.0)), (dur, v1(100.0))], i == 8);
            app.expanded.insert((layer, 0));
            app.expanded.insert((layer, 2));
        }
        7 | 8 => { app.status = "That preset needs a text layer.".into(); return; }
        9 => {
            let mut pts = Vec::new();
            let f = app.frame();
            for k in 0..10 {
                let a = (k as f32 * 2.399).sin() * 12.0 * (1.0 - k as f32 / 10.0);
                let b = (k as f32 * 1.713).cos() * 12.0 * (1.0 - k as f32 / 10.0);
                pts.push((k as f64 * 2.0 * f, [pos[0] + a, pos[1] + b, 0.0, 0.0]));
            }
            pts.push((20.0 * f, pos));
            keys(app, layer, PropRef::Position, &pts, false);
        }
        10 => {
            add_effect(app, layer, FxKind::Glow);
            let Some(n) = app.layer(layer).and_then(|l| l.fx.len().checked_sub(1)) else { return }; // a null object takes no effects
            keys(app, layer, PropRef::Fx(n as u16, 2), &[(0.0, v1(0.0)), (0.5, v1(2.0)), (1.2, v1(0.0))], true);
        }
        _ => {}
    }
    app.expanded.insert((layer, 0));
    app.status = format!("Applied “{}”.", PRESETS[i].0);
    app.frame_dirty = true;
}
