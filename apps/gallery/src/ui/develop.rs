//! The Develop window: raw photos, a look, a few sliders and a live preview (see `crate::develop`).

use egui::{Align2, Color32, RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::develop::Sliders;

type Get = fn(&mut Sliders) -> &mut f32;
/// Name, lowest value (the highest is its opposite, or 1 when it starts at 0), field.
const LIGHT: &[(&str, f32, Get)] = &[
    ("Exposure", -3.0, |s| &mut s.exposure), ("Contrast", -1.0, |s| &mut s.contrast), ("Highlights", -1.0, |s| &mut s.highlights), ("Shadows", -1.0, |s| &mut s.shadows),
];
const COLOUR: &[(&str, f32, Get)] = &[("Warmth", -1.0, |s| &mut s.warmth), ("Vibrance", -1.0, |s| &mut s.vibrance), ("Saturation", -1.0, |s| &mut s.saturation)];
const DETAIL: &[(&str, f32, Get)] = &[
    ("Clarity", -1.0, |s| &mut s.clarity), ("Sharpening", 0.0, |s| &mut s.sharpen), ("Noise reduction", 0.0, |s| &mut s.noise), ("Vignette", -1.0, |s| &mut s.vignette), ("Grain", 0.0, |s| &mut s.grain),
];

const SIDE: f32 = 320.0;

pub fn window(ctx: &egui::Context, app: &mut App) {
    if app.develop.dialog.is_none() { return; }
    let screen = ctx.content_rect().size();
    let size = vec2((screen.x - 48.0).min(1280.0), (screen.y - 48.0).min(860.0));
    let mut act = Act::None;
    let m = egui::Modal::new(egui::Id::unique("develop"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(20).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            let inner = size - vec2(40.0, 40.0);
            ui.set_min_size(inner);
            ui.set_max_size(inner);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 20.0;
                let left = vec2(inner.x - SIDE - 20.0, inner.y);
                ui.allocate_ui_with_layout(left, egui::Layout::top_down(egui::Align::Min), |ui| preview(ui, app, left));
                ui.allocate_ui_with_layout(vec2(SIDE, inner.y), egui::Layout::top_down(egui::Align::Min), |ui| side(ui, app, inner.y, &mut act));
            });
        });
    if m.should_close() && matches!(act, Act::None) {
        // Esc leaves the name box first, then the window
        match &mut app.develop.dialog { Some(d) if d.naming.is_some() => d.naming = None, _ => act = Act::Close }
    }
    match act {
        Act::None => app.develop.refresh(),
        Act::Close => app.close_develop(),
        Act::Save => { app.develop.save_photos(); app.close_develop(); }
    }
}

enum Act { None, Close, Save }

fn preview(ui: &mut Ui, app: &mut App, size: egui::Vec2) {
    let Some(d) = &mut app.develop.dialog else { return };
    let bar = 48.0;
    let (rect, _) = ui.allocate_exact_size(vec2(size.x, (size.y - bar).max(40.0)), Sense::hover());
    ui.painter().rect_filled(rect, 16, bg(0));
    let ppp = ui.ctx().pixels_per_point();
    d.area = ((rect.width() * ppp) as u32, (rect.height() * ppp) as u32);
    match (&d.error, &d.tex) {
        (Some(e), _) => {
            let g = ui.painter().layout(format!("This photo can't be developed.\n{e}"), egui::FontId::proportional(14.0), MUTED, rect.width() - 40.0);
            ui.painter().galley(rect.center() - g.size() / 2.0, g, MUTED);
        }
        (None, Some(t)) => {
            let s = (rect.width() / t.w as f32).min(rect.height() / t.h as f32).min(1.0 / ppp);
            let r = Rect::from_center_size(rect.center(), vec2(t.w as f32, t.h as f32) * s);
            let fresh = d.shown == Some(d.pos);
            ui.painter().image(t.tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), if fresh { Color32::WHITE } else { Color32::from_gray(90) });
        }
        _ => {}
    }
    if d.busy() && d.shown != Some(d.pos) { ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Developing…", egui::FontId::proportional(14.0), TEXT); }
    ui.allocate_ui_with_layout(vec2(size.x, bar - 8.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        let n = d.photos.len();
        if n > 1 {
            let keys = d.naming.is_none();
            let (l, r) = ui.input(|i| (keys && i.key_pressed(egui::Key::ArrowLeft), keys && i.key_pressed(egui::Key::ArrowRight)));
            if (icon_button(ui, ic::LEFT, "Previous photo").clicked() || l) && d.pos > 0 { d.pos -= 1; d.error = None; }
            if (icon_button(ui, ic::RIGHT, "Next photo").clicked() || r) && d.pos + 1 < n { d.pos += 1; d.error = None; }
        }
        let hold = ui.add(egui::Button::new(RichText::new("Hold to compare").size(13.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 38.0))).on_hover_text("Shows the photo without the look");
        d.plain = hold.is_pointer_button_down_on();
        let name = d.photos[d.pos].file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let t = if n > 1 { format!("{name}  ·  {} of {n}", d.pos + 1) } else { name };
        ui.add(egui::Label::new(RichText::new(t).size(13.0).color(MUTED)).truncate());
    });
}

