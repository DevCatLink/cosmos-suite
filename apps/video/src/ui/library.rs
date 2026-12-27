//! Library panel: Media pool, Effects, Titles, Transitions. Everything can be dragged onto the
//! timeline, or tapped to apply to the selection (Samsung-style one-tap).

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::app::{App, DragItem, LibTab};
use crate::model::*;

/// Media / Effects / Titles / Transitions as one segmented control, the same as the top bar's.
/// Full panel width, four equal segments; the text shrinks a little when the panel is narrow.
fn tab_strip(ui: &mut Ui, app: &mut App) {
    const TABS: [(LibTab, &str); 4] = [(LibTab::Media, "Media"), (LibTab::Effects, "Effects"), (LibTab::Titles, "Titles"), (LibTab::Transitions, "Transitions")];
    let inner = (ui.available_width() - 6.0).max(120.0);
    let seg_w = ((inner - 2.0 * 3.0) / 4.0).floor();
    let size = if seg_w < 78.0 { 11.5 } else { 13.0 };
    egui::Frame::new().fill(bg(3)).corner_radius(255).inner_margin(3).show(ui, |ui| {
        ui.set_width(inner);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (t, name) in TABS {
                let on = app.lib_tab == t;
                let (fill, col) = if on { (accent_bg(), accent_text()) } else { (Color32::TRANSPARENT, MUTED) };
                let b = egui::Button::new(RichText::new(name).color(col).size(size)).fill(fill).stroke(Stroke::NONE).corner_radius(255);
                if ui.add_sized(vec2(seg_w, CTRL_H - 6.0), b).clicked() { app.lib_tab = t; }
            }
        });
    });
    ui.add_space(sp::M);
}

/// A tile that can be dragged (payload) or tapped. Returns (clicked, double_clicked).
fn tile(ui: &mut Ui, id: egui::Id, w: f32, h: f32, payload: DragItem, paint: impl FnOnce(&egui::Painter, egui::Rect)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
    if resp.drag_started() { egui::DragAndDrop::set_payload(ui.ctx(), payload); }
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 16.0, if resp.hovered() { bg(4) } else { bg(3) });
    paint(&p, rect.shrink(6.0));
    if egui::DragAndDrop::has_payload_of_type::<DragItem>(ui.ctx()) && resp.dragged()
        && let Some(pos) = ui.ctx().pointer_interact_pos() {
            egui::Area::new(id.with("ghost")).fixed_pos(pos + vec2(8.0, 8.0)).order(egui::Order::Tooltip).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(accent()).corner_radius(255).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                    ui.label(RichText::new("Drop on the timeline").color(pal().on_accent).size(12.0));
                });
            });
        }
    resp
}

pub fn ui(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 12 }).show(ui, |ui| {
        tab_strip(ui, app);
        match app.lib_tab {
            LibTab::Media => media(ui, app),
            LibTab::Effects => effects(ui, app),
            LibTab::Titles => titles(ui, app),
            LibTab::Transitions => transitions(ui, app),
        }
    });
}

