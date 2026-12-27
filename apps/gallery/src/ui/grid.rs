//! Library: Windows 11 navigation pane (sources + scan status) and the virtualized, date-grouped
//! thumbnail grid. Only rows on screen are laid out and drawn, so 50,000 items scroll like 50.

use std::cell::RefCell;

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use super::rows::{self, Row, RowKind};
use crate::app::{App, Ask, Filter, Sort, Source};
use galaxy_picker::index::{self, Kind};

// One UI Gallery: a tight photo grid (4 px), date headers on the 4/8 scale
const GAP: f32 = 4.0;
const HEADER_H: f32 = 48.0;

#[derive(Default)]
struct Layout { generation: u64, cols: usize, cell: f32, rows: Vec<Row>, total: f32 }

thread_local! { static LAYOUT: RefCell<Layout> = RefCell::new(Layout::default()); }

pub fn ui(ui: &mut Ui, app: &mut App) {
    app.poll_ai();
    app.poll_copies();
    app.poll_outside();
    if app.view_dirty && (app.view_built.elapsed().as_millis() > 400 || app.view.ids.is_empty() || !app.progress.active) {
        app.rebuild_view();
    } else if app.view_dirty {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(450));
    }
    let side_fill = glass(bg(1), app);
    egui::Panel::left("places").exact_size(262.0).resizable(false).show_separator_line(false)
        .frame(egui::Frame::new().fill(side_fill).inner_margin(egui::Margin { left: 12, right: 8, top: 12, bottom: 12 }))
        .show(ui, |ui| sidebar(ui, app));
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(side_fill).inner_margin(egui::Margin { left: 4, right: 16, top: 12, bottom: 16 }))
        .show(ui, |ui| content(ui, app));
}

// ---------------------------------------------------------------- sidebar

fn sidebar(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
        ui.painter().rect_filled(r, 10.0, accent());
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "\u{E91B}", egui::FontId::proportional(15.0), pal().on_accent);
        ui.add_space(4.0);
        ui.label(bold("Cosmos Gallery", 16.0));
    });
    ui.add_space(16.0);
    let bottom_h = 150.0 + if app.perf_hud { 20.0 } else { 0.0 };
    let list_h = (ui.available_height() - bottom_h).max(120.0);
    egui::ScrollArea::vertical().id_salt("places_scroll").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut pick: Option<Source> = None;
        let mut ask = None;
        let mut copies = false;
        // sections: Library, Albums, Cameras & cards, Folders; Albums and Folders end with their "add" row
        let of = |p: &crate::app::Place| match (&p.source, p.removable) {
            (Source::Album(_), _) => 1,
            (Source::Camera(_), _) | (_, true) => 2,
            (Source::Folder(d), _) if app.settings.folders.contains(d) => 3,
            _ => 0,
        };
        for sec in 0..4 {
            let mut rows = app.places.iter().filter(|p| of(p) == sec).peekable();
            if sec == 2 && rows.peek().is_none() { continue; }
            if sec > 0 {
                ui.add_space(12.0);
                section_label(ui, ["", "Albums", "Cameras & cards", "Folders"][sec]);
            }
            for p in rows {
                let r = nav_row(ui, p.icon, &p.name, Some(p.count), app.source == p.source);
                if r.clicked() { pick = Some(p.source.clone()); }
                if let Source::Album(id) = p.source { r.context_menu(|ui| if let Some(a) = album_menu(ui, id, &p.name) { ask = Some(a); }); }
            }
            if sec == 0 && nav_row(ui, ic::COPY, "Copies", None, app.source == Source::Copies).on_hover_text("Find photos and videos that are on this PC more than once").clicked() { copies = true; }
            if sec == 1 && nav_row(ui, ic::ADD, "New album…", None, false).on_hover_text("Collect photos and videos from any folder. They stay where they are.").clicked() {
                ask = Some(Ask::Name { id: None, name: String::new(), add: Vec::new() });
            }
        }
        if ask.is_some() { app.ask = ask; }
        if nav_row(ui, ic::ADD, "Add folder…", None, false).on_hover_text("Show a folder here (e.g. your NX300M imports). It is always scanned.").clicked() {
            if let Some(d) = pick_folder() { app.add_folder(d); }
        }
        if let Some(s) = pick { app.set_source(s); }
        if copies { app.find_copies(); }
    });
    // ---- status card at the bottom
    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            status_card(ui, app);
        });
    });
}

