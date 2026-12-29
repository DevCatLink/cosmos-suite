//! Our own One UI–style context menu (SUITE.md "Context menus"): rounded 16 px card #121214 with a
//! 1 px #2A2A30 border and shadow, 40 px touch rows (Fluent icon + label + shortcut), accent hover
//! pill, red destructive items, 120 ms fade/slide-in, keyboard navigation (↑ ↓ Enter, Esc closes).
//! A Windows 11 quick-action icon row sits on top; the last item, "Show more options", opens the
//! real Windows shell menu (IContextMenu) so every shell extension still works.

use std::cell::Cell;
use std::path::PathBuf;

use egui::{Color32, RichText, Sense, Stroke, Ui, vec2};

use super::*;
use crate::app::{App, Loc};
use crate::fs::Kind;
use crate::settings::{GroupBy, SortBy, ViewMode};

enum Do {
    Run(&'static str),
    OpenNewTab, OpenNewWindow, OpenWith, Sibling(&'static str, Vec<String>), Share, Email, Compress, CompressRar, Extract, ExtractSelected, OpenInsideWith,
    Pin(PathBuf), Unpin(PathBuf), Terminal(PathBuf), Explorer(PathBuf, bool), Native, Restore, EmptyBin,
    View(ViewMode), Sort(SortBy), Group(GroupBy), New(chrome::NewFile), Shortcut, PasteLink, Scan(crate::fs::scan::Kind), Admin, Background, OpenLocation(PathBuf),
}

thread_local! {
    /// Keyboard navigation: (focused row, rows drawn this frame, Enter pressed this frame).
    static NAV: Cell<(Option<usize>, usize, bool)> = const { Cell::new((None, 0, false)) };
}

pub fn ui(ctx: &egui::Context, app: &mut App) {
    let Some(m) = &app.menu else { if app.flyout.is_some() { return; } NAV.with(|n| n.set((None, 0, false))); MORE_OPEN.with(|x| x.set(false)); return };
    let (pos, k, on_items) = (m.pos, m.pane, !m.items.is_empty());
    let opened = m.opened;
    keys(ctx);
    let t = app.tab;
    if k >= app.tabs[t].panes.len() { app.menu = None; return; }
    // the menu acts on the selection, asked for anew every frame: indices shift when the folder
    // changes while the menu is open
    let items = if on_items { app.tabs[t].panes[k].selected() } else { Vec::new() };
    if on_items && items.is_empty() { app.menu = None; return; }
    let mut todo: Option<Do> = None;
    let screen = ctx.content_rect();
    // 120 ms fade + slide in
    let fade = (opened.elapsed().as_secs_f32() / 0.12).clamp(0.0, 1.0);
    if fade < 1.0 { ctx.request_repaint(); }
    let area = egui::Area::new(egui::Id::unique("ctxmenu")).order(egui::Order::Foreground).fixed_pos(pos + vec2(0.0, 6.0 * (1.0 - fade))).constrain_to(screen).show(ctx, |ui| {
        ui.set_opacity(fade);
        egui::Frame::new().fill(FROST).corner_radius(16).inner_margin(8).stroke(Stroke::new(1.0, FROST_EDGE))
            .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_black_alpha(160) })
            .show(ui, |ui| {
                ui.set_width(268.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                let p = &app.tabs[t].panes[k];
                if p.loc == Loc::Recycle { recycle_menu(ui, items.is_empty(), &mut todo); }
                else if p.archive.is_some() && !items.is_empty() { inside_menu(ui, app, k, &items, &mut todo); }
                else if items.is_empty() { background_menu(ui, app, k, &mut todo); }
                else { item_menu(ui, app, k, &items, &mut todo); }
            });
    });
    // above the bar with the actions for the selection
    ctx.move_to_top(area.response.layer_id);
    let menu_rect = area.response.rect;
    // close on a click outside (but not on the click that opened it)
    let outside = ctx.input(|i| i.pointer.any_pressed()) && ctx.pointer_latest_pos().is_some_and(|p| !menu_rect.contains(p)) && opened.elapsed().as_millis() > 150;
    if outside { app.menu = None; }
    let Some(d) = todo else { return };
    app.menu = None;
    run(app, k, &items, d, pos);
}

/// Keys in an open menu: move the highlight, Enter activates it (rows count from the previous frame).
pub fn keys(ctx: &egui::Context) {
    let (down, up, enter) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown), i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp), i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)));
    NAV.with(|n| {
        let (mut f, count, _) = n.get();
        if count > 0 {
            if down { f = Some(f.map(|x| (x + 1) % count).unwrap_or(0)); }
            if up { f = Some(f.map(|x| (x + count - 1) % count).unwrap_or(count - 1)); }
        }
        n.set((f, 0, enter && f.is_some()));
    });
}

