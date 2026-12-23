//! The suite's own context menu (right-click, long press, "more" button) and the "New playlist" dialog.

use egui::{Color32, FontId, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::{Menu, NewPlaylist, Target};
use crate::model::Kind;

pub fn open(app: &mut App, at: egui::Pos2, target: Target) {
    let uri = match &target { Target::Track { track, .. } => track.uri.clone(), Target::Item(i) => i.uri() };
    if !app.saved.contains_key(&uri) { app.api.check_saved(&uri); }
    app.menu = Some(Menu { at, target, playlists: false, opened: app.frame_no });
}

pub fn on_right_click(resp: &egui::Response, app: &mut App, target: impl FnOnce() -> Target) {
    if resp.secondary_clicked() || resp.long_touched() {
        let at = resp.ctx.input(|i| i.pointer.interact_pos()).unwrap_or(resp.rect.center());
        open(app, at, target());
    }
}

fn row(ui: &mut Ui, icon: &str, label: &str, danger: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let hot = resp.hovered() || resp.has_focus();
    if hot { ui.painter().rect_filled(r, PILL, pal().accent_bg); }
    let c = if danger { DANGER } else if hot { accent_text() } else { TEXT };
    ui.painter().text(pos2(r.left() + 22.0, r.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(15.0), c);
    line_text(ui.painter(), pos2(r.left() + 42.0, r.center().y), r.width() - 54.0, label, FontId::proportional(14.5), c);
    resp.clicked()
}

pub fn draw(ctx: &egui::Context, app: &mut App) {
    let Some(m) = app.menu.take() else { return };
    let mut keep = true;
    let mut to_playlists = m.playlists;
    let saved = |app: &App, uri: &str| app.saved.get(uri).copied();
    let screen = ctx.content_rect().shrink(8.0);
    let area = egui::Area::new(egui::Id::unique("menu")).order(egui::Order::Foreground).fixed_pos(m.at).constrain_to(screen).show(ctx, |ui| {
        egui::Frame::new().fill(MENU_FILL).stroke(Stroke::new(1.0, MENU_EDGE)).corner_radius(16).inner_margin(6)
            .shadow(egui::epaint::Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(170) }).show(ui, |ui| {
            ui.set_width(260.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            match &m.target {
                Target::Track { track, .. } if m.playlists => {
                    if row(ui, ic::BACK, "Add to playlist", false) { to_playlists = false; }
                    if row(ui, ic::ADD, "New playlist…", false) { app.new_playlist = Some(NewPlaylist { name: String::new(), uri: Some(track.uri.clone()), fresh: true }); keep = false; }
                    let mine: Vec<_> = app.lib.playlists.iter().filter(|p| app.may_edit(p)).cloned().collect();
                    egui::ScrollArea::vertical().id_salt("menu playlists").max_height((screen.height() - 140.0).clamp(80.0, 320.0)).show_rows(ui, 40.0, mine.len(), |ui, range| {
                        for p in &mine[range] { if row(ui, ic::NOTE, &p.name, false) { app.api.add_to_playlist(&p.id, &p.name, &track.uri); keep = false; } }
                    });
                }
                Target::Track { track, playlist } => {
                    if !track.is_local() {
                        if app.connected() && row(ui, ic::QUEUE, "Add to queue", false) { app.api.enqueue(track); keep = false; }
                        match saved(app, &track.uri) {
                            Some(true) => if row(ui, ic::CHECK, "Remove from Liked Songs", false) { app.set_saved(&track.uri, false); keep = false; },
                            _ => if row(ui, ic::ADD, "Add to Liked Songs", false) { app.set_saved(&track.uri, true); keep = false; },
                        }
                        if row(ui, ic::NOTE, "Add to playlist", false) { to_playlists = true; }
                    }
                    if !track.album.id.is_empty() && row(ui, ic::LIBRARY, "Go to album", false) { app.go(Page::Item(Kind::Album, track.album.id.clone())); keep = false; }
                    if let Some(a) = track.artists.first().filter(|a| !a.id.is_empty()) { if row(ui, ic::PEOPLE, "Go to artist", false) { app.go(Page::Item(Kind::Artist, a.id.clone())); keep = false; } }
                    if !track.is_local() { links(ui, &track.uri, &mut keep); }
                    if let Some(id) = playlist { if row(ui, ic::DELETE, "Remove from this playlist", true) { app.api.remove_from_playlist(id, &track.uri); keep = false; } }
                }
                Target::Item(i) => {
                    if row(ui, ic::PLAY, "Play", false) { app.play_item(i); keep = false; }
                    let mine = i.kind == Kind::Playlist && i.owner == app.lib.me;
                    if !mine {
                        let (add, del) = if i.kind == Kind::Artist { ("Follow", "Stop following") } else { ("Add to library", "Remove from library") };
                        match saved(app, &i.uri()) {
                            Some(true) => if row(ui, ic::CHECK, del, false) { app.set_saved(&i.uri(), false); keep = false; },
                            _ => if row(ui, ic::ADD, add, false) { app.set_saved(&i.uri(), true); keep = false; },
                        }
                    }
                    links(ui, &i.uri(), &mut keep);
                }
            }
        });
    });
    // the click that opened the menu doesn't close it
    let outside = app.frame_no > m.opened + 1 && area.response.clicked_elsewhere();
    if keep && !outside && app.menu.is_none() { app.menu = Some(Menu { playlists: to_playlists, opened: if to_playlists != m.playlists { app.frame_no } else { m.opened }, ..m }); }
}

fn links(ui: &mut Ui, uri: &str, keep: &mut bool) {
    if row(ui, ic::COPY, "Copy link", false) { ui.ctx().copy_text(crate::model::web_link(uri)); *keep = false; }
    if row(ui, ic::OPEN, "Open Spotify", false) { crate::sys::open_uri(&crate::model::web_link(uri)); *keep = false; }
}

pub fn new_playlist(ctx: &egui::Context, app: &mut App) {
    let Some(mut d) = app.new_playlist.take() else { return };
    let mut done = None;
    let m = egui::Modal::new(egui::Id::unique("new playlist")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(bold("New playlist", 20.0));
        ui.add_space(12.0);
        let e = ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("Name").char_limit(100).desired_width(f32::INFINITY).margin(vec2(14.0, 10.0)));
        if std::mem::take(&mut d.fresh) { e.request_focus(); }
        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(20.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = !d.name.trim().is_empty();
            if (ui.add_enabled_ui(ok, |ui| accent_pill(ui, "Create")).inner.clicked() || enter) && ok { done = Some(true); }
            if ui.add(egui::Button::new(RichText::new("Cancel").size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(vec2(96.0, 40.0))).clicked() { done = Some(false); }
        });
    });
    match done {
        Some(true) => app.api.create_playlist(d.name.trim(), d.uri),
        Some(false) => {}
        None if m.should_close() => {}
        None => app.new_playlist = Some(d),
    }
}

/// The "more" button of a page or row.
pub fn button(ui: &mut Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug, app: &mut App, target: impl FnOnce() -> Target) {
    let b = round(ui, r, id, ic::MORE, 15.0, MUTED, "More");
    if b.clicked() { open(app, b.rect.left_bottom(), target()); }
}