/// Rename or delete an album (right-click in the list, ⋯ next to its title).
fn album_menu(ui: &mut Ui, id: u64, name: &str) -> Option<Ask> {
    ui.set_max_width(300.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut a = None;
    if menu_item(ui, ic::RENAME, "Rename album", false) { a = Some(Ask::Name { id: Some(id), name: name.to_string(), add: Vec::new() }); }
    if menu_item(ui, ic::DELETE, "Delete album", true) { a = Some(Ask::DeleteAlbum(id)); }
    if a.is_some() { ui.close(); }
    a
}

/// Small grey group title, aligned with the row icons.
fn section_label(ui: &mut Ui, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    ui.painter().text(r.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), MUTED);
}

/// One sidebar row: One UI selected state (accent-tinted pill, accent icon + text), one line,
/// long names end in "…" (full name in the tooltip) instead of wrapping out of the row.
pub fn nav_row(ui: &mut Ui, icon: &str, name: &str, count: Option<usize>, on: bool) -> egui::Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::click());
    let p = ui.painter();
    let pill = r.shrink2(vec2(0.0, 2.0));
    if on { p.rect_filled(pill, PILL, accent_bg()); } else if resp.hovered() { p.rect_filled(pill, PILL, bg(3)); }
    p.text(r.left_center() + vec2(18.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(16.0), if on { accent() } else { MUTED });
    let count_w = if count.is_some() { 52.0 } else { 16.0 };
    let max_w = (w - 48.0 - count_w).max(20.0);
    let col = if on { accent_text() } else { TEXT };
    let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), egui::FontId::proportional(14.0), col);
    job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let galley = p.layout_job(job);
    let cut = galley.size().x >= max_w - 1.0;
    p.galley(pos2(r.min.x + 48.0, r.center().y - galley.size().y / 2.0), galley, col);
    if let Some(n) = count {
        p.text(r.right_center() - vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, short_count(n), egui::FontId::proportional(12.5), MUTED);
    }
    if cut { resp.on_hover_text(name) } else { resp }
}

fn short_count(n: usize) -> String {
    if n >= 10_000 { format!("{:.1}k", n as f32 / 1000.0) } else { thousands(n) }
}

pub fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) { out.push(','); }
        out.push(c);
    }
    out
}

fn status_card(ui: &mut Ui, app: &mut App) {
    let pr = &app.progress;
    let title = if pr.paused { "Paused to save battery".to_string() }
        else if pr.active && pr.probing > 0 { format!("Reading details… {} left", thousands(pr.probing)) }
        else if pr.active { "Scanning this PC…".to_string() }
        else { "Up to date".to_string() };
    ui.label(bold(title, 13.0));
    // progress rail (moves with each scan update; no animation loop)
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(4));
    if pr.active {
        let t = (pr.dirs % 60) as f32 / 60.0;
        let seg = Rect::from_min_size(pos2(r.min.x + t * r.width() * 0.7, r.min.y), vec2(r.width() * 0.3, r.height()));
        ui.painter().rect_filled(seg, PILL, accent());
    } else {
        ui.painter().rect_filled(r, PILL, accent().gamma_multiply(0.35));
    }
    ui.label(RichText::new(format!("{} photos · {} videos", thousands(app.counts.0), thousands(app.counts.1))).size(12.5).color(MUTED));
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{}  Hidden: {}", ic::HIDDEN, thousands(app.hidden_count))).size(12.5).color(MUTED))
            .on_hover_text("Thumbnails, caches, icons and game/app images that were found on this PC but aren't real photos or videos.");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let showing = app.source == Source::Hidden;
            let b = egui::Button::new(RichText::new(if showing { "Back" } else { "Show" }).size(13.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(64.0, 32.0));
            if app.hidden_count > 0 && ui.add(b).clicked() { app.set_source(if showing { Source::All } else { Source::Hidden }); }
        });
    });
    // no battery readout here (the taskbar has one); only say when the battery holds work back
    if crate::power::throttle() && !app.progress.paused { ui.label(RichText::new("Background work paused to save battery").size(12.5).color(MUTED)); }
    if app.perf_hud {
        ui.label(RichText::new(format!("{:.0} fps · {:.0} MB RAM · {} thumbs", app.perf.0, app.perf.1, app.thumbs.len())).size(12.5).color(accent_text()));
    }
}

