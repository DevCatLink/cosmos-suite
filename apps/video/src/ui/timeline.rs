//! Timeline: tracks, clips, playhead, editing gestures and drop targets.

use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use super::*;
use crate::anim::{Anim, Chan, Prop};
use crate::app::{App, DragItem, KeyMenu, MarkerMenu, Tool, timecode};
use crate::edit;
use crate::model::*;

const HEADER_W: f32 = 132.0;
const RULER_H: f32 = 26.0;
const VIDEO_H: f32 = 62.0;
const AUDIO_H: f32 = 50.0;
const EDGE_PX: f32 = 8.0;
const MIN_ROW: f32 = 30.0;
const SNAP_PX: f32 = 10.0;

#[derive(Clone)]
enum Drag {
    Scrub,
    Move { grab_t: f64, grab_track: usize, orig: Vec<(u32, f64, usize)>, moved: bool, new_track: Option<usize> },
    TrimLeft { ids: Vec<u32>, orig: Vec<(u32, f64, f64, f64)>, grab_t: f64, ripple: bool, follow: Vec<(u32, f64)> },
    TrimRight { ids: Vec<u32>, orig: Vec<(u32, f64)>, grab_t: f64, ripple: bool, follow: Vec<(u32, f64)> },
    /// Selected keyframes of one clip moved in time (by whole frames). Keeps the clip's original
    /// keyframes so landing on / passing other keyframes is reversible until release.
    Keys { clip: u32, times: Vec<i32>, grab_x: f32, orig: Vec<Anim<Prop>>, orig_fx: Vec<Vec<Anim<u8>>>, d: i32 },
}

/// Keyframe diamonds sit on the bottom edge of the clip.
const KEY_R: f32 = 5.5;
const KEY_HIT: f32 = 11.0;

/// A timeline lane. `ghost` lanes (Some(is_audio)) only appear while dragging and create a track on drop.
struct Row { track: usize, top: f32, h: f32, ghost: Option<bool> }
const GHOST: usize = usize::MAX;

/// Only tracks that hold clips (or were added by the user) get a lane. Lanes shrink to fit the
/// panel (down to a touch-friendly minimum), then scroll vertically.
fn rows(p: &Project, top: f32, avail_h: f32, vscroll: f32, ghosts: bool, keep: &[usize]) -> (Vec<Row>, f32) {
    let vis = |i: &usize| p.track_visible(*i) || keep.contains(i);
    let vids: Vec<usize> = p.video_tracks().filter(vis).collect();
    let auds: Vec<usize> = p.audio_tracks().filter(vis).collect();
    let g = if ghosts { 1.0 } else { 0.0 };
    let full = (vids.len() as f32 + g * 0.6) * VIDEO_H + (auds.len() as f32 + g * 0.6) * AUDIO_H;
    let k = (avail_h / full.max(1.0)).clamp(MIN_ROW / AUDIO_H, 1.0);
    let (vh, ah) = (VIDEO_H * k, AUDIO_H * k);
    let mut out = Vec::new();
    let mut y = top - vscroll;
    if ghosts { out.push(Row { track: GHOST, top: y, h: vh * 0.6, ghost: Some(false) }); y += vh * 0.6; }
    for &t in vids.iter().rev() { out.push(Row { track: t, top: y, h: vh, ghost: None }); y += vh; }
    for &t in &auds { out.push(Row { track: t, top: y, h: ah, ghost: None }); y += ah; }
    if ghosts { out.push(Row { track: GHOST, top: y, h: ah * 0.6, ghost: Some(true) }); y += ah * 0.6; }
    (out, y - (top - vscroll))
}

