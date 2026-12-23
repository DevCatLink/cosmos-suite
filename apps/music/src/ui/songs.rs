//! Rows of songs. Lists can have ten thousand entries: only the rows on screen are drawn and loaded.

use egui::{FontId, Rect, Sense, Ui, pos2, vec2};

use super::*;
use crate::api::Src;
use crate::app::Target;
use crate::model::{Kind, Track, clock};

pub const ROW: f32 = 56.0;

#[derive(Clone, Copy)]
pub struct Look { pub cover: bool, pub album: bool }

/// One song. True = it was tapped.
pub fn row(ui: &mut Ui, app: &mut App, r: Rect, id: egui::Id, number: Option<usize>, t: &Track, look: Look, playlist: Option<&str>) -> bool {
    let more = Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), vec2(40.0, 40.0));
    let resp = ui.interact(r, id, Sense::click());
    let hover = resp.hovered() || resp.has_focus() || ui.rect_contains_pointer(r);
    if hover { ui.painter().rect_filled(r, 14.0, bg(3)); }
    let current = app.now.track.as_ref().is_some_and(|n| n.uri == t.uri);
    let dim = |c: egui::Color32| if t.playable { c } else { c.gamma_multiply(0.45) };
    let mut x = r.left() + 12.0;
    if let Some(n) = number {
        let c = pos2(x + 14.0, r.center().y);
        let icon = if current && app.now.playing { Some(ic::VOLUME) } else if hover && t.playable { Some(ic::PLAY) } else { None };
        match icon {
            Some(i) => ui.painter().text(c, egui::Align2::CENTER_CENTER, i, FontId::proportional(13.0), if current { accent_text() } else { TEXT }),
            None => ui.painter().text(c, egui::Align2::CENTER_CENTER, n, FontId::proportional(13.0), if current { accent_text() } else { MUTED }),
        };
        x += 40.0;
    }
    if look.cover {
        cover(ui, app, Rect::from_min_size(pos2(x, r.center().y - 20.0), vec2(40.0, 40.0)), &t.covers, ic::NOTE);
        x += 52.0;
    }
    let time_x = more.left() - 8.0;
    let end = time_x - 52.0;
    let wide = look.album && r.width() > 640.0;
    let name_w = if wide { (end - x) * 0.56 } else { end - x } - 12.0;
    let (_, cut) = line_text(ui.painter(), pos2(x, r.center().y - 10.0), name_w, &t.name, FontId::proportional(15.0), dim(if current { accent_text() } else { TEXT }));
    let artists = if t.explicit { format!("E  ·  {}", t.artist_line()) } else { t.artist_line() };
    let (ar, _) = line_text(ui.painter(), pos2(x, r.center().y + 10.0), name_w, &artists, FontId::proportional(13.0), dim(MUTED));
    let mut link = None;
    let mut hot = |ui: &mut Ui, r: Rect, what: &str, text: &str, kind: Kind, target: &str| {
        if target.is_empty() || text.is_empty() { return; }
        let l = ui.interact(r.expand2(vec2(0.0, 4.0)), id.with(what), Sense::click());
        if l.hovered() { ui.painter().hline(r.x_range(), r.bottom() - 1.0, egui::Stroke::new(1.0, MUTED)); ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand); }
        if l.clicked() { link = Some(Page::Item(kind, target.to_string())); }
    };
    if let Some(a) = t.artists.first() { hot(ui, ar, "artist", &a.name, Kind::Artist, &a.id); }
    if wide {
        let (al, _) = line_text(ui.painter(), pos2(x + name_w + 12.0, r.center().y), end - x - name_w - 24.0, &t.album.name, FontId::proportional(13.0), dim(MUTED));
        hot(ui, al, "album", &t.album.name, Kind::Album, &t.album.id);
    }
    ui.painter().text(pos2(time_x, r.center().y), egui::Align2::RIGHT_CENTER, clock(t.ms), FontId::proportional(13.0), dim(MUTED));
    let target = || Target::Track { track: t.clone(), playlist: playlist.map(str::to_string) };
    if hover { menu::button(ui, more, id.with("more"), app, target); }
    menu::on_right_click(&resp, app, target);
    let clicked = resp.clicked() && link.is_none();
    if cut { resp.on_hover_text(&t.name); }
    if let Some(p) = link { app.go(p); }
    if clicked && !t.playable { app.toast(if t.is_local() { "Files from your computer only play in Spotify's own app." } else { "This song isn't available in your country." }); }
    clicked && t.playable
}

/// All songs of `src` below whatever the scroll area already shows.
pub fn list(ui: &mut Ui, app: &mut App, src: &Src, look: Look, playlist: Option<&str>) {
    let l = app.lists.get(src);
    if let Some(e) = l.and_then(|l| l.error.clone()) {
        center_note(ui, ic::INFO, "Couldn't load the songs", &e);
        ui.vertical_centered(|ui| { ui.add_space(12.0); if chip(ui, "Try again", false).clicked() { app.lists.remove(src); } });
        return;
    }
    let total = l.and_then(|l| l.total);
    if total == Some(0) { return center_note(ui, ic::NOTE, "No songs here yet", ""); }
    let n = total.unwrap_or(8); // placeholders until the length is known
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), n as f32 * ROW), Sense::hover());
    let clip = ui.clip_rect();
    let first = (((clip.top() - all.top()) / ROW).floor().max(0.0) as usize).min(n);
    let last = (((clip.bottom() - all.top()) / ROW).ceil().max(0.0) as usize).min(n);
    if first >= last && total.is_some() { return; }
    // a little ahead, so slow scrolling never meets an empty row
    app.need(src, first.saturating_sub(10)..last + 20);
    let mut play = None;
    for i in first..last {
        let r = Rect::from_min_size(pos2(all.left(), all.top() + i as f32 * ROW), vec2(all.width(), ROW));
        let id = ui.scope_id().with(("song", i));
        let (t, have) = match app.lists.get(src) { Some(l) => (l.rows.get(i).cloned().flatten(), l.have.contains(&(i / src.page_size()))), None => (None, false) };
        match t {
            Some(t) => if row(ui, app, r, id, Some(i + 1), &t, look, playlist) { play = Some(i); },
            None if have => { line_text(ui.painter(), pos2(r.left() + 52.0, r.center().y), r.width() - 70.0, "Not on Spotify any more", FontId::proportional(14.0), MUTED.gamma_multiply(0.6)); }
            None => placeholder(ui, r, look),
        }
    }
    if let Some(i) = play { app.play_row(src, i); }
}

pub fn placeholder(ui: &Ui, r: Rect, look: Look) {
    let mut x = r.left() + 52.0;
    let p = ui.painter();
    if look.cover { p.rect_filled(Rect::from_min_size(pos2(x, r.center().y - 20.0), vec2(40.0, 40.0)), 4.0, bg(2)); x += 52.0; }
    p.rect_filled(Rect::from_min_size(pos2(x, r.center().y - 14.0), vec2(r.width() * 0.25, 10.0)), PILL, bg(2));
    p.rect_filled(Rect::from_min_size(pos2(x, r.center().y + 6.0), vec2(r.width() * 0.15, 8.0)), PILL, bg(2));
}
