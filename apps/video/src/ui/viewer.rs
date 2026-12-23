//! Program monitor: shows the composited frame, transport controls, preview quality.
//! On-screen transform (like Resolve): click to select, drag to move, handles to scale/rotate,
//! snapping to the frame centre/edges, and centre-cross / thirds / safe-area guides.

use egui::{Color32, RichText, Sense, Ui, vec2};

use super::*;
use crate::app::{App, Quality, timecode};
use crate::anim::{Chan, Prop};
use crate::model::ClipKind;

pub fn ui(ui: &mut Ui, app: &mut App) {
    let ctx = ui.ctx().clone();
    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 8 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(CTRL_H);
            // Preview quality, snapping and guides live in one "View" menu so the panel title stays clear.
            let quality = match app.quality { Quality::Auto => "Auto", Quality::Full => "Full", Quality::Half => "Half", Quality::Quarter => "Quarter" };
            let guides_on = app.guides.iter().filter(|g| **g).count();
            let summary = if guides_on > 0 { format!("View · {quality} · {guides_on} guide{}", if guides_on > 1 { "s" } else { "" }) } else { format!("View · {quality}") };
            let btn = egui::Button::new(RichText::new(format!("{summary}  \u{E70D}")).size(13.0).color(TEXT)).fill(bg(3)).corner_radius(255).min_size(vec2(0.0, CTRL_H));
            egui::containers::menu::MenuButton::from_button(btn)
                .config(egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside))
                .ui(ui, |ui| {
                ui.set_min_width(240.0);
                section_label(ui, "Preview quality");
                for (q, n) in [(Quality::Auto, "Auto (half while playing)"), (Quality::Full, "Full"), (Quality::Half, "Half"), (Quality::Quarter, "Quarter")] {
                    if ui.selectable_value(&mut app.quality, q, n).changed() { app.frame_dirty = true; }
                }
                ui.separator();
                section_label(ui, "On-screen editing");
                if ui.checkbox(&mut app.viewer_snap, "Snap to frame").on_hover_text("While moving, scaling or rotating in the preview: snap to the frame centre and edges, 100% and 0/90°").changed() { app.save_view_prefs(); }
                ui.separator();
                section_label(ui, "Guides");
                let mut g = false;
                for (i, n) in ["Centre cross", "Thirds grid (3×3)", "Safe areas"].iter().enumerate() { g |= ui.checkbox(&mut app.guides[i], *n).changed(); }
                if g { app.save_view_prefs(); }
                ui.separator();
                section_label(ui, "Timeline");
                let mut on = app.skim_on;
                if ui.checkbox(&mut on, "Hover skimming (P)").on_hover_text("The viewer shows the frame under the mouse while it's over the timeline's tracks. The playhead stays where it is.").changed() { app.toggle_skim(); }
                ui.add_enabled_ui(app.skim_on, |ui| {
                    if ui.checkbox(&mut app.skim_audio, "Play audio while skimming").changed() { app.save_view_prefs(); }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // while skimming the viewer shows the frame under the mouse: say so, in the skimmer's colour
                match app.skim {
                    Some(t) => { ui.label(bold(timecode(t, app.proj.fps), 16.0).color(TEXT.gamma_multiply(0.75))).on_hover_text("Skimming: the frame under the mouse. The playhead hasn't moved."); }
                    None => { ui.label(bold(timecode(app.playhead, app.proj.fps), 16.0).color(accent_text())); }
                }
            });
        });
    });

    let avail = ui.available_size() - vec2(0.0, 52.0 + sp::S * 2.0);
    let aspect = app.proj.width as f32 / app.proj.height as f32;
    let mut size = vec2(avail.x - 20.0, (avail.x - 20.0) / aspect);
    if size.y > avail.y - 4.0 { size = vec2((avail.y - 4.0) * aspect, avail.y - 4.0); }
    let size = size.max(vec2(32.0, 18.0));
    let ppp = ctx.pixels_per_point();
    app.viewer_px = ((size.x * ppp) as u32, (size.y * ppp) as u32);

    ui.vertical_centered(|ui| {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        ui.painter().rect_filled(rect, 4.0, Color32::BLACK);
        if let Some(tex) = app.program_tex {
            ui.painter().image(tex, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        if app.proj.clips.is_empty()
            && !reopen_card(ui, app, rect) {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Import media to get started", egui::FontId::proportional(15.0), MUTED);
            }
        transform_tools(ui, app, rect, &resp);
        if resp.double_clicked() { app.toggle_play(); }
    });

    ui.add_space(sp::S);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::S;
        let total = 44.0 * 4.0 + 52.0 + sp::S * 4.0;
        ui.add_space((ui.available_width() - total).max(0.0) * 0.5);
        let b = |ui: &mut Ui, s: &str, hint: &str| ui.add_sized(vec2(44.0, 44.0), egui::Button::new(RichText::new(s).size(16.0)).fill(bg(3)).corner_radius(255)).on_hover_text(hint);
        if b(ui, ic::PREV, "Go to start (Home)").clicked() { app.stop(); app.seek(0.0); }
        if b(ui, ic::LEFT, "Previous frame (Left)").clicked() { app.step_frames(-1.0); }
        let play = ui.add_sized(vec2(52.0, 52.0), egui::Button::new(RichText::new(if app.playing { ic::PAUSE } else { ic::PLAY }).size(20.0).color(Color32::BLACK))
            .fill(TEXT).corner_radius(255));
        if play.on_hover_text("Play / Stop (Space)").clicked() { app.toggle_play(); }
        if b(ui, ic::RIGHT, "Next frame (Right)").clicked() { app.step_frames(1.0); }
        if b(ui, ic::NEXT, "Go to end (End)").clicked() { app.stop(); app.seek(app.proj.end()); }
    });
}

