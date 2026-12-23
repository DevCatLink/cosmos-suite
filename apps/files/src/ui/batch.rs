//! The box for renaming several items: name and number, or find and replace, with the new names
//! listed before anything happens.

use egui::{RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::app::{App, BatchBox};

pub fn ui(ctx: &egui::Context, app: &mut App) {
    let Some(b) = &mut app.batch else { return };
    let m = egui::Modal::new(egui::Id::unique("batch_rename"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(26).inner_margin(24).stroke(Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            // (the smallest window still shows the buttons)
            ui.set_width(560.0f32.min(ctx.content_rect().width() - 80.0));
            contents(ui, b, (ctx.content_rect().height() - 400.0).clamp(80.0, 300.0))
        });
    match m.inner {
        Some(true) => app.commit_batch(),
        Some(false) => app.batch = None,
        None => if m.should_close() { app.batch = None; },
    }
}

fn contents(ui: &mut Ui, b: &mut BatchBox, list_h: f32) -> Option<bool> {
    let n = b.items.len();
    ui.label(bold(format!("Rename {n} item{}", if n == 1 { "" } else { "s" }), 20.0));
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        for (label, replace) in [("Name and number", false), ("Find and replace", true)] {
            if chip(ui, label, b.replace == replace).clicked() && b.replace != replace { b.replace = replace; b.focus = true; }
        }
    });
    ui.add_space(12.0);
    let w = ui.available_width();
    let field = |ui: &mut Ui, text: &mut String, hint: &str, w: f32| ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(w).margin(vec2(14.0, 10.0)));
    let mut enter = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (first, second) = if b.replace {
            (field(ui, &mut b.find, "Find", (w - 12.0) / 2.0), field(ui, &mut b.with, "Replace with (empty: remove it)", (w - 12.0) / 2.0))
        } else {
            let name = field(ui, &mut b.name, "New name, for example Holiday", w - 152.0);
            let first = field(ui, &mut b.first, "1", 140.0).on_hover_text("The first number. 001 makes all of them three digits long.");
            b.first.retain(|c| c.is_ascii_digit());
            b.first.truncate(9);
            (name, first)
        };
        if std::mem::take(&mut b.focus) { first.request_focus(); }
        enter = (first.lost_focus() || second.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    if b.replace { ui.add_space(8.0); ui.checkbox(&mut b.case, "Match upper and lower case"); }
    let (changed, bad) = b.update();
    ui.add_space(12.0);
    egui::Frame::new().fill(bg(1)).corner_radius(16).inner_margin(12).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        const ROW: f32 = 24.0;
        egui::ScrollArea::vertical().max_height(list_h).min_scrolled_height(list_h).auto_shrink([false, true]).show_rows(ui, ROW, n, |ui, range| {
            for i in range {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let (it, row) = (&b.items[i], &b.rows[i]);
                let half = (r.width() - 32.0) / 2.0;
                let left = Rect::from_min_size(r.min, vec2(half, ROW));
                let right = Rect::from_min_size(pos2(r.right() - half, r.top()), vec2(half, ROW));
                let same = !b.ready() || row.new == it.name;
                let problem = row.problem.as_ref().filter(|_| b.ready());
                cell(ui, left, &it.name, MUTED);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "→", egui::FontId::proportional(13.0), DISABLED);
                cell(ui, right, if b.ready() { &row.new } else { &it.name }, if problem.is_some() { DANGER } else if same { DISABLED } else { TEXT });
                if let Some(p) = problem { resp.on_hover_text(p); }
            }
        });
    });
    ui.add_space(8.0);
    let problem = b.rows.iter().find_map(|r| r.problem.as_ref()).filter(|_| bad > 0);
    let (text, color) = match problem {
        Some(p) => (if bad == 1 { p.clone() } else { format!("{p} ({bad} items, marked red)") }, DANGER),
        None if !b.ready() => (if b.replace { "File extensions stay as they are.".into() } else { "Numbered in the order shown. File extensions stay as they are.".into() }, MUTED),
        None if changed == 0 => ("No name changes.".into(), MUTED),
        None => (format!("{changed} of {n} name{} will change. Ctrl+Z undoes all of them.", if n == 1 { "" } else { "s" }), MUTED),
    };
    ui.label(RichText::new(text).size(13.0).color(color));
    ui.add_space(16.0);
    let mut go = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let ok = egui::Button::new(bold("Rename", 14.0).color(Color32::BLACK)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(120.0, 44.0));
        let can = changed > 0 && bad == 0;
        if ui.add_enabled(can, ok).clicked() || (enter && can) { go = Some(true); }
        if ui.add(egui::Button::new("Cancel").corner_radius(PILL).min_size(vec2(110.0, 44.0))).clicked() { go = Some(false); }
    });
    go
}

/// One name on one line, cut off with "…" where it is too long.
fn cell(ui: &Ui, r: Rect, text: &str, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), egui::FontId::proportional(13.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width());
    let g = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, color);
}
