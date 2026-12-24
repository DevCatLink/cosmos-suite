//! The big window's content, laid out like OBS Studio in the suite's look: the live preview on top,
//! below it scenes, sources, the audio mixer and the controls, a status line at the bottom.
//! Settings and streaming open as a panel on the right.

use std::path::PathBuf;
use std::time::Instant;

use egui::{Align, Align2, Color32, CornerRadius, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};

use super::engine::{News, RecPhase, Status};
use super::model::*;
use super::rtmp::Phase;
use crate::config::Codec;
use crate::rec::file_sink::{AAC_KBPS, Rate};
use crate::ui::settings::{device_combo, row, section, toggle};
use crate::ui::{RAISED, bold, clock, ic, pal, segmented, size, switch};

/// Texture id of the preview.
pub const PREVIEW: u64 = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Panel { #[default] None, Settings, Live }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab { Move, Size(i32, i32) }

struct Drag { id: u64, grab: Grab, from: Pos2, rect: [f32; 4] }

pub enum Act {
    Record(bool), Pause(bool), Live(bool),
    Open(PathBuf), Reveal(PathBuf), Edit(PathBuf), Videos,
    PickImage, ReplaceImage(u64), Fullscreen, Small, SaveKey, ForgetKey, Lists,
    /// Stop everything, then close the window.
    Close,
}

#[derive(Default)]
pub struct Lists { pub displays: Vec<super::find::Display>, pub windows: Vec<Kind>, pub cams: Vec<(String, String)>, pub mics: Vec<(String, String)> }

pub struct View {
    pub set: Studio,
    pub st: Status,
    pub sel: Option<u64>,
    pub panel: Panel,
    pub lists: Lists,
    pub key: String,
    pub has_key: bool,
    pub toast: Option<(News, Instant)>,
    /// Asked to close while recording or live.
    pub closing: bool,
    pub full: bool,
    pub edit_app: bool,
    /// Where the preview is, in points (the window asks the engine for that many pixels).
    pub preview: Rect,
    /// Meters: what is shown, falling slowly, in dB.
    pub meters: [f32; 3],
    drag: Option<Drag>,
    guides: (Option<f32>, Option<f32>),
    rename: Option<(u64, String, bool)>,
}

impl View {
    pub fn new(set: Studio) -> View {
        View { set, st: Status::default(), sel: None, panel: Panel::None, lists: Lists::default(), key: String::new(), has_key: false, toast: None, closing: false, full: false,
            edit_app: false, preview: Rect::ZERO, meters: [-60.0; 3], drag: None, guides: (None, None), rename: None }
    }
    pub fn busy(&self) -> bool { self.st.rec != RecPhase::Off || self.st.live.is_some() }
    fn aspect(&self) -> f32 { let (w, h) = self.set.size.px(); w as f32 / h as f32 }
}

const GAP: f32 = 12.0;
const GREEN: Color32 = Color32::from_rgb(0x30, 0xd1, 0x58);
const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd6, 0x0a);

fn kind_icon(k: &Kind) -> &'static str {
    match k {
        Kind::Display { .. } => ic::DISPLAY, Kind::Window { .. } => ic::WINDOW, Kind::Camera { .. } => ic::WEBCAM,
        Kind::Image { .. } => ic::IMAGE, Kind::Text { .. } => ic::TEXT, Kind::Color { .. } => ic::COLOR,
    }
}

pub fn ui(ui: &mut Ui, v: &mut View) -> Vec<Act> {
    let mut out = Vec::new();
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, Color32::BLACK);
    keys(ui, v, &mut out);
    let area = full.shrink(GAP);
    let side = if v.panel == Panel::None { 0.0 } else { (area.width() * 0.42).clamp(360.0, 460.0) + GAP };
    let main = Rect::from_min_max(area.min, pos2(area.right() - side, area.bottom()));
    let status = Rect::from_min_max(pos2(main.left(), main.bottom() - 24.0), main.max);
    let dock_h = (main.height() * 0.34).clamp(210.0, 290.0);
    let dock = Rect::from_min_max(pos2(main.left(), status.top() - 8.0 - dock_h), pos2(main.right(), status.top() - 8.0));
    let bar = Rect::from_min_max(pos2(main.left(), dock.top() - 8.0 - 44.0), pos2(main.right(), dock.top() - 8.0));
    let stage = Rect::from_min_max(main.min, pos2(main.right(), bar.top() - 8.0));

    preview(ui, v, stage);
    child(ui, bar, |ui| source_bar(ui, v, &mut out));
    // OBS's order: scenes, sources, mixer, controls
    let w = dock.width() - 3.0 * GAP;
    let mut x = dock.left();
    for (i, part) in [0.2, 0.28, 0.3, 0.22].into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(x, dock.top()), vec2(w * part, dock.height()));
        x = r.right() + GAP;
        ui.painter().rect_filled(r, CornerRadius::same(20), pal().item);
        let r = r.shrink2(vec2(14.0, 12.0));
        child(ui, r, |ui| match i { 0 => scenes(ui, v), 1 => sources(ui, v, &mut out), 2 => mixer(ui, v), _ => controls(ui, v, &mut out) });
    }
    child(ui, status, |ui| status_line(ui, v));
    if v.panel != Panel::None {
        let r = Rect::from_min_max(pos2(area.right() - side + GAP, area.top()), area.max);
        ui.painter().rect_filled(r, CornerRadius::same(20), Color32::from_rgb(0x0c, 0x0c, 0x0e));
        child(ui, r.shrink(4.0), |ui| if v.panel == Panel::Settings { settings(ui, v) } else { live_panel(ui, v, &mut out) });
    }
    toast(ui, v, stage, &mut out);
    if v.closing { ask_close(ui, v, full, &mut out); }
    out
}

fn child(ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Ui)) {
    ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)), |ui| {
        ui.set_clip_rect(r.expand(2.0).intersect(ui.clip_rect()));
        f(ui)
    });
}

fn title(ui: &mut Ui, t: &str) { ui.label(bold(t, 13.0).color(pal().muted)); ui.add_space(2.0); }

fn small(ui: &mut Ui, glyph: &str, on: bool, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), if on { Sense::click() } else { Sense::hover() });
    if on && resp.hovered() { ui.painter().rect_filled(r, 10.0, pal().hover); }
    let c = if on { pal().text } else { pal().muted.gamma_multiply(0.4) };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(14.0), c);
    resp.on_hover_text(tip)
}

fn pill(text: impl Into<egui::WidgetText>, fill: Color32) -> egui::Button<'static> {
    egui::Button::new(text.into()).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0))
}

