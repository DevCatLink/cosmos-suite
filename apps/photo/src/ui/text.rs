//! Text tool and Text panel, and the box with handles that moves, resizes and turns the selected
//! text or placed image.

use egui::{Color32, CursorIcon, Painter, Pos2, RichText, Stroke, Ui, vec2};

use super::canvas::ViewGeo;
use super::*;
use crate::app::{App, TYPING_PAUSE};
use crate::doc::*;
use crate::render::Engine;

const REACH: f32 = 24.0;
const STALK: f32 = 30.0;

type V = (f64, f64);

/// The box of a movable layer in source pixels.
#[derive(Clone, Copy)]
struct Placed { center: V, half: V, angle: f64 }

impl Placed {
    /// Local coordinates (origin in the centre) -> source pixels.
    fn at(&self, x: f64, y: f64) -> V { let (s, c) = self.angle.sin_cos(); (self.center.0 + c * x - s * y, self.center.1 + s * x + c * y) }
    fn contains(&self, p: V) -> bool {
        let (s, c) = self.angle.sin_cos();
        let d = (p.0 - self.center.0, p.1 - self.center.1);
        (c * d.0 + s * d.1).abs() <= self.half.0 && (-s * d.0 + c * d.1).abs() <= self.half.1
    }
}

fn placed(app: &App, engine: &mut Engine, id: u32) -> Option<Placed> {
    let l = app.doc.layer(id)?;
    let (center, half, angle) = match &l.kind {
        LayerKind::Text(t) => {
            let (w, h) = engine.text_size(id, t);
            // an empty text still needs a box to be found again
            let (w, h) = if w > 0.0 { (w, h) } else { (t.size * 2.0, t.size) };
            (t.center, (w as f64 * 0.5, h as f64 * 0.5), t.angle)
        }
        LayerKind::Image { path, center, width, angle } => {
            let (iw, ih) = engine.image_size(path)?;
            (*center, (*width as f64 * 0.5, *width as f64 * 0.5 * ih as f64 / iw.max(1) as f64), *angle)
        }
        _ => return None,
    };
    Some(Placed { center: (center[0] as f64, center[1] as f64), half, angle: angle as f64 })
}

#[derive(Clone, Copy, PartialEq)]
enum Grab { Move, Size, Turn }

#[derive(Clone)]
struct Drag { grab: Grab, layer: u32, start: V, from: Placed, kind: LayerKind }

/// Side of the box that is up on the screen (-1 or 1 in local y): the rotation handle goes there.
fn up(b: &Placed, geo: &ViewGeo, ppp: f32) -> f64 { if geo.to_screen(b.at(0.0, 1.0), ppp).y > geo.to_screen(b.at(0.0, -1.0), ppp).y { -1.0 } else { 1.0 } }

fn corners(b: &Placed, geo: &ViewGeo, ppp: f32) -> [Pos2; 4] { [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| geo.to_screen(b.at(x * b.half.0, y * b.half.1), ppp)) }

fn turn_handle(b: &Placed, geo: &ViewGeo, ppp: f32) -> Pos2 { geo.to_screen(b.at(0.0, up(b, geo, ppp) * (b.half.1 + STALK as f64 * geo.s_per_point(ppp))), ppp) }

fn hit(b: &Placed, geo: &ViewGeo, ppp: f32, p: Pos2) -> Option<Grab> {
    // small boxes: the inside still moves
    if corners(b, geo, ppp).iter().any(|c| c.distance(p) < REACH * 0.6) { return Some(Grab::Size); }
    if b.contains(geo.to_s(p, ppp)) { return Some(Grab::Move); }
    if corners(b, geo, ppp).iter().any(|c| c.distance(p) < REACH) { return Some(Grab::Size); }
    (turn_handle(b, geo, ppp).distance(p) < REACH).then_some(Grab::Turn)
}

