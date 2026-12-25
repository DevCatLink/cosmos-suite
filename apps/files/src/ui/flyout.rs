//! Small lists that open at the pointer or under a button: the history of Back and Forward, the
//! folders behind an arrow in the address bar, the menus of tabs, drives and sidebar folders, and
//! the question after dragging with the right mouse button.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::{Color32, Pos2, Stroke, Vec2, vec2};

use super::menu::{self, row, sep};
use super::*;
use crate::app::{App, How, Loc};

/// Folders in a folder, read in the background (None: still reading).
pub type Folders = Arc<Mutex<Option<Vec<(String, PathBuf)>>>>;

pub enum Kind {
    History { back: bool },
    Folders(Folders),
    Tab(usize),
    /// A drive or a folder in the sidebar. Eject: for drives that can be taken out.
    Place { path: PathBuf, eject: bool, pinned: bool },
    Bin,
    /// Files dropped with the right mouse button.
    Drop { paths: Vec<PathBuf>, dst: PathBuf },
}

pub struct Flyout { pub pos: Pos2, pub kind: Kind, opened: Instant }

impl Flyout {
    pub fn new(pos: Pos2, kind: Kind) -> Option<Flyout> { Some(Flyout { pos, kind, opened: Instant::now() }) }
}

/// The folders directly in `dir`, sorted as in the file view. At most 3000: nobody scrolls further.
pub fn folders_in(dir: &Path, hidden: bool) -> Folders {
    let slot = Folders::default();
    let (out, dir) = (slot.clone(), dir.to_path_buf());
    let _ = std::thread::Builder::new().name("subfolders".into()).spawn(move || {
        use std::os::windows::fs::MetadataExt;
        let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
            .filter(|e| e.metadata().is_ok_and(|m| { let a = m.file_attributes(); a & crate::fs::ATTR_DIR != 0 && (hidden || a & (crate::fs::ATTR_HIDDEN | crate::fs::ATTR_SYSTEM) == 0) }))
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())).take(3000).collect();
        v.sort_by_cached_key(|e| e.0.to_lowercase());
        v.sort_by(|a, b| crate::fs::natural(&a.0.to_lowercase(), &b.0.to_lowercase()));
        *out.lock().unwrap() = Some(v);
        crate::wake();
    });
    slot
}

enum Do {
    Go(Loc), Tab(Loc), Window(PathBuf), Back(usize), Forward(usize), Duplicate(usize), Close(usize), CloseOthers(usize), CloseRight(usize), Reopen,
    Pin(PathBuf), Unpin(PathBuf), Eject(PathBuf), Properties(PathBuf), Native(PathBuf), EmptyBin, Drop(How), Cancel,
}

pub fn ui(ctx: &egui::Context, app: &mut App) {
    let Some(f) = &app.flyout else { return };
    menu::keys(ctx);
    let (pos, opened) = (f.pos, f.opened);
    let mut todo = None;
    let screen = ctx.content_rect();
    let area = egui::Area::new(egui::Id::unique("flyout")).order(egui::Order::Foreground).fixed_pos(pos).constrain_to(screen).show(ctx, |ui| {
        egui::Frame::new().fill(FROST).corner_radius(16).inner_margin(8).stroke(Stroke::new(1.0, FROST_EDGE))
            .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(160) })
            .show(ui, |ui| {
                ui.set_width(268.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let room = (screen.height() - 40.0).min(520.0);
                egui::ScrollArea::vertical().id_salt("flyout").max_height(room).min_scrolled_height(room).auto_shrink([false, true]).show(ui, |ui| content(ui, app, &f.kind, &mut todo));
            });
    });
    ctx.move_to_top(area.response.layer_id);
    let outside = ctx.input(|i| i.pointer.any_pressed()) && ctx.pointer_latest_pos().is_some_and(|p| !area.response.rect.contains(p)) && opened.elapsed().as_millis() > 150;
    if outside { app.flyout = None; }
    let Some(d) = todo else { return };
    let Some(f) = app.flyout.take() else { return };
    run(app, f, d, pos);
}

fn title(l: &Loc) -> (&'static str, String) {
    (match l { Loc::Home => ic::HOME, Loc::Recycle => ic::RECYCLE, Loc::Folder(_) => ic::FOLDER }, short(&l.title()))
}

/// A name that fits into a row.
fn short(s: &str) -> String { if s.chars().count() > 28 { s.chars().take(27).chain(['…']).collect() } else { s.to_string() } }

