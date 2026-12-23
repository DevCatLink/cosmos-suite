//! The pages: home, search, library, liked songs, and one for a playlist, album or artist.

use egui::{FontId, Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use crate::api::Src;
use crate::app::{Shelf, Target};
use crate::model::{Item, Kind, Track};
use songs::Look;

const PAD: f32 = 20.0;

pub fn draw(ui: &mut Ui, app: &mut App) {
    if app.page == Page::Settings { return settings::draw(ui, app); }
    let page = app.page.clone();
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut area = egui::ScrollArea::vertical().id_salt(&page).auto_shrink([false, false]);
    if std::mem::take(&mut app.scroll_top) { area = area.vertical_scroll_offset(0.0); }
    if page == Page::Search { inner(ui, |ui| search_box(ui, app)); }
    area.show(ui, |ui| {
        match &page {
            Page::Home => inner(ui, |ui| home(ui, app)),
            Page::Search => inner(ui, |ui| results(ui, app)),
            Page::Library => inner(ui, |ui| library(ui, app)),
            Page::Liked => liked(ui, app),
            Page::Item(k, id) => item(ui, app, *k, id),
            Page::Settings => {}
        }
        ui.add_space(24.0);
    });
}

fn inner(ui: &mut Ui, f: impl FnOnce(&mut Ui)) { egui::Frame::new().inner_margin(egui::Margin::symmetric(PAD as i8, 0)).show(ui, f); }

fn back(ui: &mut Ui, app: &mut App) {
    if app.history.is_empty() { return; }
    let r = Rect::from_min_size(ui.max_rect().min + vec2(12.0, 12.0), vec2(44.0, 44.0));
    if round(ui, r, "back", ic::BACK, 16.0, TEXT, "Back (Alt+Left)").clicked() { app.go_back(); }
}

fn section(ui: &mut Ui, title: &str) { ui.add_space(24.0); ui.label(bold(title, 18.0)); ui.add_space(12.0); }

// ---------------------------------------------------------------- tiles

fn columns(width: f32) -> (usize, f32) {
    let n = ((width + 16.0) / 176.0).floor().max(2.0);
    (n as usize, (width - (n - 1.0) * 16.0) / n)
}

/// A grid of covers; only rows on screen are drawn. `rows`: at most this many.
fn tiles(ui: &mut Ui, app: &mut App, items: &[Item], rows: Option<usize>) {
    let (n, w) = columns(ui.available_width());
    let items = &items[..items.len().min(rows.map_or(usize::MAX, |r| r * n))];
    let h = w + 62.0;
    let lines = items.len().div_ceil(n);
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), lines as f32 * h), Sense::hover());
    for (i, it) in items.iter().enumerate() {
        let r = Rect::from_min_size(all.min + vec2((i % n) as f32 * (w + 16.0), (i / n) as f32 * h), vec2(w, h - 8.0));
        if ui.is_rect_visible(r) { tile(ui, app, r, it); }
    }
}

fn tile(ui: &mut Ui, app: &mut App, r: Rect, it: &Item) {
    let id = ui.scope_id().with(("tile", &it.id));
    let resp = ui.interact(r, id, Sense::click());
    let hover = ui.rect_contains_pointer(r);
    if hover || resp.has_focus() { ui.painter().rect_filled(r.expand(8.0), 16.0, bg(2)); }
    let pic = Rect::from_min_size(r.min, vec2(r.width(), r.width()));
    cover(ui, app, pic, &it.covers, if it.kind == Kind::Artist { ic::PEOPLE } else { ic::NOTE });
    let on = app.is_context(&it.uri());
    // the play button sits below the cover: nothing may cover the artwork
    let b = Rect::from_center_size(pos2(r.right() - 18.0, pic.bottom() + 27.0), vec2(36.0, 36.0));
    let show = hover || on;
    let w = r.width() - if show { 44.0 } else { 0.0 };
    let (_, cut) = line_text(ui.painter(), pos2(r.left(), pic.bottom() + 18.0), w, &it.name, bold_font(14.0), if on { accent_text() } else { TEXT });
    line_text(ui.painter(), pos2(r.left(), pic.bottom() + 38.0), w, &it.sub, FontId::proportional(13.0), MUTED);
    let mut play = false;
    if show { play = play_circle(ui, b, id.with("play"), if on && app.now.playing { ic::PAUSE } else { ic::PLAY }).clicked(); }
    menu::on_right_click(&resp, app, || Target::Item(it.clone()));
    if play { if on { app.toggle() } else { app.play_item(it) } } else if resp.clicked() { app.open(it); }
    if cut { resp.on_hover_text(&it.name); }
}

