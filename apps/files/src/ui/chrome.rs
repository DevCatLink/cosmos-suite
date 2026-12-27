//! Window chrome: keyboard shortcuts, tab strip, navigation + address + search bar,
//! the Windows 11 command bar and the status line.

use egui::{Color32, Key, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use super::flyout::{self, Flyout};
use crate::app::{App, Loc};
use crate::shell::extra::Content;
use crate::settings::{GroupBy, SortBy, ViewMode};

// ---------------------------------------------------------------- shortcuts

pub fn shortcuts(ctx: &egui::Context, app: &mut App) {
    if app.binding.is_some() || app.batch.is_some() || app.confirm.is_some() || app.password.is_some() { return; }
    if app.flyout.is_some() {
        if ctx.input(|i| i.key_pressed(Key::Escape)) { app.flyout = None; }
        return;
    }
    // an open context menu owns the keyboard (↑ ↓ Enter in menu.rs); only Esc closes it here
    if app.menu.is_some() {
        if ctx.input(|i| i.key_pressed(Key::Escape)) { app.menu = None; }
        return;
    }
    let typing = ctx.egui_wants_keyboard_input();
    // the settings page covers the files: no key may touch what can't be seen
    for id in app.keymap.triggered(ctx, typing || app.settings_open) {
        app.menu = None;
        app.run(id);
    }
    // mouse back / forward buttons
    let (b, f) = ctx.input(|i| (i.pointer.button_pressed(egui::PointerButton::Extra1), i.pointer.button_pressed(egui::PointerButton::Extra2)));
    if b { app.run("back"); }
    if f { app.run("forward"); }
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        if app.menu.is_some() { app.menu = None; }
        else if app.drag.is_some() { app.drag = None; }
        else if super::band::cancel(app.pane_mut()) {}
        else if !typing {
            let p = app.pane_mut();
            if p.search.is_some() { p.stop_search(); p.filter.clear(); }
            else if !p.filter.is_empty() { p.filter.clear(); p.view_dirty = true; }
            else { p.clear_sel(); }
        }
    }
    if typing || app.settings_open { return; }
    // cursor keys in the file view
    let cols = app.pane().layout.cols.max(1);
    let page = app.pane().layout.page_items.max(1);
    let (mods, keys, text): (egui::Modifiers, Vec<Key>, String) = ctx.input(|i| {
        let keys = [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Space]
            .into_iter().filter(|k| i.key_pressed(*k)).collect();
        let text = i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None }).collect();
        (i.modifiers, keys, text)
    });
    let p = app.pane_mut();
    if p.view.is_empty() { return; }
    let n = p.view.len();
    let cur = p.cursor.unwrap_or(0);
    let grid = p.mode != ViewMode::Details;
    for k in keys {
        let to = match k {
            Key::ArrowUp => if mods.alt { continue } else { cur.saturating_sub(if grid { cols } else { 1 }) },
            Key::ArrowDown => (cur + if grid { cols } else { 1 }).min(n - 1),
            Key::ArrowLeft if grid => cur.saturating_sub(1),
            Key::ArrowRight if grid => (cur + 1).min(n - 1),
            Key::Home => 0,
            Key::End => n - 1,
            Key::PageUp => cur.saturating_sub(page),
            Key::PageDown => (cur + page).min(n - 1),
            Key::Space => {
                let i = p.view[cur] as usize;
                if mods.ctrl { p.sel[i] = !p.sel[i]; } else if p.cursor.is_none() { p.select_only(0); }
                continue;
            }
            _ => continue,
        };
        if p.cursor.is_none() && !matches!(k, Key::Home | Key::End) { p.move_cursor(0, false, false); continue; }
        p.move_cursor(to, mods.shift, mods.ctrl);
    }
    // type-ahead: jump to the first name starting with what was typed (1 s window)
    if !text.is_empty() && !mods.ctrl && !mods.alt {
        if p.type_ahead.1.elapsed().as_millis() > 1000 { p.type_ahead.0.clear(); }
        p.type_ahead.0.push_str(&text.to_lowercase());
        p.type_ahead.1 = std::time::Instant::now();
        let q = p.type_ahead.0.clone();
        let entries = p.shown();
        if let Some(pos) = p.view.iter().position(|&i| entries[i as usize].key.starts_with(&q)) { p.move_cursor(pos, false, false); }
    }
}

// ---------------------------------------------------------------- tabs