/// Start screen: "Reopen last project" (SUITE.md: offered, never opened by itself). Returns
/// false when there's nothing to offer.
fn reopen_card(ui: &mut Ui, app: &mut App, rect: egui::Rect) -> bool {
    let Some(path) = app.reopen_offer.clone().filter(|_| app.project_path.is_none() && app.lib.items.is_empty()) else { return false };
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let size = vec2(rect.width().min(380.0) - 16.0, 124.0);
    if size.x < 200.0 || rect.height() < size.y + 16.0 { return false; }
    let card = egui::Rect::from_center_size(rect.center(), size);
    let mut open = false;
    let mut dismiss = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
        egui::Frame::new().fill(bg(3)).corner_radius(R_GROUP).inner_margin(sp::L).show(ui, |ui| {
            ui.set_width(card.width() - sp::L * 2.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::OPEN).size(18.0).color(accent_text()));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(bold("Reopen last project", 15.0));
                    ui.add(egui::Label::new(RichText::new(&name).color(MUTED).size(13.0)).truncate()).on_hover_text(path.display().to_string());
                });
            });
            ui.add_space(sp::S);
            ui.horizontal(|ui| {
                if accent_button(ui, "Reopen", vec2(112.0, CTRL_H)).clicked() { open = true; }
                if ui.add(egui::Button::new(RichText::new("Not now").size(13.0)).fill(bg(4)).corner_radius(255).min_size(vec2(0.0, CTRL_H))).clicked() { dismiss = true; }
            });
        });
    });
    if open {
        app.leave(crate::app::Leave::Open { path, same_view: true });
    }
    if dismiss { app.reopen_offer = None; }
    true
}

// ---------------------------------------------------------------------------------------------
// On-screen transform: click to select what's under the pointer, drag to move, corner handles to
// scale, the round handle above to rotate. Snaps to the frame's centre and edges (toggle "Snap").

/// Geometry of a visual clip in project pixels (y down) at the playhead: the pivot (anchor point,
/// where "position" is), visible quad corners, rotation.
struct Geo { center: egui::Pos2, corners: [egui::Pos2; 4], angle: f32, title: bool }

fn rot(v: egui::Vec2, a: f32) -> egui::Vec2 { vec2(v.x * a.cos() - v.y * a.sin(), v.x * a.sin() + v.y * a.cos()) }

