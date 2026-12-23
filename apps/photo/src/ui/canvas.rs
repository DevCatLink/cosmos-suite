//! The canvas: zoom/pan/pinch, the tools (brush, eraser, clone, heal, selection, crop, white
//! balance picker, zoom, move) and their overlays, plus the floating pill bars.

use std::sync::Arc;

use egui::{Align2, Color32, Pos2, Rect, RichText, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Tool};
use crate::color::Aff;
use crate::doc::*;
use crate::geom;
use crate::render::{Engine, Pass};

/// Texture id of the rendered view in the egui painter.
pub const VIEW_TEX: u64 = 1;

/// How the photo sits on screen this frame (all in physical pixels).
#[derive(Clone, Copy, Debug)]
pub struct ViewGeo {
    /// Size of what's displayed (the developed photo, or the uncropped photo in the crop tool).
    pub out: (f64, f64),
    pub s_from_o: Aff,
    /// Screen position of output pixel (0, 0).
    pub origin: (f64, f64),
    pub zoom: f64,
    pub canvas: Rect,
}

impl ViewGeo {
    pub fn image_rect(&self) -> Rect {
        Rect::from_min_size(pos2(self.origin.0 as f32, self.origin.1 as f32), vec2((self.out.0 * self.zoom) as f32, (self.out.1 * self.zoom) as f32))
    }
    /// Screen (logical) -> source px.
    pub fn to_s(&self, p: Pos2, ppp: f32) -> (f64, f64) {
        let (x, y) = ((p.x * ppp) as f64, (p.y * ppp) as f64);
        self.s_from_o.apply((x - self.origin.0) / self.zoom, (y - self.origin.1) / self.zoom)
    }
    /// Source px -> screen (logical).
    pub fn to_screen(&self, s: (f64, f64), ppp: f32) -> Pos2 {
        let (ox, oy) = self.s_from_o.inverse().apply(s.0, s.1);
        pos2(((self.origin.0 + ox * self.zoom) / ppp as f64) as f32, ((self.origin.1 + oy * self.zoom) / ppp as f64) as f32)
    }
    /// Source px per screen (logical) px.
    pub fn s_per_point(&self, ppp: f32) -> f64 { self.s_from_o.scale_factor() * ppp as f64 / self.zoom }
}

fn crop_tool(app: &App) -> bool { app.tool == Tool::Crop }

fn fit_zoom(out: (f64, f64), canvas: Rect) -> f64 {
    ((canvas.width() as f64 - 48.0) / out.0).min((canvas.height() as f64 - 120.0) / out.1).max(1e-3)
}

pub fn view_geo(app: &App, engine: &Engine) -> Option<ViewGeo> {
    let src = engine.source.as_ref()?;
    if app.canvas_px.width() < 8.0 || app.canvas_px.height() < 8.0 || app.loading.is_some() { return None; }
    let (sw, sh) = (src.w as f64, src.h as f64);
    let g = if crop_tool(app) { geom::uncropped(&app.doc.develop.geom) } else { app.doc.develop.geom.clone() };
    let (ow, oh) = geom::out_size(&g, sw, sh);
    let out = (ow as f64, oh as f64);
    let canvas = app.canvas_px;
    let zoom = if app.view.fit { fit_zoom(out, canvas) } else { app.view.zoom };
    let pan = if app.view.fit { (0.0, -24.0 * app.ppp as f64) } else { app.view.pan };
    let c = canvas.center();
    let origin = (c.x as f64 + pan.0 - out.0 * zoom * 0.5, c.y as f64 + pan.1 - out.1 * zoom * 0.5);
    Some(ViewGeo { out, s_from_o: geom::source_from_out(&g, sw, sh), origin, zoom, canvas })
}

/// The render pass for the visible part of the photo; also returns the screen region it covers
/// (physical px) and the before/after divider in target pixels.
pub fn view_pass(app: &App, geo: &ViewGeo) -> Option<(Pass, Rect, Option<f32>)> {
    let img = geo.image_rect();
    let region = img.intersect(geo.canvas);
    let region = Rect::from_min_max(region.min.floor(), region.max.ceil());
    if region.width() < 1.0 || region.height() < 1.0 { return None; }
    let mut q = app.quality.scale();
    if app.interacting && app.fast_drag { q = q.min(0.6); }
    if crate::power::throttle() { q = q.min(0.75); }
    let (rw, rh) = (((region.width() as f64 * q).ceil() as u32).max(1), ((region.height() as f64 * q).ceil() as u32).max(1));
    let (sx, sy) = (region.width() as f64 / rw as f64, region.height() as f64 / rh as f64);
    let o_from_t = Aff::new(sx / geo.zoom, 0.0, (region.min.x as f64 - geo.origin.0) / geo.zoom, 0.0, sy / geo.zoom, (region.min.y as f64 - geo.origin.1) / geo.zoom);
    let pass = Pass { w: rw, h: rh, s_from_t: geo.s_from_o.then_after(&o_from_t), o_from_t, out: geo.out };
    let split = (app.before_after && !crop_tool(app)).then(|| ((img.left() + img.width() * app.split - region.left()) as f64 / sx) as f32);
    Some((pass, region, split))
}

/// Brush stroke in progress.
#[derive(Clone)]
enum Target { Mask(u32), Pixel(u32), Retouch }

#[derive(Clone)]
struct StrokeState { target: Target, last: (f64, f64) }

#[derive(Clone, Copy)]
enum CropMode { Move, Rotate, Handle(f64, f64) }

#[derive(Clone)]
struct CropDrag { mode: CropMode, start: (f64, f64), g0: Geometry }