pub fn tabs(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let n = app.tabs.len();
        let w = ((ui.available_width() - 60.0) / n as f32).clamp(90.0, 220.0);
        let mut close = None;
        let mut select = None;
        let mut rects = Vec::with_capacity(n);
        for i in 0..n {
            let active = i == app.tab;
            let pane = app.tabs[i].pane();
            let title = pane.loc.title();
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 38.0), Sense::click_and_drag());
            rects.push(rect);
            // not `hovered`: over the cross the tab itself isn't, and the cross would go away under the pointer
            let hovered = resp.contains_pointer();
            let fill = if active { glass(bg(2), app) } else if hovered { bg(3) } else { Color32::TRANSPARENT };
            // One UI rounded tab, joined to the bar below when active
            let cr = egui::CornerRadius { nw: 14, ne: 14, sw: if active { 0 } else { 14 }, se: if active { 0 } else { 14 } };
            ui.painter().rect_filled(if active { rect } else { rect.shrink2(vec2(0.0, 3.0)) }, cr, fill);
            let glyph = match pane.loc { Loc::Home => ic::HOME, Loc::Recycle => ic::RECYCLE, Loc::Folder(_) => ic::FOLDER };
            ui.painter().text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, glyph, egui::FontId::proportional(14.0), if active { accent() } else { MUTED });
            let text_rect = Rect::from_min_max(rect.min + vec2(36.0, 0.0), rect.max - vec2(30.0, 0.0));
            let galley = ui.painter().layout(title, egui::FontId::proportional(13.0), if active { TEXT } else { MUTED }, f32::INFINITY);
            let clip = ui.painter().with_clip_rect(text_rect);
            clip.galley(pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0), galley, TEXT);
            if (active || hovered) && n > 1 {
                let cr = Rect::from_center_size(rect.right_center() - vec2(17.0, 0.0), vec2(22.0, 22.0));
                let cresp = ui.interact(cr, ui.scope_id().with(("tabclose", i)), Sense::click());
                if cresp.hovered() { ui.painter().rect_filled(cr, 7, bg(4)); }
                ui.painter().text(cr.center(), egui::Align2::CENTER_CENTER, ic::CLOSE, egui::FontId::proportional(10.0), TEXT);
                if cresp.clicked() { close = Some(i); }
            }
            if resp.clicked() { select = Some(i); }
            if resp.middle_clicked() { close = Some(i); }
            if resp.secondary_clicked() || resp.long_touched() { app.menu = None; app.flyout = Flyout::new(rect.left_bottom() + vec2(0.0, 2.0), flyout::Kind::Tab(i)); }
            if resp.drag_started() { app.tab_drag = Some(i); }
            // a tab is a drop target too: its folder
            if let Some(p) = app.tabs[i].pane().folder() {
                crate::shell::dnd::ZONES.lock().unwrap().push((rect, crate::shell::dnd::Target::Folder(p.to_path_buf())));
            }
            resp.on_hover_text(app.tabs[i].pane().loc.path().map(|p| p.display().to_string()).unwrap_or_default());
        }
        // drag to reorder
        if let Some(from) = app.tab_drag {
            if let Some(pos) = ui.ctx().pointer_latest_pos() {
                if let Some(to) = rects.iter().position(|r| r.x_range().contains(pos.x)) {
                    if to != from {
                        app.move_tab(from, to);
                        app.tab_drag = Some(to);
                    }
                }
            }
            if !ui.input(|i| i.pointer.any_down()) { app.tab_drag = None; }
        }
        if ui.add(egui::Button::new(RichText::new(ic::ADD).size(14.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(10).min_size(vec2(36.0, 32.0)))
            .on_hover_text("New tab (Ctrl+T)").clicked() { app.new_tab(None); }
        if let Some(i) = select { app.tab = i; app.settings_open = false; }
        if let Some(i) = close { app.close_tab(i); }
    });
}

// ---------------------------------------------------------------- navigation bar

pub fn nav_bar(ui: &mut Ui, app: &mut App) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let p = app.pane();
        let (can_back, can_fwd, can_up) = (!p.back.is_empty(), !p.fwd.is_empty(), matches!(p.loc, Loc::Folder(_)));
        for (icon, tip, on, id) in [(ic::BACK, "Back (Alt+Left)\nRight-click for the history", can_back, "back"), (ic::FORWARD, "Forward (Alt+Right)\nRight-click for the history", can_fwd, "forward")] {
            let r = tool(ui, icon, tip, on);
            if r.clicked() { app.run(id); }
            if on && (r.secondary_clicked() || r.long_touched()) { app.menu = None; app.flyout = Flyout::new(r.rect.left_bottom() + vec2(0.0, 4.0), flyout::Kind::History { back: id == "back" }); }
        }
        if tool(ui, ic::UP, "Up (Alt+Up)", can_up).clicked() { app.run("up"); }
        if tool(ui, ic::REFRESH, "Refresh (F5)", true).clicked() { app.run("refresh"); }
        ui.add_space(8.0);
        let search_w = 260.0f32.min(ui.available_width() * 0.32);
        let addr_w = ui.available_width() - search_w - 10.0;
        address(ui, app, addr_w);
        ui.add_space(10.0);
        search(ui, app, search_w);
    });
}

