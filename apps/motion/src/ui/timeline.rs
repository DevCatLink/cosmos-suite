//! Timeline: layer bars, property twirl-downs, keyframe diamonds (drag, box-select, right-click
//! interpolation), work area, RAM-preview cache bar, playhead, snapping and the graph editor.

use std::collections::HashSet;

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::effects::DragItem;
use super::widgets::*;
use super::*;
use crate::app::{App, KeySel, Ram};
use crate::model::*;

const LEFT_W: f32 = 380.0;
const LAYER_H: f32 = 34.0;
const ROW_H: f32 = 30.0;
const RULER_H: f32 = 34.0;

/// Group ids inside a layer's twirl-down.
pub const G_LAYER: u32 = 0;
const G_CONTENT: u32 = 1;
pub const G_ANIM: u32 = 2;
const G_MASKS: u32 = 3;
const G_FX: u32 = 4;
const G_TRANSFORM: u32 = 5;
const G_MASK0: u32 = 100;
const G_FX0: u32 = 1000;

enum Row { Layer(u64), Group { layer: u64, gid: u32, title: String, depth: u8 }, Prop { layer: u64, prop: PropRef, depth: u8 } }

#[derive(Clone)]
enum Drag {
    Scrub,
    Work(u8),
    Bar { mode: u8, orig: Vec<(u64, f64, f64, f64)>, x0: f32 },
    Keys { x0: f32, orig: Vec<(KeySel, f64)>, anchor_t: f64 },
    Box { start: Pos2 },
}

fn drag_id() -> egui::Id { egui::Id::unique("tl_drag") }
fn get_drag(ctx: &egui::Context) -> Option<Drag> { ctx.data(|m| m.get_temp::<Option<Drag>>(drag_id())).flatten() }
fn set_drag(ctx: &egui::Context, d: Option<Drag>) { ctx.data_mut(|m| m.insert_temp(drag_id(), d)); }

/// Shared time ↔ x mapping for the right-hand area.
#[derive(Clone, Copy)]
pub struct TimeMap { pub left: f32, pub right: f32, pub t0: f64, pub pps: f32 }
impl TimeMap {
    pub fn x(&self, t: f64) -> f32 { self.left + ((t - self.t0) as f32) * self.pps }
    pub fn t(&self, x: f32) -> f64 { self.t0 + ((x - self.left) / self.pps) as f64 }
}

/// Hit targets collected while drawing the rows.
#[derive(Default)]
struct Hits { diamonds: Vec<(Pos2, KeySel)>, layer_rows: Vec<Rect> }

pub fn ui(ui: &mut Ui, app: &mut App) {
    header(ui, app);
    ui.add_space(4.0);
    let full = ui.available_rect_before_wrap();
    let tm = TimeMap { left: full.left() + LEFT_W + 8.0, right: full.right() - 6.0, t0: app.tl.scroll_t, pps: app.tl.px_per_sec };
    let (ruler_rect, ruler) = ui.allocate_exact_size(vec2(full.width(), RULER_H), Sense::click_and_drag());
    let ruler_right = Rect::from_min_max(pos2(tm.left, ruler_rect.top()), pos2(tm.right, ruler_rect.bottom()));
    draw_ruler(ui, app, &tm, ruler_right);
    ruler_input(ui, app, &tm, ruler_right, &ruler);
    ruler_left(ui, app, Rect::from_min_max(ruler_rect.min, pos2(tm.left - 8.0, ruler_rect.bottom())));

    let rows = build_rows(app);
    let body_top = ui.cursor().top();
    let mut hits = Hits::default();
    let graph = app.tl.graph;
    // drags in the rows select and move keys, so scrolling is by wheel / scrollbar / two fingers
    egui::ScrollArea::vertical().id_salt("tl_rows").auto_shrink([false, false]).scroll_source(egui::containers::scroll_area::ScrollSource { drag: egui::containers::scroll_area::DragScroll::Never, ..Default::default() }).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for row in &rows { row_ui(ui, app, row, &tm, &mut hits, graph); }
        let rest = ui.available_size_before_wrap();
        let (r, resp) = ui.allocate_exact_size(vec2(rest.x, rest.y.max(60.0)), Sense::click());
        if app.comp().layers.is_empty() {
            // calm empty state, centred in the whole timeline (not just the time area)
            let c = pos2(full.center().x, r.top() + (r.height().min(160.0)) * 0.5);
            ui.painter().text(c + vec2(0.0, -12.0), egui::Align2::CENTER_CENTER, "No layers yet", egui::FontId::new(16.0, egui::FontFamily::Name("bold".into())), TEXT);
            ui.painter().text(c + vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, "Add one with + Layer, a tool in the top bar, or drag footage here", egui::FontId::proportional(13.5), MUTED);
        }
        empty_input(ui, app, &tm, &resp, r);
    });
    let body = Rect::from_min_max(pos2(tm.left, body_top), pos2(tm.right, full.bottom()));
    if graph { super::graph::ui(ui, app, &tm, body); } else { keys_input(ui, app, &tm, body, &hits); }
    // playhead across everything
    let x = tm.x(app.time);
    if x >= tm.left && x <= tm.right {
        let p = ui.painter_at(Rect::from_min_max(pos2(tm.left - 8.0, ruler_rect.top()), pos2(tm.right + 8.0, full.bottom())));
        p.line_segment([pos2(x, ruler_rect.top() + 4.0), pos2(x, full.bottom())], Stroke::new(1.5, PLAYHEAD));
        p.add(egui::Shape::convex_polygon(vec![pos2(x - 6.0, ruler_rect.top() + 2.0), pos2(x + 6.0, ruler_rect.top() + 2.0), pos2(x, ruler_rect.top() + 10.0)], PLAYHEAD, Stroke::NONE));
    }
    // Ctrl+wheel / pinch zooms time, Shift+wheel or horizontal wheel scrolls time
    let area = Rect::from_min_max(pos2(tm.left, ruler_rect.top()), pos2(tm.right, full.bottom()));
    if ui.rect_contains_pointer(area) {
        let (zoom, scroll, shift) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta, i.modifiers.shift));
        let px = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x).unwrap_or(tm.left);
        if zoom != 1.0 {
            let t_at = tm.t(px);
            app.tl.px_per_sec = (app.tl.px_per_sec * zoom).clamp(4.0, 4000.0);
            app.tl.scroll_t = t_at - ((px - tm.left) / app.tl.px_per_sec) as f64;
        }
        let dx = if shift { scroll.y } else { scroll.x };
        if dx != 0.0 { app.tl.scroll_t -= (dx / app.tl.px_per_sec) as f64; }
    }
    let dur = app.comp().duration;
    app.tl.scroll_t = app.tl.scroll_t.clamp(-0.5, dur.max(0.5));
}