pub fn ui(ui: &mut Ui, app: &mut App, engine: &mut Engine) {
    let rect = ui.available_rect_before_wrap();
    let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
    let ppp = app.ppp;
    app.canvas_px = Rect::from_min_max((rect.min.to_vec2() * ppp).to_pos2(), (rect.max.to_vec2() * ppp).to_pos2());

    if app.path.is_none() || engine.source.is_none() {
        empty_state(ui, app, rect);
        return;
    }
    ui.painter().rect_filled(rect, CARD_R as f32, glass(bg(1), app));
    if app.loading.is_some() {
        ui.put(Rect::from_center_size(rect.center(), vec2(40.0, 40.0)), egui::Spinner::new().size(36.0));
    }
    let img_idx = ui.painter().add(egui::Shape::Noop);
    let Some(mut geo) = view_geo(app, engine) else { return };
    if app.view.fit { app.view.zoom = geo.zoom; app.view.pan = (0.0, -24.0 * ppp as f64); }

    // a press on the photo ends typing, so tool shortcuts work again
    if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) { ui.memory_mut(|m| m.stop_text_input()); }

    navigate(ui, app, &resp, &geo);
    if let Some(g) = view_geo(app, engine) { geo = g; }
    app.interacting = false;
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    let panning = space || ui.input(|i| i.pointer.button_down(egui::PointerButton::Middle)) || ui.input(|i| i.multi_touch().is_some());
    if !panning {
        match app.tool {
            Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal => paint_tool(ui, app, &resp, &geo),
            Tool::Select => select_tool(ui, app, &resp, &geo),
            Tool::Crop => crop_tool_ui(ui, app, &resp, &geo),
            Tool::Gradient => gradient::tool(ui, app, &resp, &geo),
            Tool::Text => text::tool(ui, app, engine, &resp, &geo),
            Tool::WhiteBalance => if resp.clicked() { if let Some(p) = resp.interact_pointer_pos() { pick_wb(app, engine, geo.to_s(p, ppp)); } },
            Tool::Zoom => if resp.clicked() {
                if let Some(p) = resp.interact_pointer_pos() { let f = if ui.input(|i| i.modifiers.alt) { 0.5 } else { 2.0 }; zoom_about(app, &geo, p, f); }
            },
            Tool::Move => if !text::transform(ui, app, engine, &resp, &geo) { move_tool(app, &resp, &geo) },
        }
    }
    if let Some(g) = view_geo(app, engine) { geo = g; }

    // the rendered photo (the runtime renders exactly this region after the UI pass)
    if let Some((_, region, _)) = view_pass(app, &geo) {
        let r = Rect::from_min_max((region.min.to_vec2() / ppp).to_pos2(), (region.max.to_vec2() / ppp).to_pos2());
        let shape = egui::epaint::RectShape::filled(r, 0.0, Color32::WHITE)
            .with_texture(egui::TextureId::User(VIEW_TEX), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
        ui.painter().with_clip_rect(rect).set(img_idx, shape);
    }
    overlays(ui, app, engine, &geo, rect);
    context_bar(ui, app, engine, rect);
    view_bar(ui, app, rect, &geo);
}

/// No photo yet: one calm centred card with the only "Open photos" button of the window.
fn empty_state(ui: &mut Ui, app: &mut App, rect: Rect) {
    let c = rect.center();
    if app.loading.is_some() {
        ui.put(Rect::from_center_size(c, vec2(40.0, 40.0)), egui::Spinner::new().size(36.0).color(accent()));
        ui.painter().text(c + vec2(0.0, 40.0), Align2::CENTER_CENTER, "Opening…", egui::FontId::proportional(15.0), MUTED);
        return;
    }
    let w = 440.0f32.min(rect.width() - 32.0);
    let card = Rect::from_center_size(c, vec2(w, 272.0));
    let p = ui.painter();
    p.rect_filled(card, CARD_R as f32, glass(bg(2), app));
    let icon = Rect::from_center_size(pos2(c.x, card.top() + 56.0), vec2(56.0, 56.0));
    p.circle_filled(icon.center(), 28.0, pal().accent_bg);
    super::icons::paint(p, icon.shrink(14.0), super::icons::Icon::Photo, accent_text());
    p.text(pos2(c.x, card.top() + 116.0), Align2::CENTER_CENTER, "Open a photo to start", egui::FontId::new(22.0, egui::FontFamily::Name("bold".into())), TEXT);
    p.text(pos2(c.x, card.top() + 148.0), Align2::CENTER_CENTER, "Samsung raw (.SRW), DNG, JPEG, PNG, TIFF or HEIC", egui::FontId::proportional(13.5), MUTED);
    p.text(pos2(c.x, card.top() + 170.0), Align2::CENTER_CENTER, "or drop photos anywhere in this window", egui::FontId::proportional(13.5), MUTED);
    let r = Rect::from_center_size(pos2(c.x, card.bottom() - 48.0), vec2(168.0, 44.0));
    if ui.put(r, egui::Button::new(bold("Open photos", 15.0).color(pal().on_accent)).fill(accent()).corner_radius(255)).on_hover_text("Ctrl+O").clicked() {
        shortcuts::run_simple("open", app);
    }
}

fn zoom_about(app: &mut App, geo: &ViewGeo, p: Pos2, f: f64) {
    let ppp = app.ppp as f64;
    let (px, py) = (p.x as f64 * ppp, p.y as f64 * ppp);
    let z = (geo.zoom * f).clamp(0.02, 16.0);
    let (ox, oy) = ((px - geo.origin.0) / geo.zoom, (py - geo.origin.1) / geo.zoom);
    let origin = (px - ox * z, py - oy * z);
    let c = geo.canvas.center();
    app.view = crate::app::View { zoom: z, pan: (origin.0 + geo.out.0 * z * 0.5 - c.x as f64, origin.1 + geo.out.1 * z * 0.5 - c.y as f64), fit: false };
}

pub fn zoom_step(app: &mut App, geo: &ViewGeo, p: Pos2, f: f64) { zoom_about(app, geo, p, f); }

/// Zoom to 100 % around the canvas centre.
pub fn actual_size(app: &mut App, geo: &ViewGeo) {
    let c = geo.canvas.center();
    zoom_about(app, geo, pos2(c.x / app.ppp, c.y / app.ppp), 1.0 / geo.zoom);
}

