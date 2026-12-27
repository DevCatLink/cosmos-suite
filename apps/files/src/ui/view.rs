//! The file views (details, list, icons) — virtualized: only rows inside the viewport are laid
//! out and painted, so a 50,000-item folder scrolls as smoothly as a 50-item one — plus the Home
//! page, pane cards (one or two side by side), inline rename, item drags.

use std::path::PathBuf;

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Drag, How, Loc, Menu, Pane, State};
use crate::fs::{self, Entry, Kind};
use crate::icons::{Icons, Size};
use crate::settings::{GroupBy, Settings, SortBy, ViewMode};
use crate::shell::dnd::{Target, ZONES};
use crate::thumbs::{self, Thumbs};

// row heights and gaps on the One UI scale; 40 px rows stay comfortable for a finger
const DETAILS_H: f32 = 40.0;
const LIST_W: f32 = 260.0;
const LIST_H: f32 = 40.0;
const HEADER_H: f32 = 40.0;
pub const GAP: f32 = 8.0;

#[derive(Clone, Debug)]
pub enum Row { Header(String, usize), Items(u32, u32) }

/// Row layout of a pane's view (rebuilt only when the view, width or mode changes).
#[derive(Default)]
pub struct Layout {
    key: (u64, usize, u8, u8, usize),
    pub rows: Vec<Row>,
    /// Top of each row (content coordinates).
    pub tops: Vec<f32>,
    pub total: f32,
    pub cols: usize,
    pub cell: Vec2,
    pub page_items: usize,
}
use egui::Vec2;

#[cfg(test)]
impl Layout {
    pub fn for_test(rows: Vec<Row>, tops: Vec<f32>, cell: Vec2) -> Layout { Layout { rows, tops, cell, ..Default::default() } }
}

fn row_h(l: &Layout, r: &Row) -> f32 { match r { Row::Header(..) => HEADER_H, Row::Items(..) => l.cell.y } }

fn build_layout(p: &mut Pane, icons: &mut Icons, s: &Settings, width: f32, view_h: f32) {
    let (cols, cell) = match p.mode {
        ViewMode::Details => (1, vec2(width, DETAILS_H)),
        ViewMode::List => { let c = ((width + GAP) / (LIST_W + GAP)).floor().max(1.0) as usize; (c, vec2((width - GAP * (c - 1) as f32) / c as f32, LIST_H)) }
        ViewMode::Icons => {
            let t = s.tile;
            let c = ((width + GAP) / (t + GAP)).floor().max(1.0) as usize;
            let w = (width - GAP * (c - 1) as f32) / c as f32;
            (c, vec2(w, w + 44.0))
        }
    };
    let key = (p.view_ver, cols, p.mode as u8, p.group as u8, icons.type_names.len());
    if key == p.layout.key && (p.layout.cell.x - cell.x).abs() < 0.5 { return; }
    let mut rows = Vec::new();
    let entries = p.shown();
    let n = p.view.len();
    let mut start = 0usize;
    while start < n {
        // a group runs while the group label stays the same
        let mut end = n;
        if p.group != GroupBy::None {
            let label = group_label(p.group, &entries[p.view[start] as usize], icons);
            end = start + 1;
            while end < n && group_label(p.group, &entries[p.view[end] as usize], icons) == label { end += 1; }
            rows.push(Row::Header(label, end - start));
        }
        let mut i = start;
        while i < end { let e = (i + cols).min(end); rows.push(Row::Items(i as u32, e as u32)); i = e; }
        start = end;
    }
    let mut tops = Vec::with_capacity(rows.len());
    let mut y = 0.0;
    let l = Layout { cell, ..Default::default() };
    for r in &rows { tops.push(y); y += row_h(&l, r) + if matches!(r, Row::Items(..)) && p.mode != ViewMode::Details { GAP } else { 0.0 }; }
    p.layout = Layout { key, rows, tops, total: y, cols, cell, page_items: ((view_h / cell.y).floor().max(1.0) as usize) * cols };
}

fn group_label(g: GroupBy, e: &Entry, icons: &mut Icons) -> String {
    match g {
        GroupBy::None => String::new(),
        GroupBy::Date => fs::date_group(e.mtime).1.to_string(),
        GroupBy::Type => icons.type_name(e),
    }
}

/// Things the view asks the app to do after drawing (keeps borrows simple).
enum Act { Open(u32, bool), Menu(Pos2, Vec<u32>), Activate, Drag(Vec<PathBuf>, usize, bool), CommitRename, RenameNext(bool), Navigate(Loc), Refresh, Extra }

// ---------------------------------------------------------------- panes

pub fn panes(ui: &mut Ui, app: &mut App) {
    let t = app.tab;
    let n = app.tabs[t].panes.len();
    let full = ui.available_rect_before_wrap();
    let gap = 12.0;
    let w = (full.width() - gap * (n - 1) as f32) / n as f32;
    for k in 0..n {
        let rect = Rect::from_min_size(pos2(full.left() + k as f32 * (w + gap), full.top()), vec2(w, full.height()));
        let active = app.tabs[t].active == k;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("pane", t, k)));
        let acts = pane(&mut child, app, k, active && n > 1);
        for a in acts {
            if !matches!(a, Act::Refresh) && app.tabs[app.tab].active != k { app.tabs[app.tab].active = k; }
            match a {
                Act::Activate => app.tabs[app.tab].active = k,
                Act::Open(i, tab) => app.open_entry(i, tab),
                Act::Menu(pos, items) => app.menu = Some(Menu { pos, pane: k, items, opened: std::time::Instant::now() }),
                Act::Drag(paths, count, right) => { let archive = app.tabs[app.tab].panes[k].archive.clone(); app.drag = Some(Drag { paths, archive, count, right, over: None }) }
                Act::CommitRename => app.commit_rename(),
                Act::RenameNext(back) => app.rename_next(back),
                Act::Navigate(l) => app.open_location(l),
                Act::Refresh => app.tabs[app.tab].panes[k].refresh(),
                Act::Extra => app.tabs[app.tab].panes[k].select_extra(),
            }
        }
    }
    // Ctrl and the mouse wheel: the size of the icons (saved with the other settings when the window closes)
    let z = ui.input(|i| i.zoom_delta());
    if z != 1.0 && ui.rect_contains_pointer(full) && app.pane().mode == ViewMode::Icons { app.settings.tile = (app.settings.tile * z).clamp(80.0, 300.0); }
    ui.allocate_rect(full, Sense::hover());
}