fn media(ui: &mut Ui, app: &mut App) {
    if accent_button(ui, &format!("{}  Import media", ic::ADD), vec2(ui.available_width(), 38.0)).clicked() {
        let paths = super::shortcuts::pick_files();
        app.import_paths(paths);
    }
    ui.add_space(sp::XS);
    ui.label(RichText::new("Or drop files from Explorer anywhere on the window.").color(MUTED).size(12.0));
    ui.add_space(sp::M);
    let cols = ((ui.available_width() + 8.0) / 136.0).floor().max(1.0) as usize;
    let w = (ui.available_width() - 8.0 * (cols as f32 - 1.0)) / cols as f32;
    let h = w * 0.56 + 38.0;
    let n = app.lib.items.len();
    let mut append = None;
    let mut lost = None;
    if app.lib.items.iter().any(|m| m.error.is_some()) {
        ui.label(RichText::new("Some files can't be opened. Click one to say where it is now.").color(WARNING).size(12.0));
        ui.add_space(sp::S);
    }
    // how often each media item is used on the timeline (linked audio halves don't count twice)
    let mut uses = vec![0u32; n];
    for c in &app.proj.clips {
        if let Some(mi) = c.media
            && mi < n && (c.kind != crate::model::ClipKind::Audio || c.link == 0 || !app.lib.items[mi].is_visual()) { uses[mi] += 1; }
    }
    egui::Grid::new("media_grid").spacing(vec2(8.0, 8.0)).show(ui, |ui| {
        for i in 0..n {
            let m = &app.lib.items[i];
            let (thumb, name, ready, err, dur, kind, pending) = (m.thumb.clone(), m.name.clone(), m.ready, m.error.clone(), m.duration, m.kind, m.audio_pending);
            let (prog, has_proxy) = (m.proxy_progress, m.proxy.is_some());
            let used = uses[i];
            let r = tile(ui, egui::Id::NULL.with(("media", i)), w, h, DragItem::Media(i), |p, rc| {
                let img = egui::Rect::from_min_size(rc.min, vec2(rc.width(), rc.width() * 0.56));
                p.rect_filled(img, 10.0, Color32::BLACK);
                if let Some(t) = &thumb {
                    let s = t.resolution_vec2();
                    let sc = (img.width() / s.x).min(img.height() / s.y);
                    let r = egui::Rect::from_center_size(img.center(), s * sc);
                    p.image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                } else {
                    let label = if err.is_some() { "Can't open" } else if !ready { "Importing…" } else if kind == crate::media::MediaKind::Audio { "♪ Audio" } else { "" };
                    p.text(img.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), MUTED);
                }
                if ready && kind != crate::media::MediaKind::Image {
                    let tc = crate::app::timecode(dur, 30.0);
                    let tc = if dur < 3600.0 { &tc[3..8] } else { &tc[..tc.len() - 3] }; // no frames, hours only if there are any
                    let g = p.layout_no_wrap(tc.to_string(), egui::FontId::proportional(11.0), Color32::WHITE);
                    let br = egui::Rect::from_min_size(img.right_bottom() - g.size() - vec2(10.0, 8.0), g.size() + vec2(6.0, 2.0));
                    p.rect_filled(br, 4.0, Color32::from_black_alpha(170));
                    p.galley(br.min + vec2(3.0, 1.0), g, Color32::WHITE);
                }
                let nm = p.layout(name.clone(), egui::FontId::proportional(12.0), TEXT, rc.width());
                p.with_clip_rect(rc).galley(egui::pos2(rc.left(), img.bottom() + 5.0), nm, TEXT);
                if used > 0 {
                    // "on the timeline" badge, top right, with the count when used more than once
                    let label = if used > 1 { format!("{}  {used}", ic::CHECK) } else { ic::CHECK.to_string() };
                    let g = p.layout_no_wrap(label, egui::FontId::proportional(11.0), pal().on_accent);
                    let br = egui::Rect::from_min_size(egui::pos2(img.right() - g.size().x - 12.0, img.top() + 6.0), g.size() + vec2(6.0, 2.0));
                    p.rect_filled(br, 4.0, accent());
                    p.galley(br.min + vec2(3.0, 1.0), g, pal().on_accent);
                }
                if let Some(f) = prog {
                    // optimized media progress: thin accent bar along the bottom of the thumbnail
                    let bar = egui::Rect::from_min_max(egui::pos2(img.left() + 6.0, img.bottom() - 6.0), egui::pos2(img.right() - 6.0, img.bottom() - 3.0));
                    p.rect_filled(bar, 2.0, Color32::from_black_alpha(160));
                    p.rect_filled(egui::Rect::from_min_size(bar.min, vec2(bar.width() * f, bar.height())), 2.0, accent());
                    let g = p.layout_no_wrap(format!("Optimizing {:.0}%", f * 100.0), egui::FontId::proportional(10.0), Color32::WHITE);
                    let br = egui::Rect::from_min_size(egui::pos2(img.left() + 6.0, bar.top() - g.size().y - 5.0), g.size() + vec2(6.0, 2.0));
                    p.rect_filled(br, 3.0, Color32::from_black_alpha(170));
                    p.galley(br.min + vec2(3.0, 1.0), g, Color32::WHITE);
                } else if pending {
                    p.text(egui::pos2(rc.left(), rc.bottom()), egui::Align2::LEFT_BOTTOM, "reading audio…", egui::FontId::proportional(10.0), MUTED);
                } else if has_proxy {
                    let g = p.layout_no_wrap("OPT".into(), egui::FontId::proportional(9.0), Color32::WHITE);
                    let br = egui::Rect::from_min_size(img.left_top() + vec2(6.0, 6.0), g.size() + vec2(6.0, 2.0));
                    p.rect_filled(br, 4.0, accent());
                    p.galley(br.min + vec2(3.0, 1.0), g, Color32::WHITE);
                }
            });
            let r = r.on_hover_text(err.as_ref().map(|e| format!("{e}\n{}\nClick to look for it", app.lib.items[i].path.display())).unwrap_or_else(|| if used > 0 { format!("On the timeline {used}×{}\nDrag to the timeline · double-click to add at the end", if has_proxy { "\nOPT: the viewer uses optimized media (exports always use the original)" } else { "" }) } else if has_proxy { "Drag to the timeline · double-click to add at the end\nOPT: the viewer uses optimized media (exports always use the original)".into() } else { "Drag to the timeline · double-click to add at the end".into() }));
            if err.is_some() { if r.clicked() { lost = Some(i); } }
            else if r.double_clicked() { append = Some(i); }
            if (i + 1) % cols == 0 { ui.end_row(); }
        }
    });
    if let Some(i) = append { app.append_media(i); }
    if let Some(i) = lost { let name = app.lib.items[i].name.clone(); if let Some(p) = super::shortcuts::find_file(&name) { app.found_media(i, p); } }
    if n == 0 {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| ui.label(RichText::new("No media yet").color(MUTED)));
    }
}