/// Wheel / pinch zoom, Space / middle-button / two-finger pan.
fn navigate(ui: &mut Ui, app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    let ppp = app.ppp as f64;
    if let Some(mt) = ui.input(|i| i.multi_touch()) {
        if resp.contains_pointer() || resp.dragged() {
            zoom_about(app, geo, mt.center_pos, mt.zoom_delta as f64);
            app.view.pan.0 += mt.translation_delta.x as f64 * ppp;
            app.view.pan.1 += mt.translation_delta.y as f64 * ppp;
            return;
        }
    }
    if resp.hovered() {
        let (zd, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta.y));
        let f = zd as f64 * (scroll as f64 * 0.0025).exp();
        if (f - 1.0).abs() > 1e-4 {
            if let Some(p) = ui.input(|i| i.pointer.hover_pos()) { zoom_about(app, geo, p, f); }
        }
    }
    let space = ui.input(|i| i.key_down(egui::Key::Space));
    let middle = ui.input(|i| i.pointer.button_down(egui::PointerButton::Middle));
    if resp.dragged() && (space || middle) {
        let d = resp.drag_delta();
        if app.view.fit { app.view.fit = false; app.view.zoom = geo.zoom; }
        app.view.pan.0 += d.x as f64 * ppp;
        app.view.pan.1 += d.y as f64 * ppp;
    }
    if resp.double_clicked() && matches!(app.tool, Tool::Move | Tool::Zoom) {
        if app.view.fit { if let Some(p) = resp.interact_pointer_pos() { zoom_about(app, geo, p, 1.0 / geo.zoom); } } else { app.view.fit = true; }
    }
}

fn pressure(ui: &Ui) -> f32 {
    ui.input(|i| i.events.iter().rev().find_map(|e| match e { egui::Event::Touch { force: Some(f), .. } if *f > 0.0 => Some(*f), _ => None }))
        .unwrap_or(1.0).clamp(0.05, 1.0)
}

fn paint_tool(ui: &mut Ui, app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    let ppp = app.ppp;
    let id = ui.scope_id().with("stroke");
    let retouch = matches!(app.tool, Tool::Clone | Tool::Heal);
    // pick the clone source: Alt+click, or a tap after "Set source"
    if retouch && resp.clicked() && (ui.input(|i| i.modifiers.alt) || app.picking_source) {
        if let Some(p) = resp.interact_pointer_pos() {
            let s = geo.to_s(p, ppp);
            app.clone_src = Some([s.0 as f32, s.1 as f32]);
            app.clone_offset = None;
            app.picking_source = false;
            app.status = "Source set. Now paint over what should be covered.".into();
        }
        return;
    }
    if (ui.input(|i| i.modifiers.alt) || app.picking_source) && retouch { return; }
    let pos = resp.interact_pointer_pos();
    if resp.drag_started() || (resp.is_pointer_button_down_on() && ui.data(|d| d.get_temp::<StrokeState>(id)).is_none() && resp.dragged()) {
        let Some(p) = pos else { return };
        let s = geo.to_s(p, ppp);
        let Some(target) = begin_stroke(app, s, geo) else { return };
        ui.data_mut(|d| d.insert_temp(id, StrokeState { target, last: s }));
        add_dabs(app, ui, geo, s, s, true);
    } else if resp.dragged() || resp.drag_stopped() {
        // the frame of the release still carries the last movement of a quick stroke
        if let (Some(p), Some(st)) = (pos, ui.data(|d| d.get_temp::<StrokeState>(id))) {
            let s = geo.to_s(p, ppp);
            if let Some(last) = add_dabs(app, ui, geo, st.last, s, false) { ui.data_mut(|d| d.insert_temp(id, StrokeState { last, ..st })); }
        }
    }
    if resp.dragged() { app.interacting = true; }
    if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) { ui.data_mut(|d| d.remove::<StrokeState>(id)); }
    // tap = single dab
    if resp.clicked() {
        if let Some(p) = pos {
            let s = geo.to_s(p, ppp);
            if let Some(t) = begin_stroke(app, s, geo) { ui.data_mut(|d| d.insert_temp(id, StrokeState { target: t, last: s })); add_dabs(app, ui, geo, s, s, true); }
            ui.data_mut(|d| d.remove::<StrokeState>(id));
        }
    }
}

fn label_for(app: &App) -> &'static str {
    match app.tool { Tool::Clone => "Clone", Tool::Heal => "Heal", Tool::Eraser => "Eraser", _ => "Brush" }
}

/// Work out what this stroke paints on and append an empty operation for it.
fn begin_stroke(app: &mut App, s: (f64, f64), geo: &ViewGeo) -> Option<Target> {
    let hard = app.brush.hardness;
    match app.tool {
        Tool::Clone | Tool::Heal => {
            let heal = app.tool == Tool::Heal;
            let off = match (app.clone_offset, app.clone_src) {
                (Some(o), _) => o,
                (None, Some(src)) => { let o = [src[0] - s.0 as f32, src[1] - s.1 as f32]; app.clone_offset = Some(o); o }
                (None, None) if heal => {
                    // spot healing without a source: borrow texture from just beside the brush
                    let r = (app.brush.size * 0.5) as f64 * geo.s_per_point(app.ppp);
                    [(r * 2.2) as f32, 0.0]
                }
                _ => { app.status = "Alt+click (or tap “Set source”) where to copy from first.".into(); return None; }
            };
            app.doc.retouch.push(Retouch { dabs: Arc::new(Vec::new()), offset: off, hardness: hard, heal });
            Some(Target::Retouch)
        }
        Tool::Brush | Tool::Eraser => {
            let eraser = app.tool == Tool::Eraser;
            let layer = app.sel_layer.and_then(|id| app.doc.layer(id)).cloned();
            let (target, value, erase) = match layer {
                None => {
                    if eraser { app.status = "The eraser works on pixel layers and masks. Select one in Layers.".into(); return None; }
                    let id = app.add_pixel_layer();
                    app.status = "Painting on a new pixel layer.".into();
                    (Target::Pixel(id), None, false)
                }
                Some(l) => match &l.kind {
                    LayerKind::Pixel(_) if !app.edit_mask || l.mask.is_none() => (Target::Pixel(l.id), None, eraser),
                    _ => {
                        if l.mask.is_none() {
                            if let Some(m) = app.doc.layer_mut(l.id) { m.mask = Some(Mask { base: 1.0, ops: vec![], enabled: true, inverted: false }); }
                        }
                        app.edit_mask = true;
                        (Target::Mask(l.id), Some(if eraser { 0.0 } else { 1.0 }), false)
                    }
                },
            };
            let color = match value { Some(v) => [v, v, v, app.brush.opacity], None => [app.brush.color[0], app.brush.color[1], app.brush.color[2], app.brush.opacity] };
            let op = Op { geom: Geom::Dabs(Arc::new(Vec::new())), hardness: hard, color, erase, clip: app.selection };
            match &target {
                Target::Mask(id) => if let Some(m) = app.doc.layer_mut(*id).and_then(|l| l.mask.as_mut()) { m.ops.push(op); },
                Target::Pixel(id) => if let Some(Layer { kind: LayerKind::Pixel(ops), .. }) = app.doc.layer_mut(*id) { ops.push(op); },
                Target::Retouch => {}
            }
            Some(target)
        }
        _ => None,
    }
}