// ---------------------------------------------------------------- home

fn home(ui: &mut Ui, app: &mut App) {
    ui.add_space(24.0);
    let h = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wHour;
    let hello = match h { 5..=11 => "Good morning", 12..=17 => "Good afternoon", _ => "Good evening" };
    let first = app.lib.name.split_whitespace().next().unwrap_or("").to_string();
    ui.label(bold(if first.is_empty() { hello.to_string() } else { format!("{hello}, {first}") }, 28.0));
    // borrowed for this frame: a library can hold thousands of entries, too many to copy 60 times a second
    let l = std::mem::take(&mut app.lib);
    if !l.recent.is_empty() { section(ui, "Played recently"); recent_grid(ui, app, &l.recent); }
    for (title, v) in [("Your playlists", &l.playlists), ("Saved albums", &l.albums), ("Artists you play a lot", &l.top)] {
        if !v.is_empty() { section(ui, title); tiles(ui, app, v, Some(1)); }
    }
    if l.recent.is_empty() && l.playlists.is_empty() && l.albums.is_empty() && l.top.is_empty() { center_note(ui, ic::NOTE, "Loading your music", "If you have no saved music yet, start with a search."); }
    app.lib = l;
}

/// Two or three columns of songs, tap to play.
fn recent_grid(ui: &mut Ui, app: &mut App, songs: &[Track]) {
    let n = (ui.available_width() / 300.0).floor().clamp(1.0, 3.0) as usize;
    let w = (ui.available_width() - (n as f32 - 1.0) * 8.0) / n as f32;
    let songs = &songs[..songs.len().min(if n == 1 { 4 } else { n * 3 })];
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), songs.len().div_ceil(n) as f32 * 64.0), Sense::hover());
    for (i, t) in songs.iter().enumerate() {
        let r = Rect::from_min_size(all.min + vec2((i % n) as f32 * (w + 8.0), (i / n) as f32 * 64.0), vec2(w, 56.0));
        ui.painter().rect_filled(r, 14.0, bg(2));
        let id = ui.scope_id().with(("recent", i));
        if songs::row(ui, app, r, id, None, t, Look { cover: true, album: false }, None) {
            // the song in its album, so something follows it
            if t.album.id.is_empty() { app.play_songs(vec![t.uri.clone()], 0, Some(t.clone())); } else { app.play_in_album(t); }
        }
    }
}

// ---------------------------------------------------------------- search

fn search_box(ui: &mut Ui, app: &mut App) {
    ui.add_space(20.0);
    let w = ui.available_width().min(720.0);
    let (r, _) = ui.allocate_exact_size(vec2(w, 48.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(3));
    ui.painter().text(pos2(r.left() + 24.0, r.center().y), egui::Align2::CENTER_CENTER, ic::SEARCH, FontId::proportional(16.0), MUTED);
    let field = Rect::from_min_max(pos2(r.left() + 46.0, r.top() + 4.0), pos2(r.right() - 48.0, r.bottom() - 4.0));
    let e = ui.put(field, egui::TextEdit::singleline(&mut app.query).id(egui::Id::unique("search box")).hint_text("Songs, artists, albums or a Spotify link").frame(egui::Frame::NONE).font(FontId::proportional(16.0)).align(egui::Align2::LEFT_CENTER));
    if std::mem::take(&mut app.focus_search) { e.request_focus(); }
    if e.changed() { app.typed(); }
    if e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { app.search_now(); }
    if !app.query.is_empty() {
        let b = Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), vec2(40.0, 40.0));
        if round(ui, b, "clear search", ic::CLOSE, 12.0, MUTED, "Clear").clicked() { app.query.clear(); app.search_now(); app.focus_search = true; }
    }
    ui.add_space(8.0);
}