pub fn row(ui: &mut Ui, icon: &str, label: &str, hint: &str, color: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let (focused, enter) = NAV.with(|n| { let (f, c, e) = n.get(); n.set((f, c + 1, e)); (f == Some(c), e) });
    let hot = resp.hovered() || focused;
    let danger = color == DANGER;
    if hot { ui.painter().rect_filled(rect, PILL, if danger { Color32::from_rgb(0x46, 0x1C, 0x1A) } else { accent_bg() }); }
    let fg = if danger { DANGER } else if hot { accent_text() } else { color };
    ui.painter().text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(15.0), if danger { DANGER } else { accent_text() });
    ui.painter().text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), fg);
    if !hint.is_empty() { ui.painter().text(rect.right_center() - vec2(14.0, 0.0), egui::Align2::RIGHT_CENTER, hint, egui::FontId::proportional(11.5), MUTED); }
    resp.clicked() || (focused && enter)
}

pub fn sep(ui: &mut Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(10.0), r.center().y, Stroke::new(1.0, line()));
    ui.add_space(4.0);
}

/// Windows 11's icon row: Cut, Copy, Rename, Share, Delete.
fn quick_row(ui: &mut Ui, n: usize, todo: &mut Option<Do>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let b = |ui: &mut Ui, icon: &str, tip: &str, enabled: bool, color: Color32| {
            ui.add_enabled(enabled, egui::Button::new(RichText::new(icon).size(16.0).color(color)).fill(bg(2)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(46.0, 40.0))).on_hover_text(tip).clicked()
        };
        if b(ui, ic::CUT, "Cut", true, TEXT) { *todo = Some(Do::Run("cut")); }
        if b(ui, ic::COPY, "Copy", true, TEXT) { *todo = Some(Do::Run("copy")); }
        if b(ui, ic::RENAME, if n == 1 { "Rename" } else { "Rename all" }, true, TEXT) { *todo = Some(Do::Run("rename")); }
        if crate::shell::installed("GalaxyShare") && b(ui, ic::SHARE, "Share with Cosmos Share", true, TEXT) { *todo = Some(Do::Share); }
        if b(ui, ic::DELETE, "Delete", true, DANGER) { *todo = Some(Do::Run("delete")); }
    });
    ui.add_space(6.0);
}

