//! Sidebar (Windows 11 navigation pane in One UI style): Home, the user's folders, pinned folders
//! (drag folders onto "Pinned" to add them), drives with free-space bars (SD card marked), Recycle Bin.
//! Every row is also a drop target.

use egui::{Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Loc};
use crate::fs::drives::DriveKind;
use crate::shell::dnd::{Target, ZONES};

enum Click { None, Open(Loc), NewTab(Loc), Menu(flyout::Kind) }

pub fn ui(ui: &mut Ui, app: &mut App) {
    // app badge
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
        ui.painter().rect_filled(r, 10.0, accent());
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::FOLDER, egui::FontId::proportional(15.0), pal().on_accent);
        ui.add_space(4.0);
        ui.label(bold("Cosmos Files", 16.0));
    });
    ui.add_space(12.0);
    let cur = app.pane().loc.clone();
    let hover_target = crate::shell::dnd::HOVER.lock().unwrap().target.clone();
    let mut click = Click::None;
    egui::ScrollArea::vertical().id_salt("side").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if let Some(c) = act(&row(ui, ic::HOME, "Home", None, cur == Loc::Home, false, None), Loc::Home) { click = c; }
        for (name, glyph, path) in app.known.clone() {
            let loc = Loc::Folder(path.clone());
            let hot = hover_target == Some(Target::Folder(path.clone()));
            let r = row(ui, glyph, name, None, cur == loc, hot, Some(Target::Folder(path.clone())));
            if menu(&r) { click = Click::Menu(flyout::Kind::Place { path, eject: false, pinned: false }); }
            if let Some(c) = act(&r, loc) { click = c; }
        }
        // pinned (drop folders here to pin them)
        ui.add_space(12.0);
        let (hr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let pin_hot = hover_target == Some(Target::Pin) || app.drag.as_ref().is_some_and(|_| ui.rect_contains_pointer(hr.expand2(vec2(0.0, 6.0))));
        if pin_hot { ui.painter().rect_filled(hr, 8, accent_bg()); }
        ui.painter().text(hr.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, if app.drag.is_some() || pin_hot { "Pinned · drop here" } else { "Pinned" }, egui::FontId::proportional(13.0), MUTED);
        ZONES.lock().unwrap().push((hr.expand2(vec2(0.0, 6.0)), Target::Pin));
        if app.settings.pinned.is_empty() {
            ui.horizontal(|ui| { ui.add_space(16.0); ui.label(RichText::new("Drag folders here to pin them").size(12.5).color(DISABLED.gamma_multiply(1.4))); });
        }
        for path in app.settings.pinned.clone() {
            let loc = Loc::Folder(path.clone());
            let hot = hover_target == Some(Target::Folder(path.clone()));
            let name = crate::app::folder_title(&path);
            let resp = row(ui, ic::PIN, &name, None, cur == loc, hot, Some(Target::Folder(path.clone())));
            if menu(&resp) { click = Click::Menu(flyout::Kind::Place { path: path.clone(), eject: false, pinned: true }); }
            let resp = resp.on_hover_text(path.display().to_string());
            if let Some(c) = act(&resp, loc) { click = c; }
        }
        // drives
        ui.add_space(12.0);
        section_label(ui, "Storage");
        for d in app.drives.clone() {
            let loc = Loc::Folder(d.root.clone());
            let glyph = match d.kind { DriveKind::Removable => ic::SD, DriveKind::Network => ic::NETWORK, DriveKind::Optical => ic::DVD, _ => ic::DRIVE };
            let hot = hover_target == Some(Target::Folder(d.root.clone()));
            let sub = if d.unavailable { Some((None, "Not responding".to_string())) }
                else { d.space.map(|(free, total)| (Some(1.0 - free as f32 / total.max(1) as f32), format!("{} free of {}", crate::fs::size_label(free), crate::fs::size_label(total)))) };
            let r = drive_row(ui, glyph, &d.title(), sub, cur == loc, hot, Target::Folder(d.root.clone()));
            if menu(&r) { click = Click::Menu(flyout::Kind::Place { path: d.root.clone(), eject: matches!(d.kind, DriveKind::Removable | DriveKind::Optical), pinned: false }); }
            if let Some(c) = act(&r, loc) { click = c; }
        }
        ui.add_space(8.0);
        let hot = hover_target == Some(Target::RecycleBin);
        let n = app.recycle_count;
        let r = row(ui, ic::RECYCLE, "Recycle Bin", (n > 0).then(|| n.to_string()), cur == Loc::Recycle, hot, Some(Target::RecycleBin));
        if menu(&r) { click = Click::Menu(flyout::Kind::Bin); }
        if let Some(c) = act(&r, Loc::Recycle) { click = c; }
    });
    match click {
        Click::Open(l) => app.open_location(l),
        Click::NewTab(l) => app.new_tab(Some(l)),
        Click::Menu(k) => { app.menu = None; app.flyout = flyout::Flyout::new(ui.ctx().pointer_latest_pos().unwrap_or_default(), k); }
        Click::None => {}
    }
}