pub fn pick_folder() -> Option<std::path::PathBuf> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Shell::*;
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let o = d.GetOptions().ok()?;
        d.SetOptions(o | FOS_PICKFOLDERS).ok()?;
        d.Show(None).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(std::path::PathBuf::from)
    }
}

// ---------------------------------------------------------------- content

fn content(ui: &mut Ui, app: &mut App) {
    let title = match &app.source {
        Source::All => "Gallery".to_string(),
        Source::Hidden => "Hidden files".to_string(),
        Source::Ai(_) => "Search".to_string(),
        Source::Copies => "Copies".to_string(),
        s => app.places.iter().find(|p| p.source == *s).map(|p| p.name.clone()).unwrap_or_else(|| match s {
            // restored from the last session, before the sidebar knows it
            Source::Folder(d) => d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| d.display().to_string()),
            Source::Camera(c) => format!("Camera ({})", c.trim_start_matches("SAMSUNG ").trim()),
            Source::Favourites => "Favourites".to_string(),
            Source::Album(id) => app.marks.album(*id).map(|a| a.name.clone()).unwrap_or_default(),
            _ => String::new(),
        }),
    };
    let sub = match &app.source {
        Source::All => "All photos and videos".to_string(),
        Source::Hidden => "Found on this PC but probably not your photos. Right-click → \"Always include this folder\" if something belongs here.".into(),
        Source::Folder(d) => d.display().to_string(),
        Source::Camera(c) => format!("Shot with {c}"),
        Source::Favourites => format!("Everything with a heart{}", not_here(app, app.marks.favourites())),
        Source::Album(id) => format!("Your album · the files stay in their folders{}", app.marks.album(*id).map(|a| not_here(app, &a.items)).unwrap_or_default()),
        Source::Ai(q) => format!("Photos that show “{q}” · found on this PC by Cosmos Index"),
        Source::Copies if app.copies.busy => format!("Comparing… {} of {}", thousands(app.copies.done.load(std::sync::atomic::Ordering::Relaxed)), thousands(app.copies.total)),
        Source::Copies => "The same file more than once. The first of each is the one to keep. Memory cards are left out.".into(),
    };
    // ---- header: subtitle + big title, search pill, sort, settings
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(bold(title, 28.0));
            ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(MUTED)).truncate());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Max), |ui| {
            if icon_button(ui, ic::SETTINGS, "Settings (Ctrl+,)").clicked() { app.settings_open = true; }
            if app.upd.chip(ui) { app.quit = true; }
            if let Source::Album(id) = app.source {
                let more = icon_button(ui, ic::MORE, "Rename or delete this album");
                egui::Popup::menu(&more).show(|ui| {
                    ui.set_min_width(220.0);
                    ui.set_max_width(300.0);
                    let name = app.marks.album(id).map(|a| a.name.clone()).unwrap_or_default();
                    if let Some(a) = album_menu(ui, id, &name) { app.ask = Some(a); }
                });
            }
            let sort = ui.add(egui::Button::new(RichText::new(format!("{}  {}", ic::SORT, short_sort(app.settings.sort))).size(14.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 40.0))).on_hover_text("Sort");
            egui::Popup::menu(&sort).show(|ui| {
                ui.set_min_width(220.0);
                ui.set_max_width(300.0);
                for s in Sort::ALL {
                    let on = app.settings.sort == s;
                    if menu_item(ui, if on { ic::CHECK } else { "" }, s.name(), false) { app.settings.sort = s; app.view_dirty = true; app.save_settings(); ui.close(); }
                }
                menu_sep(ui);
                let on = app.settings.raw_with_jpeg;
                if menu_item(ui, if on { ic::CHECK } else { "" }, "RAW and JPEG as one photo", false) { app.settings.raw_with_jpeg = !on; app.view_dirty = true; app.save_settings(); ui.close(); }
            });
            if icon_button(ui, ic::OPEN, "Open photos or videos… (Ctrl+O)").clicked() {
                app.picker = Some(galaxy_picker::Picker::open(galaxy_picker::Filter::All, true).styled(crate::ui::picker_look()));
            }
            let mut w = ui.visuals_mut().widgets.clone();
            for s in [&mut w.inactive, &mut w.hovered, &mut w.active] { s.corner_radius = PILL; }
            ui.visuals_mut().widgets = w;
            // with Cosmos Index installed, Enter searches by content ("cat on a tree"); typing filters by name/camera/date
            let hint = if app.sib.index { format!("{}  Search your photos: e.g. cat on a tree", ic::SEARCH) } else { format!("{}  Search camera, place, date", ic::SEARCH) };
            let te = egui::TextEdit::singleline(&mut app.search).hint_text(hint).desired_width(if app.sib.index { 330.0 } else { 280.0 }).margin(vec2(14.0, 9.0));
            let r = ui.add(te).on_hover_text(if app.sib.index { "Type to filter by name, camera or date. Press Enter to search by what is in the photo (Cosmos Index)." } else { "Filter by name, folder, camera or date" });
            if app.focus_search { r.request_focus(); app.focus_search = false; }
            if r.changed() { app.view_dirty = true; app.scroll_to_top = true; }
            if app.sib.index && r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !app.search.trim().is_empty() {
                let q = app.search.trim().to_string();
                app.search.clear();
                app.ai_search(q);
            }

        });
    });
    ui.add_space(16.0);
    // ---- filter chips + thumbnail size
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (f, n) in [(Filter::All, "All"), (Filter::Photos, "Photos"), (Filter::Videos, "Videos"), (Filter::Raw, "RAW")] {
            if chip(ui, n, app.filter == f).clicked() && app.filter != f { app.filter = f; app.view_dirty = true; app.scroll_to_top = true; }
        }
        if app.source == Source::Copies {
            let extra = app.extra_copies();
            if !extra.is_empty() {
                let size: u64 = extra.iter().map(|i| app.items[*i as usize].e.size).sum();
                if chip(ui, "Select the extra copies", false).on_hover_text("All but the first of each. Look them over, then choose Delete.").clicked() { app.selected = extra.clone(); }
                ui.label(RichText::new(format!("{} extra · {}", thousands(extra.len()), crate::ui::viewer::human_size(size))).size(13.0).color(MUTED));
            }
        }
        // (scan state lives in the sidebar card only: no second "scanning…" here)
        ui.add_space(4.0);
        ui.label(RichText::new(format!("{} items", thousands(app.view.ids.len()))).size(13.0).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let r = chunky_slider(ui, &mut app.settings.tile, 90.0..=280.0, 170.0).on_hover_text("Thumbnail size (Ctrl + / Ctrl −)");
            if r.drag_stopped() || r.clicked() { app.save_settings(); }
            ui.label(RichText::new("\u{E8B9}").color(MUTED));
        });
    });
    ui.add_space(16.0);
    // ---- the grid card
    let card_rect = ui.available_rect_before_wrap();
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(26).inner_margin(egui::Margin { left: 16, right: 8, top: 8, bottom: 12 }).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        grid(ui, app);
    });
    action_bar(ui, app, card_rect);
}

