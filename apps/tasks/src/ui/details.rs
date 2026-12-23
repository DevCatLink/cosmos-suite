//! Details: every process on one flat, sortable line, like Task Manager's Details page.

use std::cmp::Ordering;

use egui::{Ui, pos2, vec2};

use crate::app::App;
use crate::sys::actions::Priority;
use crate::sys::procs::Proc;
use super::table::{Column, col};
use super::*;

const COLS: [Column; 9] = [col("Name", 220.0, false), col("PID", 64.0, true), col("Status", 112.0, false), col("CPU", 52.0, true),
    col("Memory", 98.0, true), col("Threads", 68.0, true), col("Handles", 72.0, true), col("Priority", 100.0, false), col("Description", 0.0, false)];

fn priority(p: &Proc) -> String { Priority::from_base(p.base_priority).map(|x| x.name().to_string()).unwrap_or_else(|| format!("Base {}", p.base_priority)) }

/// "123,456 K" like Task Manager.
fn kb(b: u64) -> String {
    let d = (b / 1024).to_string();
    let mut s = String::new();
    for (i, c) in d.chars().enumerate() { if i > 0 && (d.len() - i).is_multiple_of(3) { s.push(','); } s.push(c); }
    s + " K"
}

fn order(a: &Proc, b: &Proc, c: usize) -> Ordering {
    match COLS[c].title {
        "PID" => a.pid.cmp(&b.pid),
        "Status" => a.eco.cmp(&b.eco),
        "CPU" => a.cpu.total_cmp(&b.cpu),
        "Memory" => a.private_ws.cmp(&b.private_ws),
        "Threads" => a.threads.cmp(&b.threads),
        "Handles" => a.handles.cmp(&b.handles),
        "Priority" => a.base_priority.cmp(&b.base_priority),
        "Description" => a.label().to_lowercase().cmp(&b.label().to_lowercase()),
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    }
}

pub fn page(ui: &mut Ui, app: &mut App) {
    let s = app.snap.clone();
    let sel = processes::selected(app, &s);
    page_head(ui, "Details", |ui| {
        if cmd(ui, ic::INFO, "Properties", sel.is_some()).clicked() && let Some(p) = &sel { app.open_details(p); }
        processes::end_cmd(ui, app, sel.as_ref(), &[]);
        if cmd(ui, ic::RUN, "Run new task", true).clicked() { app.run = Some(Default::default()); }
    });
    let q = app.search.trim().to_lowercase();
    let mut rows: Vec<&Proc> = s.procs.iter().filter(|p| processes::matches(p, &q)).collect();
    let (c, desc) = app.details_sort;
    rows.sort_by(|a, b| { let o = order(a, b, c); (if desc { o.reverse() } else { o }).then(a.pid.cmp(&b.pid)) });
    ui.spacing_mut().item_spacing.y = 0.0;
    // the dense columns go first when the window is narrow
    let drop: &[&str] = match ui.available_width() { w if w < 720.0 => &["Status", "Handles", "Threads", "Priority"], w if w < 900.0 => &["Handles", "Priority"], _ => &[] };
    let shown: Vec<usize> = (0..COLS.len()).filter(|&i| !drop.contains(&COLS[i].title)).collect();
    let cols: Vec<Column> = shown.iter().map(|&i| COLS[i]).collect();
    let hit = table::header(ui, &cols, None, Some((shown.iter().position(|&i| i == c).unwrap_or(usize::MAX), desc)));
    table::resort(&mut app.details_sort, hit.map(|i| shown[i]));
    if rows.is_empty() { ui.label(muted("Nothing matches the search.")); }
    let mut area = egui::ScrollArea::vertical().id_salt("details").auto_shrink([false, false]);
    if std::mem::take(&mut app.reveal) && let Some(i) = rows.iter().position(|p| app.selected == Some((p.pid, p.create))) {
        area = area.vertical_scroll_offset((i as f32 * table::ROW - ui.available_height() / 2.0).max(0.0));
    }
    area.show_rows(ui, table::ROW, rows.len(), |ui, range| {
        for p in &rows[range] {
            let (rect, resp) = table::row(ui, app.selected == Some((p.pid, p.create)));
            let cells = table::cells(rect, &cols);
            processes::icon(ui, app, p, pos2(rect.left() + 18.0, rect.center().y));
            for (cell, &i) in cells.iter().zip(&shown) {
                let t = match COLS[i].title {
                    "PID" => p.pid.to_string(),
                    "Status" => (if p.eco { "Efficiency mode" } else { "Running" }).to_string(),
                    "CPU" => format!("{:02.0}", p.cpu),
                    "Memory" => kb(p.private_ws),
                    "Threads" => p.threads.to_string(),
                    "Handles" => p.handles.to_string(),
                    "Priority" => priority(p),
                    "Description" => p.label().to_string(),
                    _ => p.name.to_string(),
                };
                let r = if i == 0 { egui::Rect::from_min_max(cell.min + vec2(24.0, 0.0), cell.max) } else { *cell };
                table::text(ui.painter(), r, &t, 13.0, TEXT, COLS[i].right);
            }
            if resp.clicked() { app.selected = Some((p.pid, p.create)); }
            if resp.double_clicked() { app.open_details(p); }
            resp.context_menu(|ui| { app.selected = Some((p.pid, p.create)); processes::menu(ui, app, p, &[]); });
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn kilobytes() {
        assert_eq!(super::kb(0), "0 K");
        assert_eq!(super::kb(999 * 1024), "999 K");
        assert_eq!(super::kb(1_234_567 * 1024), "1,234,567 K");
    }
}
