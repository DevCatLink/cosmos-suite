//! Inspector: properties of the selected clip (transform, crop, fades, effects incl. chroma key,
//! titles, audio). Edits are grouped into one undo step per gesture.
//!
//! Keyframes: every number that can be animated has a ◇ button. The first tap turns animation on
//! (keyframe at the playhead); then ◀ ◆ ▶ jump to the previous / next keyframe and add / remove
//! the one at the playhead, and moving the slider adds or updates the keyframe at the playhead
//! (auto-key). The value curves live under "More" so the default view stays simple.

use egui::{Color32, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::anim::{Chan, Prop};
use crate::app::{App, DragItem, chan_name};
use crate::model::*;

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(sp::M);
    section_label(ui, title);
    ui.add_space(sp::XS);
}

/// Rounds and limits only what the user changes. By default a slider also corrects the value it is
/// merely showing (12.3456 becomes 12.35), which counted as an edit: an animated clip got a keyframe
/// on every frame it was shown at, and a zoom above the slider's range fell back into it.
fn precise(s: egui::Slider<'_>) -> egui::Slider<'_> { s.clamping(egui::SliderClamping::Edits).max_decimals(2) }

fn slider(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, suffix: &str) -> bool {
    ui.horizontal(|ui| {
        ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new(label).color(MUTED).size(12.0)));
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(60.0);
        ui.add(precise(egui::Slider::new(v, range)).suffix(suffix)).changed()
    }).inner
}

/// Keyframe context of this Inspector frame (copied out of App so the clip can be borrowed).
struct Kf {
    /// Playhead as a keyframe position on the clip (clamped into it).
    pf: i32,
    fps: f64,
    start: f64,
    focus: Option<Chan>,
    seek: Option<f64>,
    changed: bool,
}

/// A slider row for an animatable value: `to_ui` / `from_ui` convert between the stored value
/// and what the slider shows (%, dB …).
#[allow(clippy::too_many_arguments)]
fn anim_row(ui: &mut Ui, kf: &mut Kf, c: &mut Clip, ch: Chan, label: &str, range: std::ops::RangeInclusive<f32>, suffix: &str,
            to_ui: impl Fn(f32) -> f32, from_ui: impl Fn(f32) -> f32) {
    let animated = c.animated(ch);
    let on_key = c.keys(ch).iter().any(|k| k.t == kf.pf);
    let focused = kf.focus == Some(ch);
    ui.horizontal(|ui| {
        let col = if focused { accent_text() } else { MUTED };
        let l = ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new(label).color(col).size(12.0)).sense(Sense::click()));
        if l.clicked() { kf.focus = Some(ch); }
        let buttons = if animated { 3.0 * 28.0 } else { 28.0 };
        ui.spacing_mut().slider_width = (ui.available_width() - 70.0 - buttons).max(50.0);
        let mut v = to_ui(c.value(ch, kf.pf as f64));
        let r = ui.add(precise(egui::Slider::new(&mut v, range)).suffix(suffix));
        if r.changed() {
            c.set_value(ch, kf.pf, from_ui(v)); // auto-key when animated
            kf.focus = Some(ch);
            kf.changed = true;
        }
        if animated {
            let keys = c.keys(ch);
            let prev = keys.iter().rev().find(|k| k.t < kf.pf).map(|k| k.t);
            let next = keys.iter().find(|k| k.t > kf.pf).map(|k| k.t);
            if kbtn(ui, Btn::Prev, prev.is_some(), "Previous keyframe").clicked() { if let Some(t) = prev { kf.seek = Some(kf.start + t as f64 / kf.fps); } kf.focus = Some(ch); }
            let hint = if on_key { "Remove the keyframe at the playhead (K)" } else { "Add a keyframe at the playhead (K)" };
            if kbtn(ui, Btn::Key(on_key), true, hint).clicked() { c.toggle_key(ch, kf.pf); kf.focus = Some(ch); kf.changed = true; }
            if kbtn(ui, Btn::Next, next.is_some(), "Next keyframe").clicked() { if let Some(t) = next { kf.seek = Some(kf.start + t as f64 / kf.fps); } kf.focus = Some(ch); }
        } else if kbtn(ui, Btn::Off, true, "Animate: adds a keyframe at the playhead; changes then key automatically").clicked() {
            c.toggle_anim(ch, kf.pf);
            kf.focus = Some(ch);
            kf.changed = true;
        }
    });
}