fn header(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        let c = app.comp();
        let (fps, dur) = (c.fps, c.duration);
        // one time readout: timecode (or frames); click switches, drag left/right scrubs (AE hot text)
        let frame = (app.time * fps).round() as i64;
        let last = ((dur * fps) as i64 - 1).max(0);
        let text = if app.tl.show_frames { format!("{frame}") } else { crate::app::timecode(app.time, fps) };
        let r = ui.add(egui::Label::new(bold(text, 18.0).color(accent_text())).sense(Sense::click_and_drag()).selectable(false))
            .on_hover_text(if app.tl.show_frames { format!("{} · click for timecode · drag to scrub", crate::app::timecode(app.time, fps)) } else { format!("Frame {frame} · click for frame numbers · drag to scrub") });
        if r.hovered() || r.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
        if r.clicked() { app.tl.show_frames = !app.tl.show_frames; }
        if r.dragged() {
            let id = r.id.with("acc");
            let acc: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0) + r.drag_delta().x;
            let step = (acc / 6.0).trunc(); // one frame per 6 px
            ui.data_mut(|d| d.insert_temp(id, acc - step * 6.0));
            if step != 0.0 { app.stop(); app.seek((frame + step as i64).clamp(0, last) as f64 / fps); }
        }
        ui.add_space(8.0);
        if icon(ui, ic::PREV, "Previous keyframe (J)").clicked() { app.jump_key(false); }
        let playing = app.playing || app.ram != Ram::Off;
        if icon(ui, if playing { ic::PAUSE } else { ic::PLAY }, "Play / stop (Space)").clicked() { app.toggle_play(); }
        if icon(ui, ic::NEXT, "Next keyframe (K)").clicked() { app.jump_key(true); }
        ui.add_space(6.0);
        let add = cmd(ui, RichText::new(format!("{}  Layer", ic::ADD)).size(14.0)).on_hover_text("New layer");
        egui::Popup::menu(&add).show(|ui| {
            ui.set_min_width(240.0);
            if menu_item(ui, "Text", "").clicked() { let c = app.comp(); let p = [c.w as f32 * 0.5, c.h as f32 * 0.5]; app.new_text(Some(p), "Your title"); ui.close(); }
            if menu_item(ui, "Shape", "").clicked() {
                let c = app.comp();
                let (w, h) = (c.w as f32, c.h as f32);
                let k = app.shape_kind;
                app.new_shape(k, [w * 0.35, h * 0.3, w * 0.65, h * 0.7]);
                ui.close();
            }
            if menu_item(ui, "Solid…", "Ctrl+Y").clicked() { shortcuts::run("new_solid", app); ui.close(); }
            if menu_item(ui, "Null object", "").clicked() { app.new_null(); ui.close(); }
            if menu_item(ui, "Adjustment layer", "").clicked() { app.new_adjustment(); ui.close(); }
            ui.separator();
            if menu_item(ui, "Pre-compose selected", "Ctrl+Shift+C").clicked() { app.precompose(); ui.close(); }
            if menu_item(ui, "Duplicate", "Ctrl+D").clicked() { app.duplicate(); ui.close(); }
            if menu_item(ui, "Split at playhead", "Ctrl+Shift+D").clicked() { app.split(); ui.close(); }
        });
        if chip(ui, "Graph editor", app.tl.graph).on_hover_text("Shift+F3").clicked() { app.tl.graph = !app.tl.graph; }
        if app.tl.graph { if let Some(i) = segmented(ui, &["Value", "Speed"], app.tl.speed_graph as usize) { app.tl.speed_graph = i == 1; } }
        if chip(ui, "Snap", app.tl.snapping).on_hover_text("Snap keys and layers to the playhead, keyframes and layer ends").clicked() { app.tl.snapping = !app.tl.snapping; }
        let blur = app.comp().motion_blur;
        if chip(ui, "Motion blur", blur).on_hover_text("Blur moving layers that have their M switch on. The shutter angle is in the composition settings (Ctrl+K)").clicked() { app.comp_mut().motion_blur = !blur; app.frame_dirty = true; }
        if !app.keysel.is_empty() {
            ui.add_space(6.0);
            if cmd(ui, "Easy ease").on_hover_text("F9").clicked() { app.ease(true, true); }
            if cmd(ui, "Linear").clicked() { app.set_interp(Interp::Linear); }
            if cmd(ui, "Hold").on_hover_text("Ctrl+Alt+H").clicked() { app.set_interp(Interp::Hold); }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon(ui, ic::FIT, "Show the whole composition").clicked() {
                let w = (ui.max_rect().width() - LEFT_W - 20.0).max(100.0);
                app.tl.px_per_sec = (w / dur.max(0.1) as f32).clamp(4.0, 4000.0);
                app.tl.scroll_t = 0.0;
            }
            let mut z = app.tl.px_per_sec.ln();
            ui.spacing_mut().slider_width = 110.0;
            if ui.add(egui::Slider::new(&mut z, 4f32.ln()..=4000f32.ln()).show_value(false)).on_hover_text("Timeline zoom (Ctrl+wheel, pinch, = and -)").changed() { app.tl.px_per_sec = z.exp(); }
        });
    });
}