/// Dabs along the segment a -> b (source px), spaced by a fraction of the radius.
/// Returns where the last dab landed (the next segment starts there).
fn add_dabs(app: &mut App, ui: &Ui, geo: &ViewGeo, a: (f64, f64), b: (f64, f64), first: bool) -> Option<(f64, f64)> {
    let pr = pressure(ui);
    let base_r = (app.brush.size * 0.5) as f64 * geo.s_per_point(app.ppp);
    let (r, strength) = if app.brush.pressure_size { (base_r * (0.25 + 0.75 * pr as f64), app.brush.flow) } else { (base_r, app.brush.flow * pr) };
    let spacing = (r * 0.22).max(0.5);
    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    if !first && len < spacing { return None; }
    let n = if first { 1 } else { (len / spacing).floor() as usize };
    let mut dabs = Vec::with_capacity(n);
    for i in 1..=n {
        let t = if first { 1.0 } else { i as f64 * spacing / len };
        dabs.push([(a.0 + (b.0 - a.0) * t) as f32, (a.1 + (b.1 - a.1) * t) as f32, r as f32, strength]);
    }
    let label = label_for(app);
    let push = |v: &mut Arc<Vec<Dab>>| Arc::make_mut(v).extend_from_slice(&dabs);
    let target = ui.data(|d| d.get_temp::<StrokeState>(ui.scope_id().with("stroke"))).map(|s| s.target);
    match target {
        Some(Target::Retouch) => if let Some(r) = app.doc.retouch.last_mut() { push(&mut r.dabs); },
        Some(Target::Mask(id)) => if let Some(Op { geom: Geom::Dabs(d), .. }) = app.doc.layer_mut(id).and_then(|l| l.mask.as_mut()).and_then(|m| m.ops.last_mut()) { push(d); },
        Some(Target::Pixel(id)) => if let Some(Layer { kind: LayerKind::Pixel(ops), .. }) = app.doc.layer_mut(id) { if let Some(Op { geom: Geom::Dabs(d), .. }) = ops.last_mut() { push(d); } },
        None => return None,
    }
    app.changed(label);
    Some(if first { b } else { (a.0 + (b.0 - a.0) * (n as f64 * spacing / len), a.1 + (b.1 - a.1) * (n as f64 * spacing / len)) })
}

fn select_tool(ui: &mut Ui, app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    let id = ui.scope_id().with("sel_start");
    if resp.drag_started() { if let Some(p) = resp.interact_pointer_pos() { ui.data_mut(|d| d.insert_temp(id, p)); } }
    let start: Option<Pos2> = ui.data(|d| d.get_temp(id));
    if let (Some(a), Some(b)) = (start, resp.interact_pointer_pos()) {
        let mut b = b;
        if ui.input(|i| i.modifiers.shift) { let d = (b - a).abs().max_elem(); b = a + vec2(d * (b.x - a.x).signum(), d * (b.y - a.y).signum()); }
        let r = Rect::from_two_pos(a, b);
        if resp.dragged() {
            let st = Stroke::new(1.5, Color32::WHITE);
            if app.brush.ellipse { ui.painter().add(egui::Shape::ellipse_stroke(r.center(), r.size() * 0.5, st)); } else { ui.painter().rect_stroke(r, 0.0, st, egui::StrokeKind::Middle); }
        }
        if resp.drag_stopped() {
            ui.data_mut(|d| d.remove::<Pos2>(id));
            if r.width() > 3.0 && r.height() > 3.0 {
                let c = geo.to_s(r.center(), app.ppp);
                let k = geo.s_per_point(app.ppp);
                let ang = geo.s_from_o.d.atan2(geo.s_from_o.a);
                app.selection = Some(Shape {
                    kind: if app.brush.ellipse { ShapeKind::Ellipse } else { ShapeKind::Rect },
                    center: [c.0 as f32, c.1 as f32], half: [(r.width() as f64 * 0.5 * k) as f32, (r.height() as f64 * 0.5 * k) as f32],
                    angle: ang as f32, feather: (app.brush.feather as f64 * k) as f32, invert: false,
                });
            }
        }
    }
    if resp.clicked() { app.selection = None; }
}

/// Pan the view.
fn move_tool(app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    if !resp.dragged() { return; }
    let (d, ppp) = (resp.drag_delta(), app.ppp as f64);
    if app.view.fit { app.view.fit = false; app.view.zoom = geo.zoom; }
    app.view.pan.0 += d.x as f64 * ppp;
    app.view.pan.1 += d.y as f64 * ppp;
}