fn item_menu(ui: &mut Ui, app: &mut App, k: usize, items: &[u32], todo: &mut Option<Do>) {
    let p = &app.tabs[app.tab].panes[k];
    let n = items.len();
    let paths: Vec<PathBuf> = items.iter().map(|&i| p.path_of(i)).collect();
    let kinds: Vec<Kind> = items.iter().map(|&i| crate::fs::kind_of(&p.shown()[i as usize])).collect();
    let all = |k: &[Kind]| kinds.iter().all(|x| k.contains(x));
    let one_dir = n == 1 && kinds[0] == Kind::Folder;
    let in_search = p.search.is_some();
    quick_row(ui, n, todo);
    if row(ui, ic::OPEN, if n == 1 { "Open" } else { "Open all" }, "Enter", TEXT) { *todo = Some(Do::Run("open")); }
    if (one_dir || (n == 1 && kinds[0] == Kind::Archive)) && row(ui, ic::NEW_TAB, "Open in new tab", "", TEXT) { *todo = Some(Do::OpenNewTab); }
    if in_search && n == 1 && row(ui, ic::FOLDER, "Open file location", "", TEXT) { *todo = Some(Do::OpenLocation(paths[0].clone())); }
    // the one Cosmos Suite action that fits best (hidden when that app isn't installed)
    let args: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    let installed = crate::shell::installed;
    if all(&[Kind::Image, Kind::Raw]) {
        if installed("GalaxyPhoto") && row(ui, ic::EDIT, "Edit in Cosmos Photo", "", TEXT) { *todo = Some(Do::Sibling("GalaxyPhoto", args.clone())); }
    } else if all(&[Kind::Video]) {
        if installed("GalaxyGallery") && row(ui, ic::PLAY, "Play in Cosmos Gallery", "", TEXT) { *todo = Some(Do::Sibling("GalaxyGallery", args.clone())); }
    } else if n == 1 && kinds[0] == Kind::Project {
        let ext = paths[0].extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let (stem, label) = if ext.contains("motion") { ("GalaxyMotion", "Open in Cosmos Motion") } else { ("GalaxyVideo", "Open in Cosmos Studio") };
        if installed(stem) && row(ui, ic::VIDEO, label, "", TEXT) { *todo = Some(Do::Sibling(stem, args.clone())); }
    }
    if all(&[Kind::Archive]) && (n == 1 || crate::fs::archive::one_set(&paths)) {
        if row(ui, ic::UNZIP, "Extract all", "", TEXT) { *todo = Some(Do::Extract); }
    } else {
        if row(ui, ic::ZIP, "Compress to ZIP", "", TEXT) { *todo = Some(Do::Compress); }
        if row(ui, ic::ZIP, "Compress to RAR", "", TEXT) { *todo = Some(Do::CompressRar); }
    }
    if row(ui, ic::PROPERTIES, "Properties", "Alt+Enter", TEXT) { *todo = Some(Do::Run("properties")); }
    // everything else behind one "More" row (expands in place)
    if more_toggle(ui) {
        if n == 1 && !one_dir && row(ui, ic::OPEN_WITH, "Open with…", "", TEXT) { *todo = Some(Do::OpenWith); }
        if all(&[Kind::Image, Kind::Raw]) && installed("GalaxyGallery") && row(ui, ic::PHOTO, "Open in Cosmos Gallery", "", TEXT) { *todo = Some(Do::Sibling("GalaxyGallery", args.clone())); }
        if all(&[Kind::Video]) && installed("GalaxyVideo") && row(ui, ic::VIDEO, "Add to Cosmos Studio", "", TEXT) {
            let mut a = Vec::new();
            for x in &args { a.push("--import".to_string()); a.push(x.clone()); }
            *todo = Some(Do::Sibling("GalaxyVideo", a));
        }
        if installed("GalaxyMail") && !kinds.contains(&Kind::Folder) && row(ui, ic::MAIL, "Email with Cosmos Mail", "", TEXT) { *todo = Some(Do::Email); }
        if n == 1 && ["exe", "bat", "cmd"].iter().any(|x| paths[0].extension().is_some_and(|e| e.eq_ignore_ascii_case(x))) && row(ui, "\u{E7EF}", "Run as administrator", "", TEXT) { *todo = Some(Do::Admin); }
        if n == 1 && kinds[0] == Kind::Image && row(ui, ic::PHOTO, "Set as desktop background", "", TEXT) { *todo = Some(Do::Background); }
        if row(ui, ic::LINK, if n == 1 { "Create shortcut" } else { "Create shortcuts" }, "", TEXT) { *todo = Some(Do::Shortcut); }
        if row(ui, ic::LINK, "Copy as path", "Ctrl+Shift+C", TEXT) { *todo = Some(Do::Run("copy_path")); }
        if n == 1 && kinds[0] != Kind::Folder && row(ui, ic::CHECK, "Checksum (SHA-256)", "", TEXT) { *todo = Some(Do::Run("checksum")); }
        if one_dir {
            let pinned = app.settings.pinned.contains(&paths[0]);
            if row(ui, if pinned { ic::UNPIN } else { ic::PIN }, if pinned { "Unpin from sidebar" } else { "Pin to sidebar" }, "", TEXT) {
                *todo = Some(if pinned { Do::Unpin(paths[0].clone()) } else { Do::Pin(paths[0].clone()) });
            }
            if row(ui, ic::COPY, "Find copies in it", "", TEXT) { *todo = Some(Do::Scan(crate::fs::scan::Kind::Copies)); }
            if row(ui, ic::SEARCH, "Biggest files in it", "", TEXT) { *todo = Some(Do::Scan(crate::fs::scan::Kind::Biggest)); }
            if row(ui, ic::NEW_WINDOW, "Open in new window", "", TEXT) { *todo = Some(Do::OpenNewWindow); }
            if terminal().is_some() && row(ui, ic::TERMINAL, "Open in Terminal", "", TEXT) { *todo = Some(Do::Terminal(paths[0].clone())); }
        }
        if row(ui, ic::FOLDER, "Show in File Explorer", "", TEXT) { *todo = Some(Do::Explorer(paths[0].clone(), true)); }
    }
    sep(ui);
    if row(ui, ic::MORE, "Show more options", "", TEXT) { *todo = Some(Do::Native); }
}