#[derive(Clone, Copy)]
enum Btn { Off, Key(bool), Prev, Next }

/// Small painted keyframe button (no font dependency).
fn kbtn(ui: &mut Ui, b: Btn, enabled: bool, hint: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    let resp = resp.on_hover_text(hint);
    let p = ui.painter();
    if enabled && resp.hovered() { p.rect_filled(r, 8.0, bg(4)); }
    let c = r.center();
    let col = if !enabled { DISABLED } else { accent_text() };
    match b {
        Btn::Off => diamond(p, c, 6.0, None, Stroke::new(1.5, MUTED)),
        Btn::Key(on) => diamond(p, c, 6.5, on.then(accent), Stroke::new(1.5, if on { accent() } else { accent_text() })),
        Btn::Prev => { p.add(egui::Shape::convex_polygon(vec![c + vec2(3.0, -5.0), c + vec2(3.0, 5.0), c + vec2(-4.0, 0.0)], col, Stroke::NONE)); }
        Btn::Next => { p.add(egui::Shape::convex_polygon(vec![c + vec2(-3.0, -5.0), c + vec2(-3.0, 5.0), c + vec2(4.0, 0.0)], col, Stroke::NONE)); }
    }
    resp
}

fn same(v: f32) -> f32 { v }
fn pct(v: f32) -> f32 { v * 100.0 }
fn from_pct(v: f32) -> f32 { v / 100.0 }
fn db(v: f32) -> f32 { 20.0 * v.max(1e-4).log10() }
fn from_db(v: f32) -> f32 { 10f32.powf(v / 20.0) }