fn geo(app: &App, c: &crate::model::Clip) -> Option<Geo> {
    let (w, h) = (app.proj.width as f32, app.proj.height as f32);
    let x = c.xf_at(app.playhead, app.proj.fps.max(1.0)); // keyframed values at the playhead
    let ctr = x.center();
    let mid = egui::pos2(w * 0.5 + ctr[0], h * 0.5 - ctr[1]); // picture centre
    let center = egui::pos2(w * 0.5 + x.pos[0], h * 0.5 - x.pos[1]); // pivot
    let a = -x.rot.to_radians(); // same convention as the compositor's vertex shader
    if c.kind == ClipKind::Title {
        // approximate text box (titles are laid out by DirectWrite at render time)
        let t = c.title.as_ref()?;
        let mult = match t.style { crate::model::TitleStyle::BigTitle => 1.6, crate::model::TitleStyle::LowerThird => 0.6, _ => 1.0 };
        let fs = t.size * mult * h / 1080.0;
        let lines = t.text.lines().count().max(1) as f32;
        let chars = t.text.lines().map(|l| l.chars().count()).max().unwrap_or(1).max(1) as f32;
        let half = vec2((fs * 0.55 * chars).min(w) * 0.5 + fs * 0.3, fs * 1.25 * lines * 0.5 + fs * 0.15) * x.zoom;
        let cs = [vec2(-half.x, -half.y), vec2(half.x, -half.y), vec2(half.x, half.y), vec2(-half.x, half.y)];
        return Some(Geo { center, corners: cs.map(|d| mid + rot(d, a)), angle: a, title: true });
    }
    let m = app.lib.items.get(c.media?)?;
    let (dw, dh) = m.disp_size();
    if dw == 0 || dh == 0 { return None; }
    let fit = (w / dw as f32).min(h / dh as f32) * x.zoom;
    let size = vec2(dw as f32 * fit, dh as f32 * fit);
    let (l, t, r, b) = ((x.crop[0] - 0.5) * size.x, (x.crop[1] - 0.5) * size.y, (0.5 - x.crop[2]) * size.x, (0.5 - x.crop[3]) * size.y);
    let corners = [vec2(l, t), vec2(r, t), vec2(r, b), vec2(l, b)].map(|d| mid + rot(d, a));
    Some(Geo { center, corners, angle: a, title: false })
}

fn inside(p: egui::Pos2, q: &[egui::Pos2; 4]) -> bool {
    let mut s = 0i32;
    for i in 0..4 {
        let (a, b) = (q[i], q[(i + 1) % 4]);
        let cr = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        s += if cr >= 0.0 { 1 } else { -1 };
    }
    s.abs() == 4
}

#[derive(Clone, Copy)]
enum VDrag {
    Move { id: u32, start: [f32; 2], acc: egui::Vec2 },
    Scale { id: u32, start_zoom: f32, start_size: f32, start_dist: f32 },
    Rotate { id: u32, start_rot: f32, start_ang: f32 },
}