fn pick_wb(app: &mut App, engine: &Engine, s: (f64, f64)) {
    let Some(c) = engine.sample_source(s.0, s.1) else { return };
    if c.iter().any(|v| *v <= 1e-5) || c.iter().any(|v| *v >= 0.98) { app.status = "Pick something light grey or white that isn't blown out.".into(); return; }
    let (t, k) = match engine.source.as_ref().and_then(|s| s.cam.as_ref()) {
        Some(cam) => {
            // the source is already balanced "as shot": find the multipliers that neutralise this pixel
            let m = [cam.as_shot[0] / c[0], cam.as_shot[1] / c[1], cam.as_shot[2] / c[2]];
            let m = [m[0] / m[1], 1.0, m[2] / m[1]];
            let (t, k) = cam.temp_tint_for(m);
            (t.clamp(2000.0, 25000.0).round(), k.clamp(-150.0, 150.0).round())
        }
        None => crate::color::relative_wb_for_neutral(c),
    };
    app.doc.develop.tone.temp = t as f32;
    app.doc.develop.tone.tint = k as f32;
    app.changed("White balance picker");
    app.status = if app.editing_adjustment() { "The picker sets the photo's white balance (Develop).".into() } else { String::new() };
}

// -------------------------------------------------------------------------------------------- crop

fn crop_tool_ui(ui: &mut Ui, app: &mut App, resp: &egui::Response, geo: &ViewGeo) {
    let Some(src) = Some(app.photo_size) else { return };
    let ppp = app.ppp as f64;
    let g = app.doc.develop.geom.clone();
    let (_, (uw, uh)) = geom::user_from_source(&g, src.0 as f64, src.1 as f64);
    // in the crop tool the displayed output space is U itself
    let to_u = |p: Pos2| ((p.x as f64 * ppp - geo.origin.0) / geo.zoom, (p.y as f64 * ppp - geo.origin.1) / geo.zoom);
    let to_scr = |u: (f64, f64)| pos2(((geo.origin.0 + u.0 * geo.zoom) / ppp) as f32, ((geo.origin.1 + u.1 * geo.zoom) / ppp) as f32);
    let corners = geom::crop_corners(&g, uw, uh).map(to_scr);
    let id = ui.scope_id().with("crop_drag");
    if resp.drag_started() {
        if let Some(p) = resp.interact_pointer_pos() {
            let mut mode = CropMode::Rotate;
            let mids = [(0, 1, 0.0, -1.0), (1, 2, 1.0, 0.0), (2, 3, 0.0, 1.0), (3, 0, -1.0, 0.0)];
            let handles: Vec<(Pos2, f64, f64)> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().enumerate().map(|(i, &(sx, sy))| (corners[i], sx, sy))
                .chain(mids.iter().map(|&(a, b, sx, sy)| (corners[a].lerp(corners[b], 0.5), sx, sy))).collect();
            if let Some(h) = handles.iter().filter(|h| h.0.distance(p) < 28.0).min_by(|a, b| a.0.distance(p).total_cmp(&b.0.distance(p))) {
                mode = CropMode::Handle(h.1, h.2);
            } else if point_in_poly(p, &corners) {
                mode = CropMode::Move;
            }
            ui.data_mut(|d| d.insert_temp(id, CropDrag { mode, start: to_u(p), g0: g.clone() }));
        }
    }
    let drag: Option<CropDrag> = ui.data(|d| d.get_temp(id));
    if let (Some(dr), Some(p), true) = (drag, resp.interact_pointer_pos(), resp.dragged()) {
        let u = to_u(p);
        let mut ng = dr.g0.clone();
        let c0 = (dr.g0.crop[0] as f64 * uw, dr.g0.crop[1] as f64 * uh);
        match dr.mode {
            CropMode::Move => {
                let d = (u.0 - dr.start.0, u.1 - dr.start.1);
                // move as far as possible while the box stays inside the photo
                let (mut lo, mut hi) = (0.0, 1.0);
                for i in 0..20 {
                    let t = if i == 0 { 1.0 } else { (lo + hi) * 0.5 };
                    let mut tg = dr.g0.clone();
                    tg.crop[0] = ((c0.0 + d.0 * t) / uw) as f32;
                    tg.crop[1] = ((c0.1 + d.1 * t) / uh) as f32;
                    if geom::fit_factor(&tg, uw, uh) >= 0.9999 { lo = t; ng = tg; if i == 0 { break; } } else { hi = t; }
                }
            }
            CropMode::Rotate => {
                let a0 = (dr.start.1 - c0.1).atan2(dr.start.0 - c0.0);
                let a1 = (u.1 - c0.1).atan2(u.0 - c0.0);
                let mut da = (a1 - a0).to_degrees();
                if da > 180.0 { da -= 360.0 } else if da < -180.0 { da += 360.0 }
                ng.angle = (dr.g0.angle as f64 + da).clamp(-45.0, 45.0) as f32;
                geom::constrain(&mut ng, uw, uh);
            }
            CropMode::Handle(sx, sy) => {
                let th = (dr.g0.angle as f64).to_radians();
                let (s, c) = th.sin_cos();
                let (hw0, hh0) = (dr.g0.crop[2] as f64 * uw * 0.5, dr.g0.crop[3] as f64 * uh * 0.5);
                let (vx, vy) = (u.0 - c0.0, u.1 - c0.1);
                let pl = (c * vx + s * vy, -s * vx + c * vy);
                let anchor = (-sx * hw0, -sy * hh0);
                let min = 16.0;
                let mut w = if sx != 0.0 { ((pl.0 - anchor.0) * sx).max(min) } else { hw0 * 2.0 };
                let mut h = if sy != 0.0 { ((pl.1 - anchor.1) * sy).max(min) } else { hh0 * 2.0 };
                if let Some(r) = geom::aspect_ratio(&dr.g0, uw, uh) {
                    if sx != 0.0 && sy != 0.0 { if w / r > h { h = w / r } else { w = h * r } }
                    else if sx != 0.0 { h = w / r } else { w = h * r }
                }
                let cl = (if sx != 0.0 { anchor.0 + sx * w * 0.5 } else { 0.0 }, if sy != 0.0 { anchor.1 + sy * h * 0.5 } else { 0.0 });
                let cn = (c0.0 + c * cl.0 - s * cl.1, c0.1 + s * cl.0 + c * cl.1);
                ng.crop = [(cn.0 / uw) as f32, (cn.1 / uh) as f32, (w / uw) as f32, (h / uh) as f32];
                geom::constrain(&mut ng, uw, uh);
            }
        }
        if ng != app.doc.develop.geom { app.doc.develop.geom = ng; app.changed("Crop"); }
        app.interacting = true;
    }
    if resp.drag_stopped() { ui.data_mut(|d| d.remove::<CropDrag>(id)); }
}