thread_local! { static MORE_OPEN: Cell<bool> = const { Cell::new(false) }; }

/// "More" row that expands the secondary actions in place. Returns true while expanded.
fn more_toggle(ui: &mut Ui) -> bool {
    let open = MORE_OPEN.with(|m| m.get());
    if row(ui, if open { "\u{E70E}" } else { "\u{E70D}" }, if open { "Less" } else { "More" }, "", TEXT) { MORE_OPEN.with(|m| m.set(!open)); }
    MORE_OPEN.with(|m| m.get())
}

fn chips<T: PartialEq + Copy>(ui: &mut Ui, label: &str, opts: &[(T, &str)], cur: T) -> Option<T> {
    let mut r = None;
    ui.add_space(2.0);
    ui.horizontal(|ui| { ui.add_space(12.0); ui.label(RichText::new(label).size(13.0).color(MUTED)); });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        ui.add_space(4.0);
        for (v, l) in opts {
            if chip(ui, l, *v == cur).clicked() { r = Some(*v); }
        }
    });
    ui.add_space(4.0);
    r
}

fn background_menu(ui: &mut Ui, app: &mut App, k: usize, todo: &mut Option<Do>) {
    let p = &app.tabs[app.tab].panes[k];
    let folder = p.folder().map(|f| f.to_path_buf());
    if let Some(v) = chips(ui, "View", &[(ViewMode::Icons, "Icons"), (ViewMode::List, "List"), (ViewMode::Details, "Details")], p.mode) { *todo = Some(Do::View(v)); }
    if let Some(v) = chips(ui, "Sort by", &[(SortBy::Name, "Name"), (SortBy::Date, "Date"), (SortBy::Type, "Type"), (SortBy::Size, "Size")], p.sort) { *todo = Some(Do::Sort(v)); }
    sep(ui);
    if folder.is_some() && crate::shell::clip::has_files() && row(ui, ic::PASTE, "Paste", "Ctrl+V", TEXT) { *todo = Some(Do::Run("paste")); }
    if let Some(u) = app.undo.last() { if row(ui, ic::UNDO, &format!("Undo {}", u.label()), "Ctrl+Z", TEXT) { *todo = Some(Do::Run("undo")); } }
    if let Some(dir) = folder {
        if row(ui, ic::NEW_FOLDER, "New folder", "Ctrl+Shift+N", TEXT) { *todo = Some(Do::Run("new_folder")); }
        if row(ui, ic::REFRESH, "Refresh", "F5", TEXT) { *todo = Some(Do::Run("refresh")); }
        if more_toggle(ui) {
            if let Some(v) = chips(ui, "Group by", &[(GroupBy::None, "None"), (GroupBy::Date, "Date"), (GroupBy::Type, "Type")], p.group) { *todo = Some(Do::Group(v)); }
            if crate::shell::clip::has_files() && row(ui, ic::LINK, "Paste shortcut", "", TEXT) { *todo = Some(Do::PasteLink); }
            for f in chrome::new_files() { if row(ui, ic::EDIT, &format!("New {}", short(&f.label)), "", TEXT) { *todo = Some(Do::New(f)); } }
            if row(ui, ic::SELECT_ALL, "Select all", "Ctrl+A", TEXT) { *todo = Some(Do::Run("select_all")); }
            if row(ui, "", "Invert selection", "", TEXT) { *todo = Some(Do::Run("invert")); }
            if row(ui, ic::COPY, "Find copies in here", "", TEXT) { *todo = Some(Do::Scan(crate::fs::scan::Kind::Copies)); }
            if row(ui, ic::SEARCH, "Biggest files in here", "", TEXT) { *todo = Some(Do::Scan(crate::fs::scan::Kind::Biggest)); }
            let pinned = app.settings.pinned.contains(&dir);
            if row(ui, if pinned { ic::UNPIN } else { ic::PIN }, if pinned { "Unpin this folder" } else { "Pin this folder" }, "", TEXT) {
                *todo = Some(if pinned { Do::Unpin(dir.clone()) } else { Do::Pin(dir.clone()) });
            }
            if terminal().is_some() && row(ui, ic::TERMINAL, "Open in Terminal", "", TEXT) { *todo = Some(Do::Terminal(dir.clone())); }
            if row(ui, ic::FOLDER, "Open in File Explorer", "", TEXT) { *todo = Some(Do::Explorer(dir.clone(), false)); }
            if row(ui, ic::PROPERTIES, "Properties", "", TEXT) { *todo = Some(Do::Run("properties")); }
        }
        sep(ui);
        if row(ui, ic::MORE, "Show more options", "", TEXT) { *todo = Some(Do::Native); }
    } else {
        if p.archive.is_some() && p.search.is_none() && row(ui, ic::UNZIP, "Extract all", "", TEXT) { *todo = Some(Do::Extract); }
        if row(ui, ic::REFRESH, "Refresh", "F5", TEXT) { *todo = Some(Do::Run("refresh")); }
    }
}

