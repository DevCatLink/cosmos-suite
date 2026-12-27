//! Photo viewer and video player: full window, GPU-drawn. Photos open with the grid thumbnail at once,
//! then a screen-size image, and the full-resolution image only when you zoom past it.

use std::cell::Cell;
use std::time::{Duration, Instant};

use egui::{Color32, Mesh, Rect, RichText, Sense, Shape, TextureId, Ui, Vec2, pos2, vec2};

use super::*;
use crate::app::{App, ImgTex};
use galaxy_picker::index::{self, Kind};
use crate::work::Level;

thread_local! {
    /// Current "fit" scale (for keyboard zoom from fit).
    pub static FIT_HINT: Cell<f32> = const { Cell::new(1.0) };
}

/// Long side of the screen-size image (enough for the 1080p panel at 100–200 % zoom-out).
pub fn screen_long(app: &App) -> u32 { app.screen_px.0.max(app.screen_px.1).clamp(1280, 2560) }
/// Cap for the full-resolution texture (NX300M is 5472×3648).
pub const FULL_LONG: u32 = 7000;

pub fn ui(ui: &mut Ui, app: &mut App) {
    if app.close_req { app.close_req = false; app.close_viewer(); ui.ctx().request_repaint(); return; }
    let Some(v) = &app.viewer else { return };
    let id = v.current();
    let e = app.items[id as usize].e.clone();
    let video = e.kind == Kind::Video;
    // pointer activity shows the controls; in full screen they hide after 2.5 s
    let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed());
    if moved { app.viewer.as_mut().unwrap().active = Instant::now(); }
    let idle = app.viewer.as_ref().unwrap().active.elapsed();
    let playing = app.player.as_ref().is_some_and(|p| p.playing());
    let chrome = !app.fullscreen || idle < Duration::from_millis(2500) || (video && !playing);
    if app.fullscreen && chrome && idle < Duration::from_millis(2600) { ui.ctx().request_repaint_after(Duration::from_millis(2600) - idle); }

    let back = if app.fullscreen { Color32::BLACK } else { glass(bg(1), app) };
    if chrome && !app.fullscreen {
        egui::Panel::top("viewer_bar").exact_size(64.0).frame(egui::Frame::new().fill(back).inner_margin(egui::Margin::symmetric(16, 12)))
            .show(ui, |ui| top_bar(ui, app, id));
    }
    egui::CentralPanel::default().frame(egui::Frame::new().fill(back)).show(ui, |ui| {
        let full = ui.max_rect();
        // the info card takes the right 340 pt; the photo/video uses the rest
        let info = app.viewer.as_ref().is_some_and(|v| v.info);
        let area = if info { Rect::from_min_max(full.min, pos2(full.max.x - 346.0, full.max.y)) } else { full };
        if video { video_area(ui, app, id, area, chrome); } else { photo_area(ui, app, id, area, chrome); }
        if info {
            let r = Rect::from_min_max(pos2(full.max.x - 340.0, full.min.y + 4.0), pos2(full.max.x - 12.0, full.max.y - 12.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
            child.set_clip_rect(r);
            info_panel(&mut child, app, id);
        }
        if chrome && app.fullscreen {
            // compact floating bar in full screen
            egui::Area::new(egui::Id::unique("fs_bar")).order(egui::Order::Foreground).fixed_pos(area.left_top() + vec2(14.0, 14.0)).show(ui.ctx(), |ui| {
                floating_bar().show(ui, |ui| ui.horizontal(|ui| {
                    if bar_pill(ui, &format!("{}  Back", ic::BACK), TEXT).clicked() { app.close_req = true; app.fullscreen = false; ui.ctx().request_repaint(); }
                    if bar_pill(ui, &format!("{}  Exit full screen", ic::UNFULLSCREEN), TEXT).clicked() { app.fullscreen = false; }
                    let fav = app.is_fav(id);
                    if bar_pill(ui, if fav { ic::HEART_FILL } else { ic::HEART }, if fav { accent() } else { TEXT }).on_hover_text(if fav { "Remove from favourites (H)" } else { "Add to favourites (H)" }).clicked() { app.toggle_fav(&[id]); }
                }));
            });
        }
    });
    if let Some(v) = &app.viewer { if v.list.is_empty() { app.close_viewer(); } }
    if let Some(left) = app.slide_tick() { ui.ctx().request_repaint_after(left); }
}

fn top_bar(ui: &mut Ui, app: &mut App, id: u32) {
    let e = app.items[id as usize].e.clone();
    let video = e.kind == Kind::Video;
    let (pos, n) = app.viewer.as_ref().map(|v| (v.pos, v.list.len())).unwrap_or((0, 1));
    ui.horizontal_centered(|ui| {
        if icon_button(ui, ic::BACK, "Back to the gallery (Esc)").clicked() { app.close_req = true; ui.ctx().request_repaint(); return; }
        ui.add_space(8.0);
        let info_on = app.viewer.as_ref().is_some_and(|v| v.info);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.set_max_width((ui.available_width() - 518.0).max(120.0));
            let name = e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            ui.add(egui::Label::new(bold(name, 15.0)).truncate());
            // the date is in the info card when it is open: say it only once
            let sub = if info_on { format!("{} of {}", pos + 1, n) } else { format!("{} · {} of {}", index::datetime_label(e.taken), pos + 1, n) };
            ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(MUTED)).truncate());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // videos have full screen in their own controls: one button, not two
            if !video && icon_button(ui, if app.fullscreen { ic::UNFULLSCREEN } else { ic::FULLSCREEN }, "Full screen (F11)").clicked() { app.fullscreen = !app.fullscreen; }
            let more = icon_button(ui, ic::MORE, "More");
            egui::Popup::menu(&more).show(|ui| {
                ui.set_min_width(240.0);
                ui.set_max_width(300.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                if menu_item(ui, ic::ALBUM, "Add to album…", false) { app.ask = Some(crate::app::Ask::AddTo(vec![id])); ui.close(); }
                if menu_item(ui, ic::COPY, "Copy", false) { app.copy(&[id]); ui.close(); }
                if menu_item(ui, ic::COPY, "Copy file path", false) { crate::sys::copy_text(app.hwnd, &e.path.display().to_string()); app.toast("Path copied."); ui.close(); }
                if menu_item(ui, ic::FOLDER, "Open file location", false) { app.show_in_folder(&[id]); ui.close(); }
                if app.sib.mail && menu_item(ui, ic::MAIL, "Email", false) { app.email(&[id]); ui.close(); }
                if !video && app.sib.select && menu_item(ui, ic::SEARCH, "Search this image", false) { app.search_image(id); ui.close(); }
                if !video && menu_item(ui, ic::ROTATE, "Rotate left", false) { app.rotate(-1); ui.close(); }
                if !video && menu_item(ui, ic::SLIDESHOW, "Slideshow", false) { crate::shortcuts::run("slideshow", app); ui.close(); }
                menu_sep(ui);
                if menu_item(ui, ic::SETTINGS, "Settings", false) { app.settings_open = true; ui.close(); }
            });
            if icon_button(ui, ic::DELETE, "Delete (Del)").clicked() { app.ask_delete(vec![id]); }
            if icon_button(ui, ic::SHARE, "Share (Ctrl+Shift+S)").clicked() { app.share(&[id]); }
            let fav = app.is_fav(id);
            let hb = ui.add_sized(vec2(40.0, 40.0), egui::Button::new(RichText::new(if fav { ic::HEART_FILL } else { ic::HEART }).size(16.0).color(if fav { accent() } else { TEXT }))
                .fill(if fav { accent_bg() } else { bg(3) }).stroke(egui::Stroke::NONE).corner_radius(PILL)).on_hover_text(if fav { "Remove from favourites (H)" } else { "Add to favourites (H)" });
            if hb.clicked() { app.toggle_fav(&[id]); }
            let ib = ui.add_sized(vec2(40.0, 40.0), egui::Button::new(RichText::new(ic::INFO).size(16.0).color(if info_on { accent_text() } else { TEXT }))
                .fill(if info_on { accent_bg() } else { bg(3) }).stroke(egui::Stroke::NONE).corner_radius(PILL)).on_hover_text("Info (I)");
            if ib.clicked() { if let Some(v) = &mut app.viewer { v.info = !v.info; } }
            if !video && icon_button(ui, ic::ROTATE, "Rotate right (Ctrl+R)").clicked() { app.rotate(1); }
            let can_edit = if video { app.sib.video } else { app.sib.photo };
            if can_edit && accent_pill(ui, &format!("{}  Edit", ic::EDIT)).on_hover_text(if video { "Edit in Cosmos Studio (E)" } else { "Edit in Cosmos Photo (E)" }).clicked() { app.edit(&[id]); }
            if e.kind == Kind::Raw && app.sib.develop && icon_button(ui, ic::CAMERA, "Develop RAW with a look (D)").clicked() { app.develop(&[id]); }
        });
    });
}