fn address(ui: &mut Ui, app: &mut App, w: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 38.0), Sense::click());
    ui.painter().rect_filled(rect, PILL, glass(bg(2), app));
    if let Some(text) = &mut app.address {
        let id = egui::Id::unique("address");
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let te = egui::TextEdit::singleline(text).id(id).frame(egui::Frame::NONE).font(egui::FontId::proportional(14.0)).desired_width(f32::INFINITY);
        let r = child.add(te);
        if app.focus_address {
            app.focus_address = false;
            r.request_focus();
            // select everything, like Explorer
            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(text.chars().count()))));
                st.store(ui.ctx(), id);
            }
        }
        let typed = text.clone();
        suggest(ui, app, &typed, rect);
        // a click on a suggestion is no reason to close
        let on_list = app.suggest.as_ref().is_some_and(|s| ui.ctx().pointer_latest_pos().is_some_and(|p| s.rect.contains(p)));
        if r.lost_focus() && on_list && !ui.input(|i| i.key_pressed(Key::Enter)) { r.request_focus(); }
        else if r.lost_focus() {
            if ui.input(|i| i.key_pressed(Key::Enter)) {
                let picked = app.suggest.take().and_then(|s| s.fits(&typed).into_iter().nth(s.at?)).map(|p| p.display().to_string());
                let t = picked.unwrap_or_else(|| typed.trim().trim_matches('"').to_string());
                app.address = None;
                go_to_typed(app, &t);
            } else {
                app.address = None;
            }
        }
        return;
    }
    // breadcrumbs: Home › C: › Users › Name
    let loc = app.pane().loc.clone();
    let segs = crumbs(&loc);
    let font = egui::FontId::proportional(13.5);
    let chev_w = 22.0;
    let inner = rect.shrink2(vec2(10.0, 0.0));
    let widths: Vec<f32> = segs.iter().map(|(s, _)| ui.painter().layout_no_wrap(s.clone(), font.clone(), TEXT).size().x + 18.0).collect();
    // show the last segments that fit
    let mut first = 0;
    let home_w = 34.0;
    while first < segs.len() - 1 && home_w + widths[first..].iter().sum::<f32>() + chev_w * (segs.len() - first + 1) as f32 > inner.width() { first += 1; }
    let mut x = inner.left();
    let hr = Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(30.0, 28.0));
    let hresp = ui.interact(hr, ui.scope_id().with("crumb_home"), Sense::click());
    if hresp.hovered() { ui.painter().rect_filled(hr, 10, bg(4)); }
    ui.painter().text(hr.center(), egui::Align2::CENTER_CENTER, if first > 0 { "…" } else { ic::HOME }, egui::FontId::proportional(14.0), MUTED);
    if hresp.clicked() { if app.activation_click { app.run("address"); } else { app.open_location(Loc::Home); } }
    x += home_w;
    let mut clicked = None;
    let mut open_list = None;
    for (i, (s, l)) in segs.iter().enumerate().skip(first) {
        if matches!(loc, Loc::Home) { break; }
        // the arrow lists the folders in the place before it
        let before = if i == 0 { None } else { Some(&segs[i - 1].1) };
        arrow(ui, app, i, x, rect, before, &mut open_list);
        x += chev_w - 6.0;
        let r = Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(widths[i], 28.0));
        let resp = ui.interact(r, ui.scope_id().with(("crumb", i)), Sense::click());
        if resp.hovered() { ui.painter().rect_filled(r, 10, bg(4)); }
        let last = i == segs.len() - 1;
        ui.painter().text(r.left_center() + vec2(9.0, 0.0), egui::Align2::LEFT_CENTER, s, font.clone(), if last { TEXT } else { MUTED.gamma_multiply(1.15) });
        if resp.clicked() { clicked = Some(l.clone()); }
        // nothing can be dropped into an archive
        if let Loc::Folder(p) = l && !app.pane().archive.as_ref().is_some_and(|a| crate::fs::archive::covers(a, p)) { crate::shell::dnd::ZONES.lock().unwrap().push((r, crate::shell::dnd::Target::Folder(p.clone()))); }
        x += widths[i];
    }
    if let (Loc::Folder(_), Some(last)) = (&loc, segs.last()) { arrow(ui, app, segs.len(), x, rect, Some(&last.1), &mut open_list); }
    if let Some(f) = open_list { app.menu = None; app.flyout = f; return; }
    // the click that brought the window to the front only focuses the address bar (no surprise
    // navigation to whatever segment happened to be under the pointer)
    if clicked.is_some() && app.activation_click { app.run("address"); }
    else if let Some(l) = clicked { app.open_location(l); }
    else if resp.clicked() { app.run("address"); }
}