/// " · 3 not found right now" for entries without a photo in the gallery (card taken out, deleted elsewhere).
fn not_here(app: &App, marks: &[crate::collections::Mark]) -> String {
    let n = marks.iter().filter(|m| !m.deleted).count().saturating_sub(app.places.iter().find(|p| p.source == app.source).map_or(0, |p| p.count));
    if n == 0 || !app.scanned { String::new() } else { format!(" · {} not found right now", thousands(n)) }
}

fn short_sort(s: Sort) -> &'static str { match s { Sort::Newest => "Newest", Sort::Oldest => "Oldest", Sort::Name => "Name", Sort::Size => "Size" } }

fn build_layout(l: &mut Layout, app: &App, width: f32) {
    let tile = app.settings.tile;
    let cols = ((width + GAP) / (tile + GAP)).floor().max(1.0) as usize;
    let cell = ((width - GAP * (cols as f32 - 1.0)) / cols as f32).floor();
    if l.generation == app.view.generation && l.cols == cols && (l.cell - cell).abs() < 0.5 { return; }
    l.generation = app.view.generation;
    l.cols = cols;
    l.cell = cell;
    l.rows.clear();
    let mut y = 0.0;
    let n = app.view.ids.len();
    for (gi, &(start, _)) in app.view.groups.iter().enumerate() {
        let end = app.view.groups.get(gi + 1).map(|g| g.0).unwrap_or(n);
        l.rows.push(Row { y, h: HEADER_H, kind: RowKind::Header(gi) });
        y += HEADER_H;
        let mut s = start;
        while s < end {
            let e = (s + cols).min(end);
            l.rows.push(Row { y, h: cell + GAP, kind: RowKind::Tiles(s, e) });
            y += cell + GAP;
            s = e;
        }
        y += 8.0;
    }
    l.total = y;
}