fn pane(ui: &mut Ui, app: &mut App, k: usize, outline: bool) -> Vec<Act> {
    let mut acts = Vec::new();
    let rect = ui.max_rect();
    let card = glass(bg(2), app);
    ui.painter().rect_filled(rect, 26, card);
    if outline { ui.painter().rect_stroke(rect, 26, Stroke::new(1.5, accent()), egui::StrokeKind::Inside); }
    // clicking anywhere in a pane makes it the active one (dual pane)
    if ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(rect) { acts.push(Act::Activate); }
    // the margins around the files: the selection box may start there too, a click selects nothing
    let pane_bg = ui.interact(rect, ui.scope_id().with("pane_bg"), if app.touch { Sense::click() } else { Sense::click_and_drag() });
    let inner = rect.shrink2(vec2(16.0, 12.0));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    let t = app.tab;
    header(&mut ui, &app.tabs[t].panes[k], &mut acts);
    ui.add_space(8.0);
    {
        let p = &app.tabs[t].panes[k];
        if let Some(dir) = p.folder() { ZONES.lock().unwrap().push((inner, Target::Folder(dir.to_path_buf()))); }
        if p.loc == Loc::Recycle { ZONES.lock().unwrap().push((inner, Target::RecycleBin)); }
        match (&p.loc, &p.state) {
            (Loc::Home, _) => { home(&mut ui, app, &mut acts); return acts; }
            (_, State::Error(e)) => { let e = e.clone(); message(&mut ui, ic::WARNING, if p.archive.is_some() { "Can't open this archive" } else { "Can't open this location" }, &e, true, &mut acts); return acts; }
            (_, State::NotResponding) => { message(&mut ui, ic::NETWORK, "This location isn't responding", "The drive or network share hasn't answered for 8 seconds. It will appear here if it does.", true, &mut acts); return acts; }
            _ => {}
        }
    }
    let App { tabs, icons, thumbs, settings, drag, touch, cut, flyout, .. } = app;
    let dragging = drag.is_some() || flyout.is_some();
    let cut = &cut.0;
    let p = &mut tabs[t].panes[k];
    // a search started or cleared earlier in this frame changed the list
    p.rebuild_view_if_needed(settings);
    if p.view.is_empty() {
        let loading = p.busy();
        if loading {
            if let Some(s) = &p.search {
                let n = s.job.seen.load(std::sync::atomic::Ordering::Relaxed);
                let (t, b) = match s.job.kind {
                    crate::fs::scan::Kind::Name => ("Searching…", "Results appear here as they are found.".to_string()),
                    crate::fs::scan::Kind::Copies => ("Looking for copies…", format!("{n} files so far. Files of the same size are then compared byte for byte.")),
                    crate::fs::scan::Kind::Biggest => ("Looking for the biggest files…", format!("{n} files so far.")),
                };
                message(&mut ui, ic::SEARCH, t, &b, false, &mut acts);
            }
            else if p.loading_ms() > 150 { let c = ui.max_rect().center(); spinner(&ui, c, 14.0); }
        } else if p.search.is_some() || !p.filter.is_empty() {
            match p.search.as_ref().map(|s| s.job.kind) {
                Some(crate::fs::scan::Kind::Copies) => message(&mut ui, ic::SEARCH, "No copies", "No file in here exists twice.", false, &mut acts),
                Some(crate::fs::scan::Kind::Biggest) => message(&mut ui, ic::SEARCH, "No files", "There are no files in here.", false, &mut acts),
                _ => message(&mut ui, ic::SEARCH, "No results", "Nothing here matches your search.", false, &mut acts),
            }
        } else if p.loc == Loc::Recycle {
            message(&mut ui, ic::RECYCLE, "The Recycle Bin is empty", "", false, &mut acts);
        } else if p.archive.is_some() {
            message(&mut ui, ic::FOLDER, "Nothing in here", "", false, &mut acts);
        } else {
            message(&mut ui, ic::FOLDER, "This folder is empty", "Drop files here, paste (Ctrl+V), or press Ctrl+Shift+N for a new folder.", false, &mut acts);
        }
        // the empty area still has a menu
        let bg_resp = ui.interact(ui.max_rect(), ui.scope_id().with("empty_bg"), Sense::click());
        if bg_resp.secondary_clicked() || bg_resp.long_touched() {
            if let Some(pos) = bg_resp.interact_pointer_pos() { acts.push(Act::Menu(pos, Vec::new())); }
        }
        return acts;
    }
    // Details: the table is as wide as its columns and centred, never stretched across a
    // maximized window (SUITE.md layout width rule); grids fill the space like a gallery
    if p.mode == ViewMode::Details {
        let avail = ui.available_rect_before_wrap();
        let table = (40.0 + settings.columns.iter().sum::<f32>() + 24.0).min(avail.width());
        p.cols = if table < avail.width() { settings.columns } else { fit(settings.columns, table - 64.0) };
        let r = Rect::from_min_size(pos2(avail.center().x - table / 2.0, avail.top()), vec2(table, avail.height()));
        let mut t = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
        details_header(&mut t, p, settings);
        file_view(&mut t, p, icons, thumbs, settings, dragging, *touch, p.sel_count() > 0, k, &pane_bg, cut, &mut acts);
    }
    let sel_bar = p.sel_count() > 0;
    if p.mode != ViewMode::Details { file_view(&mut ui, p, icons, thumbs, settings, dragging, *touch, sel_bar, k, &pane_bg, cut, &mut acts); }
    // (not in the way of the selection box)
    if sel_bar && p.band.is_none() { selection_bar(&mut ui, app, k, rect); }
    acts
}

fn header(ui: &mut Ui, p: &Pane, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.label(bold(p.loc.title(), 22.0));
        let sub = match &p.loc {
            // the address bar already shows the path: only searches get a subtitle
            Loc::Folder(path) => if let Some(s) = &p.search { match s.job.kind {
                crate::fs::scan::Kind::Name => format!("Results for “{}” in {}", s.job.query, crate::app::folder_title(path)),
                crate::fs::scan::Kind::Copies => format!("Files that exist more than once in {}", crate::app::folder_title(path)),
                crate::fs::scan::Kind::Biggest => format!("The biggest files in {}", crate::app::folder_title(path)),
            } } else { String::new() },
            Loc::Recycle => "Deleted items · restore them or delete them for good".into(),
            Loc::Home => String::new(),
        };
        if !sub.is_empty() {
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(MUTED)).truncate());
        }
        if !p.busy() && p.search.as_ref().is_some_and(|s| s.job.kind == crate::fs::scan::Kind::Copies) {
            let (n, bytes) = p.extra_size();
            if n > 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if accent_pill(ui, "  Select the extra copies  ").on_hover_text("Keeps the oldest of each. Nothing is deleted yet.").clicked() { acts.push(Act::Extra); }
                    ui.label(RichText::new(format!("{n} extra · {}", crate::fs::size_label(bytes))).size(13.0).color(MUTED));
                });
            }
        }
        if p.busy() && !p.view.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                spinner(ui, r.center(), 8.0);
            });
        }
    });
}