// ---------- keyboard ----------

fn keys(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    if ui.ctx().egui_wants_keyboard_input() || v.closing { return; }
    let (del, esc, f11, arrows, digit, fast) = ui.input(|i| {
        let d = |k: Key| i.key_pressed(k) as i32 as f32;
        let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        (i.key_pressed(Key::Delete), i.key_pressed(Key::Escape), i.key_pressed(Key::F11),
         vec2(d(Key::ArrowRight) - d(Key::ArrowLeft), d(Key::ArrowDown) - d(Key::ArrowUp)),
         digits.iter().position(|k| i.modifiers.is_none() && i.key_pressed(*k)), i.modifiers.shift)
    });
    if f11 { out.push(Act::Fullscreen); }
    if esc { if v.panel != Panel::None { v.panel = Panel::None; } else if v.sel.is_some() { v.sel = None; } else if v.full { out.push(Act::Fullscreen); } }
    if let Some(i) = digit.filter(|i| *i < v.set.scenes.len()) { choose_scene(v, i); }
    let (cw, ch) = v.set.size.px();
    if let Some(id) = v.sel {
        if del { remove(v, id); }
        else if arrows != egui::Vec2::ZERO {
            let k = if fast { 10.0 } else { 1.0 };
            if let Some(s) = v.set.source_mut(id).filter(|s| !s.locked) { s.rect[0] += arrows.x * k / cw as f32; s.rect[1] += arrows.y * k / ch as f32; }
        }
    }
}

fn remove(v: &mut View, id: u64) {
    v.set.scene_mut().sources.retain(|s| s.id != id);
    if v.sel == Some(id) { v.sel = None; }
}

fn choose_scene(v: &mut View, i: usize) { if v.set.current != i { v.set.current = i; v.sel = None; v.drag = None; } }

// ---------- preview ----------

fn preview(ui: &mut Ui, v: &mut View, stage: Rect) {
    let a = v.aspect();
    let w = stage.width().min(stage.height() * a);
    let r = Rect::from_center_size(stage.center(), vec2(w, w / a));
    let stage = stage.expand(1.0);
    v.preview = r;
    let p = ui.painter().with_clip_rect(stage);
    p.rect_filled(r, 0.0, Color32::from_rgb(8, 8, 10));
    if v.st.preview.is_some() {
        p.image(egui::TextureId::User(PREVIEW), r, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    }
    p.rect_stroke(r, 0.0, Stroke::new(1.0, pal().line), StrokeKind::Outside);
    if v.set.scene().sources.is_empty() {
        p.text(r.center(), Align2::CENTER_CENTER, "This scene is empty. Add a source with + below.", FontId::proportional(16.0), pal().muted);
    }
    let to = |c: [f32; 4]| Rect::from_min_size(r.min + vec2(c[0] * r.width(), c[1] * r.height()), vec2(c[2] * r.width(), c[3] * r.height()));
    let placed = |v: &View, s: &Source| content_rect(s, v.st.sizes.get(&s.id).copied(), a);

    let resp = ui.interact(stage, ui.scope_id().with("stage"), Sense::click_and_drag());
    let sel = v.sel.and_then(|id| v.set.source(id)).filter(|s| s.visible).cloned();
    let sel_rect = sel.as_ref().map(|s| to(placed(v, s)));
    let handles = |b: Rect| {
        let mut h: Vec<((i32, i32), Pos2)> = Vec::new();
        for x in -1..=1 { for y in -1..=1 { if (x, y) != (0, 0) { h.push(((x, y), b.center() + vec2(x as f32 * b.width() / 2.0, y as f32 * b.height() / 2.0))); } } }
        h
    };
    let grab_at = |pos: Pos2| -> Option<(u64, Grab)> {
        if let (Some(s), Some(b)) = (sel.as_ref().filter(|s| !s.locked), sel_rect) {
            // corners first: on a small source they overlap the edges
            let mut h = handles(b);
            h.sort_by_key(|((x, y), _)| x.abs() + y.abs() != 2);
            if let Some((h, _)) = h.into_iter().find(|(_, c)| (*c - pos).abs().max_elem() <= 11.0) { return Some((s.id, Grab::Size(h.0, h.1))); }
            if b.contains(pos) { return Some((s.id, Grab::Move)); }
        }
        v.set.scene().sources.iter().filter(|s| s.visible && !s.locked).find(|s| to(placed(v, s)).contains(pos)).map(|s| (s.id, Grab::Move))
    };
    if let Some(pos) = resp.hover_pos() {
        let g = v.drag.as_ref().map(|d| d.grab).or(grab_at(pos).map(|g| g.1));
        ui.ctx().set_cursor_icon(match g {
            Some(Grab::Move) => egui::CursorIcon::Move,
            Some(Grab::Size(x, y)) => match (x, y) { (0, _) => egui::CursorIcon::ResizeVertical, (_, 0) => egui::CursorIcon::ResizeHorizontal, _ if x == y => egui::CursorIcon::ResizeNwSe, _ => egui::CursorIcon::ResizeNeSw },
            None => egui::CursorIcon::Default,
        });
    }
    if resp.drag_started() {
        let start = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos());
        if let Some(pos) = start {
            let g = grab_at(pos);
            v.sel = g.map(|g| g.0);
            if let Some((id, grab)) = g {
                // from here on the box is exactly the picture, so what is dragged is what is seen
                let rect = v.set.source(id).map(|s| placed(v, s)).unwrap_or_default();
                if let Some(s) = v.set.source_mut(id) { s.rect = rect; s.placed = true; }
                v.drag = Some(Drag { id, grab, from: pos, rect });
            }
        }
    } else if resp.clicked() {
        // a click goes to the frontmost source under it, even when another one is selected
        let hit = resp.interact_pointer_pos().and_then(|pos| v.set.scene().sources.iter().filter(|s| s.visible && !s.locked).find(|s| to(placed(v, s)).contains(pos)).map(|s| s.id));
        v.sel = hit;
    }
    v.guides = (None, None);
    if let (Some(d), Some(pos)) = (&v.drag, resp.interact_pointer_pos()) {
        let delta = ((pos.x - d.from.x) / r.width(), (pos.y - d.from.y) / r.height());
        let free = ui.input(|i| i.modifiers.shift);
        let loose = ui.input(|i| i.modifiers.ctrl);
        let mut n = match d.grab {
            Grab::Move => [d.rect[0] + delta.0, d.rect[1] + delta.1, d.rect[2], d.rect[3]],
            Grab::Size(x, y) => resize(d.rect, (x, y), delta, free),
        };
        if d.grab == Grab::Move && !loose { v.guides = snap(&mut n, (8.0 / r.width(), 8.0 / r.height())); }
        // always leave a piece on the canvas to grab
        n[0] = n[0].clamp(0.03 - n[2], 0.97);
        n[1] = n[1].clamp(0.03 - n[3], 0.97);
        let id = d.id;
        if let Some(s) = v.set.source_mut(id) { s.rect = n; }
    }
    if resp.drag_stopped() || !ui.input(|i| i.pointer.any_down()) { v.drag = None; }

    let acc = Color32::from_rgb(0x3e, 0x91, 0xff);
    for (g, x) in [(v.guides.0, true), (v.guides.1, false)] {
        if let Some(g) = g {
            let l = if x { [pos2(r.left() + g * r.width(), r.top()), pos2(r.left() + g * r.width(), r.bottom())] } else { [pos2(r.left(), r.top() + g * r.height()), pos2(r.right(), r.top() + g * r.height())] };
            p.line_segment(l, Stroke::new(1.0, YELLOW));
        }
    }
    if let Some(s) = v.sel.and_then(|id| v.set.source(id)).filter(|s| s.visible) {
        let b = to(placed(v, s));
        p.rect_stroke(b, 0.0, Stroke::new(2.0, acc), StrokeKind::Middle);
        if !s.locked { for (_, c) in handles(b) { p.rect(Rect::from_center_size(c, vec2(9.0, 9.0)), 2.0, Color32::WHITE, Stroke::new(1.5, acc), StrokeKind::Middle); } }
    }
}