fn point_in_poly(p: Pos2, poly: &[Pos2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + n - 1) % n]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x { inside = !inside; }
    }
    inside
}

// -------------------------------------------------------------------------------------------- overlays

fn overlays(ui: &mut Ui, app: &mut App, engine: &mut Engine, geo: &ViewGeo, canvas: Rect) {
    let ppp = app.ppp;
    let p = ui.painter().with_clip_rect(canvas);
    let img = Rect::from_min_max((geo.image_rect().min.to_vec2() / ppp).to_pos2(), (geo.image_rect().max.to_vec2() / ppp).to_pos2());
    // crop: darken outside, rule of thirds, handles
    if crop_tool(app) {
        if let Some(src) = &engine.source {
            let g = &app.doc.develop.geom;
            let (_, (uw, uh)) = geom::user_from_source(g, src.w as f64, src.h as f64);
            let to_scr = |u: (f64, f64)| pos2(((geo.origin.0 + u.0 * geo.zoom) / ppp as f64) as f32, ((geo.origin.1 + u.1 * geo.zoom) / ppp as f64) as f32);
            let c = geom::crop_corners(g, uw, uh).map(to_scr);
            let outer = [img.left_top(), img.right_top(), img.right_bottom(), img.left_bottom()];
            let mut mesh = egui::Mesh::default();
            let shade = Color32::from_black_alpha(150);
            for i in 0..4 {
                let j = (i + 1) % 4;
                let b = mesh.vertices.len() as u32;
                for q in [outer[i], outer[j], c[j], c[i]] { mesh.colored_vertex(q, shade); }
                mesh.add_triangle(b, b + 1, b + 2);
                mesh.add_triangle(b, b + 2, b + 3);
            }
            p.add(mesh);
            let thin = Stroke::new(1.0, Color32::from_white_alpha(140));
            for k in [1.0 / 3.0, 2.0 / 3.0] {
                p.line_segment([c[0].lerp(c[1], k), c[3].lerp(c[2], k)], thin);
                p.line_segment([c[0].lerp(c[3], k), c[1].lerp(c[2], k)], thin);
            }
            p.add(egui::Shape::closed_line(c.to_vec(), Stroke::new(2.0, Color32::WHITE)));
            for i in 0..4 {
                p.circle_filled(c[i], 8.0, Color32::WHITE);
                p.circle_filled(c[i].lerp(c[(i + 1) % 4], 0.5), 5.5, Color32::WHITE);
            }
        }
        return;
    }
    // selection outline (dashed white over black)
    if let Some(sel) = app.selection {
        let pts = shape_outline(&sel).into_iter().map(|s| geo.to_screen(s, ppp)).collect::<Vec<_>>();
        p.add(egui::Shape::closed_line(pts.clone(), Stroke::new(1.5, Color32::BLACK)));
        let mut closed = pts.clone();
        closed.push(pts[0]);
        p.extend(egui::Shape::dashed_line(&closed, Stroke::new(1.5, Color32::WHITE), 6.0, 6.0));
    }
    if app.tool == Tool::Gradient { gradient::overlay(&p, app, geo); }
    if matches!(app.tool, Tool::Move | Tool::Text) { text::overlay(&p, app, engine, geo); }
    // brush cursor and clone source
    if app.tool.paints() {
        if let Some(h) = ui.input(|i| i.pointer.hover_pos()).filter(|h| canvas.contains(*h)) {
            let r = app.brush.size * 0.5;
            p.circle_stroke(h, r, Stroke::new(1.5, Color32::BLACK));
            p.circle_stroke(h, r - 1.5, Stroke::new(1.0, Color32::WHITE));
            if matches!(app.tool, Tool::Clone | Tool::Heal) {
                let src = match (app.clone_offset, app.clone_src) {
                    (Some(o), _) => { let s = geo.to_s(h, ppp); Some(geo.to_screen((s.0 + o[0] as f64, s.1 + o[1] as f64), ppp)) }
                    (None, Some(s)) => Some(geo.to_screen((s[0] as f64, s[1] as f64), ppp)),
                    _ => None,
                };
                if let Some(sp) = src {
                    p.circle_stroke(sp, r, Stroke::new(1.5, accent()));
                    p.line_segment([sp - vec2(6.0, 0.0), sp + vec2(6.0, 0.0)], Stroke::new(1.5, accent()));
                    p.line_segment([sp - vec2(0.0, 6.0), sp + vec2(0.0, 6.0)], Stroke::new(1.5, accent()));
                }
            }
        }
    }
    // before / after divider
    if app.before_after {
        let x = img.left() + img.width() * app.split;
        let top = img.top().max(canvas.top());
        let bot = img.bottom().min(canvas.bottom());
        p.line_segment([pos2(x, top), pos2(x, bot)], Stroke::new(2.0, Color32::WHITE));
        let knob = pos2(x, (top + bot) * 0.5);
        let r = ui.interact(Rect::from_center_size(knob, vec2(44.0, 44.0)), ui.scope_id().with("split"), egui::Sense::drag());
        if r.dragged() { app.split = ((app.split * img.width() + r.drag_delta().x) / img.width().max(1.0)).clamp(0.0, 1.0); }
        p.circle_filled(knob, 14.0, Color32::WHITE);
        for s in [-1.0f32, 1.0] {
            let tip = knob + vec2(8.0 * s, 0.0);
            p.add(egui::Shape::convex_polygon(vec![tip, tip - vec2(4.0 * s, 4.0), tip - vec2(4.0 * s, -4.0)], Color32::BLACK, Stroke::NONE));
        }
        for (t, at, al) in [("Before", pos2(img.left().max(canvas.left()) + 14.0, top + 12.0), Align2::LEFT_TOP), ("After", pos2(img.right().min(canvas.right()) - 14.0, top + 12.0), Align2::RIGHT_TOP)] {
            let g = p.layout_no_wrap(t.into(), egui::FontId::proportional(11.5), TEXT);
            let r = al.anchor_size(at, g.size()).expand2(vec2(8.0, 3.0));
            p.rect_filled(r, 6.0, Color32::from_black_alpha(150));
            p.galley(r.min + vec2(8.0, 3.0), g, TEXT);
        }
    }
}