fn effects(ui: &mut Ui, app: &mut App) {
    ui.add(egui::TextEdit::singleline(&mut app.search).hint_text(format!("{}  Search effects", ic::SEARCH)).desired_width(f32::INFINITY));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        for cat in ["All", "Screen", "Keying", "Color", "Blur", "Stylize", "Distort"] {
            let on = app.fx_category == cat;
            let b = egui::Button::new(RichText::new(cat).size(12.0).color(if on { accent_text() } else { MUTED }))
                .fill(if on { accent_bg() } else { bg(3) }).corner_radius(99);
            if ui.add(b).clicked() { app.fx_category = cat; }
        }
    });
    ui.add_space(6.0);
    let q = app.search.to_lowercase();
    let defs: Vec<&FxDef> = FX_DEFS.iter()
        .filter(|d| app.fx_category == "All" || d.category == app.fx_category)
        .filter(|d| q.is_empty() || d.name.to_lowercase().contains(&q) || (q.contains("green") && d.kind == FxKind::ChromaKey))
        .collect();
    let cols = 2;
    let w = (ui.available_width() - 8.0) / cols as f32;
    let mut apply = None;
    egui::Grid::new("fx_grid").spacing(vec2(8.0, 8.0)).show(ui, |ui| {
        for (i, d) in defs.iter().enumerate() {
            let label = if d.kind == FxKind::ChromaKey { "Chroma Key (green screen)" } else { d.name };
            // screen effects drag as whole-picture effect clips; the rest apply to a clip
            let payload = if d.category == "Screen" { DragItem::ScreenFx(d.kind) } else { DragItem::Effect(d.kind) };
            let r = tile(ui, egui::Id::NULL.with(("fx", i)), w, 84.0, payload, |p, rc| {
                let sw = egui::Rect::from_min_size(rc.min, vec2(rc.width(), 44.0));
                p.rect_filled(sw, 8.0, Color32::from_rgb(d.swatch[0], d.swatch[1], d.swatch[2]));
                let g = p.layout(label.to_string(), egui::FontId::proportional(12.0), TEXT, rc.width());
                p.galley(egui::pos2(rc.left(), sw.bottom() + 5.0), g, TEXT);
            });
            let hint = if d.category == "Screen" { "Screen effect: drag onto the timeline (affects everything below it), or tap to add one at the playhead" } else { "Drag onto a clip, or tap to apply to the selected clips" };
            if r.on_hover_text(hint).clicked() { apply = Some(d.kind); }
            if (i + 1) % cols == 0 { ui.end_row(); }
        }
    });
    if let Some(k) = apply {
        if fx_def(k).category == "Screen" { let t = app.playhead; app.add_screen_fx(k, t, None); }
        else { let sel = app.sel.clone(); app.add_effect(&sel, k); }
    }
    ui.add_space(8.0);
    ui.label(RichText::new("Green screen: drop Chroma Key on the clip, then pick the key colour in the Inspector.").color(MUTED).size(12.0));
}