// ---------- the line under the preview: the selected source ----------

fn source_bar(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    let p = pal();
    ui.painter().rect_filled(ui.max_rect(), CornerRadius::same(16), p.item);
    let a = v.aspect();
    let (canvas, px) = (v.set.size.px(), v.sel.and_then(|id| v.st.sizes.get(&id).copied()));
    let problem = v.sel.and_then(|id| v.st.errors.get(&id).cloned());
    ui.scope_builder(UiBuilder::new().max_rect(ui.max_rect().shrink2(vec2(14.0, 4.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let Some(s) = v.sel.and_then(|id| v.set.source_mut(id)) else {
            ui.label(RichText::new("Click a source to change it. Drag it to move, drag a corner to resize.").color(p.muted).size(13.0));
            return;
        };
        ui.label(RichText::new(kind_icon(&s.kind)).size(15.0));
        ui.add(egui::Label::new(RichText::new(&s.name).size(14.0)).truncate());
        if let Some(e) = problem { ui.label(RichText::new(format!("{}  {e}", ic::WARNING)).color(crate::ui::WARN).size(13.0)); }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(!s.locked, |ui| {
                if ui.add(pill("Fill", RAISED)).on_hover_text("As big as the whole picture").clicked() { s.rect = [0.0, 0.0, 1.0, 1.0]; s.placed = true; }
                if ui.add(pill("Reset", RAISED)).on_hover_text("Back to where it was added").clicked() && let Some(px) = px { s.rect = first_rect(&s.kind, px, canvas); }
                if ui.add(pill("Centre", RAISED)).clicked() {
                    let r = content_rect(s, px, a);
                    s.rect = [(1.0 - r[2]) / 2.0, (1.0 - r[3]) / 2.0, r[2], r[3]];
                }
            });
            let mut o = s.opacity * 100.0;
            ui.spacing_mut().slider_width = 70.0;
            if ui.add(egui::Slider::new(&mut o, 5.0..=100.0).show_value(false)).on_hover_text(format!("Opacity {o:.0} %")).changed() { s.opacity = o / 100.0; }
            match &mut s.kind {
                Kind::Color { color } => { ui.color_edit_button_srgb(color); }
                Kind::Text { text, size, color, bold, plate } => {
                    if ui.selectable_label(*plate, "Plate").on_hover_text("Dark background behind the text").clicked() { *plate = !*plate; }
                    if ui.selectable_label(*bold, crate::ui::bold("B", 14.0)).clicked() { *bold = !*bold; }
                    ui.color_edit_button_srgb(color);
                    let mut z = *size * 100.0;
                    if ui.add(egui::DragValue::new(&mut z).range(1.0..=60.0).speed(0.2).suffix(" %")).on_hover_text("Text size").changed() { *size = z / 100.0; }
                    ui.add(egui::TextEdit::multiline(text).desired_rows(1).desired_width(ui.available_width().min(320.0)).hint_text("Your text"));
                }
                k => {
                    for (sh, l) in [(Shape::Circle, "Circle"), (Shape::Rounded, "Rounded"), (Shape::Full, "Full")] {
                        if ui.selectable_label(s.shape == sh, l).clicked() { s.shape = sh; }
                    }
                    if let Kind::Camera { mirror, .. } = k && ui.selectable_label(*mirror, "Mirror").clicked() { *mirror = !*mirror; }
                    if matches!(k, Kind::Camera { .. }) { green_screen(ui, &mut s.key); }
                    if matches!(k, Kind::Image { .. }) && ui.add(pill("Change picture", RAISED)).clicked() { out.push(Act::ReplaceImage(s.id)); }
                }
            }
        });
    });
}

/// One button, because the line is short while the settings are open.
fn green_screen(ui: &mut Ui, key: &mut Option<GreenScreen>) {
    use egui::containers::menu::{MenuButton, MenuConfig};
    let button = egui::Button::selectable(key.is_some(), "Green screen");
    let config = MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (r, _) = MenuButton::from_button(button).config(config).ui(ui, |ui| {
        ui.set_width(280.0);
        let mut on = key.is_some();
        toggle(ui, "Green screen", "Makes the colour behind you transparent", &mut on);
        if on != key.is_some() { *key = on.then(GreenScreen::default); }
        let Some(k) = key else { return };
        ui.label("Colour that disappears");
        let mut c = Color32::from_rgb(k.color[0], k.color[1], k.color[2]);
        if egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::Opaque) { k.color = [c.r(), c.g(), c.b()]; }
        let mut percent = |name: &str, detail: &str, v: &mut f32| row(ui, name, detail, |ui| {
            let mut n = *v * 100.0;
            if ui.add(egui::Slider::new(&mut n, 0.0..=100.0).max_decimals(0).suffix(" %")).changed() { *v = n / 100.0; }
        });
        percent("Strength", "More takes more shades", &mut k.strength);
        percent("Soft edge", "", &mut k.soft);
    });
    r.on_hover_text("Makes the colour behind you transparent");
}

// ---------- scenes and sources ----------