fn content(ui: &mut Ui, app: &App, kind: &Kind, todo: &mut Option<Do>) {
    match kind {
        Kind::History { back } => {
            let p = app.pane();
            for (n, l) in (if *back { &p.back } else { &p.fwd }).iter().rev().take(20).enumerate() {
                let (icon, name) = title(l);
                if row(ui, icon, &name, "", TEXT) { *todo = Some(if *back { Do::Back(n + 1) } else { Do::Forward(n + 1) }); }
            }
        }
        Kind::Folders(list) => match &*list.lock().unwrap() {
            None => { ui.add_space(8.0); let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover()); spinner(ui, r.center(), 9.0); }
            Some(v) if v.is_empty() => { ui.add_space(8.0); ui.horizontal(|ui| { ui.add_space(12.0); ui.label(RichText::new("No folders in here").size(13.0).color(MUTED)); }); ui.add_space(8.0); }
            Some(v) => for (name, path) in v { if row(ui, ic::FOLDER, &short(name), "", TEXT) { *todo = Some(Do::Go(Loc::Folder(path.clone()))); } },
        },
        Kind::Tab(i) => {
            let n = app.tabs.len();
            if row(ui, ic::NEW_TAB, "Duplicate tab", "", TEXT) { *todo = Some(Do::Duplicate(*i)); }
            if !app.closed.is_empty() && row(ui, ic::UNDO, "Reopen closed tab", "Ctrl+Shift+T", TEXT) { *todo = Some(Do::Reopen); }
            if n > 1 {
                sep(ui);
                if row(ui, ic::CLOSE, "Close tab", if *i == app.tab { "Ctrl+W" } else { "" }, TEXT) { *todo = Some(Do::Close(*i)); }
                if row(ui, "", "Close other tabs", "", TEXT) { *todo = Some(Do::CloseOthers(*i)); }
                if i + 1 < n && row(ui, "", "Close tabs to the right", "", TEXT) { *todo = Some(Do::CloseRight(*i)); }
            }
        }
        Kind::Place { path, eject, pinned } => {
            if row(ui, ic::OPEN, "Open", "", TEXT) { *todo = Some(Do::Go(Loc::Folder(path.clone()))); }
            if row(ui, ic::NEW_TAB, "Open in new tab", "", TEXT) { *todo = Some(Do::Tab(Loc::Folder(path.clone()))); }
            if row(ui, ic::NEW_WINDOW, "Open in new window", "", TEXT) { *todo = Some(Do::Window(path.clone())); }
            sep(ui);
            if *pinned { if row(ui, ic::UNPIN, "Unpin from sidebar", "", TEXT) { *todo = Some(Do::Unpin(path.clone())); } }
            else if !app.settings.pinned.contains(path) && !app.known.iter().any(|k| k.2 == *path) && row(ui, ic::PIN, "Pin to sidebar", "", TEXT) { *todo = Some(Do::Pin(path.clone())); }
            if *eject && row(ui, "\u{F847}", "Eject", "", TEXT) { *todo = Some(Do::Eject(path.clone())); }
            if row(ui, ic::PROPERTIES, "Properties", "", TEXT) { *todo = Some(Do::Properties(path.clone())); }
            sep(ui);
            if row(ui, ic::MORE, "Show more options", "", TEXT) { *todo = Some(Do::Native(path.clone())); }
        }
        Kind::Bin => {
            if row(ui, ic::OPEN, "Open", "", TEXT) { *todo = Some(Do::Go(Loc::Recycle)); }
            if row(ui, ic::NEW_TAB, "Open in new tab", "", TEXT) { *todo = Some(Do::Tab(Loc::Recycle)); }
            if app.recycle_count > 0 && row(ui, ic::RECYCLE, "Empty Recycle Bin", "", DANGER) { *todo = Some(Do::EmptyBin); }
        }
        Kind::Drop { paths, dst } => {
            let same = paths.iter().all(|p| crate::shell::ops::same_dir(p, dst));
            if row(ui, ic::COPY, "Copy here", "", TEXT) { *todo = Some(Do::Drop(How::Copy)); }
            if !same && row(ui, ic::CUT, "Move here", "", TEXT) { *todo = Some(Do::Drop(How::Move)); }
            if row(ui, ic::LINK, if paths.len() == 1 { "Create shortcut here" } else { "Create shortcuts here" }, "", TEXT) { *todo = Some(Do::Drop(How::Link)); }
            sep(ui);
            if row(ui, ic::CLOSE, "Cancel", "Esc", TEXT) { *todo = Some(Do::Cancel); }
        }
    }
}

fn run(app: &mut App, f: Flyout, d: Do, pos: Pos2) {
    match d {
        Do::Go(l) => app.open_location(l),
        Do::Tab(l) => app.new_tab(Some(l)),
        Do::Window(p) => crate::shell::new_window(Some(&p)),
        Do::Back(n) => app.pane_mut().jump(true, n),
        Do::Forward(n) => app.pane_mut().jump(false, n),
        Do::Duplicate(i) => if let Some(t) = app.tabs.get(i) { let l = t.pane().loc.clone(); app.tab = i; app.new_tab(Some(l)); },
        Do::Close(i) => { app.close_tab(i); }
        Do::CloseOthers(i) => { app.close_right(i); for _ in 0..i { app.close_tab(0); } }
        Do::CloseRight(i) => app.close_right(i),
        Do::Reopen => app.run("reopen_tab"),
        Do::Pin(p) => app.pin(p),
        Do::Unpin(p) => app.unpin(&p),
        Do::Eject(p) => if !crate::shell::extra::eject(app.hwnd, &p) { app.toast("Windows couldn't eject it."); },
        Do::Properties(p) => crate::shell::properties(app.hwnd, &[p]),
        Do::Native(p) => {
            let at = menu::to_screen(app, pos + Vec2::ZERO);
            if let crate::shell::menu::Picked::OpenFolder = crate::shell::menu::show(app.hwnd, std::slice::from_ref(&p), None, at, false) { app.open_location(Loc::Folder(p)); }
        }
        Do::EmptyBin => app.empty_bin(),
        Do::Drop(how) => if let Kind::Drop { paths, dst } = f.kind { app.drop_here(paths, dst, how); },
        Do::Cancel => {}
    }
}