fn results(ui: &mut Ui, app: &mut App) {
    if let Some(e) = app.search_error.clone() { center_note(ui, ic::INFO, "The search didn't work", &e); return; }
    let Some(f) = app.found.clone() else {
        if app.searching { ui.vertical_centered(|ui| { ui.add_space(64.0); ui.add(egui::Spinner::new().size(28.0).color(accent())); }); }
        else { center_note(ui, ic::SEARCH, "Find something to play", ""); }
        return;
    };
    if f.tracks.is_empty() && f.albums.is_empty() && f.artists.is_empty() && f.playlists.is_empty() { return center_note(ui, ic::SEARCH, "Nothing found", "Check the spelling or try fewer words."); }
    if !f.tracks.is_empty() {
        section(ui, "Songs");
        let mut play = None;
        for (i, t) in f.tracks.iter().enumerate() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), songs::ROW), Sense::hover());
            if !ui.is_rect_visible(r) { continue; }
            let id = ui.scope_id().with(("found", i));
            if songs::row(ui, app, r, id, None, t, Look { cover: true, album: true }, None) { play = Some(i); }
        }
        if let Some(i) = play { app.play_songs(f.tracks.iter().map(|t| t.uri.clone()).collect(), i, Some(f.tracks[i].clone())); }
        if app.more_songs { ui.add_space(8.0); if chip(ui, if app.searching { "Loading…" } else { "More songs" }, false).clicked() { app.search_more(); } }
    }
    for (title, v) in [("Artists", &f.artists), ("Albums", &f.albums), ("Playlists", &f.playlists)] {
        if !v.is_empty() { section(ui, title); tiles(ui, app, v, Some(2)); }
    }
}

// ---------------------------------------------------------------- library

fn library(ui: &mut Ui, app: &mut App) {
    ui.add_space(24.0);
    ui.label(bold("Library", 28.0));
    ui.add_space(12.0);
    ui.horizontal(|ui| for (s, label) in [(Shelf::Playlists, "Playlists"), (Shelf::Albums, "Albums"), (Shelf::Artists, "Artists")] {
        if chip(ui, label, app.shelf == s).clicked() { app.shelf = s; }
    });
    ui.add_space(20.0);
    let shelf = app.shelf;
    let (v, empty) = match shelf {
        Shelf::Playlists => (std::mem::take(&mut app.lib.playlists), "No playlists yet"),
        Shelf::Albums => (std::mem::take(&mut app.lib.albums), "No saved albums yet"),
        Shelf::Artists => (std::mem::take(&mut app.lib.artists), "You don't follow any artists yet"),
    };
    if shelf == Shelf::Playlists {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
        ui.painter().rect_filled(r, 20.0, if resp.hovered() { bg(3) } else { bg(2) });
        let pic = Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(40.0, 40.0));
        ui.painter().rect_filled(pic, 4.0, pal().accent_bg);
        ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, ic::CHECK, FontId::proportional(16.0), accent_text());
        ui.painter().text(pos2(pic.right() + 14.0, r.center().y), egui::Align2::LEFT_CENTER, "Liked Songs", bold_font(15.0), TEXT);
        ui.painter().text(pos2(r.right() - 24.0, r.center().y), egui::Align2::CENTER_CENTER, ic::RIGHT, FontId::proportional(12.0), MUTED);
        if resp.clicked() { app.go(Page::Liked); }
        ui.add_space(20.0);
    }
    if v.is_empty() {
        let (title, sub) = match &app.lib_error {
            _ if app.lib_known.contains(&shelf) => (empty, ""),
            Some(e) => ("Couldn't load this", e.as_str()),
            None => ("Loading…", ""),
        };
        center_note(ui, ic::LIBRARY, title, sub);
    } else { tiles(ui, app, &v, None); }
    *match shelf { Shelf::Playlists => &mut app.lib.playlists, Shelf::Albums => &mut app.lib.albums, Shelf::Artists => &mut app.lib.artists } = v;
}