fn nice_step(pps: f32, fps: f64) -> f64 {
    let frame = 1.0 / fps;
    for s in [frame, frame * 2.0, frame * 5.0, frame * 10.0, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0] {
        if s as f32 * pps >= 80.0 { return s; }
    }
    600.0
}

fn draw_ruler(ui: &Ui, app: &App, tm: &TimeMap, r: Rect) {
    let p = ui.painter_at(r.expand2(vec2(8.0, 0.0)));
    let c = app.comp();
    p.rect_filled(r, 8.0, bg(3));
    // work area
    let (w0, w1) = (tm.x(c.work[0]).max(r.left()), tm.x(c.work[1]).min(r.right()));
    if w1 > w0 {
        let wr = Rect::from_min_max(pos2(w0, r.bottom() - 10.0), pos2(w1, r.bottom() - 2.0));
        p.rect_filled(wr, 4.0, accent().gamma_multiply(0.35));
        for x in [tm.x(c.work[0]), tm.x(c.work[1])] {
            if x >= r.left() && x <= r.right() { p.rect_filled(Rect::from_center_size(pos2(x, wr.center().y), vec2(6.0, 14.0)), 3.0, accent()); }
        }
    }
    // RAM preview cache (green, like AE)
    if !app.cached.is_empty() {
        let fd = c.frame();
        let green = Color32::from_rgb(80, 200, 120);
        for f in &app.cached {
            let t = *f as f64 * fd;
            let (a, b) = (tm.x(t), tm.x(t + fd));
            if b < r.left() || a > r.right() { continue; }
            p.rect_filled(Rect::from_min_max(pos2(a.max(r.left()), r.top() + 1.0), pos2(b.min(r.right()) + 0.5, r.top() + 4.0)), 0.0, green);
        }
    }
    let step = nice_step(tm.pps, c.fps);
    let mut t = (tm.t0 / step).floor() * step;
    let end = tm.t(r.right());
    while t <= end {
        if t >= -1e-9 && t <= c.duration + 1e-9 {
            let x = tm.x(t);
            p.line_segment([pos2(x, r.top() + 16.0), pos2(x, r.top() + 22.0)], Stroke::new(1.0, MUTED));
            let label = if step < 0.5 { format!("{}f", (t * c.fps).round() as i64) } else { format!("{}s", (t * 10.0).round() / 10.0) };
            p.text(pos2(x + 3.0, r.top() + 5.0), egui::Align2::LEFT_TOP, label, egui::FontId::proportional(10.5), MUTED);
        }
        t += step;
    }
    let xe = tm.x(c.duration);
    if xe < r.right() { p.rect_filled(Rect::from_min_max(pos2(xe.max(r.left()), r.top()), r.max), 0.0, Color32::from_black_alpha(140)); }
}

fn ruler_left(ui: &mut Ui, app: &mut App, r: Rect) {
    let p = ui.painter_at(r);
    let n = app.comp().layers.len();
    let info = if app.sel.is_empty() { format!("{n} layer{}", if n == 1 { "" } else { "s" }) } else { format!("{} of {n} selected", app.sel.len()) };
    p.text(pos2(r.left() + 6.0, r.center().y), egui::Align2::LEFT_CENTER, info, egui::FontId::proportional(12.0), MUTED);
}

fn ruler_input(ui: &Ui, app: &mut App, tm: &TimeMap, r: Rect, resp: &egui::Response) {
    let Some(pos) = resp.interact_pointer_pos() else { return };
    if pos.x < r.left() - 8.0 { return; }
    if resp.drag_started() || resp.clicked() {
        let c = app.comp();
        let on_work = |t: f64| (tm.x(t) - pos.x).abs() < 12.0 && pos.y > r.bottom() - 16.0;
        let d = if on_work(c.work[0]) { Drag::Work(0) } else if on_work(c.work[1]) { Drag::Work(1) } else { Drag::Scrub };
        set_drag(ui.ctx(), Some(d));
    }
    // a move and the release can arrive in one frame: `drag_stopped` then brings the last bit of the drag
    if resp.dragged() || resp.clicked() || resp.drag_stopped() {
        let t = tm.t(pos.x).max(0.0);
        match get_drag(ui.ctx()) {
            Some(Drag::Work(i)) => {
                let c = app.comp_mut();
                let t = c.snap(t).min(c.duration);
                if i == 0 { c.work[0] = t.min(c.work[1] - c.frame()).max(0.0); } else { c.work[1] = t.max(c.work[0] + c.frame()); }
            }
            _ => { app.stop(); app.scrubbing = resp.dragged(); app.seek(t); }
        }
    }
    if resp.drag_stopped() || resp.clicked() { set_drag(ui.ctx(), None); }
}