fn message(ui: &mut Ui, icon: &str, title: &str, body: &str, retry: bool, acts: &mut Vec<Act>) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.25);
        let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 32.0, accent_bg());
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(26.0), accent_text());
        ui.add_space(12.0);
        ui.label(bold(title, 17.0));
        if !body.is_empty() { ui.add_space(4.0); ui.label(RichText::new(body).size(13.0).color(MUTED)); }
        if retry {
            ui.add_space(12.0);
            if accent_pill(ui, "  Try again  ").clicked() { acts.push(Act::Refresh); }
        }
    });
}

// ---------------------------------------------------------------- details header

/// The user's column widths in `width`: if they don't fit, the name gives way first, then the type
/// and the date disappear.
fn fit(mut c: [f32; 4], width: f32) -> [f32; 4] {
    let mut over = c.iter().sum::<f32>() - width;
    for (i, least) in [(0, 180.0f32), (2, 0.0), (1, 0.0)] {
        if over <= 0.0 { break; }
        // half a type or date says nothing
        let less = if least == 0.0 { c[i] } else { over.min((c[i] - least).max(0.0)) };
        c[i] -= less;
        over -= less;
    }
    // the room that a hidden column left goes back to the name
    if over < 0.0 { c[0] -= over; }
    c
}

fn details_header(ui: &mut Ui, p: &mut Pane, s: &mut Settings) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let recycle = p.loc == Loc::Recycle;
    let titles = [
        "Name",
        if recycle { "Date deleted" } else { "Date modified" },
        if recycle { "Original location" } else if p.search.is_some() { "Folder" } else { "Type" },
        "Size",
    ];
    let sorts = [SortBy::Name, SortBy::Date, SortBy::Type, SortBy::Size];
    let mut x = rect.left() + 40.0;
    for c in 0..4 {
        let w = p.cols[c];
        if w == 0.0 { continue; }
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
        let resp = ui.interact(r, ui.scope_id().with(("col", c)), Sense::click());
        if resp.hovered() { ui.painter().rect_filled(r.shrink(2.0), 8, bg(3)); }
        let sorted = p.sort == sorts[c] && !p.search.as_ref().is_some_and(|x| x.as_found);
        let arrow = if sorted { if p.desc { "  \u{E70D}" } else { "  \u{E70E}" } } else { "" };
        ui.painter().text(r.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, format!("{}{arrow}", titles[c]), egui::FontId::proportional(12.5), if sorted { accent_text() } else { MUTED });
        if resp.clicked() {
            if let Some(x) = &mut p.search { x.as_found = false; }
            if p.sort == sorts[c] { p.desc = !p.desc; } else { p.sort = sorts[c]; p.desc = matches!(sorts[c], SortBy::Date | SortBy::Size); }
            p.view_dirty = true;
            s.sort = p.sort;
            s.sort_desc = p.desc;
        }
        // resize handle on the right edge
        let h = Rect::from_center_size(pos2(r.right(), r.center().y), vec2(8.0, r.height()));
        let hr = ui.interact(h, ui.scope_id().with(("colsize", c)), Sense::drag());
        if hr.hovered() || hr.dragged() { ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal); ui.painter().vline(r.right(), r.y_range().shrink(6.0), Stroke::new(2.0, accent())); }
        else { ui.painter().vline(r.right(), r.y_range().shrink(8.0), Stroke::new(1.0, line())); }
        if hr.dragged() { s.columns[c] = (w + hr.drag_delta().x).clamp(60.0, 900.0); }
        if hr.drag_stopped() { s.save(); }
        x += w;
    }
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, line()));
}

// ---------------------------------------------------------------- the virtualized view