pub fn shape_outline(s: &Shape) -> Vec<(f64, f64)> {
    let (sn, cs) = (s.angle as f64).sin_cos();
    let pts: Vec<(f64, f64)> = match s.kind {
        ShapeKind::Rect => vec![(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)],
        ShapeKind::Ellipse => (0..64).map(|i| { let a = i as f64 / 64.0 * std::f64::consts::TAU; (a.cos(), a.sin()) }).collect(),
    };
    pts.into_iter().map(|(x, y)| {
        let (lx, ly) = (x * s.half[0] as f64, y * s.half[1] as f64);
        (s.center[0] as f64 + cs * lx - sn * ly, s.center[1] as f64 + sn * lx + cs * ly)
    }).collect()
}

// -------------------------------------------------------------------------------------------- floating bars

fn floating_bar(ui: &mut Ui, id: &str, at: Pos2, pivot: Align2, add: impl FnOnce(&mut Ui)) {
    egui::Area::new(egui::Id::unique(id)).fixed_pos(at).pivot(pivot).order(egui::Order::Middle).show(ui.ctx(), |ui| {
        frosted().corner_radius(255).inner_margin(egui::Margin::symmetric(8, 4))
            .show(ui, |ui| { ui.horizontal(|ui| { ui.spacing_mut().item_spacing.x = 4.0; add(ui) }); });
    });
}

/// Zoom and hand-off pill at the bottom of the canvas.
fn view_bar(ui: &mut Ui, app: &mut App, canvas: Rect, geo: &ViewGeo) {
    floating_bar(ui, "view_bar", pos2(canvas.center().x, canvas.bottom() - 16.0), Align2::CENTER_BOTTOM, |ui| {
        if pill(ui, "Fit", app.view.fit).on_hover_text("Ctrl+0").clicked() { app.view.fit = true; }
        let actual = !app.view.fit && (app.view.zoom - 1.0).abs() < 1e-3;
        if pill(ui, "100%", actual).on_hover_text("Ctrl+1").clicked() { actual_size(app, geo); }
        ui.label(RichText::new(format!("{:.0} %", app.view.zoom * 100.0)).color(MUTED).size(12.5));
        ui.add_space(4.0);
        if crate::app::Handoff::Gallery.installed() && pill(ui, "Show in Gallery", false).on_hover_text("Open this photo in Cosmos Gallery").clicked() {
            app.handoff(crate::app::Handoff::Gallery);
        }
        // the other Cosmos Studio apps, only those that are installed
        let others: Vec<crate::app::Handoff> = crate::app::Handoff::ALL.into_iter().filter(|h| *h != crate::app::Handoff::Gallery && h.installed()).collect();
        if !others.is_empty() {
            let r = pill(ui, "Send to…", false);
            egui::Popup::menu(&r).show(|ui| {
                ui.set_min_width(200.0);
                for h in others {
                    if ui.button(h.label()).on_hover_text(h.app_name()).clicked() { app.handoff(h); ui.close(); }
                }
            });
        }
    });
}