fn grid(ui: &mut Ui, app: &mut App) {
    if app.view.ids.is_empty() {
        let ai_msg = match (&app.source, app.ai_busy, &app.ai_error) {
            (Source::Ai(_), true, _) => Some("Searching your photos…".to_string()),
            (Source::Ai(_), false, Some(e)) => Some(format!("Cosmos Index: {e}")),
            (Source::Ai(_), false, None) => Some("No photos match. Cosmos Index may still be learning your photos (it works on AC power when the laptop is idle).".to_string()),
            (Source::Copies, ..) if app.copies.busy => Some("Comparing your photos and videos…".to_string()),
            _ => None,
        };
        if let Some(m) = ai_msg { empty_state(ui, ic::SEARCH, &m); return; }
        let msg = if app.progress.active { "Looking for photos and videos on this PC…" }
            else if !app.search.is_empty() { "Nothing matches your search." }
            else if app.source == Source::Copies { "Nothing is here twice." }
            else if app.source == Source::Hidden { "Nothing hidden." }
            else if app.source == Source::Favourites { "No favourites yet. Click the heart on a photo, or press H while it is open." }
            else if matches!(app.source, Source::Album(_)) { "This album is empty. Select photos anywhere in the gallery, then choose “Add to album”." }
            else { "No photos or videos here yet." };
        let icon = if app.progress.active { ic::REFRESH } else if !app.search.is_empty() { ic::SEARCH } else if app.source == Source::Favourites { ic::HEART } else { "\u{EB9F}" };
        empty_state(ui, icon, msg);
        return;
    }
    let width = ui.available_width() - 8.0;
    let mut sa = egui::ScrollArea::vertical().id_salt(("grid", format!("{:?}{:?}", app.source, app.filter))).auto_shrink([false, false]);
    if app.scroll_to_top { sa = sa.vertical_scroll_offset(0.0); app.scroll_to_top = false; app.restore_top = None; }
    LAYOUT.with(|l| {
        let mut l = l.borrow_mut();
        build_layout(&mut l, app, width);
        let l = &*l;
        // first grid after a start: back to the row that was on top (with its date header, if it has one right above)
        if let Some(pos) = app.restore_top.take().and_then(|p| app.by_path.get(&p).copied()).and_then(|id| app.view.ids.iter().position(|x| *x == id)) {
            if let Some(y) = rows::offset_of(&l.rows, pos) { sa = sa.vertical_scroll_offset(y); }
        }
        let mut top_item = None;
        let mut clicked: Option<(u32, bool)> = None;
        let mut menu_action: Option<(u32, &'static str)> = None;
        let mut heart: Option<u32> = None;
        let mut visible: Vec<u32> = Vec::new();
        let mut ahead: Vec<u32> = Vec::new();
        sa.show_viewport(ui, |ui, vp| {
            ui.set_min_size(vec2(width, l.total));
            let origin = ui.min_rect().min;
            // first row overlapping the viewport (binary search on y)
            let first = l.rows.partition_point(|r| r.y + r.h < vp.min.y);
            let preload = vp.height() * 0.8;
            top_item = rows::top_photo(&l.rows, vp.min.y, l.cell).map(|i| app.view.ids[i]);
            for row in &l.rows[first.saturating_sub(2)..] {
                if row.y > vp.max.y + preload { break; }
                let on_screen = row.y + row.h >= vp.min.y && row.y <= vp.max.y;
                match row.kind {
                    RowKind::Header(gi) => if on_screen {
                        let (_, label) = &app.view.groups[gi];
                        // album/date header: bold 17 on the left, sitting 12 px above its photos
                        let pos = origin + vec2(4.0, row.y + HEADER_H - 12.0);
                        ui.painter().text(pos, egui::Align2::LEFT_BOTTOM, label, egui::FontId::new(17.0, egui::FontFamily::Name("bold".into())), TEXT);
                    },
                    RowKind::Tiles(s, e) => {
                        for (c, i) in (s..e).enumerate() {
                            let id = app.view.ids[i];
                            if !on_screen {
                                if !app.thumbs.contains_key(&id) && !app.thumb_failed.contains(&id) { ahead.push(id); }
                                continue;
                            }
                            let rect = Rect::from_min_size(origin + vec2(c as f32 * (l.cell + GAP), row.y), vec2(l.cell, l.cell));
                            let mut resp = ui.interact(rect, egui::Id::unique(("tile", id)), Sense::click());
                            if let Some(j) = &app.items[id as usize].e.junk { resp = resp.on_hover_text(format!("Hidden because: {j}")); }
                            if app.source == Source::Copies { resp = resp.on_hover_text(app.path_of(id).display().to_string()); }
                            if resp.clicked() {
                                // the round check mark in the corner selects without opening
                                let on_check = resp.interact_pointer_pos().is_some_and(|p| p.distance(rect.right_top() + vec2(-17.0, 17.0)) < 16.0);
                                let toggle = on_check || ui.input(|i| i.modifiers.command) || !app.selected.is_empty();
                                // so does the heart: it marks a favourite (while selecting, every click selects)
                                let on_heart = !toggle && resp.interact_pointer_pos().is_some_and(|p| p.distance(heart_pos(rect)) < 15.0);
                                if on_heart { heart = Some(id); } else { clicked = Some((id, toggle)); }
                            }
                            if resp.long_touched() { clicked = Some((id, true)); }
                            tile(ui, app, rect, id, resp.hovered());
                            resp.context_menu(|ui| { if let Some(a) = tile_menu(ui, app, id) { menu_action = Some((id, a)); } });
                            if !app.thumbs.contains_key(&id) && !app.thumb_failed.contains(&id) { visible.push(id); }
                        }
                    }
                }
            }
        });
        app.top_item = top_item;
        // most urgent last: rows ahead first, then the visible ones bottom-up (top-left served first)
        let mut want = ahead;
        want.extend(visible.into_iter().rev());
        app.want = want;
        if let Some((id, toggle)) = clicked {
            if toggle {
                if let Some(p) = app.selected.iter().position(|x| *x == id) { app.selected.remove(p); } else { app.selected.push(id); }
            } else {
                let list = app.view.ids.clone();
                app.open_item(id, list);
            }
        }
        if let Some(id) = heart { app.toggle_fav(&[id]); }
        if let Some((id, a)) = menu_action { run_menu(app, id, a); }
    });
}

/// Calm, centred empty state: a soft accent circle with an icon and one line of text.
fn empty_state(ui: &mut Ui, icon: &str, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.3).max(24.0));
        let (r, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 32.0, accent_bg());
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(26.0), accent_text());
        ui.add_space(16.0);
        ui.set_max_width(420.0);
        ui.label(RichText::new(text).size(15.0).color(MUTED));
    });
}