#[allow(clippy::too_many_arguments)]
fn file_view(ui: &mut Ui, p: &mut Pane, icons: &mut Icons, thumbs: &mut Thumbs, s: &Settings, dragging: bool, touch: bool, bottom_pad: bool, k: usize, pane_bg: &egui::Response, cut: &std::collections::HashSet<String>, acts: &mut Vec<Act>) {
    let width = ui.available_width() - 10.0;
    build_layout(p, icons, s, width, ui.available_height());
    let mut sa = egui::ScrollArea::vertical().id_salt(("view", k)).auto_shrink([false, false]);
    if std::mem::take(&mut p.scroll_top) { sa = sa.vertical_scroll_offset(0.0); }
    let hover_target = crate::shell::dnd::HOVER.lock().unwrap().target.clone();
    let mut wanted_thumbs = 0usize;
    sa.show_viewport(ui, |ui, vp| {
        let extra = if bottom_pad { 72.0 } else { 8.0 };
        ui.set_min_size(vec2(width, p.layout.total + extra));
        let origin = ui.min_rect().min;
        let content_rect = Rect::from_min_size(origin + vp.min.to_vec2(), vp.size());
        // background first, so items (added later) win the hit test
        let bg_resp = ui.interact(content_rect, ui.scope_id().with(("bg", k)), if touch { Sense::click() } else { Sense::click_and_drag() });
        let press = ui.input(|i| i.pointer.press_origin());
        let may_box = ui.input(|i| i.pointer.primary_down()) && !touch && !dragging && p.band.is_none() && p.rename.is_none() && past_drag_threshold(ui);
        if may_box && (bg_resp.is_pointer_button_down_on() || pane_bg.is_pointer_button_down_on()) {
            if let Some(at) = press { band::begin(ui, p, at, origin); }
        }
        band::follow(ui, p, origin, ui.clip_rect());
        if (bg_resp.clicked() || pane_bg.clicked()) && !ui.input(|i| i.modifiers.ctrl || i.modifiers.shift) { p.clear_sel(); }
        if bg_resp.secondary_clicked() || bg_resp.long_touched() {
            if let Some(pos) = bg_resp.interact_pointer_pos() { p.clear_sel(); acts.push(Act::Menu(pos, Vec::new())); }
        }
        // keyboard scroll-to
        if let Some(pos) = p.scroll_to.take() {
            if let Some(r) = item_rect(p, pos, origin) {
                let mut r = r.expand(4.0);
                if bottom_pad { r.max.y += 60.0; } // clear of the selection bar
                ui.scroll_to_rect(r, None);
            }
        }
        let first = p.layout.tops.partition_point(|&t| t < vp.min.y).saturating_sub(1);
        let look_ahead = vp.height() * 0.6;
        let mut clicked: Option<(usize, egui::Modifiers)> = None;
        let mut thumbs_ahead: Vec<thumbs::Job> = Vec::new();
        for ri in first..p.layout.rows.len() {
            let top = p.layout.tops[ri];
            if top > vp.max.y + look_ahead { break; }
            let row = p.layout.rows[ri].clone();
            let on_screen = top <= vp.max.y && top + row_h(&p.layout, &row) >= vp.min.y;
            match row {
                Row::Header(label, count) => if on_screen {
                    let pos = origin + vec2(4.0, top + HEADER_H / 2.0 + 4.0);
                    ui.painter().text(pos, egui::Align2::LEFT_CENTER, label.to_string(), egui::FontId::new(16.0, egui::FontFamily::Name("bold".into())), TEXT);
                    ui.painter().text(pos + vec2(ui.painter().layout_no_wrap(label.clone(), egui::FontId::new(16.0, egui::FontFamily::Name("bold".into())), TEXT).size().x + 10.0, 0.0),
                        egui::Align2::LEFT_CENTER, format!("{count}"), egui::FontId::proportional(12.0), MUTED);
                },
                Row::Items(a, b) => {
                    for (c, pos) in (a as usize..b as usize).enumerate() {
                        let i = p.view[pos];
                        let rect = Rect::from_min_size(origin + vec2(c as f32 * (p.layout.cell.x + GAP), top), p.layout.cell);
                        if !on_screen {
                            if p.mode == ViewMode::Icons && s.thumbnails { if let Some(j) = thumb_job(p, i) { thumbs_ahead.push(j); } }
                            continue;
                        }
                        let mut e = p.shown()[i as usize].clone();
                        let path = || p.path_of(i);
                        // cut files are faded like hidden ones until they are pasted
                        if !cut.is_empty() && cut.contains(&path().to_string_lossy().to_lowercase()) { e.attrs |= fs::ATTR_HIDDEN; }
                        let id = ui.scope_id().with(("item", k, i));
                        let sense = if touch { Sense::click() } else { Sense::click_and_drag() };
                        let resp = ui.interact(rect, id, sense);
                        // a folder takes drops only well inside its tile: the gaps and edges between
                        // neighbouring folders are no target (accidental moves into a sibling)
                        if e.is_dir() && p.archive.is_none() { ZONES.lock().unwrap().push((rect.shrink(DROP_INSET), Target::Folder(path()))); }
                        let hot = e.is_dir() && hover_target.as_ref().is_some_and(|t| *t == Target::Folder(path()));
                        let selected = p.sel[i as usize];
                        let cursor = p.cursor == Some(pos);
                        paint_item(ui, p, icons, thumbs, s, &e, i, rect, selected, cursor, resp.hovered() || hot, &mut wanted_thumbs);
                        // inline rename box
                        if p.rename.as_ref().is_some_and(|r| r.idx == i) { rename_box(ui, p, rect, k, acts); }
                        if resp.clicked() { clicked = Some((pos, ui.input(|x| x.modifiers))); }
                        if resp.double_clicked() && !touch { acts.push(Act::Open(i, false)); }
                        if resp.middle_clicked() && (e.is_dir() || fs::kind_of(&e) == Kind::Archive) { acts.push(Act::Open(i, true)); }
                        if resp.secondary_clicked() || resp.long_touched() {
                            if !p.sel[i as usize] { p.select_only(pos); }
                            if let Some(pt) = resp.interact_pointer_pos() { acts.push(Act::Menu(pt, p.selected())); }
                        }
                        // our own drag start, not egui's (which also starts one after a 0.8 s still
                        // press): primary button held since the press on this item AND moved past
                        // Windows' drag rectangle (SM_CXDRAG/SM_CYDRAG at this DPI, at least 8 px);
                        // a finger swipe scrolls (touch: long-press selects, see the touch rules)
                        if !touch && !dragging && p.band.is_none() && p.rename.is_none() && resp.is_pointer_button_down_on() && past_drag_threshold(ui) {
                            // (the right button always picks up the file: it asks what to do when it is let go)
                            let right = ui.input(|i| i.pointer.secondary_down());
                            if right && (p.archive.is_some() || p.loc == Loc::Recycle) { continue; }
                            if let Some(at) = press.filter(|&at| !right && !p.sel[i as usize] && !on_content(ui, p, s, i, rect, at)) {
                                band::begin(ui, p, at, origin);
                                ui.ctx().request_repaint(); // it is followed from the next frame on
                                continue;
                            }
                            if !p.sel[i as usize] { p.select_only(pos); }
                            let paths = p.selected_paths();
                            let n = paths.len();
                            acts.push(Act::Drag(paths, n, right));
                        }
                        if resp.hovered() && !dragging && p.band.is_none() {
                            let tip = tooltip(&e, icons, p, i);
                            resp.on_hover_text_at_pointer(tip);
                        }
                    }
                }
            }
        }
        band::paint(ui, p, origin);
        if let Some((pos, m)) = clicked {
            let i = p.view[pos] as usize;
            if p.rename.as_ref().is_some_and(|r| r.idx as usize != i) { acts.push(Act::CommitRename); }
            if m.ctrl { p.sel[i] = !p.sel[i]; p.cursor = Some(pos); p.anchor = Some(pos); }
            else if m.shift { p.move_cursor(pos, true, false); }
            else if touch {
                // One UI: tap opens, unless we're in selection mode (something selected)
                if p.sel_count() > 0 { p.sel[i] = !p.sel[i]; p.cursor = Some(pos); } else { acts.push(Act::Open(i as u32, false)); }
            } else { p.select_only(pos); }
        }
        for j in thumbs_ahead { thumbs.prefetch(j); }
    });
}

/// Inset of a folder tile's drop zone (points).
const DROP_INSET: f32 = 6.0;

/// Has the mouse button, held since its press, moved far enough for a drag? See
/// shell::drag_rect_px (SM_CXDRAG/SM_CYDRAG at this DPI, at least 8 px). Holding still, however
/// long, is never a drag.
fn past_drag_threshold(ui: &Ui) -> bool {
    let (origin, now, down, ppp) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.pointer.primary_down() || i.pointer.secondary_down(), i.pixels_per_point()));
    let (Some(o), Some(n), true) = (origin, now, down) else { return false };
    let (cx, cy) = crate::shell::drag_rect_px(ppp);
    let d = (n - o) * ppp; // pixels
    d.x.abs() > cx as f32 || d.y.abs() > cy as f32
}

fn tooltip(e: &Entry, icons: &mut Icons, p: &Pane, i: u32) -> String {
    let mut t = format!("{}\nType: {}", e.name, icons.type_name(e));
    if !e.is_dir() { t += &format!("\nSize: {}", fs::size_label(e.size)); }
    t += &format!("\n{}: {}", if p.loc == Loc::Recycle { "Deleted" } else { "Modified" }, fs::date_label(e.mtime));
    if let Some(x) = &e.extra { if x.orig.starts_with("Content:") { t += &format!("\n{}", x.orig); } else { t += &format!("\nFrom: {}", x.orig); } }
    if p.search.is_some() { t += &format!("\nIn: {}", p.path_of(i).parent().map(|x| x.display().to_string()).unwrap_or_default()); }
    t
}

fn item_rect(p: &Pane, pos: usize, origin: Pos2) -> Option<Rect> {
    let ri = p.layout.rows.iter().position(|r| match r { Row::Items(a, b) => (*a as usize..*b as usize).contains(&pos), _ => false })?;
    let Row::Items(a, _) = p.layout.rows[ri] else { return None };
    let c = pos - a as usize;
    Some(Rect::from_min_size(origin + vec2(c as f32 * (p.layout.cell.x + GAP), p.layout.tops[ri]), p.layout.cell))
}