fn build_rows(app: &App) -> Vec<Row> {
    let mut rows = Vec::new();
    for l in &app.comp().layers {
        rows.push(Row::Layer(l.id));
        if !app.expanded.contains(&(l.id, G_LAYER)) { continue; }
        if let Some(rv) = app.reveal.get(&l.id) {
            for r in rv { if l.prop(*r).is_some() { rows.push(Row::Prop { layer: l.id, prop: *r, depth: 1 }); } }
            continue;
        }
        let group = |rows: &mut Vec<Row>, gid: u32, title: String, depth: u8, props: Vec<PropRef>| {
            rows.push(Row::Group { layer: l.id, gid, title, depth });
            if app.expanded.contains(&(l.id, gid)) { for p in props { rows.push(Row::Prop { layer: l.id, prop: p, depth: depth + 1 }); } }
        };
        let content = l.content_props();
        let sound = matches!(l.kind, LayerKind::Footage { .. } | LayerKind::Precomp { .. });
        if !content.is_empty() && (!sound || crate::sound::has_sound(&app.proj, &app.media, l)) {
            let t = match l.kind { LayerKind::Text(_) => "Text", LayerKind::Shape(_) => "Contents", _ if sound => "Sound", _ => "Source" };
            group(&mut rows, G_CONTENT, t.into(), 1, content);
        }
        if !l.anim_props().is_empty() { group(&mut rows, G_ANIM, "Character animator".into(), 1, l.anim_props()); }
        if !l.masks.is_empty() {
            rows.push(Row::Group { layer: l.id, gid: G_MASKS, title: "Masks".into(), depth: 1 });
            if app.expanded.contains(&(l.id, G_MASKS)) {
                for (i, mk) in l.masks.iter().enumerate() {
                    group(&mut rows, G_MASK0 + i as u32, mk.name.clone(), 2, (0..3).map(|j| PropRef::Mask(i as u16, j)).collect());
                }
            }
        }
        if !l.fx.is_empty() {
            rows.push(Row::Group { layer: l.id, gid: G_FX, title: "Effects".into(), depth: 1 });
            if app.expanded.contains(&(l.id, G_FX)) {
                for (i, e) in l.fx.iter().enumerate() {
                    group(&mut rows, G_FX0 + i as u32, e.kind.name().into(), 2, (0..e.p.len()).map(|j| PropRef::Fx(i as u16, j as u8)).collect());
                }
            }
        }
        group(&mut rows, G_TRANSFORM, "Transform".into(), 1, TRANSFORM_PROPS.to_vec());
    }
    rows
}

fn twirl(ui: &mut Ui, open: bool) -> bool {
    ui.add(egui::Button::new(RichText::new(if open { ic::DOWN } else { ic::RIGHT }).size(10.0).color(SUBTLE)).frame(false).min_size(vec2(24.0, 24.0))).clicked()
}

