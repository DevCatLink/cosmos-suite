//! The library: folders at the side, notes as cards.

use std::path::PathBuf;

use egui::{Align2, Color32, FontId, Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use super::icons as ic;
use crate::app::{App, Ask};
use crate::editor::Format;
use crate::library::{Entry, View};

pub fn search_id() -> egui::Id { egui::Id::unique("library search") }

pub fn ui(ui: &mut Ui, app: &mut App) {
    app.lib.poll(ui.ctx());
    let full = ui.available_rect_before_wrap();
    let side = Rect::from_min_size(full.min, vec2(244.0, full.height()));
    let main = Rect::from_min_max(pos2(side.right() + 16.0, full.top()), full.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| sidebar(ui, app));
    ui.scope_builder(egui::UiBuilder::new().max_rect(main), |ui| notes(ui, app));
}

fn sidebar(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(ui.available_height());
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        ui.horizontal(|ui| { ui.add_space(10.0); ui.label(bold("Cosmos Notes", 20.0)); });
        ui.add_space(10.0);
        let count = |app: &App, v: &View| match v { View::All => app.lib.entries.len(), View::Favourites => app.lib.entries.iter().filter(|e| app.lib.favourite(&e.path)).count(), View::Folder(f) => app.lib.entries.iter().filter(|e| e.folder == *f || e.folder.starts_with(&format!("{f}/"))).count(), View::Recent => 0 };
        let row = |ui: &mut Ui, app: &mut App, v: View, icon: &str, name: &str, deep: f32| {
            let on = app.lib.view == v;
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
            // a note dropped on a folder moves there
            let over = resp.dnd_hover_payload::<PathBuf>().is_some() && !matches!(v, View::Recent);
            if on || over { ui.painter().rect_filled(r, 255.0, pal().accent_bg); } else if resp.hovered() { ui.painter().rect_filled(r, 255.0, bg(3)); }
            let c = if on { accent_text() } else { TEXT };
            ic::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(24.0 + deep, 0.0), vec2(20.0, 20.0)), icon, c);
            let mut job = egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(14.5), c);
            job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 86.0 - deep);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pos2(r.left() + 44.0 + deep, r.center().y - g.size().y / 2.0), g, c);
            let n = count(app, &v);
            if n > 0 { ui.painter().text(r.right_center() - vec2(16.0, 0.0), Align2::RIGHT_CENTER, n.to_string(), FontId::proportional(12.5), MUTED); }
            if let Some(p) = resp.dnd_release_payload::<PathBuf>() { match &v { View::Folder(f) => app.move_to(&p, f), View::All => app.move_to(&p, ""), View::Favourites => app.lib.set_favourite(&p, true), View::Recent => {} } }
            if let View::Folder(f) = &v { resp.context_menu(|ui| { let p = app.lib.root.join(f); if menu_item(ui, ic::FOLDER, "Show in Explorer", "").clicked() { crate::system::reveal_in_explorer(&p); } if menu_item(ui, ic::PEN, "Rename folder…", "").clicked() { app.ask = Some(Ask::Rename(p.clone(), f.rsplit('/').next().unwrap_or(f).to_string())); } if menu_item(ui, ic::TRASH, "Delete folder…", "").clicked() { app.ask = Some(Ask::Delete(p)); } }); }
            if resp.clicked() { app.lib.view = v; app.lib.scan(); }
        };
        row(ui, app, View::All, ic::ALL, "All notes", 0.0);
        row(ui, app, View::Favourites, ic::STAR, "Favourites", 0.0);
        row(ui, app, View::Recent, ic::CLOCK, "Recently opened", 0.0);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(bold("Folders", 13.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if icon_sized(ui, ic::FOLDER_ADD, "New folder", false, 34.0, 19.0).clicked() { app.ask = Some(Ask::Folder(String::new())); });
        });
        egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(ui.available_height() - 48.0).show(ui, |ui| {
            for f in app.lib.folders.clone() {
                let (name, deep) = (f.rsplit('/').next().unwrap_or(&f).to_string(), f.matches('/').count() as f32 * 14.0);
                row(ui, app, View::Folder(f), ic::FOLDER, &name, deep);
            }
        });
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let r = ui.add(egui::Button::new(RichText::new("Open the folder in Explorer").size(12.5).color(MUTED)).fill(Color32::TRANSPARENT));
            if r.on_hover_text(app.lib.root.display().to_string()).clicked() { let _ = std::fs::create_dir_all(&app.lib.root); let _ = std::process::Command::new("explorer").arg(&app.lib.root).spawn(); }
        });
    });
}

