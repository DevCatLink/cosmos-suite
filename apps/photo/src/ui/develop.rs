//! Develop panel (the photo) / Adjustment panel (a selected adjustment layer): Light, Colour,
//! HSL, Tone curve, and for the photo also Detail, Effects and Lens.

use egui::{Color32, RichText, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::App;
use crate::color;
use crate::doc::*;
use crate::render::Engine;

/// Collapsible section with a bold title; open state remembered per section.
fn section(ui: &mut Ui, title_text: &str, default_open: bool, extra: impl FnOnce(&mut Ui), body: impl FnOnce(&mut Ui)) {
    let id = egui::Id::unique(("section", title_text));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(default_open);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        let r = ui.add(egui::Label::new(bold(format!("{}  {title_text}", if open { ic::DOWN } else { ic::RIGHT }), 15.0)).sense(egui::Sense::click()).selectable(false));
        if r.clicked() { open = !open; }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), extra);
    });
    ui.data_mut(|d| d.insert_temp(id, open));
    if open {
        ui.spacing_mut().item_spacing.y = 4.0;
        body(ui);
        ui.spacing_mut().item_spacing.y = 8.0;
    }
}

pub fn ui(ui: &mut Ui, app: &mut App, engine: &mut Engine) {
    if app.path.is_none() {
        ui.label(RichText::new("Open a photo to develop it.").color(MUTED));
        return;
    }
    let adjust = app.editing_adjustment();
    if adjust {
        let name = app.sel_layer.and_then(|id| app.doc.layer(id)).map(|l| l.name.clone()).unwrap_or_default();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Editing layer “{name}”")).color(accent_text()).size(12.5));
            if ui.link(RichText::new("Back to the photo").size(12.5)).clicked() { app.sel_layer = None; }
        });
    }
    let raw = app.is_raw && !adjust;
    let neutral = app.neutral.tone.clone();
    let mut label: Option<&'static str> = None;

    // ---------------------------------------------------------------- Light
    let auto = std::cell::Cell::new(false);
    section(ui, "Light", true, |ui| {
        let b = egui::Button::new(RichText::new("Auto").color(accent_text()).size(12.5)).fill(pal().accent_bg).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 28.0));
        if ui.add(b).on_hover_text("Balance exposure and contrast from the histogram").clicked() { auto.set(true); }
    }, |ui| {
        let t = app.tone_mut();
        if slider(ui, "Exposure", &mut t.exposure, -5.0..=5.0, 0.0, Unit::Ev) { label = Some("Exposure"); }
        if slider(ui, "Contrast", &mut t.contrast, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Contrast"); }
        if slider(ui, "Highlights", &mut t.highlights, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Highlights"); }
        if slider(ui, "Shadows", &mut t.shadows, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Shadows"); }
        if slider(ui, "Whites", &mut t.whites, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Whites"); }
        if slider(ui, "Blacks", &mut t.blacks, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Blacks"); }
    });
    if auto.get() { auto_tone(app); }

    // ---------------------------------------------------------------- Colour
    let pick_wb = std::cell::Cell::new(false);
    section(ui, "Colour", true, |ui| {
        let (r, resp) = ui.allocate_exact_size(vec2(32.0, 28.0), egui::Sense::click());
        if resp.hovered() { ui.painter().rect_filled(r, 255.0, bg(4)); }
        super::icons::paint(ui.painter(), r.shrink2(vec2(9.0, 7.0)), super::icons::Icon::Tool(crate::app::Tool::WhiteBalance), accent_text());
        if resp.on_hover_text("Pick white balance from the photo (W)").clicked() { pick_wb.set(true); }
    }, |ui| {
        let t = app.tone_mut();
        if raw {
            let mut p = kelvin_pos(t.temp);
            if slider(ui, "White balance", &mut p, 0.0..=1.0, kelvin_pos(neutral.temp), Unit::Kelvin) { t.temp = kelvin_of(p).round(); label = Some("Temperature"); }
            if slider(ui, "Tint", &mut t.tint, -150.0..=150.0, neutral.tint, Unit::Plain(1.0, "", 0)) { t.tint = t.tint.round(); label = Some("Tint"); }
        } else {
            if slider(ui, "Temperature", &mut t.temp, -100.0..=100.0, 0.0, Unit::Plain(1.0, "", 0)) { label = Some("Temperature"); }
            if slider(ui, "Tint", &mut t.tint, -100.0..=100.0, 0.0, Unit::Plain(1.0, "", 0)) { label = Some("Tint"); }
        }
        if slider(ui, "Vibrance", &mut t.vibrance, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Vibrance"); }
        if slider(ui, "Saturation", &mut t.saturation, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Saturation"); }
    });

    if pick_wb.get() { app.tool = crate::app::Tool::WhiteBalance; }

    // ---------------------------------------------------------------- HSL
    section(ui, "Colour mixer (HSL)", false, |_| {}, |ui| {
        const BANDS: [(&str, Color32); 8] = [("Red", Color32::from_rgb(235, 70, 70)), ("Orange", Color32::from_rgb(245, 150, 60)), ("Yellow", Color32::from_rgb(240, 215, 70)),
            ("Green", Color32::from_rgb(80, 200, 90)), ("Aqua", Color32::from_rgb(70, 210, 220)), ("Blue", Color32::from_rgb(70, 120, 240)),
            ("Purple", Color32::from_rgb(150, 90, 230)), ("Magenta", Color32::from_rgb(225, 80, 200))];
        let bid = egui::Id::unique("hsl_band");
        let mut band: usize = ui.data(|d| d.get_temp(bid)).unwrap_or(0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, (n, c)) in BANDS.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), egui::Sense::click());
                ui.painter().circle_filled(r.center(), 11.0, *c);
                if i == band { ui.painter().circle_stroke(r.center(), 14.0, Stroke::new(2.0, Color32::WHITE)); }
                if resp.on_hover_text(*n).clicked() { band = i; }
            }
        });
        ui.data_mut(|d| d.insert_temp(bid, band));
        let t = app.tone_mut();
        let h = &mut t.hsl[band];
        if slider(ui, &format!("{} hue", BANDS[band].0), &mut h[0], -30.0..=30.0, 0.0, Unit::Plain(1.0, "°", 0)) { label = Some("Colour mixer"); }
        if slider(ui, &format!("{} saturation", BANDS[band].0), &mut h[1], -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Colour mixer"); }
        if slider(ui, &format!("{} luminance", BANDS[band].0), &mut h[2], -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Colour mixer"); }
    });

    // ---------------------------------------------------------------- Curve
    section(ui, "Tone curve", false, |_| {}, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (i, n) in ["RGB", "Red", "Green", "Blue"].iter().enumerate() {
                if chip(ui, n, app.curve_channel == i).clicked() { app.curve_channel = i; }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Reset").size(12.5)).fill(bg(3)).corner_radius(255).min_size(vec2(0.0, 28.0))).clicked() {
                    let ch = app.curve_channel;
                    *app.tone_mut().curves.channel_mut(ch) = vec![[0.0, 0.0], [1.0, 1.0]];
                    label = Some("Tone curve");
                }
            });
        });
        let ch = app.curve_channel;
        if curve_editor(ui, app.tone_mut().curves.channel_mut(ch), ch) { label = Some("Tone curve"); }
        ui.label(RichText::new("Tap to add a point, drag to move, double-tap to remove.").color(MUTED).size(11.5));
    });

    if !adjust {
        // ------------------------------------------------------------ Detail
        section(ui, "Detail", false, |_| {}, |ui| {
            let d = &mut app.doc.develop.detail;
            if slider(ui, "Clarity", &mut d.clarity, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Clarity"); }
            if slider(ui, "Sharpening", &mut d.sharpen, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Sharpening"); }
            if slider(ui, "Radius", &mut d.sharpen_radius, 0.5..=3.0, 1.0, Unit::Plain(1.0, " px", 1)) { label = Some("Sharpening"); }
            if slider(ui, "Masking", &mut d.sharpen_masking, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Sharpening"); }
            if slider(ui, "Noise reduction", &mut d.nr_luma, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Noise reduction"); }
            if slider(ui, "Colour noise", &mut d.nr_chroma, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Noise reduction"); }
            ui.label(RichText::new("Judge sharpening and noise at 100 % (Ctrl+1).").color(MUTED).size(11.5));
        });
        // ------------------------------------------------------------ Effects
        section(ui, "Effects", false, |_| {}, |ui| {
            let e = &mut app.doc.develop.effects;
            if slider(ui, "Vignette", &mut e.vignette, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Vignette"); }
            if slider(ui, "Midpoint", &mut e.vignette_mid, 0.0..=0.95, 0.5, Unit::Percent) { label = Some("Vignette"); }
            if slider(ui, "Roundness", &mut e.vignette_round, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Vignette"); }
            if slider(ui, "Grain", &mut e.grain, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Grain"); }
            if slider(ui, "Grain size", &mut e.grain_size, 1.0..=4.0, 1.5, Unit::Plain(1.0, " px", 1)) { label = Some("Grain"); }
        });
        // ------------------------------------------------------------ Lens
        section(ui, "Lens corrections", false, |_| {}, |ui| {
            let meta = engine.source.as_ref().map(|s| s.meta.clone()).unwrap_or_default();
            let l = &mut app.doc.develop.lens;
            let detected = crate::render::lens_profile(&Lens { profile: -1, ..l.clone() }, &meta).map(|p| p.name).unwrap_or("not detected");
            let current = match l.profile { -1 => format!("Automatic ({detected})"), 0 => "None".into(), p => color::LENSES.get(p as usize - 1).map(|x| x.name.to_string()).unwrap_or_default() };
            egui::ComboBox::from_id_salt("lens").selected_text(RichText::new(current).size(12.5)).width(ui.available_width() - 8.0).show_ui(ui, |ui| {
                if ui.selectable_label(l.profile == -1, format!("Automatic ({detected})")).clicked() { l.profile = -1; label = Some("Lens profile"); }
                if ui.selectable_label(l.profile == 0, "None").clicked() { l.profile = 0; label = Some("Lens profile"); }
                for (i, p) in color::LENSES.iter().enumerate() {
                    if ui.selectable_label(l.profile == i as i32 + 1, p.name).clicked() { l.profile = i as i32 + 1; label = Some("Lens profile"); }
                }
            });
            let has_profile = crate::render::lens_profile(l, &meta).is_some();
            if has_profile {
                let mut f = if l.focal > 0.0 { l.focal } else { meta.focal.max(10.0) };
                if slider(ui, "Focal length", &mut f, 9.0..=200.0, meta.focal.max(9.0), Unit::Plain(1.0, " mm", 0)) { l.focal = f.round(); label = Some("Lens profile"); }
            }
            if slider(ui, "Distortion", &mut l.distortion, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Distortion"); }
            if slider(ui, "Vignetting", &mut l.vignetting, 0.0..=1.0, 0.0, Unit::Percent) { label = Some("Lens vignetting"); }
            if slider(ui, "Colour fringing", &mut l.ca, -1.0..=1.0, 0.0, Unit::Signed) { label = Some("Chromatic aberration"); }
            ui.label(RichText::new("Profiles: lensfun database (CC BY-SA 3.0). The kit lenses of the NX300M are included.").color(MUTED).size(11.0));
        });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let what = if adjust { "Reset adjustment" } else { "Reset develop" };
        if command(ui, what).clicked() {
            if adjust { *app.tone_mut() = Tone::default(); label = Some("Reset adjustment"); } else { app.reset_develop(); }
        }
    });
    if let Some(l) = label { app.changed(l); }
}

/// Exposure from the histogram's mean, plus gentle highlight/shadow recovery when clipped.
fn auto_tone(app: &mut App) {
    let Some(h) = &app.histogram else { app.status = "Wait for the histogram, then try Auto again.".into(); return };
    let total: u64 = h.bins[3].iter().map(|&v| v as u64).sum::<u64>().max(1);
    let mean = h.bins[3].iter().enumerate().map(|(i, &v)| i as f64 / 255.0 * v as u64 as f64).sum::<f64>() / total as f64;
    let lin = if mean <= 0.04045 { mean / 12.92 } else { ((mean + 0.055) / 1.055).powf(2.4) };
    let ev = (0.18f64 / lin.max(1e-4)).log2().clamp(-3.0, 3.0) * 0.75;
    let (lo, hi) = h.clipped;
    let t = app.tone_mut();
    t.exposure = (t.exposure as f64 + ev).clamp(-5.0, 5.0) as f32;
    t.highlights = if hi > 0.005 { -0.4 } else { -0.15 };
    t.shadows = if lo > 0.01 { 0.35 } else { 0.15 };
    t.contrast = t.contrast.max(0.08);
    app.changed("Auto");
}

/// Tone-curve editor: points in 0..1. Returns true when the curve changed.
fn curve_editor(ui: &mut Ui, pts: &mut Vec<[f32; 2]>, channel: usize) -> bool {
    let size = ui.available_width().min(300.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click_and_drag());
    let p = ui.painter_at(rect.expand(8.0));
    p.rect_filled(rect, 12.0, bg(3));
    for k in 1..4 {
        let f = k as f32 / 4.0;
        p.line_segment([pos2(rect.left() + rect.width() * f, rect.top()), pos2(rect.left() + rect.width() * f, rect.bottom())], Stroke::new(1.0, line()));
        p.line_segment([pos2(rect.left(), rect.top() + rect.height() * f), pos2(rect.right(), rect.top() + rect.height() * f)], Stroke::new(1.0, line()));
    }
    p.line_segment([rect.left_bottom(), rect.right_top()], Stroke::new(1.0, Color32::from_white_alpha(30)));
    let to_s = |q: [f32; 2]| pos2(rect.left() + q[0] * rect.width(), rect.bottom() - q[1] * rect.height());
    let to_c = |s: egui::Pos2| [((s.x - rect.left()) / rect.width()).clamp(0.0, 1.0), ((rect.bottom() - s.y) / rect.height()).clamp(0.0, 1.0)];
    let id = ui.scope_id().with("curve_drag");
    let mut changed = false;
    let near = |pts: &Vec<[f32; 2]>, s: egui::Pos2| pts.iter().enumerate().map(|(i, q)| (i, to_s(*q).distance(s))).filter(|(_, d)| *d < 20.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
    if resp.double_clicked() {
        if let Some(i) = resp.interact_pointer_pos().and_then(|s| near(pts, s)) {
            if i != 0 && i != pts.len() - 1 { pts.remove(i); changed = true; }
        }
    } else if resp.drag_started() || resp.clicked() {
        if let Some(s) = resp.interact_pointer_pos() {
            let i = match near(pts, s) {
                Some(i) => i,
                None => {
                    let c = to_c(s);
                    let at = pts.iter().position(|q| q[0] > c[0]).unwrap_or(pts.len());
                    pts.insert(at, c);
                    changed = true;
                    at
                }
            };
            ui.data_mut(|d| d.insert_temp(id, i));
        }
    }
    if resp.dragged() {
        if let (Some(i), Some(s)) = (ui.data(|d| d.get_temp::<usize>(id)), resp.interact_pointer_pos()) {
            if i < pts.len() {
                let mut c = to_c(s);
                // points keep their order; the end points stay at the edges
                let lo = if i == 0 { 0.0 } else { pts[i - 1][0] + 0.01 };
                let hi = if i + 1 == pts.len() { 1.0 } else { pts[i + 1][0] - 0.01 };
                if i == 0 { c[0] = c[0].min(hi); } else if i + 1 == pts.len() { c[0] = c[0].max(lo); } else { c[0] = c[0].clamp(lo, hi); }
                if pts[i] != c { pts[i] = c; changed = true; }
            }
        }
    }
    if resp.drag_stopped() { ui.data_mut(|d| d.remove::<usize>(id)); }
    let col = match channel { 1 => Color32::from_rgb(255, 90, 90), 2 => Color32::from_rgb(90, 220, 110), 3 => Color32::from_rgb(90, 150, 255), _ => Color32::WHITE };
    let line_pts: Vec<egui::Pos2> = (0..=96).map(|i| { let x = i as f32 / 96.0; to_s([x, color::curve_eval(pts, x)]) }).collect();
    p.add(egui::Shape::line(line_pts, Stroke::new(2.0, col)));
    for q in pts.iter() { p.circle_filled(to_s(*q), 7.0, col); p.circle_stroke(to_s(*q), 7.0, Stroke::new(1.5, Color32::BLACK)); }
    changed
}