/// Tool options (Affinity's context toolbar) as a floating pill at the top of the canvas.
fn context_bar(ui: &mut Ui, app: &mut App, engine: &mut Engine, canvas: Rect) {
    let at = pos2(canvas.center().x, canvas.top() + 14.0);
    match app.tool {
        Tool::Brush | Tool::Eraser | Tool::Clone | Tool::Heal => floating_bar(ui, "ctx_brush", at, Align2::CENTER_TOP, |ui| {
            mini_slider(ui, "Size", &mut app.brush.size, 4.0..=600.0, |v| format!("{v:.0} px"));
            mini_slider(ui, "Hardness", &mut app.brush.hardness, 0.0..=1.0, |v| format!("{:.0} %", v * 100.0));
            mini_slider(ui, "Flow", &mut app.brush.flow, 0.02..=1.0, |v| format!("{:.0} %", v * 100.0));
            match app.tool {
                Tool::Brush | Tool::Eraser => {
                    let pixel = app.sel_layer.and_then(|id| app.doc.layer(id)).is_some_and(|l| matches!(l.kind, LayerKind::Pixel(_))) && !app.edit_mask;
                    if pixel || app.sel_layer.is_none() {
                        mini_slider(ui, "Opacity", &mut app.brush.opacity, 0.05..=1.0, |v| format!("{:.0} %", v * 100.0));
                        if app.tool == Tool::Brush { ui.color_edit_button_rgb(&mut app.brush.color); }
                    } else {
                        ui.label(RichText::new(if app.tool == Tool::Brush { "Painting the mask: shows the layer" } else { "Erasing the mask: hides the layer" }).color(MUTED).size(12.0));
                    }
                }
                _ => {
                    if chip(ui, "Set source", app.picking_source).on_hover_text("Then tap where to copy from (or Alt+click)").clicked() { app.picking_source = !app.picking_source; }
                }
            }
            if chip(ui, "Pressure", app.brush.pressure_size).on_hover_text("Pen pressure changes the brush size (otherwise its flow)").clicked() { app.brush.pressure_size = !app.brush.pressure_size; }
        }),
        Tool::Select => floating_bar(ui, "ctx_select", at, Align2::CENTER_TOP, |ui| {
            if chip(ui, "Rectangle", !app.brush.ellipse).clicked() { app.brush.ellipse = false; }
            if chip(ui, "Ellipse", app.brush.ellipse).clicked() { app.brush.ellipse = true; }
            mini_slider(ui, "Feather", &mut app.brush.feather, 0.0..=200.0, |v| format!("{v:.0} px"));
            let has = app.selection.is_some();
            if ui.add_enabled(has, egui::Button::new("Invert").corner_radius(255)).on_hover_text("Ctrl+Shift+I").clicked() { shortcuts::run_simple("invert_selection", app); }
            if ui.add_enabled(has, egui::Button::new("Fill").corner_radius(255)).on_hover_text("Fill with the brush colour on a pixel layer").clicked() { app.fill_selection(); }
            if ui.add_enabled(has, egui::Button::new("Deselect").corner_radius(255)).on_hover_text("Ctrl+D").clicked() { app.selection = None; }
        }),
        Tool::Gradient => floating_bar(ui, "ctx_gradient", at, Align2::CENTER_TOP, |ui| gradient::bar(ui, app)),
        Tool::Text => floating_bar(ui, "ctx_text", at, Align2::CENTER_TOP, |ui| {
            let hint = if app.text_layer().is_some() { "Drag to move · corners change the size · tap elsewhere for another text" } else { "Tap the photo where the text should go" };
            ui.label(RichText::new(hint).color(MUTED).size(12.5));
        }),
        Tool::Crop => floating_bar(ui, "ctx_crop", at, Align2::CENTER_TOP, |ui| crop_bar(ui, app, engine)),
        Tool::Move => {
            let Some(id) = app.sel_layer else { return };
            if !app.doc.layer(id).is_some_and(|l| matches!(l.kind, LayerKind::Image { .. })) { return; }
            let pw = app.photo_size.0.max(1) as f32;
            floating_bar(ui, "ctx_move", at, Align2::CENTER_TOP, |ui| {
                let mut changed = false;
                if let Some(Layer { kind: LayerKind::Image { width, angle, .. }, .. }) = app.doc.layer_mut(id) {
                    let mut rel = *width / pw;
                    if mini_slider(ui, "Size", &mut rel, 0.02..=2.0, |v| format!("{:.0} %", v * 100.0)) { *width = rel * pw; changed = true; }
                    let mut deg = angle.to_degrees();
                    if mini_slider(ui, "Rotate", &mut deg, -180.0..=180.0, |v| format!("{v:.0}°")) { *angle = deg.to_radians(); changed = true; }
                }
                if changed { app.changed("Transform layer"); }
                ui.label(RichText::new("Drag to move · corners change the size").color(MUTED).size(12.0));
            });
        }
        Tool::WhiteBalance => floating_bar(ui, "ctx_wb", at, Align2::CENTER_TOP, |ui| {
            ui.label(RichText::new("Tap something that should be neutral grey or white").size(13.0));
        }),
        Tool::Zoom => floating_bar(ui, "ctx_zoom", at, Align2::CENTER_TOP, |ui| {
            ui.label(RichText::new("Tap to zoom in · Alt+tap to zoom out · pinch or wheel anywhere").size(13.0));
        }),
    }
}

fn crop_bar(ui: &mut Ui, app: &mut App, engine: &Engine) {
    let Some(src) = &engine.source else { return };
    let (sw, sh) = (src.w as f64, src.h as f64);
    let mut g = app.doc.develop.geom.clone();
    let (_, (uw, uh)) = geom::user_from_source(&g, sw, sh);
    let mut label = None;
    egui::ComboBox::from_id_salt("aspect").selected_text(ASPECTS.get(g.aspect).map(|a| a.0).unwrap_or("Free")).width(96.0).show_ui(ui, |ui| {
        for (i, (n, _)) in ASPECTS.iter().enumerate() {
            if ui.selectable_label(g.aspect == i, *n).clicked() { g.aspect = i; geom::apply_aspect(&mut g, uw, uh); label = Some("Crop aspect"); }
        }
    });
    let mut a = g.angle;
    if mini_slider(ui, "Straighten", &mut a, -45.0..=45.0, |v| format!("{v:.1}°")) {
        g.angle = a;
        // keep the box as large as the photo allows at this angle
        let r = (g.crop[2] as f64 * uw) / (g.crop[3] as f64 * uh);
        let (w, h) = (uw.min(uh * r), uh.min(uw / r));
        g.crop[2] = (w / uw) as f32;
        g.crop[3] = (h / uh) as f32;
        geom::constrain(&mut g, uw, uh);
        label = Some("Straighten");
    }
    if ui.add(egui::Button::new("Rotate left").corner_radius(255)).clicked() { g.rot90 = (g.rot90 + 3) % 4; g.crop = [0.5, 0.5, 1.0, 1.0]; g.angle = 0.0; label = Some("Rotate"); }
    if ui.add(egui::Button::new("Rotate right").corner_radius(255)).clicked() { g.rot90 = (g.rot90 + 1) % 4; g.crop = [0.5, 0.5, 1.0, 1.0]; g.angle = 0.0; label = Some("Rotate"); }
    if ui.add(egui::Button::new("Flip ↔").corner_radius(255)).clicked() { geom::flip(&mut g, true); label = Some("Flip"); }
    if ui.add(egui::Button::new("Flip ↕").corner_radius(255)).clicked() { geom::flip(&mut g, false); label = Some("Flip"); }
    if ui.add(egui::Button::new("Reset").corner_radius(255)).clicked() { g = Geometry::default(); label = Some("Reset crop"); }
    if let Some(l) = label { app.doc.develop.geom = g; app.changed(l); }
    if ui.add(egui::Button::new(bold("Done", 13.0).color(pal().on_accent)).fill(accent()).corner_radius(255)).clicked() { app.tool = crate::app::Tool::Move; app.view.fit = true; }
}

/// Compact slider for the floating bars.
pub fn mini_slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, fmt: impl Fn(f32) -> String) -> bool {
    ui.label(RichText::new(label).size(12.5).color(MUTED));
    let r = ui.add_sized(vec2(110.0, 30.0), egui::Slider::new(v, range).show_value(false));
    ui.label(RichText::new(fmt(*v)).size(12.5));
    r.changed()
}