// ---------------------------------------------------------------- lists

/// Title area of a page: cover, name, what it is, and its buttons.
fn head(ui: &mut Ui, app: &mut App, it: Option<&Item>, src: &Src, title: &str, kind: &str, sub: &str) {
    let full = ui.max_rect();
    let narrow = full.width() < 560.0;
    let s = if narrow { 120.0 } else { 184.0 };
    let top = if app.history.is_empty() { 24.0 } else { 64.0 };
    let area = Rect::from_min_size(full.min, vec2(full.width(), top + s + 88.0));
    let pic = Rect::from_min_size(full.min + vec2(PAD, top), vec2(s, s));
    // the cover's colour is only known once it is loaded; it was drawn small somewhere before in most cases
    let color = it.and_then(|i| i.covers.pick(s * ui.ctx().pixels_per_point())).map(str::to_string).and_then(|u| app.images.get(&u)).map(|c| c.1);
    if let Some(c) = color { tint_top(ui, area, c); } else if it.is_none() { tint_top(ui, area, accent().gamma_multiply(0.35)); }
    back(ui, app);
    match it {
        Some(i) => { cover(ui, app, pic, &i.covers, if i.kind == Kind::Artist { ic::PEOPLE } else { ic::NOTE }); }
        None => { ui.painter().rect_filled(pic, 8.0, pal().accent_bg); ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, ic::CHECK, FontId::proportional(s * 0.3), accent_text()); }
    }
    let x = pic.right() + 24.0;
    let w = full.right() - x - PAD;
    ui.painter().text(pos2(x, pic.top() + s * 0.24), egui::Align2::LEFT_CENTER, kind, FontId::proportional(13.0), TEXT);
    // the title gets smaller before it is cut
    let mut size = if narrow { 24.0 } else { 40.0 };
    while size > 20.0 && ui.painter().layout_no_wrap(title.into(), bold_font(size), TEXT).size().x > w { size -= 4.0; }
    let (tr, cut) = line_text(ui.painter(), pos2(x, pic.top() + s * 0.48), w, title, bold_font(size), TEXT);
    if cut { ui.interact(tr, ui.scope_id().with("page title"), Sense::hover()).on_hover_text(title); }
    let (sr, _) = line_text(ui.painter(), pos2(x, pic.top() + s * 0.72), w, sub, FontId::proportional(14.0), MUTED);
    if let Some(a) = it.and_then(|i| i.artists.first()).filter(|a| !a.id.is_empty()) {
        if ui.interact(sr, ui.scope_id().with("page artist"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { app.go(Page::Item(Kind::Artist, a.id.clone())); }
    }
    ui.allocate_exact_size(vec2(full.width(), top + s + 16.0), Sense::hover());

    let uri = it.map(|i| i.uri());
    let on = match &uri { Some(u) => app.is_context(u), None => app.connected() && app.now.context.as_ref().is_some_and(|c| c.ends_with(":collection")) };
    let (r, _) = ui.allocate_exact_size(vec2(full.width(), 56.0), Sense::hover());
    let b = Rect::from_min_size(r.min + vec2(PAD, 0.0), vec2(56.0, 56.0));
    if play_circle(ui, b, "play page", if on && app.now.playing { ic::PAUSE } else { ic::PLAY }).clicked() { if on { app.toggle() } else { app.play_all(src, false) } }
    let mut x = b.right() + 12.0;
    let next = |x: &mut f32| { let r = Rect::from_min_size(pos2(*x, b.top() + 6.0), vec2(44.0, 44.0)); *x += 48.0; r };
    if round(ui, next(&mut x), "shuffle page", ic::SHUFFLE, 17.0, TEXT, "Shuffle").clicked() { app.play_all(src, true); }
    if let (Some(i), Some(u)) = (it, &uri) {
        if !(i.kind == Kind::Playlist && i.owner == app.lib.me) { bar::save_button(ui, app, next(&mut x), u, false); }
        menu::button(ui, next(&mut x), "more page", app, || Target::Item(i.clone()));
        let mut u2 = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.right() - PAD - 152.0, b.top() + 6.0), vec2(152.0, 44.0))));
        open_spotify(&mut u2, u);
    }
    ui.add_space(16.0);
}