/// Toolbar in four groups, every control CTRL_H tall: edit (Split, Delete, Enable) · add (Text,
/// Transition, Track) · tools (Select/Trim/Blade) · toggles (Snap, Linked, Keyframes) · zoom on the right.
/// Labels drop to icons when the panel is narrow so nothing truncates.
fn toolbar(ui: &mut Ui, app: &mut App) {
    let compact = ui.available_width() < 1380.0;
    let l = |s: &'static str| if compact { "" } else { s };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = sp::S;
        ui.set_min_height(CTRL_H);
        if tool(ui, ic::CUT, l("Split"), None, "Split (S or Ctrl+B): at the mouse while it's over the tracks, else at the playhead. Cuts the selected clips, or everything there on unlocked tracks.").clicked() { app.split(); }
        if tool(ui, ic::DELETE, l("Delete"), None, "Delete (Backspace) · Ripple delete (Shift+Backspace / Del)").clicked() { app.delete_selected(false); }
        if tool(ui, ic::POWER, l("Enable"), None, "Enable / disable the selected clips (D)").clicked() { app.toggle_enable(); }
        group_gap(ui);
        if tool(ui, ic::TEXT, l("Text"), None, "Add a title at the playhead").clicked() { app.add_title(TitleStyle::Centered, app.playhead, None); }
        if tool(ui, ic::TRANSITION, l("Transition"), None, "Cross dissolve on the selected clips (Ctrl+T)").clicked() {
            for id in app.sel.clone() { app.add_transition(id, FadeKind::Dissolve, None); }
        }
        if tool(ui, menu::MARKER, l("Marker"), None, "Marker at the playhead (M). M again names it; right-click a marker for its menu.").clicked() { app.marker_wanted = true; }
        let track_btn = egui::Button::new(RichText::new(if compact { ic::ADD.to_string() } else { format!("{}  Track", ic::ADD) }).size(13.0).color(TEXT))
            .fill(bg(3)).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(CTRL_H, CTRL_H));
        egui::containers::menu::MenuButton::from_button(track_btn).ui(ui, |ui| {
            if ui.button("Video track").clicked() { app.snapshot(); app.proj.add_track(false, true); ui.close(); }
            if ui.button("Audio track").clicked() { app.snapshot(); app.proj.add_track(true, true); ui.close(); }
        }).0.on_hover_text("Add a track");
        group_gap(ui);
        segmented(ui, |ui| {
            if pill(ui, "Select", app.tool == Tool::Select).on_hover_text("Select tool (A)").clicked() { app.tool = Tool::Select; }
            if pill(ui, "Trim", app.tool == Tool::Trim).on_hover_text("Trim tool (T)").clicked() { app.tool = Tool::Trim; }
            if pill(ui, "Blade", app.tool == Tool::Blade).on_hover_text("Blade tool (B)").clicked() { app.tool = Tool::Blade; }
        });
        group_gap(ui);
        if tool(ui, "", "Snap", Some(app.snapping), "Snapping (N)").clicked() { app.snapping = !app.snapping; }
        if tool(ui, "\u{E71B}", l("Linked"), Some(app.linked), "Move video and its audio together (Ctrl+Shift+L)").clicked() { app.linked = !app.linked; }
        if tool(ui, "\u{E890}", l("Skim"), Some(app.skim_on), "Hover skimming (P): the viewer shows the frame under the mouse; S splits there. Never moves the playhead.").clicked() { app.toggle_skim(); }
        if tool(ui, "◆", l("Keyframes"), Some(app.kf_show_all), "Show keyframes on every clip (the selected clip always shows its own). K adds one at the playhead.").clicked() { app.kf_show_all = !app.kf_show_all; }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = sp::S;
            if tool(ui, "", "Fit", None, "Zoom to fit (Shift+Z)").clicked() { app.fit_request = true; }
            let mut z = app.px_per_sec.ln();
            ui.spacing_mut().slider_width = if compact { 90.0 } else { 140.0 };
            if ui.add(egui::Slider::new(&mut z, (2.0f32).ln()..=(1200.0f32).ln()).show_value(false)).on_hover_text("Zoom (Ctrl+wheel or pinch)").changed() { app.px_per_sec = z.exp(); }
            ui.label(RichText::new("\u{E71E}").color(MUTED).size(14.0));
        });
    });
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 8 }).show(ui, |ui| toolbar(ui, app));

    let avail = ui.available_rect_before_wrap();
    let (resp, painter) = ui.allocate_painter(avail.size(), Sense::click_and_drag());
    let rect = resp.rect;
    let lane_x0 = rect.left() + HEADER_W;
    let lane_w = (rect.width() - HEADER_W).max(10.0);
    let fps = app.proj.fps;

    if app.fit_request {
        let end = app.proj.end().max(10.0);
        app.px_per_sec = (lane_w / (end as f32 * 1.05)).clamp(2.0, 1200.0);
        app.scroll = 0.0;
        app.fit_request = false;
    }

    // ---- zoom & scroll (Resolve / Premiere): the wheel scrolls the tracks up and down, Shift+wheel
    // scrolls in time (egui turns Shift+wheel into a sideways delta), Ctrl+wheel or a pinch zooms
    // around the pointer, and a touchpad two-finger pan moves both ways at once.
    let ctx = ui.ctx().clone();
    let mut wheel_y = 0.0;
    // (over the scrollbar too, which sits on top of the tracks; not under an open menu)
    if ui.rect_contains_pointer(rect) {
        let zoom = ctx.input(|i| i.zoom_delta());
        let scroll = ctx.input(|i| i.smooth_scroll_delta);
        if let Some(p) = ctx.pointer_hover_pos()
            && zoom != 1.0 {
                let t_at = app.scroll + ((p.x.max(lane_x0) - lane_x0) / app.px_per_sec) as f64;
                app.px_per_sec = (app.px_per_sec * zoom).clamp(2.0, 1200.0);
                app.scroll = (t_at - ((p.x.max(lane_x0) - lane_x0) / app.px_per_sec) as f64).max(0.0);
            }
        if zoom == 1.0 {
            if scroll.x != 0.0 { app.scroll = (app.scroll - (scroll.x / app.px_per_sec) as f64).max(0.0); }
            wheel_y = scroll.y;
        }
    }
    // follow the playhead while playing
    if app.playing {
        let x = lane_x0 + ((app.playhead - app.scroll) as f32) * app.px_per_sec;
        if x > rect.right() - 40.0 || x < lane_x0 { app.scroll = (app.playhead - 1.0).max(0.0); }
    }

    let px = app.px_per_sec;
    let scroll = app.scroll;
    let t_to_x = |t: f64| lane_x0 + ((t - scroll) as f32) * px;
    let x_to_t = |x: f32| scroll + ((x - lane_x0) / px) as f64;
    let lanes_h = rect.height() - RULER_H;
    let drag_peek: Option<Drag> = ctx.data(|d| d.get_temp::<Option<Drag>>(resp.id.with("drag"))).flatten();
    let dnd_active = egui::DragAndDrop::has_payload_of_type::<DragItem>(&ctx);
    let ghosts = dnd_active || matches!(drag_peek, Some(Drag::Move { .. }));
    let keep: Vec<usize> = match &drag_peek {
        Some(Drag::Move { orig, new_track, .. }) => orig.iter().map(|o| o.2).chain(new_track.iter().copied()).collect(),
        _ => Vec::new(),
    };
    let (_, total_h) = rows(&app.proj, rect.top() + RULER_H, lanes_h, 0.0, ghosts, &keep);
    // vertical: the headers (names, mute / lock) scroll with their tracks; the ruler stays put
    let vmax = (total_h - lanes_h).max(0.0);
    let bar_id = resp.id.with("vbar");
    let bar_track = Rect::from_min_max(pos2(rect.right() - 10.0, rect.top() + RULER_H + 4.0), pos2(rect.right() - 3.0, rect.bottom() - 4.0));
    let thumb_h = (bar_track.height() * lanes_h / total_h.max(1.0)).clamp(28.0_f32.min(bar_track.height()), bar_track.height());
    let bar = (vmax > 0.5).then(|| ui.interact(bar_track.expand2(vec2(3.0, 0.0)), bar_id, Sense::click_and_drag()));
    let mut vscroll = app.vscroll - wheel_y;
    if let Some(b) = &bar {
        let travel = (bar_track.height() - thumb_h).max(1.0);
        if b.dragged() { vscroll += b.drag_delta().y * vmax / travel; }
        else if b.clicked() {
            // click on the track: jump so the thumb centres there
            if let Some(p) = b.interact_pointer_pos() { vscroll = (p.y - bar_track.top() - thumb_h * 0.5) / travel * vmax; }
        }
    }
    vscroll = vscroll.clamp(0.0, vmax);
    app.vscroll = vscroll;
    let (rws, _) = rows(&app.proj, rect.top() + RULER_H, lanes_h, vscroll, ghosts, &keep);

    // ---- background & ruler
    painter.rect_filled(rect, 0.0, bg(1));
    painter.rect_filled(Rect::from_min_size(rect.min, vec2(HEADER_W, rect.height())), 0.0, bg(2));
    let ruler = Rect::from_min_max(pos2(lane_x0, rect.top()), pos2(rect.right(), rect.top() + RULER_H));
    painter.rect_filled(ruler, 0.0, bg(2));
    // corner: the project's length (the playhead time is shown once, in the viewer)
    painter.text(pos2(rect.left() + 12.0, rect.top() + RULER_H * 0.5), Align2::LEFT_CENTER, timecode(app.proj.end(), fps),
        FontId::proportional(12.0), MUTED);
    let steps = [1.0 / fps, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0];
    let step = *steps.iter().find(|s| (**s as f32) * px >= 90.0).unwrap_or(&600.0);
    let mut t = (scroll / step).floor() * step;
    while t_to_x(t) < rect.right() {
        let x = t_to_x(t);
        if x >= lane_x0 {
            painter.line_segment([pos2(x, ruler.top() + 12.0), pos2(x, ruler.bottom())], Stroke::new(1.0, line()));
            painter.text(pos2(x + 4.0, ruler.top() + 3.0), Align2::LEFT_TOP, timecode(t, fps), FontId::proportional(11.0), MUTED);
        }
        t += step;
    }

    let painter_all = painter.clone();
    let painter = painter.with_clip_rect(Rect::from_min_max(pos2(rect.left(), rect.top() + RULER_H), rect.max));
    // ---- track rows
    for r in &rws {
        if let Some(audio) = r.ghost {
            let g = Rect::from_min_size(pos2(lane_x0 + 4.0, r.top + 3.0), vec2(lane_w - 8.0, r.h - 6.0));
            painter.rect_stroke(g, 6.0, Stroke::new(1.0, MUTED.gamma_multiply(0.5)), StrokeKind::Inside);
            painter.text(g.center(), Align2::CENTER_CENTER, if audio { "+ Drop here for a new audio track" } else { "+ Drop here for a new video track" },
                FontId::proportional(12.0), MUTED);
            continue;
        }
        let tr = &app.proj.tracks[r.track];
        let row = Rect::from_min_size(pos2(rect.left(), r.top), vec2(rect.width(), r.h));
        painter.line_segment([row.left_bottom(), row.right_bottom()], Stroke::new(1.0, line()));
        let badge = Rect::from_min_size(pos2(rect.left() + 8.0, r.top + r.h * 0.5 - 10.0), vec2(28.0, 20.0));
        painter.rect_filled(badge, 5.0, if tr.audio { AUDIO } else { VIDEO });
        let short = if tr.audio { format!("A{}", app.proj.audio_tracks().position(|i| i == r.track).unwrap_or(0) + 1) }
                    else { format!("V{}", app.proj.video_tracks().position(|i| i == r.track).unwrap_or(0) + 1) };
        painter.text(badge.center(), Align2::CENTER_CENTER, short, FontId::new(11.0, egui::FontFamily::Name("bold".into())), Color32::WHITE);
        let compact = r.h < 44.0;
        painter.text(pos2(badge.right() + 6.0, if compact { r.top + r.h * 0.5 } else { r.top + r.h * 0.5 - 7.0 }), Align2::LEFT_CENTER, &tr.name, FontId::proportional(12.0), MUTED);
        if compact { continue; }
        // mute / lock / hide toggles (clickable areas below)
        let flag = |i: usize, on: bool, s: &str| {
            let fr = Rect::from_min_size(pos2(badge.right() + 6.0 + i as f32 * 26.0, r.top + r.h * 0.5 + 3.0), vec2(22.0, 16.0));
            painter.rect_filled(fr, 4.0, if on { accent_bg() } else { bg(3) });
            painter.text(fr.center(), Align2::CENTER_CENTER, s, FontId::proportional(11.0), if on { accent_text() } else { MUTED });
            fr
        };
        // Segoe Fluent glyphs instead of letters: Mute / Hide / Lock
        let _ = flag(0, if tr.audio { tr.mute } else { tr.hide }, if tr.audio { "\u{E74F}" } else { "\u{ED1A}" });
        let _ = flag(1, tr.lock, "\u{E72E}");
    }

    // ---- clips
    let sel = app.sel.clone();
    for c in &app.proj.clips {
        let Some(r) = rws.iter().find(|r| r.ghost.is_none() && r.track == c.track) else { continue };
        let x0 = t_to_x(c.start).max(lane_x0 - 2.0);
        let x1 = t_to_x(c.end());
        if x1 < lane_x0 || x0 > rect.right() { continue; }
        let cr = Rect::from_min_max(pos2(x0, r.top + 4.0), pos2(x1.min(rect.right() + 4.0), r.top + r.h - 4.0));
        let mut col = match c.kind { ClipKind::Video => VIDEO, ClipKind::Audio => AUDIO, ClipKind::Title => TITLE, ClipKind::Adjust => Color32::from_rgb(122, 92, 46) };
        if !c.enabled { col = bg(4); }
        painter.rect_filled(cr, 7.0, col);
        let media = c.media.and_then(|i| app.lib.items.get(i));
        // filmstrip: thumbnails tiled along the clip (falls back to the media thumbnail)
        if c.kind == ClipKind::Video
            && let Some(m) = media {
                let h = cr.height() - 6.0;
                let (dw, dh) = m.disp_size();
                let tw = if dh > 0 { h * dw as f32 / dh as f32 } else { h * 16.0 / 9.0 };
                if tw > 4.0 && h > 8.0 {
                    let strip_clip = painter.with_clip_rect(cr.shrink(2.0).intersect(rect));
                    let full_x0 = t_to_x(c.start);
                    let first = (((lane_x0.max(cr.left()) - full_x0) / tw).floor().max(0.0)) as i32;
                    let mut i = first;
                    loop {
                        let x = full_x0 + i as f32 * tw + 3.0;
                        if x > cr.right().min(rect.right()) { break; }
                        let src_t = c.src_in + ((x + tw * 0.5 - full_x0) / px) as f64 * c.rate();
                        let tex = if m.strip.is_empty() { m.thumb.as_ref().map(|t| t.id()) } else {
                            let k = m.strip.partition_point(|(st, _)| *st <= src_t).saturating_sub(1);
                            Some(m.strip[k].1.id())
                        };
                        if let Some(id) = tex {
                            strip_clip.image(id, Rect::from_min_size(pos2(x, cr.top() + 3.0), vec2(tw - 2.0, h)),
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(225));
                        }
                        i += 1;
                        if i - first > 400 { break; }
                    }
                }
            }
        // waveform
        if c.kind == ClipKind::Audio
            && let Some(m) = media {
                let peaks = &m.peaks;
                if !peaks.is_empty() {
                    let mid = cr.center().y;
                    let half = cr.height() * 0.42;
                    let mut x = cr.left().max(lane_x0) + 1.0;
                    let wave = Color32::from_rgb(127, 211, 162);
                    while x < cr.right() - 1.0 && x < rect.right() {
                        let st = c.src_at(x_to_t(x));
                        let i = (st * crate::media::probe::PEAKS_PER_SEC as f64) as isize;
                        if i >= 0 && (i as usize) < peaks.len() {
                            let vol = c.value(Chan::Clip(Prop::Volume), (x_to_t(x) - c.start) * fps);
                            let v = peaks[i as usize] as f32 / 255.0 * half * vol.min(2.0);
                            if v > 0.5 { painter.line_segment([pos2(x, mid - v), pos2(x, mid + v)], Stroke::new(1.5, wave)); }
                        }
                        x += 2.0;
                    }
                } else if m.audio_pending {
                    painter.text(cr.left_center() + vec2(8.0, 0.0), Align2::LEFT_CENTER, "reading audio…", FontId::proportional(11.0), Color32::WHITE);
                }
            }
        let fade_in = (c.fade_in > 0.0).then(|| (c.fade_in, c.fade_in_gl.as_deref().map(galaxy_transitions::pretty).unwrap_or_else(|| c.fade_in_kind.name().to_string())));
        let fade_out = (c.fade_out > 0.0).then(|| (c.fade_out, c.fade_out_gl.as_deref().map(galaxy_transitions::pretty).unwrap_or_else(|| c.fade_out_kind.name().to_string())));
        // label
        let name = match c.kind {
            ClipKind::Title => format!("T  {}", c.title.as_ref().map(|t| t.text.as_str()).unwrap_or("")),
            ClipKind::Adjust => {
                let names: Vec<&str> = c.fx.iter().map(|e| fx_def(e.kind).name).collect();
                if names.is_empty() { "Screen effect".to_string() } else { format!("{}  {}", ic::FX, names.join(" + ")) }
            }
            _ => media.map(|m| m.name.clone()).unwrap_or_default(),
        };
        let fx = if c.fx.is_empty() { String::new() } else { format!("  ·  {}", c.fx.iter().map(|e| fx_def(e.kind).name).collect::<Vec<_>>().join(", ")) };
        let text_x = cr.left().max(lane_x0) + 8.0;
        if cr.right() - text_x > 24.0 {
            if c.kind == ClipKind::Video {
                painter.rect_filled(Rect::from_min_max(pos2(cr.left().max(lane_x0), cr.top()), pos2(cr.right(), cr.top() + 20.0)), egui::CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }, Color32::from_black_alpha(120));
            }
            let speed = if (c.rate() - 1.0).abs() > 1e-6 { format!("{}  ·  ", speed_label(c.rate())) } else { String::new() };
            let galley = painter.layout_no_wrap(format!("{speed}{name}{fx}"), FontId::proportional(12.0), Color32::WHITE);
            let clip_rect = Rect::from_min_max(pos2(text_x, cr.top()), pos2(cr.right() - 4.0, cr.bottom()));
            painter.with_clip_rect(clip_rect).galley(pos2(text_x, cr.top() + 4.0), galley, Color32::WHITE);
        }
        // transitions: Resolve-style blocks at the clip edges (drawn over the label band)
        if let Some((d, k)) = fade_in { transition_block(&painter, cr, d * px, true, &k, false); }
        if let Some((d, k)) = fade_out { transition_block(&painter, cr, d * px, false, &k, false); }
        if sel.contains(&c.id) { painter.rect_stroke(cr, 7.0, Stroke::new(2.0, accent()), StrokeKind::Inside); }
        // keyframe diamonds (selected clip, or every clip with "Keyframes" on)
        if (sel.contains(&c.id) || app.kf_show_all) && c.any_animated() && cr.height() > 18.0 {
            let y = cr.bottom() - KEY_R - 3.0;
            let last = c.last_frame(fps);
            for t in c.key_times().into_iter().filter(|t| (0..=last).contains(t)) {
                let x = t_to_x(c.start + t as f64 / fps);
                if x < lane_x0 || x > rect.right() { continue; }
                let on = app.kf_sel.contains(&(c.id, t));
                diamond(&painter, pos2(x, y), if on { KEY_R + 1.0 } else { KEY_R },
                    Some(if on { accent() } else { Color32::WHITE }), Stroke::new(1.5, if on { Color32::WHITE } else { Color32::from_rgb(20, 20, 24) }));
            }
        }
    }

    // ---- interaction
    let pointer = ctx.pointer_interact_pos();
    let modifiers = ctx.input(|i| i.modifiers);
    let drag_id = resp.id.with("drag");
    let mut drag: Option<Drag> = ctx.data_mut(|d| d.get_temp(drag_id)).flatten();

    let hit_clip = |p: Pos2, app: &App| -> Option<(u32, i8)> {
        let r = rws.iter().find(|r| p.y >= r.top && p.y < r.top + r.h && r.ghost.is_none())?;
        let t = x_to_t(p.x);
        let c = app.proj.clips.iter().rfind(|c| c.track == r.track && t >= c.start && t < c.end())?;
        let (x0, x1) = (t_to_x(c.start), t_to_x(c.end()));
        let edge = if p.x - x0 < EDGE_PX.min((x1 - x0) / 3.0) { -1 } else if x1 - p.x < EDGE_PX.min((x1 - x0) / 3.0) { 1 } else { 0 };
        Some((c.id, edge))
    };
    let row_at = |y: f32| rws.iter().position(|r| y >= r.top && y < r.top + r.h);
    // the keyframe diamond under the pointer: (clip, frame)
    let hit_key = |p: Pos2, app: &App| -> Option<(u32, i32)> {
        if p.x < lane_x0 { return None; }
        let mut best: Option<(f32, u32, i32)> = None;
        for c in app.proj.clips.iter().filter(|c| (app.sel.contains(&c.id) || app.kf_show_all) && c.any_animated()) {
            let Some(r) = rws.iter().find(|r| r.ghost.is_none() && r.track == c.track) else { continue };
            let y = r.top + r.h - 4.0 - KEY_R - 3.0;
            if (p.y - y).abs() > KEY_HIT || r.h - 8.0 <= 18.0 { continue; }
            let last = c.last_frame(fps);
            for t in c.key_times().into_iter().filter(|t| (0..=last).contains(t)) {
                let d = (t_to_x(c.start + t as f64 / fps) - p.x).abs();
                if d <= KEY_HIT && best.is_none_or(|b| d < b.0) { best = Some((d, c.id, t)); }
            }
        }
        best.map(|b| (b.1, b.2))
    };

    // the marker under the pointer, on the ruler
    let hit_marker = |p: Pos2, app: &App| -> Option<f64> {
        if p.y >= rect.top() + RULER_H || p.x < lane_x0 { return None; }
        app.proj.markers.iter().map(|m| (m.t, (t_to_x(m.t) - p.x).abs())).filter(|(_, d)| *d <= 9.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(t, _)| t)
    };
    if std::mem::take(&mut app.marker_wanted) {
        app.marker(pos2(t_to_x(app.playhead).clamp(lane_x0, rect.right()), ruler.bottom() + 4.0));
    }
    if resp.double_clicked()
        && let Some(t) = pointer.and_then(|p| hit_marker(p, app)) {
            app.marker_menu = Some(MarkerMenu { pos: pos2(t_to_x(t), ruler.bottom() + 4.0), opened: std::time::Instant::now(), t, changed: false });
        }

    // right-click / long-press a diamond, a marker or a clip: our One UI menus
    if (resp.secondary_clicked() || resp.long_touched())
        && let Some(p) = pointer {
            if let Some((cid, t)) = hit_key(p, app) {
                if !app.kf_sel.contains(&(cid, t)) { app.kf_sel = vec![(cid, t)]; }
                if !app.sel.contains(&cid) { app.sel = vec![cid]; }
                app.key_menu = Some(KeyMenu { pos: p, opened: std::time::Instant::now(), clip: cid });
            } else if let Some(t) = hit_marker(p, app) {
                app.marker_menu = Some(MarkerMenu { pos: p, opened: std::time::Instant::now(), t, changed: false });
            } else if p.x >= lane_x0 && p.y >= rect.top() + RULER_H {
                match hit_clip(p, app) {
                    Some((id, _)) => if !app.sel.contains(&id) { app.sel = vec![id]; app.kf_sel.clear(); },
                    None => { app.sel.clear(); app.kf_sel.clear(); }
                }
                app.clip_menu = Some((p, std::time::Instant::now()));
            }
        }

    // header flag clicks
    if resp.clicked()
        && let Some(p) = pointer
            && p.x < lane_x0
                && let Some(ri) = row_at(p.y).filter(|ri| rws[*ri].ghost.is_none()) {
                    let r = &rws[ri];
                    let bx = rect.left() + 8.0 + 28.0 + 6.0;
                    let fy = r.top + r.h * 0.5 + 3.0;
                    if p.y >= fy && p.y <= fy + 16.0 {
                        let tr = &mut app.proj.tracks[r.track];
                        if p.x >= bx && p.x < bx + 22.0 { if tr.audio { tr.mute = !tr.mute } else { tr.hide = !tr.hide } }
                        if p.x >= bx + 26.0 && p.x < bx + 48.0 { tr.lock = !tr.lock; }
                        app.frame_dirty = true;
                    }
                }

    // hover cursor
    if let Some(p) = ctx.pointer_hover_pos()
        && rect.contains(p) && p.x >= lane_x0 && p.y > rect.top() + RULER_H && drag.is_none() {
            match (app.tool, hit_clip(p, app)) {
                (Tool::Blade, Some(_)) => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
                (_, Some((_, e))) if e != 0 => ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal),
                _ => {}
            }
        }

    let snap_points = |app: &App, exclude: &[u32]| -> Vec<f64> {
        let mut v = vec![0.0, app.playhead];
        for c in app.proj.clips.iter().filter(|c| !exclude.contains(&c.id)) { v.push(c.start); v.push(c.end()); }
        v.extend(app.proj.markers.iter().map(|m| m.t));
        v
    };
    let snap = |t: f64, pts: &[f64], on: bool| -> f64 {
        if !on { return t; }
        let thr = (SNAP_PX / px) as f64;
        pts.iter().copied().filter(|p| (p - t).abs() < thr).min_by(|a, b| (a - t).abs().partial_cmp(&(b - t).abs()).unwrap()).unwrap_or(t)
    };

    if (resp.drag_started() || (resp.clicked() && drag.is_none()))
        && let Some(p) = ctx.input(|i| i.pointer.press_origin()).or(pointer)
            && p.x >= lane_x0 {
                if p.y < rect.top() + RULER_H {
                    app.seek(hit_marker(p, app).unwrap_or(x_to_t(p.x).max(0.0)));
                    app.scrubbing = true;
                    drag = Some(Drag::Scrub);
                } else if let Some((cid, t)) = hit_key(p, app).filter(|_| app.tool != Tool::Blade) {
                    // keyframes: tap selects (Shift/Ctrl adds) and moves the playhead there; drag moves them
                    let multi = modifiers.shift || modifiers.ctrl;
                    if multi {
                        if let Some(i) = app.kf_sel.iter().position(|s| *s == (cid, t)) { if !resp.drag_started() { app.kf_sel.remove(i); } }
                        else { app.kf_sel.retain(|s| s.0 == cid); app.kf_sel.push((cid, t)); }
                    } else if !app.kf_sel.contains(&(cid, t)) || !resp.drag_started() {
                        // a plain tap selects just this one; dragging a selected one moves the whole selection
                        app.kf_sel = vec![(cid, t)];
                    }
                    if !app.sel.contains(&cid) { app.sel = vec![cid]; }
                    if let Some(c) = app.proj.clip(cid).cloned() {
                        if !resp.drag_started() && !multi { let tt = c.start + t as f64 / fps; app.stop(); app.seek(tt); }
                        if resp.drag_started() && !app.proj.tracks[c.track].lock {
                            let (orig, orig_fx) = (c.anim.clone(), c.fx.iter().map(|e| e.anim.clone()).collect());
                            app.snapshot();
                            drag = Some(Drag::Keys { clip: cid, times: app.kf_sel_times(cid), grab_x: p.x, orig, orig_fx, d: 0 });
                        }
                    }
                } else if let Some((id, edge)) = hit_clip(p, app) {
                    let locked = app.proj.clip(id).is_none_or(|c| app.proj.tracks[c.track].lock);
                    if app.tool == Tool::Blade {
                        if !locked {
                            app.snapshot();
                            let t = snap(x_to_t(p.x), &[app.playhead], app.snapping);
                            let ids = if app.linked { edit::with_links(&app.proj, &[id]) } else { vec![id] };
                            if edit::split_at(&mut app.proj, t, Some(&ids)).is_empty() { app.hist.cancel_last(); }
                        }
                    } else {
                        app.kf_sel.clear();
                        if modifiers.ctrl || modifiers.shift {
                            if let Some(i) = app.sel.iter().position(|x| *x == id) { app.sel.remove(i); } else { app.sel.push(id); }
                        } else if !app.sel.contains(&id) {
                            app.sel = vec![id];
                        }
                        if !locked && resp.drag_started() {
                            app.snapshot();
                            let ids = if app.linked { edit::with_links(&app.proj, &[id]) } else { vec![id] };
                            let ripple = app.tool == Tool::Trim;
                            let follow_after = |app: &App, ids: &[u32], from: f64| -> Vec<(u32, f64)> {
                                let tracks: Vec<usize> = ids.iter().filter_map(|i| app.proj.clip(*i)).map(|c| c.track).collect();
                                app.proj.clips.iter().filter(|c| tracks.contains(&c.track) && !ids.contains(&c.id) && c.start >= from - 1e-6).map(|c| (c.id, c.start)).collect()
                            };
                            let c = app.proj.clip(id).unwrap().clone();
                            drag = Some(match edge {
                                -1 => Drag::TrimLeft { orig: ids.iter().filter_map(|i| app.proj.clip(*i)).map(|c| (c.id, c.start, c.src_in, c.dur)).collect(),
                                    follow: if ripple { follow_after(app, &ids, c.end()) } else { vec![] }, ids, grab_t: x_to_t(p.x), ripple },
                                1 => Drag::TrimRight { orig: ids.iter().filter_map(|i| app.proj.clip(*i)).map(|c| (c.id, c.dur)).collect(),
                                    follow: if ripple { follow_after(app, &ids, c.end()) } else { vec![] }, ids, grab_t: x_to_t(p.x), ripple },
                                _ => {
                                    let mut move_ids = app.sel.clone();
                                    if app.linked { move_ids = edit::with_links(&app.proj, &move_ids); }
                                    move_ids.retain(|i| app.proj.clip(*i).is_some_and(|c| !app.proj.tracks[c.track].lock));
                                    Drag::Move { grab_t: x_to_t(p.x), grab_track: c.track,
                                        orig: move_ids.iter().filter_map(|i| app.proj.clip(*i)).map(|c| (c.id, c.start, c.track)).collect(), moved: false, new_track: None }
                                }
                            });
                        }
                    }
                } else {
                    if !(modifiers.ctrl || modifiers.shift) { app.sel.clear(); app.kf_sel.clear(); }
                    app.seek(x_to_t(p.x).max(0.0));
                    app.scrubbing = true;
                    drag = Some(Drag::Scrub);
                }
            }

    if let (Some(d), Some(p)) = (drag.clone(), pointer)
        && (resp.dragged() || resp.drag_started() || resp.drag_stopped()) {
            match d {
                Drag::Scrub => { app.seek(hit_marker(p, app).unwrap_or(x_to_t(p.x).max(0.0))); app.scrubbing = true; }
                Drag::Keys { clip, times, grab_x, orig, orig_fx, .. } => {
                    if let Some(c) = app.proj.clip(clip) {
                        let mut d = ((p.x - grab_x) / px * fps as f32).round() as i32;
                        // snap a moved keyframe onto the playhead
                        if app.snapping {
                            let ph = c.local_frame(app.playhead, fps) as i32;
                            let thr = SNAP_PX / px * fps as f32;
                            if let Some(t) = times.iter().copied().min_by_key(|t| (t + d - ph).abs())
                                && ((t + d - ph).abs() as f32) < thr { d = ph - t; }
                        }
                        let (lo, hi) = (times.iter().copied().min().unwrap_or(0), times.iter().copied().max().unwrap_or(0));
                        let d = d.min(c.last_frame(fps) - hi).max(-lo);
                        let c = app.proj.clip_mut(clip).unwrap();
                        c.anim = orig.clone();
                        for (e, a) in c.fx.iter_mut().zip(&orig_fx) { e.anim = a.clone(); }
                        c.move_keys(&times, d);
                        app.kf_sel = times.iter().map(|t| (clip, t + d)).collect();
                        drag = Some(Drag::Keys { clip, times, grab_x, orig, orig_fx, d });
                        app.frame_dirty = true;
                    }
                }
                Drag::Move { grab_t, grab_track, orig, mut new_track, .. } => {
                    let ids: Vec<u32> = orig.iter().map(|o| o.0).collect();
                    let mut dt = x_to_t(p.x) - grab_t;
                    let min_start = orig.iter().map(|o| o.1).fold(f64::MAX, f64::min);
                    dt = dt.max(-min_start);
                    if app.snapping {
                        let pts = snap_points(app, &ids);
                        let thr = (SNAP_PX / px) as f64;
                        let mut best: Option<f64> = None;
                        for (id, s0, _) in &orig {
                            let dur = app.proj.clip(*id).map(|c| c.dur).unwrap_or(0.0);
                            for edge in [s0 + dt, s0 + dt + dur] {
                                for &pt in &pts {
                                    let delta = pt - edge;
                                    if delta.abs() < thr && best.is_none_or(|b: f64| delta.abs() < b.abs()) { best = Some(delta); }
                                }
                            }
                        }
                        if let Some(b) = best { dt += b; }
                    }
                    dt = app.proj.snap_frame(dt);
                    // vertical: the grabbed clip's kind (video or audio) can change lanes, incl. a new lane
                    let kind_audio = app.proj.tracks[grab_track].audio;
                    let lanes: Vec<usize> = rws.iter().filter(|r| r.ghost.is_none() && app.proj.tracks[r.track].audio == kind_audio).map(|r| r.track).collect();
                    let pos_of = |tr: usize| lanes.iter().position(|&x| x == tr).map(|p| p as isize);
                    let grab_pos = pos_of(grab_track).unwrap_or(0);
                    let target = match row_at(p.y).map(|ri| &rws[ri]) {
                        Some(r) if r.ghost == Some(kind_audio) => if kind_audio { lanes.len() as isize } else { -1 },
                        Some(r) if r.ghost.is_none() && app.proj.tracks[r.track].audio == kind_audio => pos_of(r.track).unwrap_or(grab_pos),
                        _ => grab_pos,
                    };
                    let delta = target - grab_pos;
                    for (id, s0, tr0) in &orig {
                        let mut ntr = *tr0;
                        if app.proj.tracks[*tr0].audio == kind_audio {
                            if let Some(p0) = pos_of(*tr0) {
                                let np = p0 + delta;
                                ntr = if np >= 0 && (np as usize) < lanes.len() { lanes[np as usize] }
                                      else { *new_track.get_or_insert_with(|| app.proj.add_track(kind_audio, false)) };
                            }
                            if app.proj.tracks[ntr].lock { ntr = *tr0; }
                        }
                        if let Some(c) = app.proj.clip_mut(*id) {
                            c.start = (s0 + dt).max(0.0);
                            c.track = ntr;
                        }
                    }
                    drag = Some(Drag::Move { grab_t, grab_track, orig, moved: true, new_track });
                    app.frame_dirty = true;
                }
                Drag::TrimLeft { ids, orig, grab_t, ripple, follow } => {
                    let pts = snap_points(app, &ids);
                    let mut d = x_to_t(p.x) - grab_t;
                    if let Some((_, s, _, _)) = orig.first() { d = snap(s + d, &pts, app.snapping) - s; }
                    d = app.proj.snap_frame(d);
                    for (id, s, src_in, dur) in &orig {
                        let unlimited = app.proj.clip(*id).is_none_or(|c| c.kind == ClipKind::Title || c.media.and_then(|m| app.lib.items.get(m)).is_none_or(|m| m.kind == crate::media::MediaKind::Image));
                        let rate = app.proj.clip(*id).map_or(1.0, |c| c.rate());
                        let lo = if unlimited { -s } else { -(src_in / rate).min(*s) };
                        // a one-frame clip has no room (and rounding can put its limit just below zero)
                        let dd = d.min(dur - app.proj.frame()).max(lo);
                        if let Some(c) = app.proj.clip_mut(*id) {
                            // keyframes stay with the picture: shift them by the change since the last drag frame
                            let shift = ((dd * fps).round() - ((c.src_in - src_in) / rate * fps).round()) as i32;
                            if shift != 0 { c.for_each_keys(|k| for x in k.iter_mut() { x.t -= shift; }); }
                            if ripple { c.src_in = src_in + dd * rate; c.dur = dur - dd; } else { c.start = s + dd; c.src_in = src_in + dd * rate; c.dur = dur - dd; }
                        }
                        if ripple { for (fid, fs) in &follow { if let Some(c) = app.proj.clip_mut(*fid) { c.start = (fs - dd).max(0.0); } } }
                    }
                    app.frame_dirty = true;
                }
                Drag::TrimRight { ids, orig, grab_t, ripple, follow } => {
                    let pts = snap_points(app, &ids);
                    let mut d = x_to_t(p.x) - grab_t;
                    if let Some((id, dur)) = orig.first()
                        && let Some(c) = app.proj.clip(*id) { let e = c.start + dur; d = snap(e + d, &pts, app.snapping) - e; }
                    d = app.proj.snap_frame(d);
                    for (id, dur) in &orig {
                        let max = app.proj.clip(*id).and_then(|c| {
                            let m = c.media.and_then(|m| app.lib.items.get(m))?;
                            if m.kind == crate::media::MediaKind::Image { None } else { Some((m.duration - c.src_in) / c.rate()) }
                        });
                        let mut nd = (dur + d).max(app.proj.frame());
                        if let Some(mx) = max { nd = nd.min(mx.max(app.proj.frame())); }
                        let dd = nd - dur;
                        if let Some(c) = app.proj.clip_mut(*id) { c.dur = nd; }
                        if ripple { for (fid, fs) in &follow { if let Some(c) = app.proj.clip_mut(*fid) { c.start = (fs + dd).max(0.0); } } }
                    }
                    app.frame_dirty = true;
                }
            }
        }

    if (resp.drag_stopped() || (drag.is_some() && !ctx.input(|i| i.pointer.any_down())))
        && let Some(d) = drag.take() {
            match d {
                Drag::Move { orig, moved, .. } => {
                    let same = orig.iter().all(|(id, s, tr)| app.proj.clip(*id).is_some_and(|c| (c.start - s).abs() < 1e-9 && c.track == *tr));
                    if moved && !same {
                        let ids: Vec<u32> = orig.iter().map(|o| o.0).collect();
                        for id in &ids {
                            if let Some(c) = app.proj.clip(*id).cloned() { edit::overwrite_region(&mut app.proj, c.track, c.start, c.end(), &ids); }
                        }
                    } else { app.hist.cancel_last(); }
                }
                Drag::TrimLeft { ref orig, .. } if orig.iter().all(|o| app.proj.clip(o.0).is_some_and(|c| (c.dur - o.3).abs() < 1e-9)) => app.hist.cancel_last(),
                Drag::TrimRight { ref orig, .. } if orig.iter().all(|o| app.proj.clip(o.0).is_some_and(|c| (c.dur - o.1).abs() < 1e-9)) => app.hist.cancel_last(),
                Drag::TrimLeft { ids, .. } | Drag::TrimRight { ids, .. } => {
                    for id in &ids {
                        if let Some(c) = app.proj.clip(*id).cloned() { edit::overwrite_region(&mut app.proj, c.track, c.start, c.end(), &ids); }
                    }
                }
                Drag::Scrub => {}
                Drag::Keys { d, .. } => { if d == 0 { app.hist.cancel_last(); } }
            }
            app.proj.compact_tracks();
            app.frame_dirty = true;
        }
    ctx.data_mut(|d| d.insert_temp(drag_id, drag.clone()));

    // ---- drops from the library
    if let Some(p) = ctx.pointer_hover_pos()
        && rect.contains(p)
            && let Some(item) = egui::DragAndDrop::payload::<DragItem>(&ctx) {
                // drop preview: a transition shows where it will land (the nearer edge of the clip)
                let tr_name = match &*item {
                    DragItem::Transition(k) => Some((k.name().to_string(), if *k == crate::model::FadeKind::Typewriter { 1.2 } else { 0.6 })),
                    DragItem::GlTransition(n) => Some((galaxy_transitions::pretty(n), 1.0)),
                    _ => None,
                };
                if let Some((tname, tdur)) = tr_name {
                    if let Some((id, _)) = hit_clip(p, app)
                        && let (Some(c), Some(r)) = (app.proj.clip(id), rws.iter().find(|r| p.y >= r.top && p.y < r.top + r.h)) {
                            let (x0, x1) = (t_to_x(c.start), t_to_x(c.end()));
                            let cr = Rect::from_min_max(pos2(x0, r.top + 4.0), pos2(x1, r.top + r.h - 4.0));
                            let at_start = (x_to_t(p.x) - c.start) < c.dur * 0.5;
                            transition_block(&painter, cr, (tdur * px).min(cr.width() * 0.5), at_start, &tname, true);
                        }
                } else if let Some(ri) = row_at(p.y).filter(|ri| rws[*ri].ghost.is_none()) {
                    let r = &rws[ri];
                    let hl = Rect::from_min_size(pos2(lane_x0, r.top), vec2(lane_w, r.h));
                    painter.rect_stroke(hl, 4.0, Stroke::new(1.5, accent()), StrokeKind::Inside);
                }
                if ctx.input(|i| i.pointer.any_released()) {
                    let t = snap(x_to_t(p.x).max(0.0), &snap_points(app, &[]), app.snapping);
                    let track = match row_at(p.y).map(|ri| (rws[ri].ghost, rws[ri].track)) {
                        Some((Some(audio), _)) => {
                            let is_media_or_title = matches!(*item, DragItem::Media(_) | DragItem::Title(_));
                            if is_media_or_title { Some(app.proj.add_track(audio, false)) } else { None }
                        }
                        Some((None, tr)) => Some(tr),
                        None => None,
                    };
                    match (*item).clone() {
                        DragItem::ScreenFx(k) => {
                            let onto = hit_clip(p, app).map(|(id, _)| id);
                            app.add_screen_fx(k, t, onto);
                        }
                        DragItem::GlTransition(name) => {
                            if let Some((id, _)) = hit_clip(p, app) {
                                let c = app.proj.clip(id).unwrap();
                                let at_start = (x_to_t(p.x) - c.start) < c.dur * 0.5;
                                app.add_gl_transition(id, &name, Some(at_start));
                                app.sel = vec![id];
                            }
                        }
                        DragItem::Media(mi) => {
                            app.snapshot();
                            let is_audio_row = track.is_some_and(|t| app.proj.tracks[t].audio);
                            let (vt, at) = if is_audio_row { (None, track) } else { (track, None) };
                            if let Some(id) = app.place_media(mi, t, vt, at) { app.sel = vec![id]; } else { app.hist.cancel_last(); }
                        }
                        DragItem::Effect(k) => { if let Some((id, _)) = hit_clip(p, app) { app.add_effect(&[id], k); app.sel = vec![id]; } }
                        DragItem::Title(st) => app.add_title(st, t, track),
                        DragItem::Transition(k) => {
                            if let Some((id, _)) = hit_clip(p, app) {
                                let c = app.proj.clip(id).unwrap();
                                let at_start = (x_to_t(p.x) - c.start) < c.dur * 0.5;
                                app.add_transition(id, k, Some(at_start));
                            }
                        }
                    }
                    egui::DragAndDrop::clear_payload(&ctx);
                    app.proj.compact_tracks();
                }
            }

    // ---- hover skimming: a light line under the mouse; the viewer shows that frame (main.rs).
    // Never while dragging, dropping, touching or playing, and it never moves the playhead.
    let painter = painter_all;
    let skim_ok = app.skim_on && !app.playing && !app.proj.clips.is_empty() && drag.is_none() && !dnd_active
        && !ctx.input(|i| i.pointer.any_down()) && !app.menu_open();
    if let Some(p) = ctx.pointer_hover_pos().filter(|_| skim_ok && resp.hovered())
        && p.x >= lane_x0 && p.y >= rect.top() + RULER_H && rect.contains(p) {
            let end = (app.proj.end() - app.proj.frame()).max(0.0);
            let t = app.proj.snap_frame(x_to_t(p.x).clamp(0.0, end));
            app.skim_next = Some(t);
            let x = t_to_x(t);
            painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.0, TEXT.gamma_multiply(0.6)));
            let g = painter.layout_no_wrap(timecode(t, fps), FontId::proportional(11.0), Color32::BLACK);
            let w = g.size().x + 10.0;
            let bx = (x - w * 0.5).min(rect.right() - w - 2.0).max(lane_x0 + 2.0);
            let br = Rect::from_min_size(pos2(bx, ruler.bottom() - 17.0), vec2(w, 15.0));
            painter.rect_filled(br, 255.0, TEXT.gamma_multiply(0.85));
            painter.galley(pos2(br.left() + 5.0, br.center().y - g.size().y * 0.5), g, Color32::BLACK);
        }

    // ---- slim One UI scrollbar when the tracks don't fit
    if let Some(b) = &bar {
        let travel = bar_track.height() - thumb_h;
        let y = bar_track.top() + if vmax > 0.0 { travel * vscroll / vmax } else { 0.0 };
        let on = b.hovered() || b.dragged();
        let w = if on { 7.0 } else { 4.0 };
        let thumb = Rect::from_min_max(pos2(bar_track.right() - w, y), pos2(bar_track.right(), y + thumb_h));
        if on { painter.rect_filled(Rect::from_min_max(pos2(bar_track.right() - w, bar_track.top()), bar_track.max), 255.0, TEXT.gamma_multiply(0.08)); }
        painter.rect_filled(thumb, 255.0, TEXT.gamma_multiply(if on { 0.55 } else { 0.3 }));
    }

    // ---- markers: a flag on the ruler and a faint line down the tracks; the name shows under the mouse
    let over = ctx.pointer_hover_pos().filter(|_| resp.hovered()).and_then(|p| hit_marker(p, app));
    for m in &app.proj.markers {
        let x = t_to_x(m.t);
        if x < lane_x0 || x > rect.right() { continue; }
        let [r, g, b] = MARKER_COLORS[m.color as usize % MARKER_COLORS.len()].1;
        let col = Color32::from_rgb(r, g, b);
        painter.line_segment([pos2(x, ruler.bottom()), pos2(x, rect.bottom())], Stroke::new(1.0, col.gamma_multiply(0.35)));
        let y = ruler.bottom();
        painter.add(egui::Shape::convex_polygon(vec![pos2(x - 5.0, y - 13.0), pos2(x + 5.0, y - 13.0), pos2(x + 5.0, y - 5.0), pos2(x, y), pos2(x - 5.0, y - 5.0)], col, Stroke::new(1.0, bg(0))));
        if over == Some(m.t) && !m.name.is_empty() {
            let g = painter.layout_no_wrap(m.name.clone(), FontId::proportional(12.0), Color32::BLACK);
            let left = (x + 8.0).min(rect.right() - g.size().x - 14.0).max(lane_x0);
            let br = Rect::from_min_size(pos2(left, ruler.top() + 4.0), g.size() + vec2(12.0, 4.0));
            painter.rect_filled(br, 255.0, col);
            painter.galley(br.min + vec2(6.0, 2.0), g, Color32::BLACK);
        }
    }

    // ---- playhead
    let x = t_to_x(app.playhead);
    if x >= lane_x0 && x <= rect.right() {
        painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(2.0, PLAYHEAD));
        painter.add(egui::Shape::convex_polygon(vec![pos2(x - 7.0, rect.top()), pos2(x + 7.0, rect.top()), pos2(x + 7.0, rect.top() + 9.0), pos2(x, rect.top() + 15.0), pos2(x - 7.0, rect.top() + 9.0)], PLAYHEAD, Stroke::NONE));
    }
    if app.proj.clips.is_empty() {
        painter.text(pos2(lane_x0 + lane_w * 0.5, rect.top() + RULER_H + 70.0), Align2::CENTER_CENTER,
            "Drag clips here from the Media pool, or double-click a clip to add it to the end", FontId::proportional(14.0), MUTED);
    }
}