fn thumb_job(p: &Pane, i: u32) -> Option<thumbs::Job> {
    let e = &p.shown()[i as usize];
    // shell thumbnails only for photos and videos; every other type gets our own glyph
    if !matches!(fs::kind_of(e), Kind::Image | Kind::Raw | Kind::Video) || e.is_cloud() || p.archive.is_some() { return None; }
    let path = p.path_of(i);
    let network = fs::is_network(&path);
    Some(thumbs::Job { key: thumbs::key(&path, e.size, e.mtime), path, network })
}

/// Display name: extension hidden when the setting says so (never for folders).
fn display_name<'a>(e: &'a Entry, s: &Settings) -> &'a str {
    if s.show_ext { &e.name } else { e.split_name().0 }
}

#[allow(clippy::too_many_arguments)]
fn paint_item(ui: &Ui, p: &Pane, icons: &mut Icons, thumbs: &mut Thumbs, s: &Settings, e: &Entry, i: u32, rect: Rect, selected: bool, cursor: bool, hover: bool, wanted: &mut usize) {
    let painter = ui.painter_at(rect.expand(2.0));
    let fill = if selected { accent_bg() } else if hover { bg(3) } else { Color32::TRANSPARENT };
    let radius = if p.mode == ViewMode::Icons { 16 } else { 10 };
    if fill != Color32::TRANSPARENT { painter.rect_filled(rect, radius, fill); }
    if cursor { painter.rect_stroke(rect, radius, Stroke::new(1.0, if selected { accent() } else { line().gamma_multiply(2.0) }), egui::StrokeKind::Inside); }
    let dim = if e.is_hidden() { 0.5 } else { 1.0 };
    let tint = Color32::WHITE.gamma_multiply(dim);
    let name = display_name(e, s);
    let renaming = p.rename.as_ref().is_some_and(|r| r.idx == i);
    match p.mode {
        ViewMode::Details => {
            let ir = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(22.0, 22.0));
            paint_icon(&painter, icons, e, Size::Small, ir, tint, dim, || p.archive.is_none().then(|| p.path_of(i)));
            let cols = p.cols;
            let mut x = rect.left() + 40.0;
            let font = egui::FontId::proportional(13.5);
            let small = egui::FontId::proportional(12.5);
            let cell = |x: f32, w: f32| Rect::from_min_size(pos2(x + 8.0, rect.top()), vec2(w - 14.0, rect.height()));
            if !renaming { clipped_text(&painter, cell(x, cols[0]), name, font, TEXT.gamma_multiply(if e.is_hidden() { 0.6 } else { 1.0 })); }
            x += cols[0];
            if cols[1] > 0.0 { clipped_text(&painter, cell(x, cols[1]), &fs::date_label(e.mtime), small.clone(), MUTED); }
            x += cols[1];
            let third = if let Some(xx) = &e.extra { xx.orig.clone() }
                else if p.search.is_some() { p.path_of(i).parent().map(|d| d.display().to_string()).unwrap_or_default() }
                else { icons.type_name(e) };
            if cols[2] > 0.0 { clipped_text(&painter, cell(x, cols[2]), &third, small.clone(), MUTED); }
            x += cols[2];
            if !e.is_dir() {
                let r = cell(x, cols[3]);
                painter.text(pos2(r.right(), r.center().y), egui::Align2::RIGHT_CENTER, fs::size_label(e.size), small, MUTED);
            }
        }
        ViewMode::List => {
            let ir = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(22.0, 22.0));
            paint_icon(&painter, icons, e, Size::Small, ir, tint, dim, || p.archive.is_none().then(|| p.path_of(i)));
            if !renaming { clipped_text(&painter, Rect::from_min_max(pos2(rect.left() + 40.0, rect.top()), rect.max - vec2(8.0, 0.0)), name, egui::FontId::proportional(13.5), TEXT); }
        }
        ViewMode::Icons => {
            let pic = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(rect.width() - 16.0, rect.width() - 16.0));
            let mut drawn = false;
            if s.thumbnails {
                if let Some(job) = thumb_job(p, i) {
                    *wanted += 1;
                    if let Some((tex, size)) = thumbs.get(job) {
                        // fit inside the square, rounded One UI corners
                        let sc = (pic.width() / size.x).min(pic.height() / size.y);
                        let r = Rect::from_center_size(pic.center(), size * sc);
                        egui::Image::new((tex, size)).corner_radius(10).tint(tint).paint_at(ui, r);
                        if fs::kind_of(e) == Kind::Video { glyphs::play_badge(&painter, r.center(), 16.0); }
                        drawn = true;
                    }
                }
            }
            if !drawn {
                let big = pic.width() > 56.0;
                let isz = (pic.width() * 0.62).min(128.0);
                let ir = Rect::from_center_size(pic.center(), vec2(isz, isz));
                paint_icon(&painter, icons, e, if big { Size::Large } else { Size::Small }, ir, tint, dim, || p.archive.is_none().then(|| p.path_of(i)));
            }
            if !renaming {
                let tr = Rect::from_min_max(pos2(rect.left() + 6.0, pic.bottom() + 4.0), rect.max - vec2(6.0, 2.0));
                let g = tile_label(&painter, name, tr.width());
                painter.with_clip_rect(tr).galley(pos2(tr.center().x, tr.top()), g, TEXT);
            }
        }
    }
}

/// An entry's picture: its own icon (programs, shortcuts, icon files) once the shell delivered
/// it, otherwise — and always for folders and ordinary files — our vector glyph. Never blank.
#[allow(clippy::too_many_arguments)]
fn paint_icon(painter: &egui::Painter, icons: &mut Icons, e: &Entry, size: Size, r: Rect, tint: Color32, dim: f32, path: impl FnOnce() -> Option<PathBuf>) {
    // (no path: the file is inside an archive)
    match path().and_then(|p| icons.own_icon(e, size, || p)) {
        Some(t) => { painter.image(t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint); }
        None => glyphs::entry(painter, r, e, dim),
    }
}

const TILE_FONT: f32 = 13.0;

thread_local! {
    /// Shortened tile labels ("GalaxyInd…probe.bat") by (name, width): the search below runs once per name.
    static SHORT: std::cell::RefCell<std::collections::HashMap<(Box<str>, u32), String>> = Default::default();
}

