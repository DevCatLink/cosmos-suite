//! Dense tables in the style of Windows Task Manager: header with sort arrow, thin column lines,
//! whole-row hover and selection. Pages paint their own cells into the column rectangles.

use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::*;

pub const ROW: f32 = 32.0;

/// A column: title, width (0 = shares what's left), right-aligned.
#[derive(Clone, Copy)]
pub struct Column { pub title: &'static str, pub w: f32, pub right: bool }

pub const fn col(title: &'static str, w: f32, right: bool) -> Column { Column { title, w, right } }

/// Column rectangles inside `row`.
pub fn cells(row: Rect, cols: &[Column]) -> Vec<Rect> {
    let fixed: f32 = cols.iter().map(|c| c.w).sum();
    let flex = cols.iter().filter(|c| c.w == 0.0).count().max(1) as f32;
    let each = ((row.width() - fixed) / flex).max(80.0);
    let mut x = row.left();
    cols.iter().map(|c| {
        let w = if c.w == 0.0 { each } else { c.w };
        let r = Rect::from_min_max(pos2(x, row.top()), pos2(x + w, row.bottom()));
        x += w;
        r
    }).collect()
}

/// One line of text in a cell, cut with "…" when it doesn't fit.
pub fn text(p: &egui::Painter, r: Rect, s: &str, size: f32, color: Color32, right: bool) {
    let r = r.shrink2(vec2(8.0, 0.0));
    let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(8.0));
    let g = p.layout_job(job);
    let x = if right { r.right() - g.size().x } else { r.left() };
    p.galley(pos2(x, r.center().y - g.size().y / 2.0), g, color);
}

/// Header row. `totals` (one per column, may be empty strings) are drawn large above the titles, like
/// Task Manager's CPU/Memory percentages. Returns the clicked column.
pub fn header(ui: &mut Ui, cols: &[Column], totals: Option<&[String]>, sort: Option<(usize, bool)>) -> Option<usize> {
    let h = if totals.is_some() { 50.0 } else { 32.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let mut out = None;
    for (i, (c, r)) in cols.iter().zip(cells(rect, cols)).enumerate() {
        let resp = ui.interact(r, ui.scope_id().with(("head", i, c.title)), if sort.is_some() { Sense::click() } else { Sense::hover() });
        if sort.is_some() && resp.hovered() { ui.painter().rect_filled(r, 0, bg(3)); }
        let on = sort.is_some_and(|s| s.0 == i);
        let p = ui.painter();
        let label = Rect::from_min_max(pos2(r.left(), r.bottom() - 24.0), r.max);
        text(p, label, c.title, 12.5, if on { TEXT } else { MUTED }, c.right);
        if on {
            let desc = sort.is_some_and(|s| s.1);
            p.text(pos2(r.center().x, r.top() + 5.0), Align2::CENTER_CENTER, if desc { "\u{E70D}" } else { "\u{E70E}" }, FontId::proportional(8.0), MUTED);
        }
        if let Some(t) = totals.and_then(|t| t.get(i)).filter(|t| !t.is_empty()) {
            text(p, Rect::from_min_max(pos2(r.left(), r.top() + 7.0), pos2(r.right(), r.bottom() - 22.0)), t, 16.0, TEXT, c.right);
        }
        p.vline(r.right(), r.y_range(), Stroke::new(1.0, line()));
        if resp.clicked() { out = Some(i); }
    }
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, line()));
    out
}

/// Click on a header: same column flips the direction.
pub fn resort(sort: &mut (usize, bool), clicked: Option<usize>) {
    if let Some(i) = clicked { *sort = if sort.0 == i { (i, !sort.1) } else { (i, false) }; }
}

/// Allocate a row and paint its hover / selection.
pub fn row(ui: &mut Ui, selected: bool) -> (Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if selected { ui.painter().rect_filled(rect, BTN_R, pal().accent_bg); }
    else if resp.hovered() { ui.painter().rect_filled(rect, BTN_R, bg(3)); }
    (rect, resp)
}