fn notes(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
    ui.horizontal(|ui| {
        ui.set_height(44.0);
        let t = match &app.lib.view { View::All => "All notes".to_string(), View::Favourites => "Favourites".into(), View::Recent => "Recently opened".into(), View::Folder(f) => f.rsplit('/').next().unwrap_or(f).to_string() };
        ui.label(bold(t, 24.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_pill(ui, ic::PEN, "New note", accent(), pal().on_accent).on_hover_text("A page to write on by hand (Ctrl+N)").clicked() { app.new_note(true); }
            if icon_pill(ui, ic::NOTE, "New document", bg(3), TEXT).on_hover_text("Text, as in Word (Ctrl+Shift+N)").clicked() { app.new_note(false); }
            if icon_pill(ui, ic::FOLDER, "Open", bg(3), TEXT).on_hover_text("Word, PDF, Markdown, text and pictures (Ctrl+O)").clicked() { app.open_dialog(); }
            if app.lib.view != View::Recent {
                let by = app.lib.marks.by_name;
                if icon_sized(ui, ic::LINES, if by { "Sorted by name. Click for the newest first" } else { "Newest first. Click to sort by name" }, by, 38.0, 19.0).clicked() { app.lib.marks.by_name = !by; app.lib.save_marks(); app.lib.scan(); }
            }
            let w = (ui.available_width() - 12.0).clamp(80.0, 300.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 38.0), Sense::hover());
            ui.painter().rect_filled(r, 255.0, bg(3));
            ic::paint(ui.painter(), Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), vec2(17.0, 17.0)), ic::SEARCH, MUTED);
            let inner = Rect::from_min_max(r.min + vec2(36.0, 0.0), r.max - vec2(14.0, 0.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| ui.add(egui::TextEdit::singleline(&mut app.lib.search).align(egui::Align2::LEFT_CENTER).id(search_id()).hint_text(RichText::new("Search in all text").color(MUTED)).frame(egui::Frame::NONE).margin(egui::Margin::ZERO).desired_width(inner.width())));
        });
    });
    let list = app.lib.shown();
    if list.is_empty() { empty(ui, app); return; }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        const GAP: f32 = 16.0;
        let full = ui.available_width();
        let cols = ((full + GAP) / (196.0 + GAP)).floor().max(1.0);
        let w = (full - GAP * (cols - 1.0)) / cols;
        let h = w * 1.18 + 62.0;
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for row in list.chunks(cols as usize) {
            ui.horizontal(|ui| for e in row { let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click_and_drag()); if ui.is_rect_visible(r) { card_of(ui, app, e, r, resp); } });
        }
        ui.add_space(8.0);
    });
}

fn empty(ui: &mut Ui, app: &mut App) {
    let searching = !app.lib.search.trim().is_empty();
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.28);
        let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        ic::paint(ui.painter(), r, if searching { ic::SEARCH } else { ic::PEN }, MUTED);
        ui.add_space(8.0);
        ui.label(bold(if searching { "Nothing found" } else { "Nothing here yet" }, 20.0));
        ui.label(RichText::new(if searching { "The search looks at names and typed text, not at handwriting." } else { "Write by hand, type a document, or drop a Word file, PDF or picture here." }).color(MUTED));
    });
}