/// Centre of the heart in a tile's bottom left corner.
fn heart_pos(tile: Rect) -> egui::Pos2 { tile.left_bottom() + vec2(17.0, -17.0) }

fn tile(ui: &Ui, app: &mut App, rect: Rect, id: u32, hovered: bool) {
    let p = ui.painter();
    let r = CornerRadius::same(8);
    let frame = app.frame;
    p.rect_filled(rect, r, bg(3));
    if let Some(t) = app.thumbs.get_mut(&id) {
        t.used = frame;
        let [w, h] = t.size;
        let uv = if w > h { let d = (1.0 - h / w) / 2.0; Rect::from_min_max(pos2(d, 0.0), pos2(1.0 - d, 1.0)) }
                 else { let d = (1.0 - w / h) / 2.0; Rect::from_min_max(pos2(0.0, d), pos2(1.0, 1.0 - d)) };
        egui::Image::new((t.tex, rect.size())).uv(uv).corner_radius(r).paint_at(ui, rect);
    } else {
        // loading (or no picture possible): the file type, so the tile is never just grey
        let failed = app.thumb_failed.contains(&id);
        let icon = match app.items[id as usize].e.kind { Kind::Video => ic::VIDEO, Kind::Raw => ic::CAMERA, Kind::Image => "\u{EB9F}" };
        let col = if failed { MUTED } else { MUTED.gamma_multiply(0.45) };
        p.text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional((rect.width() * 0.2).clamp(16.0, 30.0)), col);
    }
    let e = &app.items[id as usize].e;
    if e.kind == Kind::Video {
        let label = if e.duration > 0.0 { index::duration_label(e.duration) } else { ic::PLAY.to_string() };
        galaxy_picker::badge(p, rect.right_bottom() + vec2(-6.0, -6.0), egui::Align2::RIGHT_BOTTOM, &label, Color32::from_black_alpha(155));
    } else if e.kind == Kind::Raw {
        galaxy_picker::badge(p, rect.left_top() + vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "RAW", RAW_BADGE);
    } else if app.view.with_raw.contains(&id) {
        galaxy_picker::badge(p, rect.left_top() + vec2(6.0, 6.0), egui::Align2::LEFT_TOP, "+ RAW", RAW_BADGE);
    }
    let fav = app.is_fav(id);
    let heart = fav || (hovered && app.selected.is_empty());
    if heart {
        p.circle_filled(heart_pos(rect), 11.0, Color32::from_black_alpha(if fav { 130 } else { 80 }));
        p.text(heart_pos(rect), egui::Align2::CENTER_CENTER, if fav { ic::HEART_FILL } else { ic::HEART }, egui::FontId::proportional(12.0), if fav { accent() } else { Color32::WHITE });
    }
    if e.cloud { p.text(rect.left_bottom() + vec2(if heart { 34.0 } else { 8.0 }, -8.0), egui::Align2::LEFT_BOTTOM, "\u{E753}", egui::FontId::proportional(13.0), Color32::WHITE); }
    let sel = app.selected.contains(&id);
    if sel { p.rect_stroke(rect, r, Stroke::new(3.0, accent()), egui::StrokeKind::Inside); }
    if hovered && !sel { p.rect_filled(rect, r, Color32::from_white_alpha(16)); }
    let c = rect.right_top() + vec2(-17.0, 17.0);
    if sel {
        p.circle_filled(c, 11.0, accent());
        p.text(c, egui::Align2::CENTER_CENTER, ic::CHECK, egui::FontId::proportional(11.0), pal().on_accent);
    } else if hovered || !app.selected.is_empty() {
        p.circle_filled(c, 10.5, Color32::from_black_alpha(80));
        p.circle_stroke(c, 10.0, Stroke::new(2.0, Color32::WHITE));
    }
}