/// One arrow between the parts of the address: a click lists the folders in `dir` (None: the drives).
fn arrow(ui: &Ui, app: &App, i: usize, x: f32, bar: Rect, dir: Option<&Loc>, open: &mut Option<Option<Flyout>>) {
    let r = Rect::from_min_size(pos2(x - 1.0, bar.top() + 5.0), vec2(17.0, 28.0));
    let resp = ui.interact(r, ui.scope_id().with(("crumb_arrow", i)), Sense::click());
    // (what is inside an archive isn't on the disk)
    let folder = match dir { Some(Loc::Folder(p)) => (!app.pane().archive.as_ref().is_some_and(|a| crate::fs::archive::covers(a, p))).then_some(p), _ => None };
    let works = dir.is_none() || folder.is_some();
    if works && resp.hovered() { ui.painter().rect_filled(r, 8, bg(4)); }
    ui.painter().text(pos2(x + 4.0, bar.center().y), egui::Align2::LEFT_CENTER, ic::CHEVRON, egui::FontId::proportional(9.0), MUTED);
    if !works || !resp.clicked() { return; }
    let list = match folder {
        Some(p) => flyout::folders_in(p, app.settings.show_hidden),
        None => std::sync::Arc::new(std::sync::Mutex::new(Some(app.drives.iter().map(|d| (d.title(), d.root.clone())).collect()))),
    };
    *open = Some(Flyout::new(pos2(r.left() - 8.0, bar.bottom() + 6.0), flyout::Kind::Folders(list)));
}

/// Folders that fit what is typed in the address bar.
pub struct Suggest { dir: std::path::PathBuf, list: flyout::Folders, /** the highlighted row */ at: Option<usize>, /** where it was drawn */ rect: Rect, bar: Rect }

const MAX_SUGGESTIONS: usize = 8;

/// The folder that is being typed in and the beginning of the name after it.
fn split_typed(t: &str) -> Option<(std::path::PathBuf, String)> {
    let t = t.trim_start().trim_start_matches('"');
    let at = t.rfind(['\\', '/'])?;
    let dir = &t[..=at];
    // complete enough to ask the disk: C:\ or \\server\share\
    let ok = dir.as_bytes().get(1) == Some(&b':') || dir.starts_with(r"\\") && dir[2..].split('\\').filter(|p| !p.is_empty()).count() >= 2;
    ok.then(|| (dir.into(), t[at + 1..].to_lowercase()))
}

impl Suggest {
    fn fits(&self, typed: &str) -> Vec<std::path::PathBuf> {
        let Some((_, begin)) = split_typed(&expand(typed, |v| std::env::var(v).ok())) else { return Vec::new() };
        let list = self.list.lock().unwrap();
        list.iter().flatten().filter(|(n, _)| { let n = n.to_lowercase(); n.starts_with(&begin) && n != begin }).take(MAX_SUGGESTIONS).map(|x| x.1.clone()).collect()
    }
}

fn suggest(ui: &Ui, app: &mut App, typed: &str, bar: Rect) {
    let Some((dir, _)) = split_typed(&expand(typed, |v| std::env::var(v).ok())) else { app.suggest = None; return };
    if app.suggest.as_ref().is_none_or(|s| s.dir != dir) {
        // (not for the address that the bar opens with: only once something is typed)
        if app.pane().loc.path().is_some_and(|p| p.as_os_str() == typed) { app.suggest = None; return; }
        app.suggest = Some(Suggest { list: flyout::folders_in(&dir, app.settings.show_hidden), dir, at: None, rect: Rect::NOTHING, bar });
    }
    let Some(s) = &mut app.suggest else { return };
    s.bar = bar;
    let n = s.fits(typed).len();
    let (down, up) = ui.input(|i| (i.key_pressed(Key::ArrowDown), i.key_pressed(Key::ArrowUp)));
    if n == 0 { s.at = None; }
    else if down { s.at = Some(s.at.map_or(0, |a| (a + 1) % n)); }
    else if up { s.at = s.at.and_then(|a| a.checked_sub(1)); }
    else if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_)))) { s.at = None; }
}