fn row_ui(ui: &mut Ui, app: &mut App, row: &Row, tm: &TimeMap, hits: &mut Hits, graph: bool) {
    let h = if matches!(row, Row::Layer(_)) { LAYER_H } else { ROW_H };
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let left = Rect::from_min_max(rect.min, pos2(tm.left - 8.0, rect.bottom()));
    let right = Rect::from_min_max(pos2(tm.left, rect.top()), pos2(tm.right, rect.bottom()));
    let layer_id = match row { Row::Layer(id) => *id, Row::Group { layer, .. } => *layer, Row::Prop { layer, .. } => *layer };
    let selected = app.sel.contains(&layer_id);
    if matches!(row, Row::Layer(_)) {
        ui.painter().rect_filled(rect.shrink2(vec2(0.0, 2.0)), 10.0, if selected { accent_bg().gamma_multiply(0.9) } else { bg(3).gamma_multiply(0.6) });
        hits.layer_rows.push(right);
    }
    if !ui.is_rect_visible(rect) { return; }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 4.0;
    match row {
        Row::Layer(id) => layer_left(&mut child, app, *id),
        Row::Group { layer, gid, title, depth } => {
            child.add_space(18.0 * *depth as f32);
            let open = app.expanded.contains(&(*layer, *gid));
            if twirl(&mut child, open) { toggle(app, *layer, *gid); }
            child.label(RichText::new(title).size(13.0).color(SUBTLE));
            group_extras(&mut child, app, *layer, *gid);
        }
        Row::Prop { layer, prop, depth } => {
            child.add_space(18.0 * *depth as f32 + 6.0);
            let name_w = (LEFT_W - 18.0 * *depth as f32 - 236.0).max(64.0);
            prop_row(&mut child, app, *layer, *prop, name_w);
        }
    }
    // drop effects / presets / transitions / footage on a layer row
    if ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.any_released()) {
        if let Some(payload) = egui::DragAndDrop::take_payload::<DragItem>(ui.ctx()) {
            match (*payload).clone() {
                DragItem::Effect(k) => super::effects::add_effect(app, layer_id, k),
                DragItem::Preset(i) => super::effects::apply_preset(app, layer_id, i),
                DragItem::Transition(n) => { if let Some(l) = app.layer_mut(layer_id) { l.transition = Some(Transition { name: n, dur: 1.0 }); } }
                DragItem::Footage(f) => { app.sel = vec![layer_id]; app.add_footage_layer(f); }
                DragItem::Comp(c) => { app.sel = vec![layer_id]; app.add_precomp_layer(c); }
            }
            app.frame_dirty = true;
        }
    }
    if graph && !matches!(row, Row::Layer(_)) { return; }
    let p = ui.painter_at(right);
    let Some(l) = app.layer(layer_id) else { return };
    match row {
        Row::Layer(_) => {
            let (x0, x1) = (tm.x(l.in_pt), tm.x(l.out_pt));
            let bar = Rect::from_min_max(pos2(x0, right.top() + 5.0), pos2(x1, right.bottom() - 5.0));
            let col = LABELS[l.label as usize % LABELS.len()];
            p.rect_filled(bar, 8.0, if l.visible { col } else { col.gamma_multiply(0.35) });
            if selected { p.rect_stroke(bar, 8.0, Stroke::new(1.5, accent_text()), egui::StrokeKind::Inside); }
            if let Some(tr) = &l.transition {
                let w = (tr.dur * tm.pps).min(bar.width());
                p.rect_filled(Rect::from_min_size(bar.min, vec2(w, bar.height())), 8.0, Color32::from_white_alpha(40));
            }
            p.text(pos2(x0.max(right.left()) + 8.0, bar.center().y), egui::Align2::LEFT_CENTER, &l.name, egui::FontId::proportional(12.0), Color32::from_white_alpha(220));
            if !app.expanded.contains(&(l.id, G_LAYER)) {
                for r in l.all_props() {
                    if let Some(pr) = l.prop(r) {
                        for k in &pr.keys { p.circle_filled(pos2(tm.x(l.start + k.t), bar.bottom() - 4.0), 2.0, KEY.gamma_multiply(0.8)); }
                    }
                }
            }
            bar_input(ui, app, tm, layer_id, bar, right);
        }
        Row::Prop { prop, .. } => {
            let Some(pr) = l.prop(*prop) else { return };
            if pr.keys.len() > 1 {
                let (a, b) = (tm.x(l.start + pr.keys[0].t), tm.x(l.start + pr.keys[pr.keys.len() - 1].t));
                p.line_segment([pos2(a, right.center().y), pos2(b, right.center().y)], Stroke::new(1.0, Color32::from_white_alpha(18)));
            }
            for k in &pr.keys {
                let c = pos2(tm.x(l.start + k.t), right.center().y);
                if c.x < right.left() - 8.0 || c.x > right.right() + 8.0 { continue; }
                let ks = KeySel { layer: layer_id, prop: *prop, key: k.id };
                diamond(&p, c, 6.5, k, app.keysel.contains(&ks));
                hits.diamonds.push((c, ks));
            }
        }
        Row::Group { .. } => {}
    }
}

fn toggle(app: &mut App, layer: u64, gid: u32) {
    if !app.expanded.remove(&(layer, gid)) { app.expanded.insert((layer, gid)); }
    if gid == G_LAYER { app.reveal.remove(&layer); }
}