// ---------------------------------------------------------------- photos

/// Best texture available for `id`: full resolution, screen size, or the grid thumbnail.
fn best_tex(app: &App, id: u32, want_full: bool) -> Option<ImgTex> {
    if want_full { if let Some((fid, t)) = app.full { if fid == id { return Some(t); } } }
    if let Some(t) = app.images.get(&id) { return Some(*t); }
    if let Some((fid, t)) = app.full { if fid == id { return Some(t); } }
    app.thumbs.get(&id).map(|t| ImgTex { tex: t.tex, w: t.size[0] as u32, h: t.size[1] as u32 })
}

fn photo_area(ui: &mut Ui, app: &mut App, id: u32, area: Rect, chrome: bool) {
    let e = app.items[id as usize].e.clone();
    let resp = ui.interact(area, egui::Id::unique("photo_area"), Sense::click_and_drag());
    let v = app.viewer.as_ref().unwrap();
    // ask for the screen image of this photo and its neighbours (current one last = first served)
    let mut want = Vec::new();
    for d in [1isize, -1, 0] {
        let i = v.pos as isize + d;
        if let Some(&nid) = (i >= 0).then(|| v.list.get(i as usize)).flatten() {
            if app.items[nid as usize].e.kind != Kind::Video && !app.images.contains_key(&nid) && !app.img_failed.contains(&(nid, Level::Screen)) {
                want.push((nid, Level::Screen));
            }
        }
    }
    let Some(tex) = best_tex(app, id, true) else {
        app.img_want = want;
        let msg = if app.img_failed.contains(&(id, Level::Screen)) { "This photo can't be opened. For HEIC install \"HEIF Image Extensions\", for RAW \"Raw Image Extension\" (Microsoft Store)." } else { "" };
        ui.painter().text(area.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(14.0), MUTED);
        return;
    };
    let v = app.viewer.as_mut().unwrap();
    // natural (upright) pixel size of the photo
    let (nw, nh) = if e.width > 0 && e.height > 0 && ((e.width >= e.height) == (tex.w >= tex.h)) { (e.width as f32, e.height as f32) } else { (tex.w as f32, tex.h as f32) };
    let (dw, dh) = if v.rot % 2 == 1 { (nh, nw) } else { (nw, nh) };
    let fit = (area.width() / dw).min(area.height() / dh).min(1.0);
    FIT_HINT.with(|f| f.set(fit));
    let mut scale = v.zoom.unwrap_or(fit);

    // ---- input: wheel / pinch zoom around the pointer, drag to pan, swipe to change photo
    let (scroll, zoom_d, pointer) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
    let mut factor = zoom_d;
    if resp.hovered() && scroll != 0.0 { factor *= (scroll * 0.0025).exp(); }
    if (factor - 1.0).abs() > 1e-4 {
        let new = (scale * factor).clamp(fit.min(0.05), 16.0);
        let anchor = pointer.unwrap_or(area.center());
        let c = area.center() + v.pan;
        let q = (anchor - c) / scale;
        v.pan = (anchor - q * new) - area.center();
        scale = new;
        v.zoom = if (new - fit).abs() < 1e-3 { None } else { Some(new) };
        v.active = Instant::now();
    }
    let zoomed = scale > fit * 1.001;
    let mut swipe_dx = 0.0;
    if resp.dragged() {
        if zoomed { v.pan += resp.drag_delta(); } else {
            swipe_dx = resp.total_drag_delta().map(|d| d.x).unwrap_or(0.0);
        }
    }
    let mut step = 0;
    if resp.drag_stopped() && !zoomed {
        let dx = resp.total_drag_delta().map(|d| d.x).unwrap_or(0.0);
        if dx.abs() > 80.0 { step = if dx < 0.0 { 1 } else { -1 }; }
    }
    if resp.double_clicked() {
        // double click / tap: fit ↔ 100 % at the pointer
        let anchor = pointer.unwrap_or(area.center());
        if zoomed { v.zoom = None; v.pan = Vec2::ZERO; scale = fit; }
        else {
            let new = 1.0f32.max(fit * 2.0).min(16.0);
            let c = area.center() + v.pan;
            let q = (anchor - c) / scale;
            v.pan = (anchor - q * new) - area.center();
            v.zoom = Some(new);
            scale = new;
        }
    }
    // keep the photo on screen
    let (w, h) = (dw * scale, dh * scale);
    let lim = vec2(((w - area.width()) / 2.0).max(0.0), ((h - area.height()) / 2.0).max(0.0));
    v.pan = vec2(v.pan.x.clamp(-lim.x, lim.x), v.pan.y.clamp(-lim.y, lim.y));
    if !zoomed { v.pan = Vec2::ZERO; }
    let rect = Rect::from_center_size(area.center() + v.pan + vec2(swipe_dx, 0.0), vec2(w, h));
    let rot = v.rot;

    // the full-resolution image only when the screen image would be magnified
    let screen_w = app.images.get(&id).map(|t| if rot % 2 == 1 { t.h } else { t.w } as f32).unwrap_or(0.0);
    let need_full = screen_w > 0.0 && w > screen_w * 1.05 && (e.width.max(e.height) > screen_long(app));
    if need_full && !app.full.is_some_and(|f| f.0 == id) && !app.img_failed.contains(&(id, Level::Full)) { want.push((id, Level::Full)); }
    app.img_want = want;
    let tex = best_tex(app, id, need_full).unwrap_or(tex);
    let painter = ui.painter_at(area);
    draw_rotated(&painter, tex.tex, rect, rot);

    // neighbour peeking while swiping
    if swipe_dx.abs() > 1.0 {
        let v = app.viewer.as_ref().unwrap();
        let ni = if swipe_dx < 0.0 { v.pos + 1 } else { v.pos.wrapping_sub(1) };
        if let Some(&nid) = v.list.get(ni) {
            if let Some(t) = best_tex(app, nid, false) {
                let (tw, th) = (t.w as f32, t.h as f32);
                let s = (area.width() / tw).min(area.height() / th).min(1.0);
                let off = if swipe_dx < 0.0 { area.width() } else { -area.width() };
                draw_rotated(&painter, t.tex, Rect::from_center_size(area.center() + vec2(off + swipe_dx, 0.0), vec2(tw * s, th * s)), 0);
            }
        }
    }

    // ---- floating controls: previous / next and the zoom pill
    if chrome {
        let n = app.viewer.as_ref().map(|v| v.list.len()).unwrap_or(1);
        if n > 1 && ui.rect_contains_pointer(area) {
            for (dir, icon, x) in [(-1, ic::LEFT, area.left() + 34.0), (1, ic::RIGHT, area.right() - 34.0)] {
                let r = Rect::from_center_size(pos2(x, area.center().y), vec2(46.0, 46.0));
                let br = ui.interact(r, egui::Id::unique(("nav", dir)), Sense::click());
                ui.painter().circle_filled(r.center(), 23.0, if br.hovered() { bg(4) } else { FROST });
                ui.painter().circle_stroke(r.center(), 23.0, egui::Stroke::new(1.0, FROST_EDGE));
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(16.0), TEXT);
                if br.clicked() { step = dir; }
            }
        }
        let fit_now = app.viewer.as_ref().is_some_and(|v| v.zoom.is_none());
        egui::Area::new(egui::Id::unique("zoom_bar")).order(egui::Order::Foreground)
            .fixed_pos(pos2(area.center().x, area.bottom() - 16.0)).pivot(egui::Align2::CENTER_BOTTOM)
            .show(ui.ctx(), |ui| {
                floating_bar().show(ui, |ui| ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let v = app.viewer.as_mut().unwrap();
                    if bar_pill(ui, ic::ZOOM_OUT, TEXT).on_hover_text("Zoom out (−)").clicked() { v.zoom = Some((scale * 0.8).max(0.02)); }
                    ui.label(RichText::new(format!("{:.0} %", scale * 100.0)).size(13.0)).on_hover_text("Zoom (wheel or pinch)");
                    if bar_pill(ui, ic::ZOOM_IN, TEXT).on_hover_text("Zoom in (+)").clicked() { v.zoom = Some((scale * 1.25).min(16.0)); }
                    let label = if fit_now { "100 %" } else { "Fit" };
                    if bar_pill(ui, &format!("{}  {label}", ic::FIT), TEXT).on_hover_text("Fit (0) / actual size (1) — or double-click the photo").clicked() {
                        if fit_now { v.zoom = Some(1.0); } else { v.zoom = None; }
                        v.pan = Vec2::ZERO;
                    }
                }));
            });
    }
    if step != 0 { app.step(step); }
}