/// The list under the address bar.
pub fn suggestions(ctx: &egui::Context, app: &mut App) {
    let (Some(typed), Some(s)) = (&app.address, &mut app.suggest) else { app.suggest = None; return };
    let fits = s.fits(typed);
    if fits.is_empty() { s.rect = Rect::NOTHING; return; }
    let mut go = None;
    let area = egui::Area::new(egui::Id::unique("suggest")).order(egui::Order::Foreground).fixed_pos(s.bar.left_bottom() + vec2(0.0, 6.0)).show(ctx, |ui| {
        egui::Frame::new().fill(FROST).corner_radius(16).inner_margin(8).stroke(Stroke::new(1.0, FROST_EDGE)).show(ui, |ui| {
            ui.set_width(s.bar.width().min(420.0) - 16.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, p) in fits.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
                if s.at == Some(i) || resp.hovered() { ui.painter().rect_filled(r, PILL, accent_bg()); }
                ui.painter().text(r.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, ic::FOLDER, egui::FontId::proportional(14.0), accent_text());
                ui.painter().with_clip_rect(r.shrink2(vec2(8.0, 0.0))).text(r.left_center() + vec2(42.0, 0.0), egui::Align2::LEFT_CENTER, crate::app::folder_title(p), egui::FontId::proportional(13.5), TEXT);
                if resp.clicked() { go = Some(p.clone()); }
            }
        });
    });
    ctx.move_to_top(area.response.layer_id);
    s.rect = area.response.rect;
    if let Some(p) = go { app.address = None; app.suggest = None; app.open_location(Loc::Folder(p)); }
}

/// The parts of a location: name and where a click leads.
fn crumbs(loc: &Loc) -> Vec<(String, Loc)> {
    let mut segs: Vec<(String, Loc)> = vec![];
    match loc {
        Loc::Home => segs.push(("Home".into(), Loc::Home)),
        Loc::Recycle => segs.push(("Recycle Bin".into(), Loc::Recycle)),
        Loc::Folder(p) => {
            let mut acc = std::path::PathBuf::new();
            for c in p.components() {
                match c {
                    std::path::Component::Prefix(px) => { acc.push(px.as_os_str()); }
                    std::path::Component::RootDir => { acc.push("\\"); segs.push((crate::app::folder_title(&acc), Loc::Folder(acc.clone()))); }
                    std::path::Component::Normal(n) => {
                        acc.push(n);
                        // an archive taken out of another one: show where it came from, not our temp folder
                        if let Some(o) = crate::fs::archive::origin(&acc) { segs = o.parent().map(|o| crumbs(&Loc::Folder(o.to_path_buf()))).unwrap_or_default(); }
                        segs.push((n.to_string_lossy().into_owned(), Loc::Folder(acc.clone())));
                    }
                    _ => {}
                }
            }
            if segs.is_empty() { segs.push((p.display().to_string(), loc.clone())); }
        }
    }
    segs
}

/// Address bar input: a path, %VARIABLES%, "home", "recycle bin", or shell:-style names.
fn go_to_typed(app: &mut App, t: &str) {
    if t.is_empty() { return; }
    let low = t.to_lowercase();
    if low == "home" || low == "shell:home" { app.open_location(Loc::Home); return; }
    if matches!(low.as_str(), "recycle" | "recycle bin" | "recyclebin" | "$recycle.bin") || low.starts_with("shell:recycle") { app.open_location(Loc::Recycle); return; }
    // %USERPROFILE%\Desktop etc.
    let s = expand(t, |v| std::env::var(v).ok());
    if let Some(name) = low.strip_prefix("shell:") {
        if let Some((_, _, p)) = app.known.iter().find(|k| k.0.to_lowercase() == name) { let p = p.clone(); app.open_location(Loc::Folder(p)); return; }
    }
    let mut p = std::path::PathBuf::from(s);
    if p.as_os_str().len() == 2 && p.to_string_lossy().ends_with(':') { p.push("\\"); }
    if p.is_relative() { if let Some(cur) = app.pane().loc.path() { p = cur.join(p); } }
    // a file: open its folder and select it (no metadata call on a network path here)
    let ext_like = !crate::fs::archive::is_archive(&p) && p.extension().is_some() && !p.to_string_lossy().starts_with(r"\\") && p.is_file();
    if ext_like {
        let key = crate::app::name_key(&p);
        if let Some(d) = p.parent() { app.open_location(Loc::Folder(d.to_path_buf())); app.pane_mut().pending_select = vec![key]; }
    } else {
        app.open_location(Loc::Folder(p));
    }
}