fn titles(ui: &mut Ui, app: &mut App) {
    let w = ui.available_width();
    let mut add = None;
    for (i, (st, name, hint)) in [(TitleStyle::Centered, "Text", "Centered text with shadow"), (TitleStyle::LowerThird, "Lower third", "Name bar at the bottom left"), (TitleStyle::BigTitle, "Big title", "Large bold headline")].into_iter().enumerate() {
        let r = tile(ui, egui::Id::NULL.with(("title", i)), w, 70.0, DragItem::Title(st), |p, rc| {
            let pv = egui::Rect::from_min_size(rc.min, vec2(96.0, rc.height()));
            p.rect_filled(pv, 6.0, Color32::BLACK);
            match st {
                TitleStyle::LowerThird => {
                    let b = egui::Rect::from_min_size(pv.left_bottom() + vec2(8.0, -22.0), vec2(60.0, 12.0));
                    p.rect_filled(b, 2.0, bg(2));
                    p.rect_filled(egui::Rect::from_min_size(b.min, vec2(3.0, 12.0)), 0.0, accent());
                }
                _ => { p.text(pv.center(), egui::Align2::CENTER_CENTER, "Aa", egui::FontId::proportional(if st == TitleStyle::BigTitle { 26.0 } else { 18.0 }), Color32::WHITE); }
            }
            p.text(egui::pos2(pv.right() + 10.0, rc.top() + 14.0), egui::Align2::LEFT_CENTER, name, egui::FontId::new(14.0, egui::FontFamily::Name("bold".into())), TEXT);
            p.text(egui::pos2(pv.right() + 10.0, rc.top() + 36.0), egui::Align2::LEFT_CENTER, hint, egui::FontId::proportional(12.0), MUTED);
        });
        if r.on_hover_text("Drag to the timeline or tap to add at the playhead").clicked() { add = Some(st); }
        ui.add_space(6.0);
    }
    if let Some(st) = add { app.add_title(st, app.playhead, None); }
}

fn transition_icon(p: &egui::Painter, r: egui::Rect, k: FadeKind) {
    p.rect_filled(r, 6.0, Color32::BLACK);
    let inner = r.shrink(6.0);
    let a = VIDEO;
    let b = accent().gamma_multiply(0.85);
    match k {
        FadeKind::SlideLeft | FadeKind::SlideRight | FadeKind::SlideUp | FadeKind::SlideDown | FadeKind::WipeLeft | FadeKind::WipeRight => {
            let (horiz, from_end) = match k { FadeKind::SlideLeft | FadeKind::WipeLeft => (true, true), FadeKind::SlideRight | FadeKind::WipeRight => (true, false), FadeKind::SlideUp => (false, true), _ => (false, false) };
            p.rect_filled(inner, 3.0, a);
            let part = if horiz { egui::Rect::from_min_size(if from_end { egui::pos2(inner.center().x, inner.top()) } else { inner.min }, vec2(inner.width() * 0.5, inner.height())) }
                       else { egui::Rect::from_min_size(if from_end { egui::pos2(inner.left(), inner.center().y) } else { inner.min }, vec2(inner.width(), inner.height() * 0.5)) };
            p.rect_filled(part, 3.0, b);
        }
        FadeKind::Iris => { p.rect_filled(inner, 3.0, a); p.circle_filled(inner.center(), inner.height() * 0.35, b); }
        FadeKind::Zoom | FadeKind::Pop => { p.rect_filled(inner, 3.0, a); p.rect_filled(egui::Rect::from_center_size(inner.center(), inner.size() * 0.5), 3.0, b); }
        FadeKind::Typewriter => { p.text(inner.center(), egui::Align2::CENTER_CENTER, "Ab|", egui::FontId::proportional(16.0), Color32::WHITE); }
        FadeKind::DipToBlack | FadeKind::DipToWhite => {
            let mid = if k == FadeKind::DipToBlack { Color32::BLACK } else { Color32::WHITE };
            let w3 = inner.width() / 3.0;
            p.rect_filled(egui::Rect::from_min_size(inner.min, vec2(w3, inner.height())), 3.0, a);
            p.rect_filled(egui::Rect::from_min_size(inner.min + vec2(w3, 0.0), vec2(w3, inner.height())), 0.0, mid);
            p.rect_filled(egui::Rect::from_min_size(inner.min + vec2(w3 * 2.0, 0.0), vec2(w3, inner.height())), 3.0, b);
        }
        _ => {
            p.rect_filled(inner, 3.0, a);
            p.add(egui::Shape::convex_polygon(vec![inner.center_top(), inner.right_top(), inner.right_bottom(), inner.center_bottom()], b.gamma_multiply(0.7), Stroke::NONE));
        }
    }
}