/// Move / resize / turn the selected text or image. False when the pointer isn't on it.
pub fn transform(ui: &mut Ui, app: &mut App, engine: &mut Engine, resp: &egui::Response, geo: &ViewGeo) -> bool {
    let id = ui.scope_id().with("placed_drag");
    let ppp = app.ppp;
    let sel = app.sel_layer.and_then(|l| placed(app, engine, l).map(|b| (l, b)));
    if let (Some((_, b)), Some(p)) = (&sel, resp.hover_pos()) {
        match hit(b, geo, ppp, p) {
            Some(Grab::Move) => ui.ctx().set_cursor_icon(CursorIcon::Move),
            Some(Grab::Size) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            Some(Grab::Turn) => ui.ctx().set_cursor_icon(CursorIcon::Alias),
            None => {}
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if let (Some((layer, b)), Some(p)) = (sel, ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())) {
            if let (Some(grab), Some(l)) = (hit(&b, geo, ppp, p), app.doc.layer(layer)) {
                let kind = l.kind.clone();
                ui.data_mut(|d| d.insert_temp(id, Drag { grab, layer, start: geo.to_s(p, ppp), from: b, kind }));
            }
        }
    }
    let Some(dr) = ui.data(|d| d.get_temp::<Drag>(id)) else { return false };
    if resp.dragged() || resp.drag_stopped() {
        app.interacting = resp.dragged();
        if let Some(p) = resp.interact_pointer_pos() {
            let s = geo.to_s(p, ppp);
            let c = dr.from.center;
            let (r0, r1) = ((dr.start.0 - c.0, dr.start.1 - c.1), (s.0 - c.0, s.1 - c.1));
            let k = (r1.0.hypot(r1.1) / r0.0.hypot(r0.1).max(1e-6)) as f32;
            let mut turn = r1.1.atan2(r1.0) - r0.1.atan2(r0.0);
            if ui.input(|i| i.modifiers.shift) { let step = std::f64::consts::PI / 12.0; turn = ((dr.from.angle + turn) / step).round() * step - dr.from.angle; }
            let mut kind = dr.kind.clone();
            let longest = app.photo_size.0.max(app.photo_size.1) as f32;
            let (center, size, angle) = match &mut kind {
                LayerKind::Text(t) => (&mut t.center, &mut t.size, &mut t.angle),
                LayerKind::Image { center, width, angle, .. } => (center, width, angle),
                _ => return true,
            };
            match dr.grab {
                Grab::Move => *center = [center[0] + (s.0 - dr.start.0) as f32, center[1] + (s.1 - dr.start.1) as f32],
                Grab::Size => *size = (*size * k).clamp(2.0, longest * 2.0),
                Grab::Turn => *angle = (*angle + turn as f32 + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI,
            }
            if let Some(l) = app.doc.layer_mut(dr.layer) {
                if l.kind != kind { l.kind = kind; app.changed(if dr.grab == Grab::Move { "Move layer" } else { "Transform layer" }); }
            }
        }
    }
    if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) { ui.data_mut(|d| d.remove::<Drag>(id)); }
    true
}

/// Text tool: tap a text to select it, tap elsewhere for a new one.
pub fn tool(ui: &mut Ui, app: &mut App, engine: &mut Engine, resp: &egui::Response, geo: &ViewGeo) {
    let ppp = app.ppp;
    if resp.hovered() { ui.ctx().set_cursor_icon(CursorIcon::Text); }
    let under = |app: &App, engine: &mut Engine, p: Pos2| {
        let ids: Vec<u32> = app.doc.layers.iter().rev().filter(|l| l.visible && matches!(l.kind, LayerKind::Text(_))).map(|l| l.id).collect();
        ids.into_iter().find(|id| placed(app, engine, *id).is_some_and(|b| b.contains(geo.to_s(p, ppp))))
    };
    if resp.clicked() {
        let Some(p) = resp.interact_pointer_pos() else { return };
        if let Some(id) = under(app, engine, p) {
            app.sel_layer = Some(id);
            app.edit_mask = false;
            app.right_tab = crate::app::RightTab::Develop;
            app.focus_text = true;
        } else if let Some((id, _)) = app.text_layer().filter(|(_, t)| t.text.is_empty()) {
            // still empty: it moves here instead of leaving an empty layer behind
            let s = geo.to_s(p, ppp);
            if let Some(Layer { kind: LayerKind::Text(t), .. }) = app.doc.layer_mut(id) { t.center = [s.0 as f32, s.1 as f32]; }
            app.focus_text = true;
            app.changed("Move layer");
        } else {
            let s = geo.to_s(p, ppp);
            if s.0 < 0.0 || s.1 < 0.0 || s.0 > app.photo_size.0 as f64 || s.1 > app.photo_size.1 as f64 { return; }
            // upright on the screen, also when the photo is turned or mirrored
            let m = geo.s_from_o;
            let angle = if m.mirrored() { (-m.d).atan2(-m.a) } else { m.d.atan2(m.a) };
            app.add_text_layer([s.0 as f32, s.1 as f32], angle as f32);
        }
        return;
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        // drag a text that isn't selected yet
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let on_selected = app.sel_layer.and_then(|l| placed(app, engine, l)).is_some_and(|b| hit(&b, geo, ppp, p).is_some());
            if !on_selected { if let Some(id) = under(app, engine, p) { app.sel_layer = Some(id); app.edit_mask = false; } }
        }
    }
    transform(ui, app, engine, resp, geo);
}

pub fn overlay(p: &Painter, app: &App, engine: &mut Engine, geo: &ViewGeo) {
    let ppp = app.ppp;
    let Some(b) = app.sel_layer.and_then(|id| placed(app, engine, id)) else { return };
    let c = corners(&b, geo, ppp);
    let turn = turn_handle(&b, geo, ppp);
    let foot = geo.to_screen(b.at(0.0, up(&b, geo, ppp) * b.half.1), ppp);
    let dark = Color32::from_black_alpha(120);
    p.add(egui::Shape::closed_line(c.to_vec(), Stroke::new(2.75, dark)));
    p.add(egui::Shape::closed_line(c.to_vec(), Stroke::new(1.25, Color32::WHITE)));
    p.line_segment([foot, turn], Stroke::new(2.75, dark));
    p.line_segment([foot, turn], Stroke::new(1.25, Color32::WHITE));
    for q in c { p.circle_filled(q, 7.5, dark); p.circle_filled(q, 6.0, Color32::WHITE); }
    p.circle_filled(turn, 7.5, dark);
    p.circle_filled(turn, 6.0, accent());
}