/// A list row; returns (clicked, double clicked, response).
fn list_row(ui: &mut Ui, sel: bool, text: &str, right: f32, dim: bool, icon: Option<&str>) -> egui::Response {
    let p = pal();
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    if sel { ui.painter().rect_filled(r, 11.0, p.accent_bg); } else if resp.hovered() { ui.painter().rect_filled(r, 11.0, p.hover); }
    let c = if dim { p.muted } else if sel { p.accent_text } else { p.text };
    let mut x = r.left() + 10.0;
    if let Some(i) = icon { ui.painter().text(pos2(x + 7.0, r.center().y), Align2::CENTER_CENTER, i, FontId::proportional(14.0), c); x += 24.0; }
    let clip = Rect::from_min_max(r.min, pos2(r.right() - right - 6.0, r.bottom()));
    ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(pos2(x, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(14.0), c);
    resp
}

/// The name box while a row is being renamed. Returns the new name when done.
fn rename_row(ui: &mut Ui, r: &mut Option<(u64, String, bool)>) -> Option<String> {
    let (_, name, fresh) = r.as_mut()?;
    let e = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).min_size(vec2(0.0, 34.0)));
    if std::mem::take(fresh) { e.request_focus(); }
    if ui.input(|i| i.key_pressed(Key::Escape)) { *r = None; return None; }
    if e.lost_focus() { let n = name.trim().to_string(); *r = None; return Some(n).filter(|n| !n.is_empty()); }
    None
}

fn scenes(ui: &mut Ui, v: &mut View) {
    title(ui, "Scenes");
    let h = ui.available_height() - 40.0;
    egui::ScrollArea::vertical().id_salt("scenes").max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for i in 0..v.set.scenes.len() {
            let id = v.set.scenes[i].id;
            if v.rename.as_ref().is_some_and(|r| r.0 == id) {
                if let Some(n) = rename_row(ui, &mut v.rename) { v.set.scenes[i].name = n; }
                continue;
            }
            let r = list_row(ui, v.set.current == i, &v.set.scenes[i].name, 0.0, false, None);
            if r.clicked() { choose_scene(v, i); }
            if r.double_clicked() { v.rename = Some((id, v.set.scenes[i].name.clone(), true)); }
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let i = v.set.current;
        if small(ui, ic::ADD, true, "New scene").clicked() {
            let n = v.set.scenes.len() + 1;
            v.set.add_scene(&format!("Scene {n}"));
            v.sel = None;
            v.rename = Some((v.set.scene().id, v.set.scene().name.clone(), true));
        }
        if small(ui, ic::COPY, true, "Copy this scene").clicked() {
            let mut s = v.set.scene().clone();
            s.id = v.set.id();
            s.name = format!("{} copy", s.name);
            for x in s.sources.iter_mut() { x.id = v.set.id(); }
            v.set.scenes.insert(i + 1, s);
            choose_scene(v, i + 1);
        }
        if small(ui, ic::DELETE, v.set.scenes.len() > 1, "Delete this scene (Ctrl + Z brings it back)").clicked() {
            v.set.scenes.remove(i);
            v.set.current = i.min(v.set.scenes.len() - 1);
            v.sel = None;
        }
        if small(ui, ic::UP, i > 0, "Move up").clicked() { v.set.scenes.swap(i, i - 1); v.set.current = i - 1; }
        if small(ui, ic::DOWN, i + 1 < v.set.scenes.len(), "Move down").clicked() { v.set.scenes.swap(i, i + 1); v.set.current = i + 1; }
    });
}

fn sources(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    title(ui, "Sources");
    let h = ui.available_height() - 40.0;
    egui::ScrollArea::vertical().id_salt("sources").max_height(h).min_scrolled_height(h).auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        if v.set.scene().sources.is_empty() { ui.label(RichText::new("Add your screen, a window, the camera, a picture or text with +.").color(pal().muted).size(13.0)); }
        for i in 0..v.set.scene().sources.len() {
            let s = v.set.scene().sources[i].clone();
            if v.rename.as_ref().is_some_and(|r| r.0 == s.id) {
                if let Some(n) = rename_row(ui, &mut v.rename) { v.set.scene_mut().sources[i].name = n; }
                continue;
            }
            let bad = v.st.errors.get(&s.id);
            let icon = if bad.is_some() { ic::WARNING } else { kind_icon(&s.kind) };
            let mut r = list_row(ui, v.sel == Some(s.id), &s.name, 60.0, !s.visible, Some(icon));
            if let Some(e) = bad { r = r.on_hover_text(e); }
            let at = r.rect;
            let button = |k: f32, glyph: &str, on: bool, tip: &str| {
                let b = Rect::from_center_size(pos2(at.right() - k, at.center().y), vec2(26.0, 30.0));
                let resp = ui.interact(b, r.id.with(k as i32), Sense::click());
                ui.painter().text(b.center(), Align2::CENTER_CENTER, glyph, FontId::proportional(13.0), if resp.hovered() || !on { pal().text } else { pal().muted });
                resp.on_hover_text(tip).clicked()
            };
            if button(42.0, if s.visible { ic::EYE } else { ic::EYE_OFF }, s.visible, "Show or hide") { v.set.scene_mut().sources[i].visible = !s.visible; }
            if button(15.0, if s.locked { ic::LOCK } else { ic::UNLOCK }, !s.locked, "Lock its place") { v.set.scene_mut().sources[i].locked = !s.locked; }
            if r.clicked() { v.sel = Some(s.id); }
            if r.double_clicked() { v.rename = Some((s.id, s.name.clone(), true)); }
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let m = ui.scope(|ui| {
            ui.spacing_mut().button_padding = vec2(9.0, 6.0);
            ui.menu_button(RichText::new(ic::ADD).size(14.0), |ui| add_menu(ui, v, out))
        }).inner;
        if m.response.clicked() { out.push(Act::Lists); }
        let i = v.sel.and_then(|id| v.set.scene().sources.iter().position(|s| s.id == id));
        let n = v.set.scene().sources.len();
        if small(ui, ic::DELETE, i.is_some(), "Remove (Delete)").clicked() && let Some(id) = v.sel { remove(v, id); }
        if small(ui, ic::UP, i.is_some_and(|i| i > 0), "Bring forward").clicked() && let Some(i) = i { v.set.scene_mut().sources.swap(i, i - 1); }
        if small(ui, ic::DOWN, i.is_some_and(|i| i + 1 < n), "Send back").clicked() && let Some(i) = i { v.set.scene_mut().sources.swap(i, i + 1); }
    });
}