fn transitions(ui: &mut Ui, app: &mut App) {
    let mut apply = None;
    for (section, list) in [("Video", FadeKind::VIDEO), ("Text", FadeKind::TEXT)] {
        section_label(ui, section);
        ui.add_space(sp::XS);
        let cols = 2;
        let w = (ui.available_width() - 8.0) / cols as f32;
        egui::Grid::new(("tr_grid", section)).spacing(vec2(8.0, 8.0)).show(ui, |ui| {
            for (i, k) in list.iter().enumerate() {
                let r = tile(ui, egui::Id::NULL.with(("tr", section, i)), w, 74.0, DragItem::Transition(*k), |p, rc| {
                    let pv = egui::Rect::from_min_size(rc.min, vec2(rc.width(), 40.0));
                    transition_icon(p, pv, *k);
                    p.text(egui::pos2(rc.left(), pv.bottom() + 12.0), egui::Align2::LEFT_CENTER, k.name(), egui::FontId::proportional(12.0), TEXT);
                });
                if r.on_hover_text("Drop on the start or end of a clip, or tap to add to both ends of the selected clips").clicked() { apply = Some(*k); }
                if (i + 1) % cols == 0 { ui.end_row(); }
            }
        });
        ui.add_space(8.0);
    }
    if let Some(k) = apply { for id in app.sel.clone() { app.add_transition(id, k, None); } }

    // ---- GL Transitions (gl-transitions.com, MIT)
    let all = galaxy_transitions::all();
    let (nb, np) = galaxy_transitions::count();
    ui.horizontal(|ui| {
        section_label(ui, "GL Transitions");
        ui.label(RichText::new(format!("{}", nb + np)).color(MUTED).size(12.0));
    });
    ui.label(RichText::new("Blend from the previous clip into this one. Drop on a clip's start.").color(MUTED).size(11.5));
    ui.add(egui::TextEdit::singleline(&mut app.gl_search).hint_text(format!("{}  Search {} transitions", ic::SEARCH, nb + np)).desired_width(f32::INFINITY));
    ui.add_space(4.0);
    let q = app.gl_search.to_lowercase();
    let list: Vec<_> = all.iter().filter(|e| q.is_empty() || e.meta.name.to_lowercase().contains(&q) || e.meta.tags.iter().any(|t| t.contains(&q)) || e.meta.description.to_lowercase().contains(&q)).collect();
    let cols = 2;
    let w = (ui.available_width() - 8.0) / cols as f32;
    let mut apply_gl = None;
    egui::Grid::new("gl_grid").spacing(vec2(8.0, 8.0)).show(ui, |ui| {
        for (i, e) in list.iter().take(300).enumerate() {
            let name = e.meta.name.clone();
            let r = tile(ui, egui::Id::NULL.with(("gl", &name)), w, 74.0, DragItem::GlTransition(name.clone()), |p, rc| {
                let pv = egui::Rect::from_min_size(rc.min, vec2(rc.width(), 40.0));
                gl_icon(p, pv, &name);
                let n = galaxy_transitions::pretty(&name);
                p.with_clip_rect(rc).text(egui::pos2(rc.left(), pv.bottom() + 12.0), egui::Align2::LEFT_CENTER, n, egui::FontId::proportional(12.0), TEXT);
            });
            let tip = format!("{}\n{}\nby {} · {}", galaxy_transitions::pretty(&name), e.meta.description, e.meta.author, e.meta.license);
            if r.on_hover_text(tip).clicked() { apply_gl = Some(name); }
            if (i + 1) % cols == 0 { ui.end_row(); }
        }
    });
    if list.len() > 300 { ui.label(RichText::new(format!("…and {} more — refine the search", list.len() - 300)).color(MUTED).size(12.0)); }
    if np == 0 {
        ui.add_space(6.0);
        if ui.button(format!("{}  Get 430+ more (Settings → Content packs)", ic::ADD)).clicked() { app.settings_open = true; app.settings_page = 4; }
    }
    if let Some(n) = apply_gl { for id in app.sel.clone() { app.add_gl_transition(id, &n, Some(true)); } }
}

/// Little preview for a GL transition: two colour fields split by a shape derived from its name
/// (gives every tile a distinct look without rendering anything).
fn gl_icon(p: &egui::Painter, r: egui::Rect, name: &str) {
    p.rect_filled(r, 6.0, Color32::BLACK);
    let inner = r.shrink(6.0);
    let hsh = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    p.rect_filled(inner, 3.0, VIDEO);
    let b = accent().gamma_multiply(0.85);
    let f = 0.35 + (hsh % 30) as f32 / 100.0;
    match hsh % 4 {
        0 => { p.circle_filled(inner.center(), inner.height() * f, b); }
        1 => { p.add(egui::Shape::convex_polygon(vec![inner.left_top(), egui::pos2(inner.left() + inner.width() * f * 1.4, inner.top()), inner.left_bottom()], b, Stroke::NONE)); }
        2 => { for k in 0..4 { let x = inner.left() + inner.width() * k as f32 / 4.0; p.rect_filled(egui::Rect::from_min_size(egui::pos2(x, inner.top()), vec2(inner.width() / 4.0 * f * 1.6, inner.height())), 0.0, b); } }
        _ => { p.rect_filled(egui::Rect::from_center_size(inner.center(), inner.size() * f * 1.5), 3.0, b); }
    }
}