/// A tile's name: centred, at most two lines; a name that doesn't fit loses its middle
/// ("GalaxyInd…probe.bat"), so the end and the extension stay readable.
fn tile_label(painter: &egui::Painter, name: &str, width: f32) -> std::sync::Arc<egui::Galley> {
    let job = |text: String, anywhere: bool| {
        let mut j = egui::text::LayoutJob::simple(text, egui::FontId::proportional(TILE_FONT), TEXT, width);
        j.halign = egui::Align::Center;
        j.wrap.break_anywhere = anywhere;
        j
    };
    let fits = |g: &egui::Galley| g.rows.len() <= 2;
    let g = painter.layout_job(job(name.to_string(), false));
    if fits(&g) { return g; }
    let g = painter.layout_job(job(name.to_string(), true));
    if fits(&g) { return g; }
    let key = (Box::<str>::from(name), width.to_bits());
    if let Some(s) = SHORT.with(|c| c.borrow().get(&key).cloned()) { return painter.layout_job(job(s, true)); }
    let chars: Vec<char> = name.chars().collect();
    // keep the extension plus a few characters before it
    let ext = name.rfind('.').map(|d| name[d..].chars().count()).filter(|&n| n <= 8).unwrap_or(0);
    let tail = (ext + 5).min(chars.len() / 2);
    let tail_s: String = chars[chars.len() - tail..].iter().collect();
    let (mut lo, mut hi) = (1usize, chars.len() - tail);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect::<String>() + "…" + &tail_s;
        if fits(&painter.layout_job(job(t, true))) { lo = mid; } else { hi = mid - 1; }
    }
    let short: String = chars[..lo].iter().collect::<String>() + "…" + &tail_s;
    SHORT.with(|c| { let mut c = c.borrow_mut(); if c.len() > 4000 { c.clear(); } c.insert(key, short.clone()); });
    painter.layout_job(job(short, true))
}

fn clipped_text(p: &egui::Painter, r: Rect, s: &str, font: egui::FontId, color: Color32) {
    let g = p.layout_no_wrap(s.to_string(), font.clone(), color);
    if g.size().x <= r.width() {
        p.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, color);
    } else {
        // ellipsis
        let mut job = egui::text::LayoutJob::simple_singleline(s.to_string(), font, color);
        job.wrap = egui::text::TextWrapping { max_width: r.width(), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let g = p.layout_job(job);
        p.galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, color);
    }
}

fn rename_box(ui: &mut Ui, p: &mut Pane, rect: Rect, k: usize, acts: &mut Vec<Act>) {
    let is_dir = p.rename.as_ref().is_some_and(|r| p.shown()[r.idx as usize].is_dir());
    let Some(r) = &mut p.rename else { return };
    let tr = match p.mode {
        ViewMode::Details => Rect::from_min_size(pos2(rect.left() + 40.0, rect.top() + 3.0), vec2(p.cols[0] - 8.0, rect.height() - 6.0)),
        ViewMode::List => Rect::from_min_max(pos2(rect.left() + 38.0, rect.top() + 3.0), rect.max - vec2(4.0, 3.0)),
        ViewMode::Icons => Rect::from_min_max(pos2(rect.left() + 2.0, rect.bottom() - 40.0), rect.max - vec2(2.0, 4.0)),
    };
    // one box per pane; not by index, which shifts when the folder changes (the box would lose focus)
    let id = egui::Id::unique(("rename", k));
    ui.painter().rect_filled(tr, 8, bg(1));
    ui.painter().rect_stroke(tr, 8, Stroke::new(1.5, accent()), egui::StrokeKind::Outside);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tr.shrink2(vec2(6.0, 2.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let resp = child.add(egui::TextEdit::singleline(&mut r.text).id(id).frame(egui::Frame::NONE).font(egui::FontId::proportional(13.5)).desired_width(f32::INFINITY));
    if r.fresh {
        r.fresh = false;
        resp.request_focus();
        // select the name without its extension, like Explorer
        let stem = match r.text.rfind('.') { Some(d) if d > 0 && !is_dir => r.text[..d].chars().count(), _ => r.text.chars().count() };
        if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
            st.store(ui.ctx(), id);
        }
    }
    if std::mem::take(&mut r.focus) { resp.request_focus(); return; }
    if let Some(e) = &r.error {
        let er = Rect::from_min_size(tr.left_bottom() + vec2(0.0, 4.0), vec2(tr.width().max(220.0), 26.0));
        ui.painter().rect_filled(er, 8, Color32::from_rgb(90, 24, 24));
        ui.painter().text(er.left_center() + vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, e, egui::FontId::proportional(12.0), Color32::WHITE);
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) { p.rename = None; return; }
    if resp.lost_focus() {
        // Tab goes on to the next file, Shift+Tab to the one before
        let (tab, back) = ui.input(|i| (i.key_pressed(egui::Key::Tab), i.modifiers.shift));
        acts.push(if tab { Act::RenameNext(back) } else { Act::CommitRename });
    }
}

/// Is `at` on the item's picture or its name? Those are what a drag picks up; from anywhere else
/// on the item it draws the selection box.
fn on_content(ui: &Ui, p: &Pane, s: &Settings, i: u32, rect: Rect, at: Pos2) -> bool {
    let e = &p.shown()[i as usize];
    let name = display_name(e, s);
    match p.mode {
        ViewMode::Icons => {
            let side = rect.width() - 16.0;
            let pic = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(side, side));
            // a thumbnail fills the square, an icon only its middle
            let icon = if s.thumbnails && thumb_job(p, i).is_some() { side } else { (side * 0.62).min(128.0) };
            let g = tile_label(ui.painter(), name, rect.width() - 12.0);
            let label = Rect::from_min_size(pos2(rect.center().x - g.size().x / 2.0, pic.bottom() + 4.0), g.size());
            Rect::from_center_size(pic.center(), vec2(icon, icon)).contains(at) || label.expand(3.0).contains(at)
        }
        ViewMode::Details | ViewMode::List => {
            let room = if p.mode == ViewMode::Details { p.cols[0] - 14.0 } else { rect.width() - 48.0 };
            let w = ui.painter().layout_no_wrap(name.to_string(), egui::FontId::proportional(13.5), TEXT).size().x.min(room);
            at.x < rect.left() + 40.0 + if p.mode == ViewMode::Details { 8.0 } else { 0.0 } + w + 4.0
        }
    }
}