fn add_menu(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    ui.set_min_width(220.0);
    let mut add: Option<(String, Kind)> = None;
    let item = |ui: &mut Ui, icon: &str, t: &str| ui.button(format!("{icon}   {t}")).clicked();
    if v.lists.displays.len() < 2 {
        if item(ui, ic::DISPLAY, "Screen") && let Some(d) = v.lists.displays.first() { add = Some(("Screen".into(), Kind::Display { device: d.device.clone() })); }
    } else {
        ui.menu_button(format!("{}   Screen", ic::DISPLAY), |ui| for (i, d) in v.lists.displays.iter().enumerate() {
            if ui.button(format!("Screen {}  ({} × {}){}", i + 1, d.w, d.h, if d.main { ", main" } else { "" })).clicked() { add = Some((format!("Screen {}", i + 1), Kind::Display { device: d.device.clone() })); }
        });
    }
    ui.menu_button(format!("{}   Window", ic::WINDOW), |ui| {
        egui::ScrollArea::vertical().id_salt("windows").max_height(320.0).show(ui, |ui| {
            if v.lists.windows.is_empty() { ui.label("No open windows"); }
            for k in &v.lists.windows {
                let Kind::Window { title, .. } = k else { continue };
                let short: String = if title.chars().count() > 48 { title.chars().take(46).chain("…".chars()).collect() } else { title.clone() };
                if ui.button(&short).clicked() { add = Some((short.clone(), k.clone())); }
            }
        });
    });
    if v.lists.cams.len() < 2 {
        if ui.add_enabled(!v.lists.cams.is_empty(), egui::Button::new(format!("{}   {}", ic::WEBCAM, if v.lists.cams.is_empty() { "No camera found" } else { "Camera" }))).clicked() {
            add = Some(("Camera".into(), Kind::Camera { link: None, mirror: true }));
        }
    } else {
        ui.menu_button(format!("{}   Camera", ic::WEBCAM), |ui| for (l, n) in &v.lists.cams {
            if ui.button(n).clicked() { add = Some((n.clone(), Kind::Camera { link: Some(l.clone()), mirror: true })); }
        });
    }
    if item(ui, ic::IMAGE, "Picture…") { out.push(Act::PickImage); ui.close(); }
    if item(ui, ic::TEXT, "Text") { add = Some(("Text".into(), Kind::Text { text: "Your text".into(), size: 0.08, color: [255; 3], bold: true, plate: false })); }
    if item(ui, ic::COLOR, "Colour") { add = Some(("Colour".into(), Kind::Color { color: [0x1b, 0x24, 0x38] })); }
    if let Some((n, k)) = add { v.sel = Some(v.set.add_source(n, k)); ui.close(); }
}

// ---------- mixer ----------

fn meter(ui: &mut Ui, r: Rect, db: f32, dim: bool) {
    let p = ui.painter();
    p.rect_filled(r, r.height() / 2.0, pal().hover);
    let at = |d: f32| r.left() + r.width() * ((d + 60.0) / 60.0).clamp(0.0, 1.0);
    let end = at(db);
    // green up to -20 dB, yellow up to -9, red above: the marks OBS users know
    for (a, b, c) in [(-60.0, -20.0, GREEN), (-20.0, -9.0, YELLOW), (-9.0, 0.0, pal().accent)] {
        let (x0, x1) = (at(a), at(b).min(end));
        if x1 > x0 { p.rect_filled(Rect::from_min_max(pos2(x0, r.top()), pos2(x1, r.bottom())), if a == -60.0 { r.height() / 2.0 } else { 0.0 }, if dim { c.gamma_multiply(0.3) } else { c }); }
    }
}

fn mixer(ui: &mut Ui, v: &mut View) {
    title(ui, "Audio mixer");
    let m = v.meters;
    let channel = |ui: &mut Ui, name: &str, glyph: [&str; 2], f: &mut Fader, bars: &[f32]| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(name).size(14.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(if f.muted { "Off".into() } else { f.label() }).size(12.0).color(pal().muted)));
        });
        for b in bars {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
            meter(ui, r, *b, f.muted);
        }
        ui.horizontal(|ui| {
            if small(ui, glyph[f.muted as usize], true, if f.muted { "Turn on" } else { "Turn off" }).clicked() { f.muted = !f.muted; }
            ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(40.0);
            let before = f.pos;
            ui.add(egui::Slider::new(&mut f.pos, 0.0..=1.0).show_value(false));
            if f.pos != before && f.pos > 0.0 && f.muted && glyph[0] == ic::VOLUME { f.muted = false; }
        });
        ui.add_space(4.0);
    };
    ui.spacing_mut().item_spacing.y = 4.0;
    egui::ScrollArea::vertical().id_salt("mixer").auto_shrink([false, false]).show(ui, |ui| {
        channel(ui, "Sound from this PC", [ic::VOLUME, ic::MUTE], &mut v.set.sound, &m[..2]);
        channel(ui, "Microphone", [ic::MIC, ic::MUTE], &mut v.set.mic, &m[2..]);
    });
}

// ---------- controls ----------

fn controls(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    title(ui, "Controls");
    let p = pal();
    let w = ui.available_width();
    ui.spacing_mut().item_spacing.y = 6.0;
    let h = ((ui.available_height() - 24.0) / 5.0).clamp(28.0, 42.0);
    let big = |ui: &mut Ui, w: f32, t: String, fill: Color32, c: Color32, on: bool| {
        ui.add_enabled_ui(on, |ui| ui.add_sized(vec2(w, h), egui::Button::new(RichText::new(t).color(c).size(14.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255))).inner
    };
    let small_one = |r: egui::Response| r.on_hover_text("Closes this window and opens the small toolbar").on_disabled_hover_text("Stop the recording or stream first").clicked();
    match v.st.rec {
        RecPhase::Off => if big(ui, w, "Start recording".into(), p.accent, p.on_accent, true).clicked() { out.push(Act::Record(true)); },
        RecPhase::Saving => { big(ui, w, "Saving…".into(), RAISED, p.muted, false); }
        ph => { ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if big(ui, w - h - 6.0, "Stop recording".into(), p.accent_bg, p.accent_text, true).clicked() { out.push(Act::Record(false)); }
            let paused = ph == RecPhase::Paused;
            if ui.add_sized(vec2(h, h), egui::Button::new(RichText::new(if paused { ic::PLAY } else { ic::PAUSE }).size(14.0)).fill(RAISED).corner_radius(255)).on_hover_text(if paused { "Go on" } else { "Pause" }).clicked() { out.push(Act::Pause(!paused)); }
        }); }
    }
    match &v.st.live {
        None => if big(ui, w, "Go live".into(), if v.panel == Panel::Live { p.accent_bg } else { RAISED }, p.text, true).clicked() {
            v.panel = if v.panel == Panel::Live { Panel::None } else { Panel::Live };
        },
        Some(ph) => {
            let t = match ph { Phase::Live => "End stream", Phase::Connecting => "Cancel (connecting…)", Phase::Reconnecting(_) => "End stream (reconnecting…)", _ => "End stream" };
            if big(ui, w, t.into(), p.accent_bg, p.accent_text, true).clicked() { out.push(Act::Live(false)); }
        }
    }
    if big(ui, w, "Settings".into(), if v.panel == Panel::Settings { p.accent_bg } else { RAISED }, p.text, true).clicked() { v.panel = if v.panel == Panel::Settings { Panel::None } else { out.push(Act::Lists); Panel::Settings }; }
    if big(ui, w, "My videos".into(), RAISED, p.text, true).clicked() { out.push(Act::Videos); }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        // the line is short while the settings are open
        ui.spacing_mut().button_padding.x = 4.0;
        if small_one(big(ui, w - h - 6.0, "Small recorder".into(), RAISED, p.text, !v.busy())) { out.push(Act::Small); }
        if ui.add_sized(vec2(h, h), egui::Button::new(RichText::new(if v.full { ic::WINDOW_BACK } else { ic::FULLSCREEN }).size(14.0)).fill(RAISED).corner_radius(255))
            .on_hover_text(if v.full { "Leave full screen (F11)" } else { "Full screen (F11)" }).clicked() { out.push(Act::Fullscreen); }
    });
}