fn layer_left(ui: &mut Ui, app: &mut App, id: u64) {
    let Some(idx) = app.comp().index(id) else { return };
    let l = &app.comp().layers[idx];
    let (visible, solo, locked, blur, name, label) = (l.visible, l.solo, l.locked, l.motion_blur, l.name.clone(), l.label);
    let is_matte_src = app.comp().layers.get(idx + 1).is_some_and(|b| b.matte != Matte::None);
    let open = app.expanded.contains(&(id, G_LAYER));
    if twirl(ui, open) { toggle(app, id, G_LAYER); }
    let small = |ui: &mut Ui, s: &str, on: bool, tip: &str| ui.add(egui::Button::new(RichText::new(s).size(12.0).color(if on { TEXT } else { MUTED.gamma_multiply(0.6) })).frame(false).min_size(vec2(26.0, 28.0))).on_hover_text(tip).clicked();
    if small(ui, if visible { ic::EYE } else { ic::HIDDEN }, visible, "Show / hide") { if let Some(l) = app.layer_mut(id) { l.visible = !l.visible; } app.frame_dirty = true; }
    if crate::sound::has_sound(&app.proj, &app.media, &app.comp().layers[idx]) {
        let on = app.comp().layers[idx].audio;
        if small(ui, if on { ic::SOUND } else { ic::MUTED }, on, "Sound on / off (it is also heard when the layer is hidden)") { if let Some(l) = app.layer_mut(id) { l.audio = !l.audio; } }
    } else { ui.add_space(30.0); }
    if small(ui, "S", solo, "Solo: show only soloed layers") { if let Some(l) = app.layer_mut(id) { l.solo = !l.solo; } app.frame_dirty = true; }
    if small(ui, ic::LOCK, locked, "Lock (can't be changed in the viewer)") { if let Some(l) = app.layer_mut(id) { l.locked = !l.locked; } }
    if !matches!(app.comp().layers[idx].kind, LayerKind::Null | LayerKind::Adjustment { .. }) {
        let on = blur && app.comp().motion_blur;
        let col = if on { accent_text() } else if blur { TEXT } else { MUTED.gamma_multiply(0.6) };
        let tip = if blur && !on { "Motion blur (switched off for the composition: see above)" } else { "Motion blur for this layer" };
        if ui.add(egui::Button::new(RichText::new("M").size(12.0).color(col)).frame(false).min_size(vec2(26.0, 28.0))).on_hover_text(tip).clicked() { app.toggle_motion_blur(id); }
    } else { ui.add_space(30.0); }
    let (r, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
    ui.painter().rect_filled(r, 4.0, LABELS[label as usize % LABELS.len()]);
    if resp.on_hover_text("Label colour").clicked() { if let Some(l) = app.layer_mut(id) { l.label = (l.label + 1) % LABELS.len() as u8; } }
    ui.label(RichText::new(format!("{}", idx + 1)).size(12.0).color(MUTED));
    let rename_id = egui::Id::unique("rename");
    if ui.ctx().data(|d| d.get_temp::<u64>(rename_id)) == Some(id) {
        let mut n = name.clone();
        let r = ui.add(egui::TextEdit::singleline(&mut n).desired_width(150.0));
        if r.changed() { if let Some(l) = app.layer_mut(id) { l.name = n; } }
        if r.lost_focus() { ui.ctx().data_mut(|d| d.remove::<u64>(rename_id)); } else { r.request_focus(); }
    } else {
        let txt = RichText::new(&name).size(13.5).color(if is_matte_src { MUTED } else { TEXT });
        let r = ui.add(egui::Label::new(txt).sense(Sense::click()).truncate()).on_hover_text("Click to select · double-click to rename");
        if r.double_clicked() { ui.ctx().data_mut(|d| d.insert_temp(rename_id, id)); }
        else if r.clicked() { select_layer(ui, app, id); }
    }
}

fn select_layer(ui: &Ui, app: &mut App, id: u64) {
    let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
    if ctrl {
        if let Some(p) = app.sel.iter().position(|x| *x == id) { app.sel.remove(p); } else { app.sel.push(id); }
    } else if shift && !app.sel.is_empty() {
        let c = app.comp();
        let (a, b) = (c.index(app.sel[0]).unwrap_or(0), c.index(id).unwrap_or(0));
        app.sel = c.layers[a.min(b)..=a.max(b)].iter().map(|l| l.id).collect();
    } else {
        app.sel = vec![id];
    }
    app.text_edit = None;
}

fn group_extras(ui: &mut Ui, app: &mut App, layer: u64, gid: u32) {
    if (G_MASK0..G_FX0).contains(&gid) {
        let i = (gid - G_MASK0) as usize;
        let Some(mk) = app.layer(layer).and_then(|l| l.masks.get(i)).cloned() else { return };
        let mut mode = mk.mode;
        egui::ComboBox::from_id_salt(("mmode", layer, i)).selected_text(mode.name()).width(90.0).show_ui(ui, |ui| {
            for m in MaskMode::ALL { ui.selectable_value(&mut mode, m, m.name()); }
        });
        let mut inv = mk.inverted;
        let ci = ui.checkbox(&mut inv, "Invert").changed();
        let del = ui.add(egui::Button::new(RichText::new(ic::DELETE).size(12.0).color(DANGER)).frame(false).min_size(vec2(28.0, 28.0))).on_hover_text("Delete mask").clicked();
        if let Some(l) = app.layer_mut(layer) {
            if del { l.masks.remove(i); } else if mode != mk.mode || ci { l.masks[i].mode = mode; l.masks[i].inverted = inv; }
        }
        if del || ci || mode != mk.mode { app.keysel.clear(); app.frame_dirty = true; }
    } else if gid >= G_FX0 {
        let i = (gid - G_FX0) as usize;
        let Some(on) = app.layer(layer).and_then(|l| l.fx.get(i)).map(|e| e.on) else { return };
        let mut o = on;
        if ui.checkbox(&mut o, "").on_hover_text("Effect on/off").changed() {
            if let Some(e) = app.layer_mut(layer).and_then(|l| l.fx.get_mut(i)) { e.on = o; }
            app.frame_dirty = true;
        }
    }
}

/// Snap a composition time to the playhead, keyframes and layer ends within 8 px.
pub fn snap_time(app: &App, pps: f32, t: f64, skip_layer: Option<u64>, skip_keys: &HashSet<u32>) -> f64 {
    let c = app.comp();
    let t = c.snap(t);
    if !app.tl.snapping { return t; }
    let tol = 8.0 / pps as f64;
    let mut best = (tol, t);
    let mut consider = |x: f64| { let d = (x - t).abs(); if d < best.0 { best = (d, x); } };
    consider(app.time);
    consider(0.0);
    consider(c.duration);
    for l in &c.layers {
        if Some(l.id) != skip_layer { consider(l.in_pt); consider(l.out_pt); }
        for r in l.all_props() { if let Some(p) = l.prop(r) { for k in &p.keys { if !skip_keys.contains(&k.id) { consider(l.start + k.t); } } } }
    }
    best.1
}

fn bar_input(ui: &Ui, app: &mut App, tm: &TimeMap, id: u64, bar: Rect, right: Rect) {
    let resp = ui.interact(right, egui::Id::unique(("bar", id)), Sense::click_and_drag());
    let Some(pos) = resp.interact_pointer_pos().or(resp.hover_pos()) else { return };
    let near_edge = bar.contains(pos) && ((pos.x - bar.left()).abs() < 10.0 || (pos.x - bar.right()).abs() < 10.0);
    if resp.hovered() && near_edge { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); }
    if resp.clicked() {
        if bar.contains(pos) { select_layer(ui, app, id); } else { app.sel.clear(); app.keysel.clear(); }
    }
    if resp.drag_started() && matches!(get_drag(ui.ctx()), Some(Drag::Bar { .. })) { set_drag(ui.ctx(), None); }
    if resp.drag_started() && bar.expand(6.0).contains(pos) {
        if !app.sel.contains(&id) { app.sel = vec![id]; }
        let mode = if (pos.x - bar.left()).abs() < 10.0 { 1 } else if (pos.x - bar.right()).abs() < 10.0 { 2 } else { 0 };
        let orig: Vec<(u64, f64, f64, f64)> = app.comp().layers.iter().filter(|l| app.sel.contains(&l.id) && !l.locked).map(|l| (l.id, l.start, l.in_pt, l.out_pt)).collect();
        set_drag(ui.ctx(), Some(Drag::Bar { mode, orig, x0: pos.x }));
    }
    if resp.dragged() || resp.drag_stopped() {
        if let Some(Drag::Bar { mode, orig, x0 }) = get_drag(ui.ctx()) {
            let raw = ((pos.x - x0) / tm.pps) as f64;
            let Some(&(_, _, i0, o0)) = orig.iter().find(|o| o.0 == id).or(orig.first()) else { return };
            let none = HashSet::new();
            let dt = match mode {
                1 => snap_time(app, tm.pps, i0 + raw, Some(id), &none) - i0,
                2 => snap_time(app, tm.pps, o0 + raw, Some(id), &none) - o0,
                _ => {
                    let a = snap_time(app, tm.pps, i0 + raw, Some(id), &none) - i0;
                    let b = snap_time(app, tm.pps, o0 + raw, Some(id), &none) - o0;
                    if (a - raw).abs() <= (b - raw).abs() { a } else { b }
                }
            };
            let fr = app.frame();
            for (lid, s, i, o) in orig {
                let Some(l) = app.layer_mut(lid) else { continue };
                match mode {
                    1 => l.in_pt = (i + dt).min(o - fr),
                    2 => l.out_pt = (o + dt).max(i + fr),
                    _ => { l.start = s + dt; l.in_pt = i + dt; l.out_pt = o + dt; }
                }
            }
            app.frame_dirty = true;
        }
    }
    if resp.drag_stopped() { set_drag(ui.ctx(), None); }
    resp.context_menu(|ui| {
        if !app.sel.contains(&id) { app.sel = vec![id]; }
        if menu_item(ui, "Duplicate", "Ctrl+D").clicked() { app.duplicate(); ui.close(); }
        if menu_item(ui, "Split at playhead", "Ctrl+Shift+D").clicked() { app.split(); ui.close(); }
        if menu_item(ui, "Pre-compose", "Ctrl+Shift+C").clicked() { app.precompose(); ui.close(); }
        if menu_item(ui, "Delete", "").clicked() { app.keysel.clear(); app.delete(); ui.close(); }
    });
}