/// Files inside an archive: open them or get them out, nothing that would change the archive.
fn inside_menu(ui: &mut Ui, app: &App, k: usize, items: &[u32], todo: &mut Option<Do>) {
    let p = &app.tabs[app.tab].panes[k];
    let one = (items.len() == 1).then(|| &p.shown()[items[0] as usize]);
    if row(ui, ic::OPEN, if one.is_some() { "Open" } else { "Open all" }, "Enter", TEXT) { *todo = Some(Do::Run("open")); }
    if one.is_some_and(|e| e.is_dir()) && row(ui, ic::NEW_TAB, "Open in new tab", "", TEXT) { *todo = Some(Do::OpenNewTab); }
    if one.is_some_and(|e| !e.is_dir()) && row(ui, ic::OPEN_WITH, "Open with…", "", TEXT) { *todo = Some(Do::OpenInsideWith); }
    if one.is_some() && p.search.is_some() && row(ui, ic::FOLDER, "Open file location", "", TEXT) { *todo = Some(Do::OpenLocation(p.path_of(items[0]))); }
    sep(ui);
    if row(ui, ic::COPY, "Copy", "Ctrl+C", TEXT) { *todo = Some(Do::Run("copy")); }
    let home = p.archive.as_ref().map(|a| crate::app::folder_title(&crate::fs::archive::home(a))).unwrap_or_default();
    if row(ui, ic::UNZIP, &format!("Extract to {}", short(&home)), "", TEXT) { *todo = Some(Do::ExtractSelected); }
}

/// A folder name that fits into a menu row.
fn short(s: &str) -> String { if s.chars().count() > 22 { s.chars().take(21).chain(['…']).collect() } else { s.to_string() } }

fn recycle_menu(ui: &mut Ui, background: bool, todo: &mut Option<Do>) {
    if background {
        if row(ui, ic::REFRESH, "Refresh", "F5", TEXT) { *todo = Some(Do::Run("refresh")); }
        if row(ui, ic::RECYCLE, "Empty Recycle Bin", "", DANGER) { *todo = Some(Do::EmptyBin); }
    } else {
        if row(ui, ic::RESTORE, "Restore", "", TEXT) { *todo = Some(Do::Restore); }
        if row(ui, ic::DELETE, "Delete permanently", "Del", DANGER) { *todo = Some(Do::Run("delete_perm")); }
    }
}