fn status_line(ui: &mut Ui, v: &View) {
    let p = pal();
    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let s = &v.st;
        let l = |ui: &mut Ui, t: String, c: Color32| { ui.label(RichText::new(t).size(12.5).color(c)); };
        match s.rec {
            RecPhase::On => l(ui, format!("●  Recording {}  ·  {}", clock(s.rec_secs), size(s.rec_bytes)), p.accent_text),
            RecPhase::Paused => l(ui, format!("Paused at {}", clock(s.rec_secs)), p.text),
            RecPhase::Saving => l(ui, "Saving…".into(), p.text),
            RecPhase::Off => {}
        }
        match &s.live {
            Some(Phase::Live) => l(ui, format!("●  Live on {} {}  ·  {:.1} Mbit/s", v.set.service.name(), clock(s.live_secs), s.live_kbps as f32 / 1000.0), p.accent_text),
            Some(Phase::Connecting) => l(ui, "Connecting…".into(), p.text),
            Some(Phase::Reconnecting(n)) => l(ui, format!("Connection lost, trying again ({n})"), crate::ui::WARN),
            _ => {}
        }
        if s.net_dropped > 0 { l(ui, format!("{} pictures dropped (internet too slow)", s.net_dropped), crate::ui::WARN); }
        if s.late > 0 { l(ui, format!("{} pictures late (PC too busy)", s.late), crate::ui::WARN); }
        if !v.busy() { l(ui, "Ready".into(), p.muted); }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(f) = s.free { l(ui, format!("{} free", size(f)), p.muted); }
            l(ui, format!("Processor {:.0} %", s.cpu), p.muted);
            if v.busy() {
                l(ui, format!("Graphics {:.1} ms", s.gpu_ms), p.muted);
                l(ui, format!("{:.0} fps", s.fps), p.muted);
            }
            let q = v.set.size.px();
            l(ui, format!("{} × {}, {} fps", q.0, q.1, v.set.fps), p.muted);
        });
    });
}

// ---------- panels ----------

fn panel_head(ui: &mut Ui, v: &mut View, t: &str) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(bold(t, 20.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| { ui.add_space(6.0); if small(ui, ic::CLOSE, true, "Close").clicked() { v.panel = Panel::None; } });
    });
}

fn panel_body(ui: &mut Ui, which: &str, f: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(which).auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 14, top: 0, bottom: 16 }).show(ui, f);
    });
}

/// A bitrate in Mbit/s: a slider and a box to type in.
fn mbit(ui: &mut Ui, kbps: &mut u32, range: std::ops::RangeInclusive<f32>) {
    let mut m = *kbps as f32 / 1000.0;
    ui.spacing_mut().slider_width = 110.0;
    if ui.add(egui::Slider::new(&mut m, range).logarithmic(true).max_decimals(1).suffix(" Mbit/s")).changed() { *kbps = (m * 1000.0).round() as u32; }
}

fn note(ui: &mut Ui, t: &str) { ui.label(RichText::new(t).color(pal().muted).size(13.0)); }

fn advanced(ui: &mut Ui, v: &mut View, live: bool) {
    let caps = v.st.caps.codecs.clone();
    let service_max = v.set.service.max_kbps();
    let a = if live { &mut v.set.live_adv } else { &mut v.set.rec_adv };
    if live {
        row(ui, "Codec", "Twitch and YouTube both take it", |ui| { ui.label("H.264"); });
    } else {
        row(ui, "Codec", "", |ui| {
            let list: Vec<(Codec, &str)> = [Codec::H264, Codec::Hevc, Codec::Av1].into_iter().filter(|c| *c == Codec::H264 || *c == a.codec || caps.iter().any(|x| x.0 == *c)).map(|c| (c, c.name())).collect();
            segmented(ui, &mut a.codec, &list);
        });
    }
    let codec = if live { Codec::H264 } else { a.codec };
    let hw = caps.iter().find(|c| c.0 == codec);
    row(ui, "Rate control", match a.rate { Rate::Constant => "Always the same bitrate; what streaming services ask for", Rate::Variable => "More for busy pictures, less for calm ones", Rate::Quality => "Same quality throughout, any file size" }, |ui| {
        let all = [(Rate::Constant, "CBR"), (Rate::Variable, "VBR"), (Rate::Quality, "Quality")];
        segmented(ui, &mut a.rate, if live { &all[..2] } else { &all });
    });
    if a.rate == Rate::Quality {
        row(ui, "Quality", "", |ui| { ui.add(egui::Slider::new(&mut a.quality, 20..=100)); });
    } else {
        if !live { row(ui, "Bitrate", "", |ui| mbit(ui, &mut a.kbps, 1.0..=150.0)); }
        if a.rate == Rate::Variable {
            let top = if live { service_max as f32 / 1000.0 } else { 200.0 };
            row(ui, "Highest bitrate", "", |ui| mbit(ui, &mut a.max_kbps, 1.0..=top));
            if !live { a.max_kbps = a.max_kbps.max(a.kbps); }
        }
    }
    row(ui, "Keyframe every", if live { "Twitch and YouTube want 2 s" } else { "Shorter is easier to edit, longer is smaller" }, |ui| { ui.add(egui::Slider::new(&mut a.keyframe_secs, 1..=if live { 4 } else { 10 }).suffix(" s")); });
    let b_ok = hw.is_none_or(|c| c.2);
    row(ui, "B-frames", if b_ok { "Better picture at the same bitrate, a little more delay" } else { "Not offered by this graphics chip" }, |ui| {
        ui.add_enabled_ui(b_ok, |ui| { segmented(ui, &mut a.b_frames, &[(0, "0"), (1, "1"), (2, "2"), (3, "3")]); });
    });
    row(ui, "Encoder effort", "", |ui| { segmented(ui, &mut a.effort, &[(0, "Fast"), (33, "Light"), (66, "Good"), (100, "Best")]); });
    row(ui, "Sound bitrate", "AAC", |ui| { segmented(ui, &mut a.audio_kbps, &AAC_KBPS.map(|k| (k, match k { 96 => "96", 128 => "128", 160 => "160", _ => "192" }))); });
    match hw { Some(c) => note(ui, &format!("Encoder: {}", c.1)), None if caps.is_empty() => note(ui, "No hardware encoder found; Windows' own one is used for recordings."), None => note(ui, "This graphics chip has no encoder for this codec; the next best one is used.") }
}