fn card_of(ui: &mut Ui, app: &mut App, e: &Entry, r: Rect, resp: egui::Response) {
    let p = ui.painter();
    p.rect_filled(r, GROUP_R, if resp.hovered() { bg(3) } else { bg(2) });
    let pic = Rect::from_min_max(r.min + vec2(10.0, 10.0), pos2(r.right() - 10.0, r.bottom() - 62.0));
    let star = app.lib.favourite(&e.path);
    let round = 14.0;
    match app.lib.look(e) {
        Some(s) if s.picture.is_some() => {
            let t = s.picture.as_ref().unwrap();
            let z = t.resolution_vec2();
            // the top of the page, as wide as the card
            let v = (pic.aspect_ratio().recip() * z.x / z.y).min(1.0);
            let to = if v < 1.0 || pic.height() <= pic.width() * z.y / z.x + 0.5 { pic } else { Rect::from_min_size(pic.min, vec2(pic.width(), pic.width() * z.y / z.x)) };
            p.add(egui::epaint::RectShape::filled(to, round, Color32::WHITE).with_texture(t.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, v))));
        }
        s => {
            // other files show the start of their text
            p.rect_filled(pic, round, Color32::from_rgb(0xF6, 0xF6, 0xF8));
            let t: String = s.map(|s| s.text.chars().take(700).collect()).unwrap_or_default();
            let g = p.layout(t, FontId::proportional(8.5), Color32::from_gray(50), pic.width() - 24.0);
            p.with_clip_rect(pic.shrink(12.0).intersect(ui.clip_rect())).galley(pic.min + vec2(12.0, 14.0), g, Color32::from_gray(50));
        }
    }
    let kind = match e.format { Format::Word => "Word", Format::Plain => "Text", Format::Markdown => "Markdown", Format::Note => "" };
    if !kind.is_empty() {
        let g = p.layout_no_wrap(kind.into(), FontId::proportional(11.5), Color32::WHITE);
        let b = Rect::from_min_size(pic.left_bottom() + vec2(8.0, -28.0), g.size() + vec2(16.0, 7.0));
        p.rect_filled(b, 255.0, Color32::from_rgb(0x2B, 0x57, 0x9A));
        p.galley(b.min + vec2(8.0, 3.5), g, Color32::WHITE);
    }
    let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), FontId::new(14.0, egui::FontFamily::Name("bold".into())), TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 28.0);
    let g = p.layout_job(job);
    p.galley(pos2(r.left() + 14.0, r.bottom() - 50.0), g, TEXT);
    let mut sub = crate::system::when(e.time);
    if app.lib.view != View::Recent && !e.folder.is_empty() { sub += &format!("  ·  {}", e.folder.rsplit('/').next().unwrap_or("")); }
    p.text(pos2(r.left() + 14.0, r.bottom() - 28.0), Align2::LEFT_TOP, sub, FontId::proportional(12.0), MUTED);
    let s = Rect::from_center_size(pic.right_top() + vec2(-18.0, 18.0), vec2(30.0, 30.0));
    let in_lib = e.path.starts_with(&app.lib.root);
    // not `hovered`: over the star the card itself isn't, and the star would go away under the pointer
    if in_lib && (star || resp.contains_pointer()) {
        let b = ui.interact(s, resp.id.with("star"), Sense::click()).on_hover_text(if star { "Remove from favourites" } else { "Add to favourites" });
        ui.painter().circle_filled(s.center(), 15.0, Color32::from_black_alpha(150));
        ic::paint(ui.painter(), s.shrink(6.0), ic::STAR, if star { Color32::from_rgb(0xFF, 0xC8, 0x3D) } else { Color32::WHITE });
        if b.clicked() { app.lib.set_favourite(&e.path, !star); return; }
    }
    if resp.drag_started() && in_lib { resp.dnd_set_drag_payload(e.path.clone()); }
    if resp.dragged() && in_lib && let Some(m) = ui.input(|i| i.pointer.hover_pos()) { resp.dnd_set_drag_payload(e.path.clone()); let tip = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("moving"))); let g = tip.layout_no_wrap(e.name.clone(), FontId::proportional(13.0), TEXT); let b = Rect::from_min_size(m + vec2(12.0, 12.0), g.size() + vec2(24.0, 14.0)); tip.rect_filled(b, 255.0, bg(4)); tip.galley(b.min + vec2(12.0, 7.0), g, TEXT); }
    resp.context_menu(|ui| {
        ui.set_min_width(210.0);
        if menu_item(ui, ic::NOTE, "Open", "").clicked() { app.open(&e.path); }
        if menu_item(ui, ic::PEN, "Rename…", "").clicked() { app.ask = Some(Ask::Rename(e.path.clone(), e.name.clone())); }
        if in_lib && menu_item(ui, ic::COPY, "Duplicate", "").clicked() { app.duplicate(&e.path); }
        if in_lib && menu_item(ui, ic::STAR, if star { "Remove from favourites" } else { "Add to favourites" }, "").clicked() { app.lib.set_favourite(&e.path, !star); }
        if in_lib && !app.lib.folders.is_empty() { ui.menu_button("Move to", |ui| { let mut to = None; if menu_item(ui, "", "All notes", "").clicked() { to = Some(String::new()); } for f in &app.lib.folders { if menu_item(ui, ic::FOLDER, f, "").clicked() { to = Some(f.clone()); } } if let Some(t) = to { app.move_to(&e.path, &t); } }); }
        if menu_item(ui, ic::FOLDER, "Show in Explorer", "").clicked() { crate::system::reveal_in_explorer(&e.path); }
        ui.separator();
        if menu_item(ui, ic::TRASH, "Delete…", "").clicked() { app.ask = Some(Ask::Delete(e.path.clone())); }
    });
    if resp.clicked() { app.open(&e.path); }
}