pub fn ui(ui: &mut Ui, app: &mut App) {
    // Undo baseline: edits only happen in frames with input, so don't copy the whole project on
    // the frames that just repaint (playback, animations): that was a full clone 60× a second.
    let edits_possible = ui.input(|i| i.pointer.any_down() || i.events.iter().any(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_))));
    let before = edits_possible.then(|| app.proj.clone());
    let mut changed = false;
    let fps = app.proj.fps.max(1.0);
    let playhead = app.playhead;
    let mut new_speed = None;
    let mut kf = Kf { pf: 0, fps, start: 0.0, focus: app.kf_prop, seek: None, changed: false };
    egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 16 }).show(ui, |ui| {
        let Some(&id) = app.sel.first() else {
            // calm, centred empty state (the tab title already says "Inspector")
            ui.add_space((ui.available_height() * 0.35).max(sp::XL));
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("\u{E8B3}").size(28.0).color(DISABLED));
                ui.add_space(sp::S);
                ui.label(RichText::new("Select a clip to edit it").color(MUTED).size(14.0));
            });
            return;
        };
        let media_name = app.proj.clip(id).and_then(|c| c.media).and_then(|m| app.lib.items.get(m)).map(|m| m.name.clone());
        let source = app.proj.clip(id).and_then(|c| c.media).and_then(|m| app.lib.items.get(m)).filter(|m| m.kind != crate::media::MediaKind::Image).map(|m| m.fps);
        let locked = app.proj.clip(id).is_some_and(|c| app.proj.tracks[c.track].lock);
        let Some(c) = app.proj.clip_mut(id) else { return };
        kf.pf = c.key_frame_at(playhead, fps);
        kf.start = c.start;
        let fallback = if c.kind == ClipKind::Adjust { "Screen effect" } else { "Title" };
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(bold(media_name.unwrap_or_else(|| fallback.into()), 15.0)).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{:.2} s", c.dur)).color(MUTED).size(12.0));
            });
        });
        if c.kind == ClipKind::Adjust {
            ui.label(RichText::new("Applies its effects to everything below it. Drop more screen effects on it.").color(MUTED).size(12.0));
        }

        if c.kind == ClipKind::Title
            && let Some(t) = &mut c.title {
                section(ui, "Text");
                changed |= ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(2).desired_width(f32::INFINITY)
                    .frame(egui::Frame::new().fill(bg(3)).corner_radius(12)).margin(egui::Margin::symmetric(12, 8))).changed();
                ui.horizontal(|ui| {
                    for (s, n) in [(TitleStyle::Centered, "Centered"), (TitleStyle::LowerThird, "Lower third"), (TitleStyle::BigTitle, "Big")] {
                        if pill(ui, n, t.style == s).clicked() { t.style = s; changed = true; }
                    }
                });
                changed |= slider(ui, "Size", &mut t.size, 12.0..=300.0, "");
                ui.horizontal(|ui| {
                    ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("Colour").color(MUTED).size(12.0)));
                    changed |= ui.color_edit_button_rgba_unmultiplied(&mut t.color).changed();
                    ui.label(RichText::new("Box").color(MUTED).size(12.0));
                    changed |= ui.color_edit_button_rgba_unmultiplied(&mut t.bg).changed();
                    changed |= ui.checkbox(&mut t.bold, "Bold").changed();
                });
            }

        if let Some(source_fps) = source.filter(|_| matches!(c.kind, ClipKind::Video | ClipKind::Audio)) {
            changed |= speed_ui(ui, c, source_fps, fps, locked, &mut new_speed);
        }

        if c.kind != ClipKind::Audio && c.kind != ClipKind::Adjust {
            section(ui, "Transform");
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::Scale), "Zoom", 0.1..=5.0, "", same, same);
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::PosX), "Position X", -4000.0..=4000.0, "", same, same);
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::PosY), "Position Y", -4000.0..=4000.0, "", same, same);
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::Rotation), "Rotation", -180.0..=180.0, "°", same, same);
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::AnchorX), "Anchor X", -2000.0..=2000.0, "", same, same);
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::AnchorY), "Anchor Y", -2000.0..=2000.0, "", same, same);
            ui.horizontal(|ui| {
                ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("Flip").color(MUTED).size(12.0)));
                changed |= ui.toggle_value(&mut c.flip[0], "Horizontal").changed();
                changed |= ui.toggle_value(&mut c.flip[1], "Vertical").changed();
                if ui.button("Reset").on_hover_text("Back to fit, centred, no rotation (removes their keyframes)").clicked() {
                    c.zoom = 1.0; c.pos = [0.0; 2]; c.rot = 0.0; c.flip = [false; 2]; c.anchor = [0.0; 2];
                    c.anim.retain(|a| !matches!(a.p, Prop::PosX | Prop::PosY | Prop::Scale | Prop::Rotation | Prop::AnchorX | Prop::AnchorY));
                    changed = true;
                }
            });
            section(ui, "Cropping");
            for (p, n) in [(Prop::CropL, "Left"), (Prop::CropT, "Top"), (Prop::CropR, "Right"), (Prop::CropB, "Bottom")] {
                anim_row(ui, &mut kf, c, Chan::Clip(p), n, 0.0..=49.0, "%", pct, from_pct);
            }
            section(ui, "Composite");
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::Opacity), "Opacity", 0.0..=100.0, "%", pct, from_pct);
        } else if c.kind == ClipKind::Adjust {
            section(ui, "Strength");
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::Opacity), "Mix", 0.0..=100.0, "%", pct, from_pct);
        } else {
            section(ui, "Audio");
            anim_row(ui, &mut kf, c, Chan::Clip(Prop::Volume), "Volume", -40.0..=12.0, " dB", db, from_db);
        }

        section(ui, if matches!(c.kind, ClipKind::Audio | ClipKind::Adjust) { "Fades" } else { "Transitions" });
        let maxf = (c.dur as f32 * 0.5).max(0.05);
        let is_title = c.kind == ClipKind::Title;
        let is_audio = matches!(c.kind, ClipKind::Audio | ClipKind::Adjust); // plain fades only
        let gl_all = galaxy_transitions::all();
        for (label, dur, kind, gl, id) in [("In", &mut c.fade_in, &mut c.fade_in_kind, &mut c.fade_in_gl, "tin"), ("Out", &mut c.fade_out, &mut c.fade_out_kind, &mut c.fade_out_gl, "tout")] {
            changed |= slider(ui, label, dur, 0.0..=maxf, " s");
            if !is_audio {
                ui.horizontal(|ui| {
                    ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("").size(12.0)));
                    let shown = gl.as_deref().map(galaxy_transitions::pretty).unwrap_or_else(|| kind.name().to_string());
                    egui::ComboBox::from_id_salt((id, c.id)).width(ui.available_width() - 4.0).height(420.0).selected_text(shown).show_ui(ui, |ui| {
                        for k in FadeKind::ALL.iter().copied().filter(|k| is_title || !k.text_only()) {
                            if ui.selectable_label(gl.is_none() && *kind == k, k.name()).clicked() { *kind = k; *gl = None; changed = true; if *dur == 0.0 { *dur = maxf.min(0.6); } }
                        }
                        if !is_title {
                            ui.separator();
                            ui.label(RichText::new("GL Transitions").color(MUTED).size(11.0));
                            for e in gl_all.iter() {
                                let on = gl.as_deref() == Some(e.meta.name.as_str());
                                if ui.selectable_label(on, galaxy_transitions::pretty(&e.meta.name)).clicked() { *gl = Some(e.meta.name.clone()); changed = true; if *dur == 0.0 { *dur = maxf.min(1.0); } }
                            }
                        }
                    });
                });
            }
        }

        if c.kind != ClipKind::Audio {
            ui.add_space(sp::M);
            ui.horizontal(|ui| {
                section_label(ui, "Effects");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(RichText::new(format!("{} applied", c.fx.len())).color(MUTED).size(12.0)); });
            });
            let mut remove = None;
            let mut up = None;
            let n = c.fx.len();
            for i in 0..n {
                let d = fx_def(c.fx[i].kind);
                egui::Frame::new().fill(bg(3)).corner_radius(R_GROUP).inner_margin(sp::M).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        changed |= ui.checkbox(&mut c.fx[i].enabled, "").on_hover_text("On / off").changed();
                        ui.label(bold(d.name, 13.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button(ic::CLOSE).on_hover_text("Remove").clicked() { remove = Some(i); }
                            if i > 0 && ui.small_button(ic::UP).on_hover_text("Move up").clicked() { up = Some(i); }
                        });
                    });
                    if c.fx[i].kind == FxKind::ChromaKey {
                        let e = &mut c.fx[i];
                        ui.horizontal(|ui| {
                            ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("Key colour").color(MUTED).size(12.0)));
                            changed |= ui.color_edit_button_rgb(&mut e.color).changed();
                            if ui.small_button("Green").clicked() { e.color = [0.0, 0.85, 0.2]; changed = true; }
                            if ui.small_button("Blue").clicked() { e.color = [0.05, 0.25, 0.95]; changed = true; }
                        });
                    }
                    for (pi, pd) in d.params.iter().enumerate() {
                        anim_row(ui, &mut kf, c, Chan::Fx(i as u16, pi as u8), pd.name, pd.min..=pd.max, "", same, same);
                    }
                });
                ui.add_space(sp::S);
            }
            if let Some(i) = remove { c.fx.remove(i); changed = true; kf.focus = None; }
            if let Some(i) = up && i > 0 && i < n { c.fx.swap(i, i - 1); changed = true; kf.focus = None; }
            // drop zone
            let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::hover());
            let hovering = egui::DragAndDrop::has_payload_of_type::<DragItem>(ui.ctx()) && resp.contains_pointer();
            ui.painter().rect_stroke(r, R_GROUP as f32, egui::Stroke::new(1.5, if hovering { accent() } else { line() }), egui::StrokeKind::Inside);
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "Drop effects here", egui::FontId::proportional(12.0), MUTED);
            if hovering && ui.input(|i| i.pointer.any_released()) {
                if let Some(p) = egui::DragAndDrop::payload::<DragItem>(ui.ctx())
                    && let DragItem::Effect(k) = *p { c.fx.push(Effect::new(k)); changed = true; }
                egui::DragAndDrop::clear_payload(ui.ctx());
            }
        }

        // "More": value curves of animated values (kept out of the way of the simple view)
        ui.add_space(sp::M);
        egui::CollapsingHeader::new(RichText::new("Animation curves").color(MUTED).size(13.0)).id_salt("anim-curves").show(ui, |ui| {
            let chans = c.anim_chans();
            if chans.is_empty() {
                ui.label(RichText::new("Tap ◇ next to a value to animate it; its curve shows here.").color(MUTED).size(12.0));
                return;
            }
            let shown = kf.focus.filter(|f| chans.contains(f)).unwrap_or(chans[0]);
            ui.horizontal_wrapped(|ui| {
                for ch in &chans { if pill(ui, &chan_name(c, *ch), *ch == shown).clicked() { kf.focus = Some(*ch); } }
            });
            curve_view(ui, &mut kf, c, shown);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Drag points to change time and value, handles to shape the ease.").color(MUTED).size(11.5));
            });
            if ui.button(format!("{}  Stop animating {}", ic::DELETE, chan_name(c, shown))).on_hover_text("Removes its keyframes; the value at the playhead stays").clicked() {
                c.toggle_anim(shown, kf.pf);
                kf.changed = true;
            }
        });
    });
    changed |= kf.changed;
    app.kf_prop = kf.focus;
    if let Some(t) = kf.seek { app.stop(); app.seek(t); }
    if changed {
        app.frame_dirty = true;
        if app.pending_undo.is_none() { app.pending_undo = before; }
    }
    // one undo step per gesture: commit when the pointer is released
    if app.pending_undo.is_some() && !ui.input(|i| i.pointer.any_down()) && !ui.ctx().egui_wants_keyboard_input() {
        let snap = app.pending_undo.take().unwrap();
        app.hist.push(&snap);
    }
    if let (Some(s), Some(&id)) = (new_speed, app.sel.first()) { app.set_speed(id, s); }
}