fn advanced_switch(ui: &mut Ui, v: &mut View) {
    let was = v.set.advanced;
    toggle(ui, "Advanced", if was { "You set the encoder yourself" } else { "Off: chosen to suit this PC's graphics chip" }, &mut v.set.advanced);
    if v.set.advanced && !was {
        // start from what was used until now, not from something else
        let t = v.st.caps.tier;
        v.set.advanced = false;
        let (r, l) = (v.set.recording(t), v.set.live(t));
        v.set.advanced = true;
        v.set.rec_adv = Adv { kbps: r.kbps, max_kbps: r.kbps * 3 / 2, ..Adv::recording(t) };
        v.set.live_adv = Adv { max_kbps: l.kbps, ..Adv::live(t) };
    }
}

fn settings(ui: &mut Ui, v: &mut View) {
    panel_head(ui, v, "Settings");
    panel_body(ui, "settings", |ui| {
        let busy = v.busy();
        section(ui, "Picture", |ui| {
            if busy { note(ui, "Size, frame rate and quality can be changed after recording or streaming."); }
            ui.add_enabled_ui(!busy, |ui| {
                row(ui, "Size", "", |ui| { segmented(ui, &mut v.set.size, &Size::ALL); });
                row(ui, "Frame rate", "", |ui| { segmented(ui, &mut v.set.fps, &[(30, "30 fps"), (60, "60 fps")]); });
            });
            row(ui, "Scene change", "", |ui| { segmented(ui, &mut v.set.transition, &[(Transition::Fade, "Fade"), (Transition::Cut, "Cut")]); });
            toggle(ui, "Show the mouse pointer", "", &mut v.set.cursor);
            toggle(ui, "Hide this window in recordings", "Also keeps it out of screenshots", &mut v.set.hide_window);
        });
        section(ui, "Recording", |ui| {
            if !v.set.advanced {
                row(ui, "Quality", "", |ui| { segmented(ui, &mut v.set.quality, &[(Quality::Small, "Small"), (Quality::Balanced, "Balanced"), (Quality::High, "High")]); });
                let e = v.set.recording(v.st.caps.tier);
                note(ui, &format!("{}, about {:.0} Mbit/s, {:.0} MB per minute", e.codec.name(), e.kbps as f32 / 1000.0, e.kbps as f32 * 60.0 / 8000.0));
            }
            ui.add_enabled_ui(v.st.rec == RecPhase::Off, |ui| {
                row(ui, "Split into files", "Nothing is missing between them", |ui| { segmented(ui, &mut v.set.split, &[(Split::Off, "Off"), (Split::Time, "By time"), (Split::Size, "By size")]); });
                match v.set.split {
                    Split::Off => {}
                    Split::Time => { row(ui, "New file every", "", |ui| { ui.add(egui::Slider::new(&mut v.set.split_min, 1..=180).suffix(" min")); }); }
                    Split::Size => { row(ui, "New file at", "", |ui| {
                        let mut gb = v.set.split_mb as f32 / 1000.0;
                        if ui.add(egui::Slider::new(&mut gb, 0.5..=50.0).logarithmic(true).max_decimals(1).suffix(" GB")).changed() { v.set.split_mb = (gb * 1000.0).round() as u32; }
                    }); }
                }
            });
            advanced_switch(ui, v);
            if v.set.advanced { ui.add_enabled_ui(v.st.rec == RecPhase::Off, |ui| advanced(ui, v, false)); }
        });
        section(ui, "Sound", |ui| {
            row(ui, "Microphone", "", |ui| device_combo(ui, "studio-mic", &mut v.set.mic_device, &v.lists.mics, "Windows default"));
            row(ui, "Extra loudness", "For a quiet microphone", |ui| { ui.add(egui::Slider::new(&mut v.set.mic_boost, 1.0..=4.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0))); });
            toggle(ui, "Noise suppression", "Takes fans and other noise out of your voice", &mut v.set.denoise);
            toggle(ui, "Quiet between sentences", "Keeps keyboard and room noise out", &mut v.set.gate);
            ui.add_enabled_ui(v.st.rec == RecPhase::Off, |ui| toggle(ui, "Voice on its own track", "Edit your voice separately in Cosmos Studio", &mut v.set.mic_track));
        });
        section(ui, "This PC", |ui| {
            ui.label(RichText::new(&v.st.caps.gpu).size(15.0));
            let list: Vec<String> = v.st.caps.codecs.iter().map(|c| format!("{}{}", c.0.name(), if c.2 { " (with B-frames)" } else { "" })).collect();
            note(ui, &if list.is_empty() { "No hardware encoder found".to_string() } else { format!("Encodes in hardware: {}", list.join(", ")) });
        });
        ui.add_space(12.0);
        note(ui, "Shortcuts: 1 to 9 scenes, arrows move a source, Delete removes it, Ctrl + Z undoes, F11 full screen. Shift while resizing changes the proportions, Ctrl while moving turns off the magnet.");
    });
}