/// Windows Terminal, if installed (the Store alias lives in WindowsApps).
fn terminal() -> Option<PathBuf> {
    let p = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?.join(r"Microsoft\WindowsApps\wt.exe");
    p.exists().then_some(p)
}

fn run(app: &mut App, k: usize, items: &[u32], d: Do, pos: egui::Pos2) {
    let paths: Vec<PathBuf> = { let p = &app.tabs[app.tab].panes[k]; items.iter().map(|&i| p.path_of(i)).collect() };
    match d {
        Do::Run(id) => app.run(id),
        Do::OpenNewTab => if let Some(p) = paths.first() { app.new_tab(Some(Loc::Folder(p.clone()))); },
        Do::OpenNewWindow => if let Some(p) = paths.first() { crate::shell::new_window(Some(p)); },
        Do::OpenWith => if let Some(p) = paths.first() { crate::shell::open_with(app.hwnd, p.clone()); },
        Do::Sibling(stem, args) => app.launch(stem, args),
        Do::Share => chrome::share(app),
        Do::Email => chrome::email(app),
        Do::Compress => app.compress(false),
        Do::CompressRar => app.compress(true),
        Do::Extract => app.extract(),
        Do::ExtractSelected => app.extract_selected(),
        Do::OpenInsideWith => app.take_selected(crate::app::To::OpenWith),
        Do::Pin(p) => app.pin(p),
        Do::Unpin(p) => app.unpin(&p),
        Do::Terminal(dir) => if let Some(wt) = terminal() { let _ = std::process::Command::new(wt).arg("-d").arg(dir).spawn(); },
        Do::Explorer(p, select) => crate::shell::explorer(&p, select),
        Do::Restore => app.restore(),
        Do::EmptyBin => app.empty_bin(),
        Do::View(v) => app.set_view(v),
        Do::Sort(s) => app.set_sort(s),
        Do::Group(g) => app.set_group(g),
        Do::New(f) => chrome::new_file(app, &f),
        Do::Shortcut => app.create_shortcuts(),
        Do::Scan(kind) => {
            if let Some(p) = paths.first() { app.open_location(Loc::Folder(p.clone())); }
            let hidden = app.settings.show_hidden;
            app.pane_mut().start_scan(kind, hidden);
        }
        Do::PasteLink => app.paste_link(),
        Do::Admin => if let Some(p) = paths.first() { crate::shell::extra::run_as_admin(app.hwnd, p.clone()); },
        Do::Background => if let Some(p) = paths.first() { crate::shell::extra::set_background(p.clone()); app.toast("Set as desktop background"); },
        Do::OpenLocation(p) => {
            if let Some(dir) = p.parent() {
                let key = crate::app::name_key(&p);
                app.open_location(Loc::Folder(dir.to_path_buf()));
                app.pane_mut().pending_select = vec![key];
            }
        }
        Do::Native => native(app, k, &paths, pos),
    }
}

/// A place in the window as Windows' own menus want it: in pixels of the screen.
pub fn to_screen(app: &App, pos: egui::Pos2) -> (i32, i32) {
    let mut pt = windows::Win32::Foundation::POINT { x: (pos.x * app.ppp) as i32, y: (pos.y * app.ppp) as i32 };
    unsafe { let _ = windows::Win32::Graphics::Gdi::ClientToScreen(app.hwnd, &mut pt); }
    (pt.x, pt.y)
}

/// The real Windows context menu at the same place.
fn native(app: &mut App, k: usize, paths: &[PathBuf], pos: egui::Pos2) {
    let at = to_screen(app, pos);
    let folder = app.tabs[app.tab].panes[k].folder().map(|f| f.to_path_buf());
    let shift = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
    match crate::shell::menu::show(app.hwnd, paths, folder.as_deref(), at, shift) {
        crate::shell::menu::Picked::Rename => app.start_rename(),
        crate::shell::menu::Picked::OpenFolder => if let Some(p) = paths.first() { app.open_location(Loc::Folder(p.clone())); },
        crate::shell::menu::Picked::Done => app.pane_mut().refresh(),
        crate::shell::menu::Picked::None => {}
    }
}