/// Speed and smooth motion. A new speed goes to `new_speed`: it also moves other clips.
fn speed_ui(ui: &mut Ui, c: &mut Clip, source_fps: f64, fps: f64, locked: bool, new_speed: &mut Option<f64>) -> bool {
    let mut changed = false;
    section(ui, "Speed");
    ui.add_enabled_ui(!locked, |ui| {
        ui.horizontal(|ui| {
            ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("Speed").color(MUTED).size(12.0)));
            // applied when the drag or the typing ends, because the clips after it move along
            let key = ui.scope_id().with(("speed", c.id));
            let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(c.rate() * 100.0);
            let r = ui.add(egui::DragValue::new(&mut v).range(SPEED_MIN * 100.0..=SPEED_MAX * 100.0).speed(1.0).suffix(" %").max_decimals(1).update_while_editing(false))
                .on_hover_text("Drag, or click to type");
            if r.dragged() { ui.data_mut(|d| d.insert_temp(key, v)); }
            else {
                ui.data_mut(|d| d.remove::<f64>(key));
                if (v / 100.0 - c.rate()).abs() > 1e-6 { *new_speed = Some(v / 100.0); }
            }
        });
        ui.horizontal_wrapped(|ui| {
            for s in [0.1, 0.25, 0.5, 1.0, 2.0, 4.0] {
                let on = (c.rate() - s).abs() < 1e-6;
                if pill(ui, &speed_label(s), on).clicked() && !on { *new_speed = Some(s); }
            }
        });
        if c.kind == ClipKind::Audio {
            ui.label(RichText::new("The sound gets deeper when slowed down and higher when sped up.").color(MUTED).size(11.5));
            return;
        }
        ui.horizontal(|ui| {
            ui.add_sized([86.0, 22.0], egui::Label::new(RichText::new("Smooth motion").color(MUTED).size(12.0)));
            for (s, n, hint) in [(Smooth::Off, "Off", "Repeats the clip's own pictures"),
                                 (Smooth::Fast, "Fast", "Adds pictures in between. Good for the laptop"),
                                 (Smooth::Best, "Best", "Measures movement more finely. Slower to export")] {
                if pill(ui, n, c.smooth == s).on_hover_text(hint).clicked() && c.smooth != s { c.smooth = s; changed = true; }
            }
        });
        let note = if c.lacks_frames(source_fps, fps) {
            if c.smooth == Smooth::Off { "Turn on Smooth motion to add the missing pictures." } else { "" }
        } else if c.smooth != Smooth::Off { "Nothing to add yet: this clip has a picture for every frame. Slow it down, or raise the project's frame rate at the top." } else { "" };
        if !note.is_empty() { ui.label(RichText::new(note).color(MUTED).size(11.5)); }
    });
    changed
}