fn empty_input(ui: &Ui, app: &mut App, tm: &TimeMap, resp: &egui::Response, r: Rect) {
    if resp.clicked() { app.sel.clear(); app.keysel.clear(); }
    if ui.rect_contains_pointer(r) && ui.input(|i| i.pointer.any_released()) {
        if let Some(p) = egui::DragAndDrop::take_payload::<DragItem>(ui.ctx()) {
            let t = ui.input(|i| i.pointer.hover_pos()).map(|p| tm.t(p.x)).unwrap_or(app.time).max(0.0);
            let keep = app.time;
            app.time = app.comp().snap(t);
            app.sel.clear();
            match (*p).clone() {
                DragItem::Footage(f) => { app.add_footage_layer(f); }
                DragItem::Comp(c) => { app.add_precomp_layer(c); }
                _ => {}
            }
            app.time = keep;
            app.frame_dirty = true;
        }
    }
}

/// Keyframe clicks, drags, box selection and the right-click interpolation menu.
fn keys_input(ui: &mut Ui, app: &mut App, tm: &TimeMap, body: Rect, hits: &Hits) {
    let ptr = ui.input(|i| i.pointer.interact_pos());
    let hit = |p: Pos2| hits.diamonds.iter().filter(|(c, _)| c.distance(p) < 11.0).min_by(|a, b| a.0.distance(p).total_cmp(&b.0.distance(p))).map(|(_, k)| *k);
    let (pressed, released, down, shift, ctrl) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down(), i.modifiers.shift, i.modifiers.ctrl));
    // not through a window, menu or dialog that lies over the timeline
    let free = ui.rect_contains_pointer(body);
    let menu_id = egui::Id::unique("key_menu");
    if let Some(p) = ptr.filter(|_| free) {
        if ui.input(|i| i.pointer.secondary_clicked()) {
            if let Some(k) = hit(p) {
                if !app.keysel.contains(&k) { app.keysel.clear(); app.keysel.insert(k); }
                ui.ctx().data_mut(|m| m.insert_temp(menu_id, p));
            }
        }
    }
    if let Some(at) = ui.ctx().data(|m| m.get_temp::<Pos2>(menu_id)) { key_menu(ui, app, at, menu_id); }
    let over_popup = ui.ctx().data(|m| m.get_temp::<Pos2>(menu_id)).is_some();
    match (get_drag(ui.ctx()), ptr) {
        (None, Some(p)) if pressed && free && !over_popup => {
            if let Some(k) = hit(p) {
                if shift || ctrl {
                    if !app.keysel.remove(&k) { app.keysel.insert(k); }
                } else if !app.keysel.contains(&k) {
                    app.keysel.clear();
                    app.keysel.insert(k);
                }
                let orig: Vec<(KeySel, f64)> = app.keysel.iter().filter_map(|ks| {
                    let l = app.layer(ks.layer)?;
                    l.prop(ks.prop)?.keys.iter().find(|x| x.id == ks.key).map(|x| (*ks, x.t))
                }).collect();
                let anchor_t = app.layer(k.layer).and_then(|l| l.prop(k.prop).and_then(|p| p.keys.iter().find(|x| x.id == k.key)).map(|x| l.start + x.t)).unwrap_or(0.0);
                set_drag(ui.ctx(), Some(Drag::Keys { x0: p.x, orig, anchor_t }));
            } else if !hits.layer_rows.iter().any(|r| r.contains(p)) {
                set_drag(ui.ctx(), Some(Drag::Box { start: p }));
            }
        }
        // pressed and released within one frame: nothing to drag any more
        (Some(Drag::Keys { .. } | Drag::Box { .. }), _) if !released && !down => set_drag(ui.ctx(), None),
        (Some(Drag::Keys { x0, orig, anchor_t }), Some(p)) => {
            let raw = ((p.x - x0) / tm.pps) as f64;
            let moving: HashSet<u32> = orig.iter().map(|(k, _)| k.key).collect();
            let dt = if raw.abs() < 1e-9 { 0.0 } else { snap_time(app, tm.pps, anchor_t + raw, None, &moving) - anchor_t };
            for (ks, t0) in &orig {
                if let Some(pr) = app.comp_mut().layer_mut(ks.layer).and_then(|l| l.prop_mut(ks.prop)) {
                    if let Some(k) = pr.keys.iter_mut().find(|x| x.id == ks.key) { k.t = t0 + dt; }
                    pr.sort();
                }
            }
            app.frame_dirty = true;
            if released {
                let fr = app.frame();
                let props: HashSet<(u64, PropRef)> = orig.iter().map(|(k, _)| (k.layer, k.prop)).collect();
                for (l, r) in props { if let Some(pr) = app.comp_mut().layer_mut(l).and_then(|l| l.prop_mut(r)) { pr.dedup(fr, &moving); } }
                let alive: HashSet<KeySel> = app.keysel.iter().copied().filter(|k| app.layer(k.layer).and_then(|l| l.prop(k.prop)).is_some_and(|p| p.keys.iter().any(|x| x.id == k.key))).collect();
                app.keysel = alive;
                set_drag(ui.ctx(), None);
            }
        }
        (Some(Drag::Box { start }), Some(p)) => {
            let r = Rect::from_two_pos(start, p);
            ui.painter().rect(r, 4.0, accent().gamma_multiply(0.15), Stroke::new(1.0, accent()), egui::StrokeKind::Inside);
            if released {
                if r.width() < 3.0 && r.height() < 3.0 {
                    if !shift { app.keysel.clear(); }
                } else {
                    if !shift && !ctrl { app.keysel.clear(); }
                    for (c, k) in &hits.diamonds { if r.contains(*c) { app.keysel.insert(*k); } }
                }
                set_drag(ui.ctx(), None);
            }
        }
        (Some(Drag::Keys { .. } | Drag::Box { .. }), None) => set_drag(ui.ctx(), None),
        _ => {}
    }
}