fn tile_menu(ui: &mut Ui, app: &App, id: u32) -> Option<&'static str> {
    let e = &app.items[id as usize].e;
    let mut a = None;
    let video = e.kind == Kind::Video;
    ui.set_min_width(260.0);
    ui.set_max_width(300.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    if menu_item(ui, ic::OPEN, "Open", false) { a = Some("open"); }
    let can_edit = if video { app.sib.video } else { app.sib.photo };
    if can_edit && menu_item(ui, ic::EDIT, if video { "Edit in Cosmos Studio" } else { "Edit in Cosmos Photo" }, false) { a = Some("edit"); }
    if e.kind == Kind::Raw && app.sib.develop && menu_item(ui, ic::CAMERA, "Develop RAW…", false) { a = Some("develop"); }
    if !video && app.sib.select && menu_item(ui, ic::SEARCH, "Search this image", false) { a = Some("search_image"); }
    if menu_item(ui, ic::FOLDER, "Open file location", false) { a = Some("show_in_folder"); }
    menu_sep(ui);
    let group: &[u32] = if app.selected.contains(&id) { &app.selected } else { &[id] };
    let fav = group.iter().all(|i| app.is_fav(*i));
    if menu_item(ui, if fav { ic::HEART_FILL } else { ic::HEART }, if fav { "Remove from favourites" } else { "Add to favourites" }, false) { a = Some("favourite"); }
    if menu_item(ui, ic::ALBUM, "Add to album…", false) { a = Some("add_to_album"); }
    if matches!(app.source, Source::Album(_)) && menu_item(ui, ic::CLOSE, "Remove from album", false) { a = Some("remove_from_album"); }
    menu_sep(ui);
    if menu_item(ui, ic::COPY, "Copy", false) { a = Some("copy"); }
    if menu_item(ui, ic::SHARE, "Share", false) { a = Some("share"); }
    if app.sib.mail && menu_item(ui, ic::MAIL, "Email", false) { a = Some("email"); }
    if menu_item(ui, ic::CHECK, if app.selected.contains(&id) { "Deselect" } else { "Select" }, false) { a = Some("select"); }
    menu_sep(ui);
    if e.junk.is_some() && menu_item(ui, ic::ADD, "Not junk: always include this folder", false) { a = Some("include"); }
    if menu_item(ui, ic::HIDDEN, "Never show this folder", false) { a = Some("exclude"); }
    if menu_item(ui, ic::DELETE, "Delete", true) { a = Some("delete"); }
    if a.is_some() { ui.close(); }
    a
}