/// The Text card on the right, in place of Develop while a text layer is selected.
pub fn panel(ui: &mut Ui, app: &mut App) {
    let Some((id, t)) = app.text_layer() else { return };
    let mut t = t.clone();
    let mut label = None;
    let mut typed = false;
    if ui.link(RichText::new("Back to the photo").size(12.5)).clicked() { app.sel_layer = None; return; }
    ui.add_space(4.0);
    let r = ui.add(egui::TextEdit::multiline(&mut t.text).hint_text("Type your text").desired_rows(3).desired_width(f32::INFINITY).id(egui::Id::unique("layer_text")));
    if std::mem::take(&mut app.focus_text) { r.request_focus(); }
    if r.changed() { label = Some("Text"); typed = true; }
    ui.add_space(8.0);

    let fonts = app.fonts.get_or_insert_with(crate::text::families);
    let filter_id = ui.scope_id().with("font_filter");
    let mut filter: String = ui.data(|d| d.get_temp(filter_id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Font").size(13.0));
        let b = ui.add(egui::Button::new(RichText::new(format!("{}  {}", t.font, ic::DOWN)).size(13.0)).fill(bg(3)).corner_radius(255).min_size(vec2(0.0, 32.0)).truncate());
        egui::Popup::menu(&b).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(260.0);
            ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Search fonts").desired_width(f32::INFINITY));
            let want = filter.to_lowercase();
            let hits: Vec<&String> = fonts.iter().filter(|f| want.is_empty() || f.to_lowercase().contains(&want)).collect();
            if hits.is_empty() { ui.label(RichText::new("No font with that name").color(MUTED)); }
            // only the visible rows are laid out: some PCs have hundreds of fonts
            egui::ScrollArea::vertical().id_salt("fonts").max_height(320.0).show_rows(ui, 32.0, hits.len(), |ui, rows| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    for f in &hits[rows] {
                        if ui.add(egui::Button::selectable(t.font == **f, f.as_str()).min_size(vec2(0.0, 32.0))).clicked() { t.font = (*f).clone(); label = Some("Font"); ui.close(); }
                    }
                });
            });
        });
    });
    ui.data_mut(|d| d.insert_temp(filter_id, filter));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        if chip(ui, "Bold", t.bold).clicked() { t.bold = !t.bold; label = Some("Bold"); }
        if chip(ui, "Italic", t.italic).clicked() { t.italic = !t.italic; label = Some("Italic"); }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (a, n) in [(TextAlign::Left, "Left"), (TextAlign::Center, "Centre"), (TextAlign::Right, "Right")] {
            if chip(ui, n, t.align == a).clicked() { t.align = a; label = Some("Align text"); }
        }
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Colour").size(13.0));
        if ui.color_edit_button_rgb(&mut t.color).changed() { label = Some("Text colour"); }
        for c in [[1.0; 3], [0.0; 3]] {
            let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), egui::Sense::click());
            ui.painter().circle(r.center(), 11.0, Color32::from_gray((c[0] * 255.0) as u8), Stroke::new(1.5, if t.color == c { accent() } else { line() }));
            if resp.on_hover_text(if c[0] > 0.5 { "White" } else { "Black" }).clicked() { t.color = c; label = Some("Text colour"); }
        }
    });
    ui.add_space(4.0);
    // the size as a share of the photo: the same number looks the same on every photo
    let side = app.photo_size.0.min(app.photo_size.1).max(1) as f32;
    let mut rel = (t.size / side).sqrt();
    if slider(ui, "Size", &mut rel, 0.05..=1.4, 0.08f32.sqrt(), Unit::Square) { t.size = rel * rel * side; label = Some("Text size"); }
    if slider(ui, "Letter spacing", &mut t.spacing, -0.1..=0.6, 0.0, Unit::Signed) { label = Some("Letter spacing"); }
    let mut deg = t.angle.to_degrees();
    if slider(ui, "Rotation", &mut deg, -180.0..=180.0, 0.0, Unit::Plain(1.0, "°", 0)) { t.angle = deg.to_radians(); label = Some("Rotate text"); }

    let Some(what) = label else { return };
    if let Some(l) = app.doc.layer_mut(id) {
        // the layer is called what it says, unless it was given a name
        let auto = |s: &str| { let n: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(28).collect(); if n.is_empty() { "Text".to_string() } else { n } };
        if let LayerKind::Text(old) = &l.kind { if l.name == auto(&old.text) { l.name = auto(&t.text); } }
        l.kind = LayerKind::Text(t);
    }
    app.changed(what);
    if typed {
        app.typing = Some(std::time::Instant::now());
        ui.ctx().request_repaint_after(TYPING_PAUSE + std::time::Duration::from_millis(50));
    }
}