fn transform_tools(ui: &mut Ui, app: &mut App, rect: egui::Rect, resp: &egui::Response) {
    let ctx = ui.ctx().clone();
    let painter = ui.painter_at(rect);
    let (w, h) = (app.proj.width as f32, app.proj.height as f32);
    let s = rect.width() / w; // screen points per project pixel
    let to_s = |p: egui::Pos2| rect.min + p.to_vec2() * s;
    let to_p = |p: egui::Pos2| egui::pos2((p.x - rect.left()) / s, (p.y - rect.top()) / s);

    // guides
    let gs = egui::Stroke::new(1.0, Color32::from_white_alpha(90));
    if app.guides[0] {
        painter.line_segment([rect.center_top(), rect.center_bottom()], gs);
        painter.line_segment([rect.left_center(), rect.right_center()], gs);
    }
    if app.guides[1] {
        for k in [1.0 / 3.0, 2.0 / 3.0] {
            let x = rect.left() + rect.width() * k;
            let y = rect.top() + rect.height() * k;
            painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())], gs);
            painter.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], gs);
        }
    }
    if app.guides[2] {
        for k in [0.93, 0.90] {
            painter.rect_stroke(egui::Rect::from_center_size(rect.center(), rect.size() * k), 0.0, gs, egui::StrokeKind::Inside);
        }
    }
    // while playing or skimming the picture isn't the playhead's frame: no handles to grab
    if app.playing || app.skim.is_some() { return; }

    // visual clips at the playhead, topmost last (same order as the compositor)
    let t = app.playhead;
    let fps = app.proj.fps.max(1.0);
    let mut stack: Vec<u32> = Vec::new();
    for ti in app.proj.video_tracks() {
        if app.proj.tracks[ti].hide { continue; }
        for c in app.proj.clips.iter().filter(|c| c.track == ti && c.kind != ClipKind::Audio && c.active_at(t)) { stack.push(c.id); }
    }

    let drag_id = resp.id.with("vdrag");
    let mut drag: Option<VDrag> = ctx.data(|d| d.get_temp(drag_id)).flatten();
    let sel = app.sel.iter().copied().find(|id| stack.contains(id));
    let sel_geo = sel.and_then(|id| app.proj.clip(id).and_then(|c| geo(app, c)));

    // handles of the selected clip (screen space)
    let handle_r = 7.0;
    let (corners_s, rot_handle) = match &sel_geo {
        Some(g) => {
            let cs = g.corners.map(to_s);
            let top_mid = cs[0] + (cs[1] - cs[0]) * 0.5;
            let up = rot(vec2(0.0, -1.0), g.angle);
            (Some(cs), (!g.title).then(|| top_mid + up * 26.0))
        }
        None => (None, None),
    };

    // start a gesture
    if (resp.drag_started() || resp.clicked())
        && let Some(p) = resp.interact_pointer_pos() {
            let pp = to_p(p);
            let mut gesture = None;
            if let (Some(id), Some(cs), Some(g)) = (sel, corners_s, &sel_geo) {
                let c = app.proj.clip(id).unwrap();
                let x = c.xf_at(t, fps);
                if rot_handle.is_some_and(|r| r.distance(p) < handle_r + 6.0) {
                    let ang = (p - to_s(g.center)).angle();
                    gesture = Some(VDrag::Rotate { id, start_rot: x.rot, start_ang: ang });
                } else if cs.iter().any(|h| h.distance(p) < handle_r + 6.0) {
                    let d = (p - to_s(g.center)).length().max(1.0);
                    gesture = Some(VDrag::Scale { id, start_zoom: x.zoom, start_size: c.title.as_ref().map_or(0.0, |t| t.size), start_dist: d });
                }
            }
            if gesture.is_none() {
                // pick the topmost clip under the pointer (keeps the current one if it's under too)
                let hit = stack.iter().rev().copied().find(|id| app.proj.clip(*id).and_then(|c| geo(app, c)).is_some_and(|g| inside(pp, &g.corners)));
                let pick = if sel.is_some_and(|id| app.proj.clip(id).and_then(|c| geo(app, c)).is_some_and(|g| inside(pp, &g.corners))) { sel } else { hit };
                if let Some(id) = pick {
                    if app.sel != vec![id] { app.sel = vec![id]; }
                    let c = app.proj.clip(id).unwrap();
                    gesture = Some(VDrag::Move { id, start: c.xf_at(t, fps).pos, acc: vec2(0.0, 0.0) });
                } else if resp.clicked() {
                    app.sel.clear();
                }
            }
            if resp.drag_started() {
                if gesture.is_some() { app.snapshot(); }
                drag = gesture;
            }
        }

    // continue the gesture
    let snap_px = 8.0 / s; // 8 screen points, in project pixels
    let mut snap_lines: Vec<[egui::Pos2; 2]> = Vec::new();
    // the frame of the release can still carry the last bit of movement
    if (resp.dragged() || resp.drag_stopped())
        && let Some(g) = drag.as_mut() {
            match g {
                VDrag::Move { id, start, acc } => {
                    *acc += ctx.input(|i| i.pointer.delta()) / s;
                    let mut pos = [start[0] + acc.x, start[1] - acc.y];
                    if app.viewer_snap
                        && let Some(c) = app.proj.clip(*id) {
                            let mut c2 = c.clone();
                            c2.anim.retain(|a| !matches!(a.p, Prop::PosX | Prop::PosY));
                            c2.pos = pos;
                            if let Some(gg) = geo(app, &c2) {
                                let xs: Vec<f32> = gg.corners.iter().map(|p| p.x).collect();
                                let ys: Vec<f32> = gg.corners.iter().map(|p| p.y).collect();
                                let (minx, maxx) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max));
                                let (miny, maxy) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MIN, f32::max));
                                // candidates: (clip feature, frame target)
                                let mut best_x: Option<(f32, f32)> = None;
                                for (f, target) in [(gg.center.x, w * 0.5), (minx, 0.0), (maxx, w), (minx, w * 0.5), (maxx, w * 0.5)] {
                                    let d = target - f;
                                    if d.abs() < snap_px && best_x.is_none_or(|b| d.abs() < b.0.abs()) { best_x = Some((d, target)); }
                                }
                                let mut best_y: Option<(f32, f32)> = None;
                                for (f, target) in [(gg.center.y, h * 0.5), (miny, 0.0), (maxy, h), (miny, h * 0.5), (maxy, h * 0.5)] {
                                    let d = target - f;
                                    if d.abs() < snap_px && best_y.is_none_or(|b| d.abs() < b.0.abs()) { best_y = Some((d, target)); }
                                }
                                if let Some((d, x)) = best_x { pos[0] += d; snap_lines.push([to_s(egui::pos2(x, 0.0)), to_s(egui::pos2(x, h))]); }
                                if let Some((d, y)) = best_y { pos[1] -= d; snap_lines.push([to_s(egui::pos2(0.0, y)), to_s(egui::pos2(w, y))]); }
                            }
                        }
                    if let Some(c) = app.proj.clip_mut(*id) {
                        // with position animated (X or Y), a drag keys both at the playhead
                        let f = c.key_frame_at(t, fps);
                        let (cx, cy) = (Chan::Clip(Prop::PosX), Chan::Clip(Prop::PosY));
                        if c.animated(cx) || c.animated(cy) {
                            for ch in [cx, cy] { if !c.animated(ch) { c.toggle_anim(ch, f); } }
                        }
                        c.set_value(cx, f, pos[0]);
                        c.set_value(cy, f, pos[1]);
                    }
                    app.frame_dirty = true;
                }
                VDrag::Scale { id, start_zoom, start_size, start_dist } => {
                    if let (Some(p), Some(c)) = (resp.interact_pointer_pos(), app.proj.clip(*id)) {
                        let pos = c.xf_at(t, fps).pos;
                        let center = to_s(egui::pos2(w * 0.5 + pos[0], h * 0.5 - pos[1]));
                        let mut k = ((p - center).length() / *start_dist).max(0.02);
                        let mut z = *start_zoom * k;
                        // snap to "fit" (100%)
                        if app.viewer_snap && c.kind != ClipKind::Title && (z - 1.0).abs() < 0.03 { z = 1.0; k = z / start_zoom.max(1e-3); }
                        let (sz, ss) = (*start_size, k);
                        if let Some(c) = app.proj.clip_mut(*id) {
                            let f = c.key_frame_at(t, fps);
                            if let Some(t) = c.title.as_mut() { t.size = (sz * ss).clamp(6.0, 600.0); } else { c.set_value(Chan::Clip(Prop::Scale), f, z.clamp(0.02, 20.0)); }
                        }
                        app.frame_dirty = true;
                    }
                }
                VDrag::Rotate { id, start_rot, start_ang } => {
                    if let (Some(p), Some(c)) = (resp.interact_pointer_pos(), app.proj.clip(*id)) {
                        let pos = c.xf_at(t, fps).pos;
                        let center = to_s(egui::pos2(w * 0.5 + pos[0], h * 0.5 - pos[1]));
                        let ang = (p - center).angle();
                        // screen angle grows clockwise; the clip's rotation is the opposite sign
                        let mut r = *start_rot - (ang - *start_ang).to_degrees();
                        r = ((r + 180.0).rem_euclid(360.0)) - 180.0;
                        // snap to 0/90/180 (Shift = 15° steps)
                        if ctx.input(|i| i.modifiers.shift) { r = (r / 15.0).round() * 15.0; }
                        else if app.viewer_snap { for t in [-180.0f32, -90.0, 0.0, 90.0, 180.0] { if (r - t).abs() < 3.0 { r = t; } } }
                        if let Some(c) = app.proj.clip_mut(*id) { let f = c.key_frame_at(t, fps); c.set_value(Chan::Clip(Prop::Rotation), f, r); }
                        app.frame_dirty = true;
                    }
                }
            }
        }
    if resp.drag_stopped() { drag = None; }
    ctx.data_mut(|d| d.insert_temp(drag_id, drag));

    for l in &snap_lines { painter.line_segment(*l, egui::Stroke::new(1.5, accent())); }

    // hover outline for what a click would pick
    if drag.is_none()
        && let Some(p) = resp.hover_pos() {
            let pp = to_p(p);
            if let Some(id) = stack.iter().rev().copied().find(|id| app.proj.clip(*id).and_then(|c| geo(app, c)).is_some_and(|g| inside(pp, &g.corners)))
                && Some(id) != sel
                    && let Some(g) = app.proj.clip(id).and_then(|c| geo(app, c)) {
                        let cs = g.corners.map(to_s);
                        painter.add(egui::Shape::closed_line(cs.to_vec(), egui::Stroke::new(1.0, Color32::from_white_alpha(120))));
                    }
        }

    // motion path of the selected clip: where its position goes, a dot per keyframe
    if let Some(c) = sel.and_then(|id| app.proj.clip(id)) {
        let (kx, ky) = (c.keys(Chan::Clip(Prop::PosX)), c.keys(Chan::Clip(Prop::PosY)));
        if !kx.is_empty() || !ky.is_empty() {
            let mut times: Vec<i32> = kx.iter().chain(ky).map(|k| k.t).collect();
            times.sort_unstable();
            times.dedup();
            let at = |f: f64| { let x = c.xf(f); to_s(egui::pos2(w * 0.5 + x.pos[0], h * 0.5 - x.pos[1])) };
            // keyframes past the clip's ends stay in the file, but the path only needs the clip itself
            let (f0, f1) = (times[0].max(0), times[times.len() - 1].min(c.last_frame(fps)));
            if f1 > f0 {
                let path: Vec<egui::Pos2> = (f0..=f1).map(|f| at(f as f64)).collect();
                painter.add(egui::Shape::line(path, egui::Stroke::new(1.5, accent().gamma_multiply(0.7))));
            }
            let now = c.local_frame(t, fps) as i32;
            for f in times {
                let pt = at(f as f64);
                let cur = f == now;
                painter.circle_filled(pt, if cur { 5.5 } else { 4.0 }, if cur { accent() } else { Color32::WHITE });
                painter.circle_stroke(pt, if cur { 5.5 } else { 4.0 }, egui::Stroke::new(1.5, accent()));
            }
        }
    }

    // selection: outline + handles (re-read geometry after this frame's edit)
    if let Some(g) = sel.and_then(|id| app.proj.clip(id).and_then(|c| geo(app, c))) {
        let cs = g.corners.map(to_s);
        painter.add(egui::Shape::closed_line(cs.to_vec(), egui::Stroke::new(2.0, accent())));
        for hpt in cs {
            painter.circle_filled(hpt, handle_r - 1.0, Color32::WHITE);
            painter.circle_stroke(hpt, handle_r - 1.0, egui::Stroke::new(1.5, accent()));
        }
        // anchor point (pivot) when it isn't the picture centre
        if sel.and_then(|id| app.proj.clip(id)).is_some_and(|c| c.xf_at(t, fps).anchor != [0.0, 0.0]) {
            let pc = to_s(g.center);
            for d in [vec2(7.0, 0.0), vec2(0.0, 7.0)] { painter.line_segment([pc - d, pc + d], egui::Stroke::new(1.5, Color32::WHITE)); }
            painter.circle_stroke(pc, 4.0, egui::Stroke::new(1.5, accent()));
        }
        if !g.title {
            let top_mid = cs[0] + (cs[1] - cs[0]) * 0.5;
            let rh = top_mid + rot(vec2(0.0, -1.0), g.angle) * 26.0;
            painter.line_segment([top_mid, rh], egui::Stroke::new(1.5, accent()));
            painter.circle_filled(rh, handle_r - 1.0, accent());
        }
        // hover feedback / cursor
        if let Some(p) = resp.hover_pos() {
            let rh = (!g.title).then(|| cs[0] + (cs[1] - cs[0]) * 0.5 + rot(vec2(0.0, -1.0), g.angle) * 26.0);
            if rh.is_some_and(|r| r.distance(p) < handle_r + 6.0) { ctx.set_cursor_icon(egui::CursorIcon::Alias); }
            else if cs.iter().any(|h| h.distance(p) < handle_r + 6.0) { ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe); }
            else if inside(to_p(p), &g.corners) { ctx.set_cursor_icon(egui::CursorIcon::Move); }
        }
        // live readout while transforming
        if let (Some(dg), Some(c)) = (drag, sel.and_then(|id| app.proj.clip(id))) {
            let x = c.xf_at(t, fps);
            let key = if c.any_animated() { "  ◆" } else { "" };
            let txt = match dg {
                VDrag::Move { .. } => format!("X {:.0}  Y {:.0}{key}", x.pos[0], x.pos[1]),
                VDrag::Scale { .. } => c.title.as_ref().map_or(format!("Zoom {:.0}%{key}", x.zoom * 100.0), |t| format!("Size {:.0}", t.size)),
                VDrag::Rotate { .. } => format!("{:.0}°{key}", x.rot),
            };
            let at = cs[2] + vec2(8.0, 8.0);
            let gal = painter.layout_no_wrap(txt, egui::FontId::proportional(12.0), Color32::WHITE);
            let br = egui::Rect::from_min_size(at, gal.size() + vec2(8.0, 4.0));
            painter.rect_filled(br, 4.0, Color32::from_black_alpha(190));
            painter.galley(br.min + vec2(4.0, 2.0), gal, Color32::WHITE);
        }
    }
}