/// Textured quad turned by `rot` quarter turns clockwise.
fn draw_rotated(p: &egui::Painter, tex: TextureId, rect: Rect, rot: u32) {
    let uvs = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];
    let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    let mut m = Mesh::with_texture(tex);
    for k in 0..4 {
        let uv = uvs[(k + 4 - rot as usize % 4) % 4];
        m.vertices.push(egui::epaint::Vertex { pos: corners[k], uv, color: Color32::WHITE });
    }
    m.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    p.add(Shape::mesh(m));
}

// ---------------------------------------------------------------- video

fn fmt_time(t: f64) -> String { index::duration_label(t as f32) }

fn video_area(ui: &mut Ui, app: &mut App, id: u32, area: Rect, chrome: bool) {
    let painter = ui.painter_at(area);
    let err = app.player.as_ref().and_then(|p| p.error());
    let (vw, vh) = app.player.as_ref().map(|p| p.size).unwrap_or((0, 0));
    if let (Some(t), true) = (app.video_tex, vw > 0) {
        let s = (area.width() / vw as f32).min(area.height() / vh as f32);
        painter.image(t.tex, Rect::from_center_size(area.center(), vec2(vw as f32 * s, vh as f32 * s)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    } else if let Some(t) = app.thumbs.get(&id) {
        let s = (area.width() / t.size[0]).min(area.height() / t.size[1]);
        painter.image(t.tex, Rect::from_center_size(area.center(), vec2(t.size[0] * s, t.size[1] * s)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(120));
    }
    if let Some(e) = &err {
        painter.text(area.center(), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(14.0), TEXT);
    }
    let resp = ui.interact(area.shrink2(vec2(0.0, 70.0)), egui::Id::unique("video_area"), Sense::click());
    if resp.double_clicked() { app.fullscreen = !app.fullscreen; }
    else if resp.clicked() { if let Some(p) = &mut app.player { p.toggle(); } }
    let playing = app.player.as_ref().is_some_and(|p| p.playing());
    if !playing && err.is_none() && app.video_tex.is_some() {
        painter.circle_filled(area.center(), 34.0, Color32::from_black_alpha(140));
        painter.text(area.center() + vec2(3.0, 0.0), egui::Align2::CENTER_CENTER, ic::PLAY, egui::FontId::proportional(26.0), Color32::WHITE);
    }
    // n-1 / n+1 with the keyboard (PageUp/PageDown) or these buttons
    if chrome { transport(ui, app, id, area); }
}

fn transport(ui: &mut Ui, app: &mut App, id: u32, area: Rect) {
    let width = (area.width() - 40.0).min(980.0);
    egui::Area::new(egui::Id::unique("transport")).order(egui::Order::Foreground)
        .fixed_pos(pos2(area.center().x, area.bottom() - 16.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ui.ctx(), |ui| {
            floating_bar().inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let Some(p) = &mut app.player else { return };
                    let (t, dur, playing) = (p.time(), p.duration(), p.playing());
                    if bar_pill(ui, if playing { ic::PAUSE } else { ic::PLAY }, TEXT).on_hover_text("Play / pause (Space, K)").clicked() { p.toggle(); }
                    if bar_pill(ui, ic::STEP_BACK, TEXT).on_hover_text("Previous frame (,)").clicked() { p.step(false); }
                    if bar_pill(ui, ic::STEP_FWD, TEXT).on_hover_text("Next frame (.)").clicked() { p.step(true); }
                    let v = app.viewer.as_mut().unwrap();
                    let shown = v.scrub.unwrap_or(t);
                    ui.label(RichText::new(format!(" {} / {} ", fmt_time(shown), fmt_time(dur))).size(12.5));
                    // seek bar takes the remaining width minus the right-hand controls
                    let right = 300.0;
                    let seek_w = (ui.available_width() - right).max(120.0);
                    let mut pos = shown as f32;
                    let r = chunky_slider(ui, &mut pos, 0.0..=(dur.max(0.01) as f32), seek_w);
                    if r.changed() {
                        v.scrub = Some(pos as f64);
                        p.seek(pos as f64, true);
                    }
                    if r.drag_stopped() || (r.clicked() && v.scrub.is_some()) {
                        if let Some(s) = v.scrub.take() { p.seek(s, false); }
                    }
                    // hover preview above the seek bar
                    if let Some(hp) = r.hover_pos() {
                        let rail = r.rect.shrink2(vec2(12.0, 0.0));
                        let ht = (((hp.x - rail.left()) / rail.width()).clamp(0.0, 1.0) as f64) * dur;
                        let bucket = if dur > 0.0 { ((ht / dur) * 100.0).round() as u32 } else { 0 };
                        v.hover_want = Some((bucket, ht));
                        let tip = Rect::from_center_size(pos2(hp.x, r.rect.top() - 70.0), vec2(176.0, 108.0));
                        let lp = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("seek_tip")));
                        lp.rect_filled(tip.expand(4.0), 16.0, FROST);
                        lp.rect_stroke(tip.expand(4.0), 16.0, egui::Stroke::new(1.0, FROST_EDGE), egui::StrokeKind::Outside);
                        if let Some(ht_tex) = v.hover.get(&bucket) {
                            let s = (tip.width() / ht_tex.w as f32).min(tip.height() / ht_tex.h as f32);
                            let ir = Rect::from_center_size(tip.center(), vec2(ht_tex.w as f32 * s, ht_tex.h as f32 * s));
                            lp.image(ht_tex.tex, ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        }
                        lp.text(tip.center_bottom() + vec2(0.0, -4.0), egui::Align2::CENTER_BOTTOM, fmt_time(ht), egui::FontId::proportional(12.0), Color32::WHITE);
                    } else {
                        v.hover_want = None;
                    }
                    // speed
                    let speed = v.speed;
                    let sp = bar_pill(ui, &format!("{speed}×"), TEXT).on_hover_text("Speed");
                    egui::Popup::menu(&sp).show(|ui| {
                        ui.set_min_width(140.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for s in [0.5f32, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0] {
                            let on = (s - speed).abs() < 0.01;
                            if menu_item(ui, if on { ic::CHECK } else { "" }, &format!("{s}×"), false) { p.set_rate(s as f64); v.speed = s; ui.close(); }
                        }
                    });
                    let lp = app.settings.loop_video;
                    if bar_pill(ui, ic::LOOP, if lp { accent() } else { MUTED }).on_hover_text("Loop (Ctrl+L)").clicked() {
                        app.settings.loop_video = !lp; p.set_loop(!lp); app.settings.save();
                    }
                    let muted = app.settings.muted;
                    if bar_pill(ui, if muted { ic::MUTE } else { ic::VOLUME }, TEXT).on_hover_text("Mute (M)").clicked() {
                        app.settings.muted = !muted; p.set_muted(!muted);
                    }
                    let mut vol = if app.settings.muted { 0.0 } else { app.settings.volume };
                    let vr = chunky_slider(ui, &mut vol, 0.0..=1.0, 100.0).on_hover_text("Volume (Up / Down)");
                    if vr.changed() { app.settings.volume = vol; app.settings.muted = false; p.set_volume(vol); p.set_muted(false); }
                    if vr.drag_stopped() { app.settings.save(); }
                    if bar_pill(ui, if app.fullscreen { ic::UNFULLSCREEN } else { ic::FULLSCREEN }, TEXT).on_hover_text("Full screen (F)").clicked() { app.fullscreen = !app.fullscreen; }
                });
            });
        });
    let _ = id;
}