/// Put in the values of %VARIABLES%; a % that belongs to a folder's name stays.
pub fn expand(t: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut s = String::new();
    let mut rest = t;
    while let Some(a) = rest.find('%') {
        s.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%').and_then(|b| Some((var(&after[..b])?, b))) {
            Some((v, b)) => { s.push_str(&v); rest = &after[b + 1..]; }
            None => { s.push('%'); rest = after; }
        }
    }
    s + rest
}

fn search(ui: &mut Ui, app: &mut App, w: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(w, 38.0), Sense::hover());
    ui.painter().rect_filled(rect, PILL, glass(bg(2), app));
    ui.painter().text(rect.left_center() + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, ic::SEARCH, egui::FontId::proportional(13.0), MUTED);
    let id = egui::Id::unique("search");
    let p = app.pane_mut();
    let hint = match &p.loc { Loc::Folder(f) => format!("Search {}", crate::app::folder_title(f.as_path())), _ => "Filter".into() };
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(rect.min + vec2(38.0, 6.0), rect.max - vec2(34.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let before = p.filter.clone();
    let r = child.add(egui::TextEdit::singleline(&mut p.filter).id(id).frame(egui::Frame::NONE).hint_text(hint).font(egui::FontId::proportional(13.5)).desired_width(f32::INFINITY));
    if r.gained_focus() && crate::index::installed() { crate::index::warm_up(); }
    if p.filter != before {
        if p.search.is_some() { p.stop_search(); }
        p.view_dirty = true;
    }
    // Enter: search all subfolders too (live results on a background thread)
    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !p.filter.trim().is_empty() && matches!(p.loc, Loc::Folder(_)) {
        let q = p.filter.clone();
        let hidden = app.settings.show_hidden;
        app.pane_mut().start_search(&q, hidden);
    }
    if !app.pane().filter.is_empty() || app.pane().search.is_some() {
        let cr = Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), vec2(24.0, 24.0));
        let c = ui.interact(cr, ui.scope_id().with("search_clear"), Sense::click());
        if c.hovered() { ui.painter().rect_filled(cr, PILL, bg(4)); }
        ui.painter().text(cr.center(), egui::Align2::CENTER_CENTER, ic::CLOSE, egui::FontId::proportional(10.0), MUTED);
        if c.clicked() { let p = app.pane_mut(); p.stop_search(); p.filter.clear(); p.view_dirty = true; }
    }
    if app.focus_search {
        app.focus_search = false;
        ui.ctx().memory_mut(|m| m.request_focus(id));
    }
}

// ---------------------------------------------------------------- command bar