/// One UI floating pill bar with the main actions for the selection.
fn selection_bar(ui: &mut Ui, app: &mut App, k: usize, pane_rect: Rect) {
    let p = &app.tabs[app.tab].panes[k];
    let n = p.sel_count();
    let recycle = p.loc == Loc::Recycle;
    let at = pos2(pane_rect.center().x, pane_rect.bottom() - 14.0);
    let mut act: Option<&'static str> = None;
    egui::Area::new(egui::Id::unique(("selbar", k))).order(egui::Order::Foreground).fixed_pos(at).pivot(egui::Align2::CENTER_BOTTOM).show(ui.ctx(), |ui| {
        floating_bar().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.add_space(10.0);
                ui.label(RichText::new(format!("{n} selected")).size(13.0).color(TEXT));
                ui.add_space(6.0);
                if p.archive.is_some() {
                    if bar_pill(ui, &format!("{}  Copy", ic::COPY), TEXT).clicked() { act = Some("copy"); }
                    if bar_pill(ui, &format!("{}  Extract", ic::UNZIP), TEXT).clicked() { act = Some("extract_selected"); }
                } else if recycle {
                    if bar_pill(ui, &format!("{}  Restore", ic::RESTORE), TEXT).clicked() { act = Some("restore"); }
                    if bar_pill(ui, &format!("{}  Delete", ic::DELETE), DANGER).clicked() { act = Some("delete_perm"); }
                } else {
                    if bar_pill(ui, &format!("{}  Copy", ic::COPY), TEXT).clicked() { act = Some("copy"); }
                    if bar_pill(ui, &format!("{}  Cut", ic::CUT), TEXT).clicked() { act = Some("cut"); }
                    if crate::shell::installed("GalaxyShare") && bar_pill(ui, &format!("{}  Share", ic::SHARE), TEXT).clicked() { act = Some("share"); }
                    if bar_pill(ui, &format!("{}  Delete", ic::DELETE), DANGER).clicked() { act = Some("delete"); }
                }
                let more = bar_pill(ui, ic::MORE, TEXT);
                if more.clicked() { act = Some("more"); }
                if bar_pill(ui, ic::CLOSE, MUTED).on_hover_text("Clear selection").clicked() { act = Some("clear"); }
            });
        });
    });
    match act {
        Some("restore") => app.restore(),
        Some("share") => chrome::share(app),
        Some("extract_selected") => app.extract_selected(),
        Some("more") => {
            let items = app.tabs[app.tab].panes[k].selected();
            app.menu = Some(Menu { pos: at - vec2(0.0, 60.0), pane: k, items, opened: std::time::Instant::now() });
        }
        Some("clear") => app.tabs[app.tab].panes[k].clear_sel(),
        Some(a) => app.run(a),
        None => {}
    }
}

// ---------------------------------------------------------------- internal drag & drop

/// How long the pointer must rest on a drop target before it takes the drop. Short enough not to
/// be noticed when you aim, long enough that sweeping over a neighbouring folder and letting go
/// (or the pointer jumping on release) doesn't move anything.
const DROP_ARM: std::time::Duration = std::time::Duration::from_millis(220);

/// Same drive (Explorer's rule: move on the same drive, copy across drives and to network shares)?
fn same_drive(a: &std::path::Path, b: &std::path::Path) -> bool {
    let root = |p: &std::path::Path| p.to_string_lossy().chars().take(2).collect::<String>().to_lowercase();
    !root(b).starts_with("\\\\") && root(a) == root(b)
}

/// The chip that follows the pointer during an item drag, the drop target's highlight, and the
/// drop when the button is released (only onto an armed target, see `DROP_ARM`).
pub fn drag_ghost(ctx: &egui::Context, app: &mut App) {
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    let Some(d) = &mut app.drag else { return };
    // the top-most zone under the pointer (folder tiles are added after their pane's background)
    let zone = ZONES.lock().unwrap().iter().rev().find(|(r, _)| r.contains(pos)).cloned();
    let lower = |p: &std::path::Path| p.to_string_lossy().to_lowercase();
    // never onto a dragged item itself, the folder it's already in, or inside a dragged folder
    let link = d.archive.is_none() && !crate::shell::recycle::is_binned(&d.paths[0]) && ctx.input(|i| i.modifiers.alt || i.modifiers.ctrl && i.modifiers.shift);
    let right = d.right;
    let zone = zone.filter(|(_, t)| match t {
        Target::Folder(f) => {
            let fl = lower(f);
            !d.paths.iter().any(|p| { let pl = lower(p); fl == pl || fl.starts_with(&format!("{pl}\\")) || !d.right && !link && p.parent().is_some_and(|x| lower(x) == fl) })
        }
        Target::Pin => d.archive.is_none() && d.paths.iter().all(|p| p.is_dir()),
        Target::RecycleBin => d.archive.is_none() && !d.paths.iter().any(|p| crate::shell::recycle::is_binned(p)),
    });
    let now = std::time::Instant::now();
    match (&zone, &d.over) {
        (Some((_, t)), Some((o, _))) if o == t => {}
        (Some((_, t)), _) => d.over = Some((t.clone(), now)),
        (None, _) => d.over = None,
    }
    let armed = d.over.as_ref().is_some_and(|(_, since)| now.duration_since(*since) >= DROP_ARM);
    let (copy_key, move_key) = ctx.input(|i| (i.modifiers.ctrl, i.modifiers.shift));
    let src0 = d.paths[0].clone();
    let inside = d.archive.is_some();
    let binned = crate::shell::recycle::is_binned(&src0);
    let copy_to = |f: &std::path::Path| inside || !binned && ( copy_key || (!move_key && !same_drive(&src0, f)));
    let what = if d.count == 1 { format!("'{}'", d.paths[0].file_name().unwrap_or_default().to_string_lossy()) } else { format!("{} items", d.count) };
    let hint = match zone.as_ref().map(|z| &z.1) {
        Some(Target::RecycleBin) => Some(format!("Delete {what}")),
        Some(Target::Pin) => Some("Pin to the sidebar".to_string()),
        Some(Target::Folder(f)) if right => Some(format!("Drop in {}", crate::app::folder_title(f))),
        Some(Target::Folder(f)) if link => Some(format!("{} in {}", if d.count == 1 { "Create shortcut" } else { "Create shortcuts" }, crate::app::folder_title(f))),
        Some(Target::Folder(f)) => Some(format!("{} to {}", if copy_to(f) { "Copy" } else { "Move" }, crate::app::folder_title(f))),
        None => None,
    };
    // highlight: a faint outline while the target arms, accent fill + outline once it takes the drop
    if let Some((r, _)) = &zone {
        let hl = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop_hl")));
        if armed {
            hl.rect_filled(*r, 14, accent().gamma_multiply(0.16));
            hl.rect_stroke(*r, 14, Stroke::new(2.5, accent()), egui::StrokeKind::Inside);
        } else {
            hl.rect_stroke(*r, 14, Stroke::new(1.0, accent().gamma_multiply(0.5)), egui::StrokeKind::Inside);
        }
    }
    // the chip: "Move to GalaxyShare" in accent once armed; otherwise just what is being dragged
    let (text, fill, col) = match (&hint, armed) {
        (Some(h), true) => (if d.count > 1 { format!("{h} · {what}") } else { h.clone() }, accent(), pal().on_accent),
        _ => (what.clone(), FROST, TEXT),
    };
    egui::Area::new(egui::Id::unique("ghost")).order(egui::Order::Tooltip).interactable(false).fixed_pos(pos + vec2(16.0, 16.0)).show(ctx, |ui| {
        egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, FROST_EDGE)).corner_radius(PILL).inner_margin(egui::Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(13.0).color(col)).extend());
        });
    });
    if !armed && zone.is_some() { ctx.request_repaint_after(DROP_ARM); }
    if ctx.input(|i| if right { i.pointer.secondary_released() } else { i.pointer.primary_released() }) {
        let d = app.drag.take().unwrap();
        match zone {
            Some((_, t)) if armed => {
                let how = match &t { Target::Folder(_) if link => How::Link, Target::Folder(f) if copy_to(f) => How::Copy, _ => How::Move };
                match (d.archive, t) {
                    (Some(a), Target::Folder(dst)) => { let inner = d.paths.iter().filter_map(|p| p.strip_prefix(&a).ok()).map(|p| p.to_path_buf()).collect(); app.take(a, inner, crate::app::To::Folder(dst, true)); }
                    (_, t) => app.drop_any(d.paths, t, how, right),
                }
            }
            Some(_) => app.toast("Nothing moved: rest on a folder until it lights up, then let go."),
            None => app.drag_let_go(),
        }
    }
}