/// A transition marker on a clip edge: dark block with a diagonal (like Resolve) and its name.
/// `preview` draws the drop target while a transition is being dragged.
fn transition_block(painter: &egui::Painter, cr: Rect, w: f32, at_start: bool, name: &str, preview: bool) {
    let w = w.max(12.0).min(cr.width());
    let r = if at_start { Rect::from_min_size(cr.left_top(), vec2(w, cr.height())) }
            else { Rect::from_min_size(pos2(cr.right() - w, cr.top()), vec2(w, cr.height())) };
    let fill = if preview { accent().gamma_multiply(0.45) } else { Color32::from_rgba_unmultiplied(10, 10, 12, 190) };
    painter.rect_filled(r, 6.0, fill);
    painter.rect_stroke(r, 6.0, Stroke::new(1.5, if preview { accent() } else { accent_text() }), StrokeKind::Inside);
    let (a, b) = if at_start { (r.left_bottom(), r.right_top()) } else { (r.left_top(), r.right_bottom()) };
    painter.line_segment([a + vec2(3.0, if at_start { -3.0 } else { 3.0 }), b + vec2(-3.0, if at_start { 3.0 } else { -3.0 })],
        Stroke::new(1.0, Color32::from_white_alpha(70)));
    let g = painter.layout_no_wrap(name.to_string(), FontId::proportional(11.0), Color32::WHITE);
    if g.size().x + 10.0 <= r.width() {
        let bg = Rect::from_center_size(r.center(), g.size() + vec2(8.0, 2.0));
        painter.rect_filled(bg, 4.0, Color32::from_black_alpha(150));
        painter.galley(bg.min + vec2(4.0, 1.0), g, Color32::WHITE);
    } else {
        painter.text(r.center(), Align2::CENTER_CENTER, crate::ui::ic::TRANSITION, FontId::proportional(12.0), Color32::WHITE);
    }
}