fn count(n: usize, one: &str, many: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {many}") } }

fn liked(ui: &mut Ui, app: &mut App) {
    let n = app.lists.get(&Src::Liked).and_then(|l| l.total);
    let sub = n.map(|n| count(n, "song", "songs")).unwrap_or_default();
    head(ui, app, None, &Src::Liked, "Liked Songs", "Collection", &sub);
    list_area(ui, |ui| songs::list(ui, app, &Src::Liked, Look { cover: true, album: true }, None));
}

fn list_area(ui: &mut Ui, f: impl FnOnce(&mut Ui)) { egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 0)).show(ui, f); }

fn item(ui: &mut Ui, app: &mut App, kind: Kind, id: &str) {
    let uri = format!("spotify:{}:{id}", kind.word());
    let Some(it) = app.infos.get(&uri).cloned() else {
        let e = app.info_errors.get(&uri).cloned();
        back(ui, app);
        match e {
            Some(e) => {
                center_note(ui, ic::INFO, &format!("Can't show this {}", kind.word()), &e);
                ui.vertical_centered(|ui| { ui.add_space(16.0); open_spotify(ui, &uri); });
            }
            None => { ui.vertical_centered(|ui| { ui.add_space(120.0); ui.add(egui::Spinner::new().size(28.0).color(accent())); }); }
        }
        return;
    };
    let src = app.page_src().unwrap_or(Src::Liked);
    let total = app.lists.get(&src).and_then(|l| l.total).or(it.total.map(|n| n as usize));
    match kind {
        Kind::Playlist => {
            let sub = match total { Some(n) => format!("{} · {}", it.sub, count(n, "song", "songs")), None => it.sub.clone() };
            head(ui, app, Some(&it), &src, &it.name, "Playlist", &sub);
            let edit = app.may_edit(&it).then(|| it.id.clone());
            list_area(ui, |ui| songs::list(ui, app, &src, Look { cover: true, album: true }, edit.as_deref()));
        }
        Kind::Album => {
            let sub = match total { Some(n) => format!("{} · {}", it.sub, count(n, "song", "songs")), None => it.sub.clone() };
            head(ui, app, Some(&it), &src, &it.name, "Album", &sub);
            list_area(ui, |ui| songs::list(ui, app, &src, Look { cover: false, album: false }, None));
        }
        Kind::Artist => {
            head(ui, app, Some(&it), &src, &it.name, "Artist", "");
            inner(ui, |ui| section(ui, "Songs"));
            list_area(ui, |ui| songs::list(ui, app, &src, Look { cover: true, album: true }, None));
            let Some((total, albums)) = app.artist_albums.get(id).cloned() else { return };
            if albums.is_empty() { return; }
            inner(ui, |ui| {
                section(ui, "Albums and singles");
                tiles(ui, app, &albums, None);
                if albums.len() < total && chip(ui, "More", false).clicked() { app.api.artist_albums(id, albums.len()); }
            });
        }
    }
    if let Some(e) = app.info_errors.get(&uri) { inner(ui, |ui| { ui.label(RichText::new(e).size(13.0).color(MUTED)); }); }
}