fn side(ui: &mut Ui, app: &mut App, height: f32, act: &mut Act) {
    let dev = &mut app.develop;
    let looks = dev.looks.clone();
    let (mut save_look, mut delete) = (None, false);
    let busy = dev.saving.is_some();
    let Some(d) = &mut dev.dialog else { return };
    let n = d.photos.len();
    ui.horizontal(|ui| {
        ui.label(bold(if n == 1 { "Develop RAW photo".into() } else { format!("Develop {n} RAW photos") }, 20.0));
    });
    let base = looks.iter().find(|l| l.name == d.look.name && l.own == d.look.own);
    egui::ScrollArea::vertical().max_height((height - 170.0).max(80.0)).auto_shrink([false, false]).show(ui, |ui| {
        ui.set_width(SIDE - 14.0);
        head(ui, "Look");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for l in &looks {
                if chip(ui, &l.name, l.name == d.look.name && l.own == d.look.own).clicked() { d.look = l.clone(); d.naming = None; d.sure = false; }
            }
        });
        let changed = base.is_some_and(|b| b.sliders != d.look.sliders);
        ui.add_space(4.0);
        if let Some(name) = &mut d.naming {
            let r = ui.add(egui::TextEdit::singleline(name).hint_text("Name of your look").char_limit(40).desired_width(f32::INFINITY).margin(vec2(14.0, 9.0)));
            if !r.has_focus() && !r.lost_focus() { r.request_focus(); }
            let t = name.trim().to_string();
            let replaces = looks.iter().any(|l| l.own && l.name.to_lowercase() == t.to_lowercase());
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut close = false;
            ui.horizontal(|ui| {
                let yes = ui.add_enabled_ui(!t.is_empty(), |ui| accent_pill(ui, if replaces { "Replace look" } else { "Save look" })).inner;
                if yes.clicked() || (enter && !t.is_empty() && !replaces) { save_look = Some(t.clone()); close = true; }
                if bar_pill(ui, "Cancel", TEXT).clicked() { close = true; }
            });
            if replaces { ui.label(RichText::new("You already have a look with this name.").size(12.5).color(MUTED)); }
            if close { d.naming = None; }
        } else {
            ui.horizontal_wrapped(|ui| {
                if bar_pill(ui, "Save as my look…", accent_text()).clicked() { d.naming = Some(if d.look.own { d.look.name.clone() } else { String::new() }); }
                if changed && bar_pill(ui, "Reset", TEXT).clicked() { if let Some(b) = base { d.look = b.clone(); } }
                if d.look.own && !changed && bar_pill(ui, if d.sure { "Really delete?" } else { "Delete look" }, DANGER).clicked() { if d.sure { delete = true; } d.sure = !d.sure; }
            });
        }
        for (title, rows) in [("Light", LIGHT), ("Colour", COLOUR), ("Detail and effects", DETAIL)] {
            head(ui, title);
            for (name, lo, get) in rows {
                let v = get(&mut d.look.sliders);
                let hi = if *lo == 0.0 { 1.0 } else { -lo };
                let r = ui.allocate_ui_with_layout(vec2(SIDE - 14.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.label(RichText::new(*name).size(13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let t = if hi > 1.0 { format!("{v:+.2} EV") } else { format!("{:+.0}", *v * 100.0) };
                        ui.label(RichText::new(if v.abs() < 0.005 { "0".into() } else { t }).size(13.0).color(MUTED));
                    });
                });
                let _ = r;
                let s = chunky_slider(ui, v, *lo..=hi, SIDE - 18.0); // double-click: back to the look's value
                // easy to hit "nothing"
                if s.changed() && v.abs() < 0.02 * hi { *v = 0.0; }
                if s.double_clicked() { let mut b = base.map(|b| b.sliders).unwrap_or_default(); *v = *get(&mut b); }
            }
        }
    });
    ui.add_space(8.0);
    let note = if d.edited && d.shown == Some(d.pos) { "This photo has edits from Cosmos Photo. Its crop and layers stay, the look replaces its colours." }
        else if n == 1 { "Saved as a new JPEG next to the RAW file. The RAW file isn't changed." }
        else { "Saved as new JPEGs next to the RAW files. The RAW files aren't changed." };
    ui.label(RichText::new(note).size(12.5).color(MUTED));
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Max), |ui| ui.horizontal(|ui| {
        if ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(100.0, 44.0))).clicked() { *act = Act::Close; }
        let label = if n == 1 { "Save JPEG".into() } else { format!("Save {n} JPEGs") };
        let b = egui::Button::new(bold(label, 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(150.0, 44.0));
        let ready = !busy && !looks.is_empty();
        if ui.add_enabled(ready, b).on_disabled_hover_text(if busy { "Other photos are still being saved." } else { "Cosmos Photo is starting…" }).clicked() { *act = Act::Save; }
    }));
    if let Some(name) = save_look { dev.save_look(&name); }
    if delete { dev.delete_look(); }
}

fn head(ui: &mut Ui, t: &str) { ui.add_space(8.0); ui.label(bold(t, 14.0)); }

/// While photos are being saved: how far, and a way to stop.
pub fn progress(ctx: &egui::Context, app: &mut App) {
    let Some((done, all)) = app.develop.saving else { return };
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("develop_progress")).order(egui::Order::Foreground).fixed_pos(pos2(screen.right() - 20.0, screen.bottom() - 84.0)).pivot(Align2::RIGHT_BOTTOM)
        .show(ctx, |ui| floating_bar().show(ui, |ui| ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("Developing {} of {all}", (done as usize + 1).min(all))).size(13.5));
            let (r, _) = ui.allocate_exact_size(vec2(120.0, 8.0), Sense::hover());
            ui.painter().rect_filled(r, PILL, bg(4));
            let w = (done / all.max(1) as f32).clamp(0.0, 1.0) * r.width();
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(w.max(8.0), 8.0)), PILL, accent());
            if bar_pill(ui, "Stop", DANGER).clicked() { app.develop.cancel(); }
        })));
}