/// What a curve-view drag holds: a keyframe, or one of its ease handles; plus the frozen value range.
#[derive(Clone, Copy)]
enum CDrag { Key(usize, f32, f32), In(usize), Out(usize) }

/// Value over time for one channel: keyframes as diamonds (drag = time + value), ease handles
/// (drag = how long the ease is), the playhead as a line. Tap a keyframe to move the playhead to it.
fn curve_view(ui: &mut Ui, kf: &mut Kf, c: &mut Clip, ch: Chan) {
    let keys: Vec<crate::anim::Key> = c.keys(ch).to_vec();
    if keys.is_empty() { return; }
    let len = c.last_frame(kf.fps).max(1) as f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 10.0, bg(1));
    let did = resp.id.with("cdrag");
    let mut drag: Option<CDrag> = ui.ctx().data(|d| d.get_temp(did));
    // value range (frozen while a keyframe is dragged so the curve doesn't run away)
    let (mut lo, mut hi) = keys.iter().fold((f32::MAX, f32::MIN), |(a, b), k| (a.min(k.v), b.max(k.v)));
    if let Some(CDrag::Key(_, l, h)) = drag { lo = l; hi = h; }
    if hi - lo < 1e-3 { lo -= 1.0; hi += 1.0; }
    let pad = (hi - lo) * 0.12;
    let (lo, hi) = (lo - pad, hi + pad);
    let inner = rect.shrink2(vec2(10.0, 12.0));
    let fx = |f: f32| inner.left() + f / len * inner.width();
    let vy = |v: f32| inner.bottom() - (v - lo) / (hi - lo) * inner.height();
    let xf = |x: f32| ((x - inner.left()) / inner.width() * len).round() as i32;
    let yv = |y: f32| lo + (inner.bottom() - y) / inner.height() * (hi - lo);
    // grid + playhead
    for k in 1..4 { p.hline(inner.x_range(), inner.top() + inner.height() * k as f32 / 4.0, Stroke::new(1.0, line())); }
    p.vline(fx(kf.pf as f32), rect.y_range(), Stroke::new(1.5, PLAYHEAD));
    p.text(rect.left_top() + vec2(8.0, 4.0), egui::Align2::LEFT_TOP, format!("{:.2}", hi - pad), egui::FontId::proportional(10.5), MUTED);
    p.text(rect.left_bottom() + vec2(8.0, -4.0), egui::Align2::LEFT_BOTTOM, format!("{:.2}", lo + pad), egui::FontId::proportional(10.5), MUTED);
    // the curve (one sample every 2 points)
    let n = (inner.width() / 2.0) as usize;
    let pts: Vec<egui::Pos2> = (0..=n).map(|i| { let f = i as f32 / n as f32 * len; pos2(fx(f), vy(crate::anim::eval(&keys, f as f64))) }).collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.0, accent())));
    // handles: (key index, incoming?) → screen position
    let handle = |i: usize, incoming: bool| -> Option<egui::Pos2> {
        let k = &keys[i];
        let eased = if incoming { matches!(k.ease, crate::anim::Ease::In | crate::anim::Ease::InOut) } else { matches!(k.ease, crate::anim::Ease::Out | crate::anim::Ease::InOut) };
        let other = if incoming { i.checked_sub(1).map(|j| keys[j].t) } else { keys.get(i + 1).map(|k| k.t) }?;
        if !eased { return None; }
        let seg = (other - k.t) as f32;
        Some(pos2(fx(k.t as f32 + seg * if incoming { k.inf[0] } else { k.inf[1] }), vy(k.v)))
    };
    for (i, k) in keys.iter().enumerate() {
        let kp = pos2(fx(k.t as f32), vy(k.v));
        for inc in [true, false] {
            if let Some(h) = handle(i, inc) {
                p.line_segment([kp, h], Stroke::new(1.0, accent_text()));
                p.circle_filled(h, 4.0, accent_text());
            }
        }
        diamond(&p, kp, 6.0, Some(if k.t == kf.pf { accent() } else { Color32::WHITE }), Stroke::new(1.5, accent()));
    }
    // interaction
    let hit = |pt: egui::Pos2| -> Option<CDrag> {
        for (i, _) in keys.iter().enumerate() {
            if handle(i, true).is_some_and(|h| h.distance(pt) < 10.0) { return Some(CDrag::In(i)); }
            if handle(i, false).is_some_and(|h| h.distance(pt) < 10.0) { return Some(CDrag::Out(i)); }
        }
        keys.iter().enumerate().map(|(i, k)| (i, pos2(fx(k.t as f32), vy(k.v)).distance(pt)))
            .filter(|(_, d)| *d < 12.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| CDrag::Key(i, lo + pad, hi - pad))
    };
    if resp.clicked()
        && let Some(CDrag::Key(i, ..)) = resp.interact_pointer_pos().and_then(hit) { kf.seek = Some(kf.start + keys[i].t as f64 / kf.fps); }
    if resp.drag_started() { drag = resp.interact_pointer_pos().and_then(hit); }
    if let (true, Some(d), Some(pt)) = (resp.dragged() || resp.drag_stopped(), drag, resp.interact_pointer_pos()) {
        let Some(ks) = c.keys_mut(ch) else { return };
        match d {
            CDrag::Key(i, ..) | CDrag::In(i) | CDrag::Out(i) if i >= ks.len() => {} // removed meanwhile
            CDrag::Key(i, ..) => {
                let t_lo = if i > 0 { ks[i - 1].t + 1 } else { i32::MIN / 2 };
                let t_hi = ks.get(i + 1).map_or(i32::MAX / 2, |k| k.t - 1);
                ks[i].t = xf(pt.x).clamp(t_lo, t_hi);
                ks[i].v = yv(pt.y);
            }
            CDrag::In(i) | CDrag::Out(i) => {
                let incoming = matches!(d, CDrag::In(_));
                let other = if incoming { i.checked_sub(1).map(|j| ks[j].t) } else { ks.get(i + 1).map(|k| k.t) };
                if let Some(o) = other {
                    let seg = (o - ks[i].t) as f32;
                    let f = (pt.x - inner.left()) / inner.width() * len;
                    let inf = ((f - ks[i].t as f32) / seg).clamp(0.05, 0.95);
                    ks[i].inf[if incoming { 0 } else { 1 }] = inf;
                }
            }
        }
        kf.changed = true;
        kf.focus = Some(ch);
    }
    if resp.drag_stopped() { drag = None; }
    ui.ctx().data_mut(|dd| match drag { Some(d) => { dd.insert_temp(did, d); } None => { dd.remove::<CDrag>(did); } });
}