/// Simple command bar (Samsung My Files–like): New, Paste when there is something to paste,
/// View, Sort and one "More" menu for everything else. Actions on selected files live in the
/// floating selection bar and the context menu.
pub fn command_bar(ui: &mut Ui, app: &mut App) {
    let p = app.pane();
    let in_folder = p.folder().is_some();
    let recycle = matches!(p.loc, Loc::Recycle);
    let nsel = p.sel_count();
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if recycle {
            if cmd(ui, ic::RESTORE, "Restore", nsel > 0).clicked() { app.restore(); }
            if cmd(ui, ic::RECYCLE, "Empty Recycle Bin", !app.pane().entries.is_empty()).clicked() { app.empty_bin(); }
        } else if let Some(a) = app.pane().archive.clone() {
            let all = ui.add_enabled(app.pane().state == crate::app::State::Ready, egui::Button::new(bold(format!("{}  Extract all", ic::UNZIP), 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(132.0, 40.0)));
            if all.clicked() { app.extract_archive(a); }
        } else {
            let new = ui.add_enabled(in_folder, egui::Button::new(bold(format!("{}  New", ic::ADD), 14.0).color(pal().on_accent)).fill(accent()).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(96.0, 40.0)));
            egui::Popup::menu(&new).show(|ui| {
                ui.set_min_width(200.0);
                if menu_row(ui, ic::NEW_FOLDER, "Folder", "Ctrl+Shift+N") { app.run("new_folder"); ui.close(); }
                for f in new_files() { if menu_row(ui, ic::EDIT, &f.label, "") { new_file(app, &f); ui.close(); } }
            });
            if in_folder && crate::shell::clip::has_files() && cmd(ui, ic::PASTE, "Paste", true).clicked() { app.run("paste"); }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if app.upd.chip(ui) { app.quit = true; }
            let more = cmd(ui, ic::MORE, "More", true);
            egui::Popup::menu(&more).show(|ui| {
                ui.set_min_width(240.0);
                if let Some(u) = app.undo.last().map(|r| r.label()) { if menu_row(ui, ic::UNDO, &format!("Undo {u}"), "Ctrl+Z") { app.run("undo"); ui.close(); } }
                if let Some(r) = app.redo.last().map(|r| r.label()) { if menu_row(ui, ic::REDO, &format!("Redo {r}"), "Ctrl+Y") { app.run("redo"); ui.close(); } }
                if menu_row(ui, ic::SELECT_ALL, "Select all", "Ctrl+A") { app.run("select_all"); ui.close(); }
                if menu_row(ui, "", "Invert selection", "") { app.run("invert"); ui.close(); }
                ui.separator();
                let g = app.pane().group;
                let next = match g { GroupBy::None => GroupBy::Date, GroupBy::Date => GroupBy::Type, GroupBy::Type => GroupBy::None };
                let gl = match g { GroupBy::None => "Group: off", GroupBy::Date => "Group: by date", GroupBy::Type => "Group: by type" };
                if menu_row(ui, ic::GROUP, gl, "") { app.set_group(next); }
                let h = app.settings.show_hidden;
                if menu_row(ui, if h { ic::CHECK } else { ic::HIDDEN }, "Hidden files", "Ctrl+H") { app.run("hidden"); ui.close(); }
                let e = app.settings.show_ext;
                if menu_row(ui, if e { ic::CHECK } else { "" }, "File extensions", "") { app.settings.show_ext = !e; app.save_settings(); ui.close(); }
                let pv = app.settings.preview;
                if menu_row(ui, if pv { ic::CHECK } else { ic::PREVIEW }, "Preview pane", "Alt+P") { app.run("preview"); ui.close(); }
                let dual = app.tab().panes.len() == 2;
                if menu_row(ui, if dual { ic::CHECK } else { ic::DUAL }, "Two panes side by side", "F3") { app.run("dual_pane"); ui.close(); }
                if menu_row(ui, if app.fullscreen { ic::CHECK } else { "\u{E740}" }, "Full screen", "F11") { app.run("fullscreen"); ui.close(); }
                ui.separator();
                if menu_row(ui, ic::SETTINGS, "Settings", "Ctrl+,") { app.settings_open = true; ui.close(); }
            });
            let sort = cmd(ui, ic::SORT, "Sort", true);
            egui::Popup::menu(&sort).show(|ui| {
                ui.set_min_width(200.0);
                let (cur, desc) = (app.pane().sort, app.pane().desc);
                for (s, l) in [(SortBy::Name, "Name"), (SortBy::Date, if recycle { "Date deleted" } else { "Date" }), (SortBy::Type, "Type"), (SortBy::Size, "Size")] {
                    let mark = if cur == s { if desc { "  ↓" } else { "  ↑" } } else { "" };
                    if menu_row(ui, if cur == s { ic::CHECK } else { "" }, &format!("{l}{mark}"), "") { app.set_sort(s); ui.close(); }
                }
            });
            let view = cmd(ui, match app.pane().mode { ViewMode::Details => ic::DETAILS, ViewMode::List => ic::LIST, ViewMode::Icons => ic::GRID }, "View", true);
            egui::Popup::menu(&view).show(|ui| {
                ui.set_min_width(200.0);
                let m = app.pane().mode;
                for (v, i, l) in [(ViewMode::Icons, ic::GRID, "Icons"), (ViewMode::List, ic::LIST, "List"), (ViewMode::Details, ic::DETAILS, "Details")] {
                    if menu_row(ui, if m == v { ic::CHECK } else { i }, l, "") { app.set_view(v); ui.close(); }
                }
            });
        });
    });
}

/// Row in a dropdown: icon, label, shortcut hint.
pub fn menu_row(ui: &mut Ui, icon: &str, label: &str, hint: &str) -> bool {
    // same look as the context menu rows (menu.rs): 40 px, accent pill on hover
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width().max(160.0), 40.0), Sense::click());
    let hot = resp.hovered();
    if hot { ui.painter().rect_filled(rect, PILL, accent_bg()); }
    ui.painter().text(rect.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, icon, egui::FontId::proportional(15.0), accent_text());
    ui.painter().text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), if hot { accent_text() } else { TEXT });
    if !hint.is_empty() { ui.painter().text(rect.right_center() - vec2(14.0, 0.0), egui::Align2::RIGHT_CENTER, hint, egui::FontId::proportional(12.0), MUTED); }
    resp.clicked()
}