fn live_panel(ui: &mut Ui, v: &mut View, out: &mut Vec<Act>) {
    panel_head(ui, v, "Go live");
    panel_body(ui, "live", |ui| {
        let on = v.st.live.is_some();
        section(ui, "Where", |ui| {
            ui.add_enabled_ui(!on, |ui| {
                ui.add_space(4.0);
                let before = v.set.service;
                segmented(ui, &mut v.set.service, &Service::ALL);
                if v.set.service != before { v.key.clear(); out.push(Act::Lists); }
                ui.add_space(8.0);
                if v.set.service == Service::Custom {
                    ui.label("Server address");
                    ui.add(egui::TextEdit::singleline(&mut v.set.own_server).hint_text("rtmps://server/app").desired_width(f32::INFINITY));
                    if v.set.own_server.starts_with("rtmp://") { note(ui, "This address isn't encrypted. Only use it in your own network."); }
                }
                ui.label("Stream key");
                if v.has_key {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Saved on this PC, encrypted").color(pal().muted));
                        if ui.add(pill("Replace", RAISED)).clicked() { out.push(Act::ForgetKey); }
                    });
                } else {
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 80.0).max(80.0);
                        // masked, and never shown again once saved
                        let e = ui.add(egui::TextEdit::singleline(&mut v.key).password(true).hint_text("Paste it here").desired_width(w).id_salt("stream-key"));
                        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if (ui.add_enabled(!v.key.trim().is_empty(), pill("Save", pal().accent)).clicked() || enter) && !v.key.trim().is_empty() { out.push(Act::SaveKey); }
                    });
                    note(ui, match v.set.service {
                        Service::Twitch => "Twitch: Creator Dashboard, Settings, Stream, Primary Stream key.",
                        Service::YouTube => "YouTube Studio: Create, Go live, Stream, Stream key.",
                        Service::Custom => "The key or stream name your server expects.",
                    });
                }
            });
        });
        section(ui, "Quality", |ui| {
            ui.add_enabled_ui(!on, |ui| {
                let top = v.set.service.max_kbps() as f32 / 1000.0;
                let tw = v.set.service == Service::Twitch;
                let q = v.set.stream_mut();
                row(ui, "Size", "", |ui| { segmented(ui, &mut q.size, if tw { &Size::ALL[..2] } else { &Size::ALL }); });
                row(ui, "Frame rate", "", |ui| { segmented(ui, &mut q.fps, &[(30, "30 fps"), (60, "60 fps")]); });
                row(ui, "Bitrate", if tw { "Twitch takes up to 6" } else { "Stay below your upload speed" }, |ui| mbit(ui, &mut q.kbps, 1.0..=top));
                advanced_switch(ui, v);
                if v.set.advanced { advanced(ui, v, true); }
            });
        });
        section(ui, "While live", |ui| {
            row(ui, "Also record", "A copy on this PC in recording quality", |ui| { switch(ui, &mut v.set.record_live); });
        });
        ui.add_space(12.0);
        let p = pal();
        let w = ui.available_width();
        if on {
            if ui.add_sized(vec2(w, 44.0), egui::Button::new(RichText::new("End stream").color(p.accent_text)).fill(p.accent_bg).corner_radius(255)).clicked() { out.push(Act::Live(false)); }
        } else {
            let ready = v.has_key && !v.set.server().is_empty();
            let t = format!("Go live on {} now", if v.set.service == Service::Custom { "your server" } else { v.set.service.name() });
            if ui.add_enabled_ui(ready, |ui| ui.add_sized(vec2(w, 44.0), egui::Button::new(RichText::new(t).color(p.on_accent).size(15.0)).fill(p.accent).corner_radius(255)).clicked()).inner { out.push(Act::Live(true)); }
            note(ui, if ready { "Everyone who can open your channel sees the picture above right away." } else { "Save a stream key first." });
        }
    });
}

// ---------- messages ----------

fn toast(ui: &mut Ui, v: &mut View, stage: Rect, out: &mut Vec<Act>) {
    let Some((n, since)) = v.toast.clone() else { return };
    let left = 10.0 - since.elapsed().as_secs_f32();
    let mut close = left <= 0.0;
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(left.max(0.05)));
    let area = egui::Area::new(ui.scope_id().with("toast")).order(egui::Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(stage.center_bottom() - vec2(0.0, 14.0));
    area.show(ui.ctx(), |ui| {
        egui::Frame::new().fill(pal().item).stroke(Stroke::new(1.0, pal().line)).corner_radius(22).inner_margin(egui::Margin::symmetric(18, 12)).show(ui, |ui| {
            ui.set_max_width((stage.width() - 60.0).max(200.0));
            ui.horizontal(|ui| {
                match &n {
                    News::Trouble(t) => { ui.label(RichText::new(ic::WARNING).color(crate::ui::WARN)); ui.add(egui::Label::new(t).wrap()); }
                    News::Saved { path, secs, bytes, note } => {
                        ui.vertical(|ui| {
                            ui.label(format!("Saved  ·  {}  ·  {}", clock(*secs), size(*bytes)));
                            if let Some(t) = note { ui.label(RichText::new(t).color(crate::ui::WARN).size(13.0)); }
                        });
                        for (t, a) in [("Play", Act::Open(path.clone())), ("Show file", Act::Reveal(path.clone())), ("Edit", Act::Edit(path.clone()))] {
                            if t == "Edit" && !v.edit_app { continue; }
                            if ui.add(pill(t, RAISED)).clicked() { out.push(a); close = true; }
                        }
                    }
                }
                if small(ui, ic::CLOSE, true, "Close").clicked() { close = true; }
            });
        });
    });
    if close { v.toast = None; }
}

fn ask_close(ui: &mut Ui, v: &mut View, full: Rect, out: &mut Vec<Act>) {
    let shade = egui::Area::new(ui.scope_id().with("shade")).order(egui::Order::Foreground).fixed_pos(full.min);
    shade.show(ui.ctx(), |ui| {
        let (r, _) = ui.allocate_exact_size(full.size(), Sense::click_and_drag());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(170));
        let b = Rect::from_center_size(r.center(), vec2(400.0, 170.0));
        ui.painter().rect_filled(b, CornerRadius::same(26), pal().item);
        ui.painter().rect_stroke(b, CornerRadius::same(26), Stroke::new(1.0, pal().line), StrokeKind::Inside);
        child(ui, b.shrink(24.0), |ui| {
            let what = match (v.st.rec != RecPhase::Off, v.st.live.is_some()) { (true, true) => "You are recording and live.", (_, true) => "You are live.", _ => "You are recording." };
            ui.label(bold(what, 18.0));
            ui.label(RichText::new("Closing the window saves the recording and ends the stream.").color(pal().muted));
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add(pill(RichText::new("Stop and close").color(pal().on_accent), pal().accent)).clicked() { out.push(Act::Close); }
                if ui.add(pill("Keep going", RAISED)).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) { v.closing = false; }
            });
        });
    });
}