pub fn key_menu(ui: &mut Ui, app: &mut App, at: Pos2, menu_id: egui::Id) {
    let mut close = false;
    let area = egui::Area::new(egui::Id::unique("key_menu_area")).fixed_pos(at).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).corner_radius(14).show(ui, |ui| {
            ui.set_min_width(220.0);
            ui.label(bold("Keyframe interpolation", 13.0));
            if menu_item(ui, "Easy ease", "F9").clicked() { app.ease(true, true); close = true; }
            if menu_item(ui, "Easy ease in", "Shift+F9").clicked() { app.ease(true, false); close = true; }
            if menu_item(ui, "Easy ease out", "Ctrl+Shift+F9").clicked() { app.ease(false, true); close = true; }
            if menu_item(ui, "Linear", "").clicked() { app.set_interp(Interp::Linear); close = true; }
            if menu_item(ui, "Hold", "").clicked() { app.set_interp(Interp::Hold); close = true; }
            if menu_item(ui, "Curved motion path (auto-bezier)", "").clicked() {
                let layers: HashSet<u64> = app.keysel.iter().filter(|k| k.prop == PropRef::Position).map(|k| k.layer).collect();
                for l in layers { if let Some(p) = app.layer_mut(l).map(|l| &mut l.tf.pos) { crate::model::anim::auto_tangents(p); } }
                app.frame_dirty = true;
                close = true;
            }
            ui.separator();
            if menu_item(ui, "Copy", "Ctrl+C").clicked() { app.copy(); close = true; }
            if menu_item(ui, "Delete", "").clicked() { app.delete(); close = true; }
        });
    });
    let outside = ui.input(|i| i.pointer.any_pressed()) && !area.response.rect.contains(ui.input(|i| i.pointer.interact_pos()).unwrap_or(at));
    if close || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) { ui.ctx().data_mut(|m| m.remove::<Pos2>(menu_id)); }
}