/// A row under "New".
#[derive(Clone)]
pub struct NewFile { pub label: String, name: String, content: Content }

/// Text, and what the installed programs offer (Word, Excel and so on).
pub fn new_files() -> Vec<NewFile> {
    let text = NewFile { label: "Text document".into(), name: "New Text Document.txt".into(), content: Content::Empty };
    let more = crate::shell::extra::new_types().unwrap_or_default().into_iter().map(|t| NewFile { name: format!("New {}{}", t.name, t.ext).replace(|c| r#"\/:*?"<>|"#.contains(c), "-"), label: t.name, content: t.content });
    std::iter::once(text).chain(more).collect()
}

/// A new file: created, selected and put in rename mode.
pub fn new_file(app: &mut App, f: &NewFile) {
    let Some(dir) = app.pane().folder().map(|p| p.to_path_buf()) else { return };
    let path = crate::fs::unique_name(&dir, &f.name);
    match crate::shell::extra::create(&path, &f.content) {
        Ok(_) => {
            let p = app.pane_mut();
            p.pending_select = vec![crate::app::name_key(&path)];
            p.pending_rename = true;
            p.refresh();
            app.undo.push(crate::app::UndoRec::NewFolder { path });
            app.redo.clear();
        }
        Err(e) => app.toast(format!("Couldn't create it: {e}")),
    }
}

/// Send the selection to Cosmos Share.
pub fn share(app: &mut App) {
    let paths: Vec<String> = app.pane().selected_paths().iter().map(|p| p.display().to_string()).collect();
    if paths.is_empty() { return; }
    let mut args = vec!["--send".to_string()];
    args.extend(paths);
    app.launch("GalaxyShare", args);
}

/// Compose a mail with the selection attached in Cosmos Mail.
pub fn email(app: &mut App) {
    let mut args = vec!["--compose".to_string()];
    for p in app.pane().selected_paths() { args.push("--attach".into()); args.push(p.display().to_string()); }
    app.launch("GalaxyMail", args);
}

// ---------------------------------------------------------------- status line

pub fn status(ui: &mut Ui, app: &mut App) {
    let p = app.pane();
    ui.horizontal_centered(|ui| {
        let small = |t: String| RichText::new(t).size(12.5).color(MUTED);
        match &p.loc {
            Loc::Home => {} // the page title already says Home
            _ => {
                let n = p.view.len();
                ui.label(small(format!("{n} item{}", if n == 1 { "" } else { "s" })));
                let sel = p.selected();
                if !sel.is_empty() {
                    let counted = app.sizer.as_ref().filter(|s| sel.len() == 1 && p.path_of(sel[0]) == s.path).map(|s| s.totals()).filter(|t| t.state == crate::fs::size::State::Done);
                    let bytes: u64 = counted.map_or(0, |t| t.bytes) + sel.iter().map(|&i| &p.shown()[i as usize]).filter(|e| !e.is_dir()).map(|e| e.size).sum::<u64>();
                    ui.label(small(format!("·  {} selected{}", sel.len(), if bytes > 0 { format!("  {}", crate::fs::size_label(bytes)) } else { String::new() })));
                }
                if let Some(s) = &p.search {
                    let t = if s.job.finished() && s.index.is_none() { format!("·  {} found", s.entries.len()) } else { format!("·  searching… {} found", s.entries.len()) };
                    ui.label(RichText::new(t).size(12.0).color(accent_text()));
                }
            }
        }
        if app.ops.running > 0 {
            ui.label(RichText::new("·  working…").size(12.0).color(accent_text()));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn variables_in_the_address() {
        let var = |v: &str| (v == "HOME").then(|| r"C:\me".to_string());
        assert_eq!(super::expand(r"%HOME%\x", var), r"C:\me\x");
        assert_eq!(super::expand(r"D:\100% wool\50%\%HOME%", var), r"D:\100% wool\50%\C:\me");
        assert_eq!(super::expand("a%", var), "a%");
    }

    #[test]
    fn typed_paths() {
        let s = |t: &str| super::split_typed(t).map(|(d, n)| (d.display().to_string(), n));
        assert_eq!(s(r"C:\Us"), Some((r"C:\".into(), "us".into())));
        assert_eq!(s(r"C:\Users\"), Some((r"C:\Users\".into(), "".into())));
        assert_eq!(s(r"\\nas\film"), None); // the share isn't complete
        assert_eq!(s(r"\\nas\film\A"), Some((r"\\nas\film\".into(), "a".into())));
        assert_eq!(s("home"), None);
        assert_eq!(s("fö/ä"), None);
    }
}