fn run_menu(app: &mut App, id: u32, a: &str) {
    // actions apply to the selection when the clicked tile is part of it
    let ids = if app.selected.contains(&id) { app.selected.clone() } else { vec![id] };
    let dir = app.path_of(id).parent().map(|p| p.to_path_buf());
    match a {
        "open" => { let list = app.view.ids.clone(); app.open_item(id, list); }
        "favourite" => app.toggle_fav(&ids),
        "add_to_album" => app.ask = Some(Ask::AddTo(ids)),
        "remove_from_album" => app.remove_from_album(&ids),
        "edit" => app.edit(&ids),
        "develop" => app.develop(&ids),
        "show_in_folder" => app.show_in_folder(&[id]),
        "copy" => app.copy(&ids),
        "share" => app.share(&ids),
        "email" => app.email(&ids),
        "search_image" => app.search_image(id),
        "select" => { if let Some(p) = app.selected.iter().position(|x| *x == id) { app.selected.remove(p); } else { app.selected.push(id); } }
        "include" => if let Some(d) = dir {
            if !app.settings.folders.contains(&d) { app.settings.folders.push(d.clone()); }
            app.settings.exclude.retain(|x| x != &d);
            app.save_settings();
            app.push_rules();
            app.toast(format!("{} is now always included.", d.display()));
        },
        "exclude" => if let Some(d) = dir { app.exclude_folder(d) },
        "delete" => app.ask_delete(ids),
        _ => {}
    }
}

/// One UI floating action bar for the selection.
fn action_bar(ui: &mut Ui, app: &mut App, area: Rect) {
    let n = app.selected.len();
    let t = ui.ctx().animate_bool_with_time(egui::Id::unique("sel_bar"), n > 0, 0.18);
    if t <= 0.0 { return; }
    let any_video = app.selected.iter().any(|i| app.items[*i as usize].e.kind == Kind::Video);
    let any_photo = app.selected.iter().any(|i| app.items[*i as usize].e.kind != Kind::Video);
    let pos = pos2(area.center().x, area.bottom() - 14.0 + (1.0 - t) * 40.0);
    egui::Area::new(egui::Id::unique("sel_bar_area")).order(egui::Order::Foreground).fixed_pos(pos).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ui.ctx(), |ui| {
            ui.set_opacity(t);
            floating_bar().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if bar_pill(ui, &format!("{}  {n} selected", ic::CLOSE), TEXT).on_hover_text("Clear selection (Esc)").clicked() { app.selected.clear(); }
                    let ids = app.selected.clone();
                    if any_photo && app.sib.photo && accent_pill(ui, "Edit in Cosmos Photo").clicked() {
                        let p: Vec<u32> = ids.iter().copied().filter(|i| app.items[*i as usize].e.kind != Kind::Video).collect();
                        app.edit(&p);
                    }
                    if app.sib.develop && !app.raws(&ids).is_empty() && bar_pill(ui, &format!("{}  Develop", ic::CAMERA), TEXT).on_hover_text("Develop the RAW photos with a look (D)").clicked() { app.develop(&ids); }
                    if any_video && app.sib.video && bar_pill(ui, "Edit in Cosmos Studio", TEXT).clicked() {
                        let v: Vec<u32> = ids.iter().copied().filter(|i| app.items[*i as usize].e.kind == Kind::Video).collect();
                        app.edit(&v);
                    }
                    let fav = ids.iter().all(|i| app.is_fav(*i));
                    if bar_pill(ui, if fav { ic::HEART_FILL } else { ic::HEART }, if fav { accent() } else { TEXT }).on_hover_text(if fav { "Remove from favourites (H)" } else { "Add to favourites (H)" }).clicked() { app.toggle_fav(&ids); }
                    if bar_pill(ui, &format!("{}  Album", ic::ALBUM), TEXT).on_hover_text("Add to an album").clicked() { app.ask = Some(Ask::AddTo(ids.clone())); }
                    if matches!(app.source, Source::Album(_)) && bar_pill(ui, "Remove from album", TEXT).clicked() { app.remove_from_album(&ids); }
                    if bar_pill(ui, &format!("{}  Copy", ic::COPY), TEXT).clicked() { app.copy(&ids); }
                    if bar_pill(ui, &format!("{}  Share", ic::SHARE), TEXT).clicked() { app.share(&ids); }
                    if app.sib.mail && bar_pill(ui, &format!("{}  Email", ic::MAIL), TEXT).clicked() { app.email(&ids); }
                    if bar_pill(ui, &format!("{}  Delete", ic::DELETE), DANGER).clicked() { app.ask_delete(ids); }
                });
            });
        });
}