// ---------------------------------------------------------------- Home

fn home(ui: &mut Ui, app: &mut App, acts: &mut Vec<Act>) {
    // one centred column of at most 720 px (SUITE.md layout width rule)
    let avail = ui.available_rect_before_wrap();
    let w = avail.width().min(720.0);
    let r = Rect::from_min_size(pos2(avail.center().x - w / 2.0, avail.top()), vec2(w, avail.height()));
    let mut col = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min)));
    let ui = &mut col;
    egui::ScrollArea::vertical().id_salt("home").auto_shrink([false, false]).show(ui, |ui| {
        ui.label(bold("Folders", 16.0));
        ui.add_space(8.0);
        let folders: Vec<(String, &'static str, PathBuf)> = app.known.iter().map(|(n, g, p)| (n.to_string(), *g, p.clone()))
            .chain(app.settings.pinned.iter().map(|p| (crate::app::folder_title(p), ic::PIN, p.clone()))).collect();
        let w = ui.available_width();
        let cw = 168.0;
        let cols = ((w + 10.0) / (cw + 10.0)).floor().max(1.0) as usize;
        let cw = (w - 10.0 * (cols - 1) as f32) / cols as f32;
        for chunk in folders.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for (name, glyph, path) in chunk {
                    let (r, resp) = ui.allocate_exact_size(vec2(cw, 84.0), Sense::click());
                    ui.painter().rect_filled(r, 20, if resp.hovered() { bg(4) } else { bg(3) });
                    ui.painter().circle_filled(r.left_top() + vec2(30.0, 30.0), 17.0, accent_bg());
                    ui.painter().text(r.left_top() + vec2(30.0, 30.0), egui::Align2::CENTER_CENTER, *glyph, egui::FontId::proportional(15.0), accent_text());
                    ui.painter().text(r.left_bottom() + vec2(14.0, -18.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(13.5), TEXT);
                    ZONES.lock().unwrap().push((r, Target::Folder(path.clone())));
                    if resp.clicked() { acts.push(Act::Navigate(Loc::Folder(path.clone()))); }
                    resp.on_hover_text(path.display().to_string());
                }
            });
            ui.add_space(10.0);
        }
        ui.add_space(8.0);
        ui.label(bold("Storage", 16.0));
        ui.add_space(8.0);
        let dw = 250.0f32.min(w);
        let dcols = ((w + 10.0) / (dw + 10.0)).floor().max(1.0) as usize;
        let dw = (w - 10.0 * (dcols - 1) as f32) / dcols as f32;
        for chunk in app.drives.clone().chunks(dcols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for d in chunk {
                    let (r, resp) = ui.allocate_exact_size(vec2(dw, 78.0), Sense::click());
                    ui.painter().rect_filled(r, 20, if resp.hovered() { bg(4) } else { bg(3) });
                    let glyph = match d.kind { fs::drives::DriveKind::Removable => ic::SD, fs::drives::DriveKind::Network => ic::NETWORK, _ => ic::DRIVE };
                    ui.painter().text(r.left_top() + vec2(18.0, 22.0), egui::Align2::LEFT_CENTER, glyph, egui::FontId::proportional(16.0), accent_text());
                    ui.painter().text(r.left_top() + vec2(44.0, 22.0), egui::Align2::LEFT_CENTER, d.title(), egui::FontId::proportional(13.5), TEXT);
                    let bar = Rect::from_min_size(r.left_top() + vec2(18.0, 40.0), vec2(r.width() - 36.0, 8.0));
                    ui.painter().rect_filled(bar, PILL, bg(1));
                    let sub = match d.space {
                        Some((free, total)) => {
                            let used = 1.0 - free as f32 / total.max(1) as f32;
                            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2((bar.width() * used).max(8.0), bar.height())), PILL, if used > 0.9 { DANGER } else { accent() });
                            format!("{} free of {}", fs::size_label(free), fs::size_label(total))
                        }
                        None if d.unavailable => "Not responding".into(),
                        None => "…".into(),
                    };
                    ui.painter().text(r.left_top() + vec2(18.0, 62.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(11.5), MUTED);
                    ZONES.lock().unwrap().push((r, Target::Folder(d.root.clone())));
                    if resp.clicked() { acts.push(Act::Navigate(Loc::Folder(d.root.clone()))); }
                }
            });
            ui.add_space(10.0);
        }
        let recent = app.recent.lock().unwrap().clone();
        if !recent.is_empty() {
            ui.add_space(8.0);
            ui.label(bold("Recent files", 16.0));
            ui.add_space(6.0);
            for (name, lnk, t) in recent {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 10, bg(3)); }
                let ext = name.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
                let ir = Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), vec2(22.0, 22.0));
                // programs, shortcuts and folders show the Recent shortcut's own icon, the rest our glyph
                let own = if crate::icons::per_file(&ext) || ext.is_empty() || ext.len() > 5 { app.icons.own_icon_of((lnk.clone(), 0), Size::Small) } else { None };
                match own {
                    Some(tex) => { ui.painter().image(tex, ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
                    None => glyphs::file(ui.painter(), ir, &ext, 1.0),
                }
                clipped_text(ui.painter(), Rect::from_min_max(r.min + vec2(44.0, 0.0), r.max - vec2(170.0, 0.0)), &name, egui::FontId::proportional(13.5), TEXT);
                ui.painter().text(r.right_center() - vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, fs::date_label(t), egui::FontId::proportional(12.0), MUTED);
                if resp.double_clicked() || (resp.clicked() && app.touch) { crate::shell::open(app.hwnd, lnk.clone()); }
            }
        }
        ui.add_space(20.0);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn columns_fit() {
        let all = [340.0, 150.0, 150.0, 100.0];
        assert_eq!(super::fit(all, 740.0), all);
        assert_eq!(super::fit(all, 600.0), [200.0, 150.0, 150.0, 100.0]);
        // no room for the type: it goes, and the name gets what is left of it
        assert_eq!(super::fit(all, 500.0), [250.0, 150.0, 0.0, 100.0]);
        assert_eq!(super::fit(all, 300.0), [200.0, 0.0, 0.0, 100.0]);
        assert_eq!(super::fit(all, 250.0), [180.0, 0.0, 0.0, 100.0]);
    }
}