/// Small grey group title, aligned with the row icons.
fn section_label(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(r.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), MUTED);
}

fn menu(r: &egui::Response) -> bool { r.secondary_clicked() || r.long_touched() }

/// Click = open here, middle click = open in a new tab.
fn act(r: &egui::Response, loc: Loc) -> Option<Click> {
    if r.clicked() { Some(Click::Open(loc)) } else if r.middle_clicked() { Some(Click::NewTab(loc)) } else { None }
}

/// One navigation row.
fn row(ui: &mut Ui, icon: &str, name: &str, count: Option<String>, active: bool, hot: bool, zone: Option<Target>) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    paint_row(ui, rect, icon, name, active, hot || resp.hovered());
    if let Some(c) = count { ui.painter().text(rect.right_center() - vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, c, egui::FontId::proportional(12.5), MUTED); }
    if let Some(z) = zone { ZONES.lock().unwrap().push((rect, z)); }
    resp
}

fn paint_row(ui: &Ui, rect: Rect, icon: &str, name: &str, active: bool, hover: bool) {
    let p = ui.painter();
    // One UI selected item: accent-tinted pill, accent icon and text; monochrome otherwise
    if active { p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), PILL, accent_bg()); } else if hover { p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), PILL, bg(3)); }
    p.text(rect.left_center() + vec2(18.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(16.0), if active { accent() } else { MUTED });
    let clip = p.with_clip_rect(rect.shrink2(vec2(12.0, 0.0)));
    clip.text(rect.left_center() + vec2(48.0, 0.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), if active { accent_text() } else { TEXT });
}

/// Drive row with a One UI free-space bar under the name.
fn drive_row(ui: &mut Ui, icon: &str, name: &str, sub: Option<(Option<f32>, String)>, active: bool, hot: bool, zone: Target) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    let p = ui.painter();
    if active { p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 20, accent_bg()); } else if hot || resp.hovered() { p.rect_filled(rect.shrink2(vec2(0.0, 2.0)), 20, bg(3)); }
    p.text(pos2(rect.left() + 18.0, rect.top() + 18.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(16.0), if active { accent() } else { MUTED });
    let clip = p.with_clip_rect(rect.shrink2(vec2(12.0, 0.0)));
    clip.text(pos2(rect.left() + 48.0, rect.top() + 18.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(14.0), if active { accent_text() } else { TEXT });
    match sub {
        Some((Some(used), text)) => {
            let bar = Rect::from_min_size(pos2(rect.left() + 48.0, rect.top() + 32.0), vec2(rect.width() - 64.0, 6.0));
            p.rect_filled(bar, PILL, bg(4));
            let col = if used > 0.9 { DANGER } else { accent() };
            p.rect_filled(Rect::from_min_size(bar.min, vec2((bar.width() * used).max(6.0), bar.height())), PILL, col);
            clip.text(pos2(rect.left() + 48.0, rect.top() + 47.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(12.0), MUTED);
        }
        Some((None, text)) => { clip.text(pos2(rect.left() + 48.0, rect.top() + 38.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(12.0), DANGER); }
        None => { clip.text(pos2(rect.left() + 48.0, rect.top() + 38.0), egui::Align2::LEFT_CENTER, "…", egui::FontId::proportional(12.0), MUTED); }
    }
    ZONES.lock().unwrap().push((rect, zone));
    resp
}