// ---------------------------------------------------------------- info panel

fn info_panel(ui: &mut Ui, app: &mut App, id: u32) {
    let e = app.items[id as usize].e.clone();
    // EXIF is read on a short-lived thread (never block the UI on disk)
    let need = app.viewer.as_ref().is_some_and(|v| v.exif.as_ref().map(|x| x.0) != Some(id));
    if need && e.kind != Kind::Video {
        if let Some(v) = &mut app.viewer { v.exif = Some((id, None)); }
        let path = e.path.clone();
        let slot = EXIF_SLOT.with(|s| s.clone());
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || { let ex = crate::exif::read(&path); slot.lock().unwrap().push((id, ex)); ctx.request_repaint(); });
    }
    for (rid, ex) in EXIF_SLOT.with(|s| std::mem::take(&mut *s.lock().unwrap())) {
        if let Some(v) = &mut app.viewer { if rid == v.current() { v.exif = Some((rid, ex)); } }
    }
    let ex = app.viewer.as_ref().and_then(|v| v.exif.as_ref()).filter(|x| x.0 == id).and_then(|x| x.1.clone());
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_min_height(ui.available_height());
        ui.horizontal(|ui| {
            ui.label(bold("Details", 22.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new(ic::CLOSE).size(13.0)).corner_radius(PILL)).on_hover_text("Close (I)").clicked() {
                    if let Some(v) = &mut app.viewer { v.info = false; }
                }
            });
        });
        ui.add_space(16.0);
        let row = |ui: &mut Ui, icon: &str, title: &str, value: String| {
            if value.is_empty() { return; }
            ui.horizontal_top(|ui| {
                ui.label(RichText::new(icon).size(16.0).color(accent()));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(title).size(13.0).color(MUTED));
                    ui.add(egui::Label::new(RichText::new(value).size(15.0)).wrap());
                });
            });
            ui.add_space(8.0);
        };
        let name = e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        // the top bar shows the name (except in full screen)
        if app.fullscreen { row(ui, "\u{E8A5}", "Name", name); }
        row(ui, "\u{E787}", "Taken", index::datetime_label(e.taken));
        if let Some(x) = &ex {
            row(ui, ic::CAMERA, "Camera", x.camera());
            row(ui, "\u{E8B3}", "Lens", x.lens.clone());
            let mut parts = Vec::new();
            if let Some((n, d)) = x.exposure { if n > 0 && d > 0 { parts.push(if n >= d { format!("{:.1} s", n as f32 / d as f32) } else { format!("1/{:.0} s", d as f32 / n as f32) }); } }
            if let Some(f) = x.fnumber { parts.push(format!("f/{f:.1}")); }
            if let Some(i) = x.iso { parts.push(format!("ISO {i}")); }
            if let Some(b) = x.bias { if b.abs() > 0.01 { parts.push(format!("{b:+.1} EV")); } }
            row(ui, "\u{E9E9}", "Exposure", parts.join(" · "));
            let focal = match (x.focal, x.focal35) {
                (Some(f), Some(f35)) => format!("{f:.0} mm ({f35} mm full-frame equiv.)"),
                (Some(f), None) => format!("{f:.0} mm"),
                _ => String::new(),
            };
            row(ui, "\u{E71E}", "Focal length", focal);
            if let Some(fl) = x.flash { row(ui, "\u{E754}", "Flash", if fl & 1 == 1 { "Fired".into() } else { "Off".into() }); }
        }
        if e.width > 0 {
            let mp = e.width as f32 * e.height as f32 / 1e6;
            row(ui, "\u{E740}", "Size", if e.kind == Kind::Video { format!("{} × {}", e.width, e.height) } else { format!("{} × {} · {mp:.1} MP", e.width, e.height) });
        }
        if e.kind == Kind::Video {
            let d = app.player.as_ref().map(|p| p.duration()).filter(|d| *d > 0.0).unwrap_or(e.duration as f64);
            row(ui, ic::VIDEO, "Length", fmt_time(d));
        }
        let ext = e.path.extension().map(|x| x.to_string_lossy().to_uppercase()).unwrap_or_default();
        row(ui, "\u{E7C3}", "File", format!("{} · {ext}", human_size(e.size)));
        if let Some(j) = &e.junk { row(ui, ic::HIDDEN, "Hidden from the gallery", j.clone()); }
        ui.add_space(4.0);
        let folder = e.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(ic::FOLDER).size(16.0).color(accent()));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new("Folder").size(13.0).color(MUTED));
                if ui.add(egui::Link::new(RichText::new(folder).size(14.0))).on_hover_text("Open file location").clicked() { app.show_in_folder(&[id]); }
            });
        });
    });
}

/// Finished EXIF reads: item id and what was found.
type ExifSlot = std::sync::Arc<std::sync::Mutex<Vec<(u32, Option<crate::exif::Exif>)>>>;

thread_local! {
    static EXIF_SLOT: ExifSlot = Default::default();
}

pub fn human_size(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 { format!("{:.2} GB", b / 1e9) } else if b >= 1e6 { format!("{:.1} MB", b / 1e6) } else { format!("{:.0} KB", b / 1e3) }
}

