//! The player bar, the large "now playing" view, the queue and the choice of device.

use std::time::Duration;

use egui::{CornerRadius, FontId, Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use crate::app::{Sleep, Target};
use crate::model::{Device, Kind, Repeat, Track, clock};

/// A slider without a frame: thin line, thicker with a knob under the pointer.
/// Returns the value under the finger and whether it was let go.
fn slider(ui: &mut Ui, r: Rect, id: &str, value: f32, on: bool) -> (Option<f32>, bool) {
    let resp = ui.interact(r.expand2(vec2(0.0, 10.0)), ui.scope_id().with(id), if on { Sense::click_and_drag() } else { Sense::hover() });
    let held = resp.is_pointer_button_down_on() || resp.dragged();
    let at = (held || resp.clicked() || resp.drag_stopped()).then(|| resp.interact_pointer_pos()).flatten().map(|p| ((p.x - r.left()) / r.width().max(1.0)).clamp(0.0, 1.0));
    let v = at.unwrap_or(value).clamp(0.0, 1.0);
    let h = if on && (resp.hovered() || held) { 6.0 } else { 4.0 };
    let line = Rect::from_center_size(r.center(), vec2(r.width(), h));
    let x = line.left() + line.width() * v;
    ui.painter().rect_filled(line, PILL, bg(4));
    ui.painter().rect_filled(Rect::from_min_max(line.min, pos2(x, line.bottom())), PILL, if on { accent() } else { MUTED });
    if on && (resp.hovered() || held) { ui.painter().circle_filled(pos2(x, r.center().y), 7.0, TEXT); }
    (at, resp.clicked() || resp.drag_stopped())
}

fn seek(ui: &mut Ui, app: &mut App, r: Rect) {
    let total = app.now.track.as_ref().map_or(0, |t| t.ms);
    let pos = app.position();
    let on = total > 0 && app.connected() && app.now.allows("seeking");
    let line = Rect::from_min_max(pos2(r.left() + 48.0, r.top()), pos2(r.right() - 48.0, r.bottom()));
    let (at, done) = slider(ui, line, "seek", if total > 0 { pos as f32 / total as f32 } else { 0.0 }, on);
    let shown = at.map_or(pos, |v| (v * total as f32) as u32);
    ui.painter().text(pos2(line.left() - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, clock(shown), FontId::proportional(12.0), MUTED);
    ui.painter().text(pos2(line.right() + 10.0, r.center().y), egui::Align2::LEFT_CENTER, clock(total), FontId::proportional(12.0), MUTED);
    if let (Some(v), true) = (at, done) { app.seek((v * total as f32) as u32); }
    // the clock moves once a second; nothing else needs drawing while music plays
    if app.now.playing && !app.starting { ui.ctx().request_repaint_after(Duration::from_millis(1000 - (pos % 1000) as u64 + 5)); }
}

fn buttons(ui: &mut Ui, app: &mut App, center: egui::Pos2, big: f32) {
    let step = big + 8.0;
    let at = |i: f32, s: f32| Rect::from_center_size(center + vec2(i * step, 0.0), vec2(s, s));
    let con = app.connected();
    let tone = |on: bool, ok: bool| if !ok { MUTED.gamma_multiply(0.5) } else if on { accent_text() } else { TEXT };
    let ok = con && app.now.allows("toggling_shuffle");
    if round(ui, at(-2.0, 40.0), "shuffle", ic::SHUFFLE, 15.0, tone(app.now.shuffle, ok), if app.now.shuffle { "Shuffle is on" } else { "Shuffle is off" }).clicked() && ok { app.toggle_shuffle(); }
    let ok = con && app.now.allows("skipping_prev");
    if round(ui, at(-1.0, 40.0), "prev", ic::PREV, 17.0, tone(false, ok), "Previous").clicked() && ok { app.skip(false); }
    let r = at(0.0, big);
    if app.starting { ui.painter().circle_filled(r.center(), big / 2.0, accent()); ui.put(r.shrink(big * 0.28), egui::Spinner::new().size(big * 0.42).color(pal().on_accent)); }
    else if play_circle(ui, r, "play", if app.now.playing { ic::PAUSE } else { ic::PLAY }).on_hover_text("Play or pause (Space)").clicked() { app.toggle(); }
    let ok = con && app.now.allows("skipping_next");
    if round(ui, at(1.0, 40.0), "next", ic::NEXT, 17.0, tone(false, ok), "Next").clicked() && ok { app.skip(true); }
    let ok = con && app.now.allows("toggling_repeat_context");
    let (icon, tip) = match app.now.repeat { Repeat::Off => (ic::REPEAT, "Repeat is off"), Repeat::All => (ic::REPEAT, "Repeats the list"), Repeat::One => (ic::REPEAT_ONE, "Repeats this song") };
    if round(ui, at(2.0, 40.0), "repeat", icon, 15.0, tone(app.now.repeat != Repeat::Off, ok), tip).clicked() && ok { app.cycle_repeat(); }
}

/// "+" to add, a tick once it is in Liked Songs.
pub fn save_button(ui: &mut Ui, app: &mut App, r: Rect, uri: &str, song: bool) {
    let on = app.saved.get(uri).copied().unwrap_or(false);
    let tip = match (song, on) { (true, false) => "Add to Liked Songs", (true, true) => "Remove from Liked Songs", (_, false) => "Add to library", _ => "Remove from library" };
    if round(ui, r, ("save", uri), if on { ic::CHECK } else { ic::ADD }, 15.0, if on { accent_text() } else { MUTED }, tip).clicked() { app.set_saved(uri, !on); }
}

fn device_icon(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() { "smartphone" | "tablet" => ic::PHONE, "speaker" | "avr" | "stb" | "audiodongle" | "castaudio" => ic::SPEAKER, "tv" | "castvideo" | "gameconsole" => ic::TV, _ => ic::PC }
}

pub fn draw(ui: &mut Ui, app: &mut App, narrow: bool) {
    let r = ui.max_rect();
    ui.painter().rect_filled(r, 26.0, bg(2));
    let track = app.now.track.clone();
    let pic = Rect::from_min_size(pos2(r.left() + 14.0, r.center().y - 28.0), vec2(56.0, 56.0));
    // everything left of the buttons opens the large view
    let left_w = if narrow { r.width() - 130.0 } else { (r.width() * 0.3).clamp(200.0, 420.0) };
    let left = Rect::from_min_size(r.min, vec2(left_w, r.height()));
    if let Some(t) = &track {
        let resp = ui.interact(left, ui.scope_id().with("open now"), Sense::click()).on_hover_text("Show what's playing");
        if resp.clicked() { app.now_open = !app.now_open; app.queue_open = false; if app.now_open { app.api.queue(); } }
        menu::on_right_click(&resp, app, || Target::Track { track: t.clone(), playlist: None });
        cover(ui, app, pic, &t.covers, ic::NOTE);
        let x = pic.right() + 12.0;
        let w = left.right() - x - 52.0;
        line_text(ui.painter(), pos2(x, r.center().y - 10.0), w, &t.name, bold_font(15.0), TEXT);
        let sub = match &app.on { Some(d) => format!("{} · on {}", t.artist_line(), d.name), None => t.artist_line() };
        line_text(ui.painter(), pos2(x, r.center().y + 11.0), w, &sub, FontId::proportional(13.0), MUTED);
        if !t.is_local() { save_button(ui, app, Rect::from_center_size(pos2(left.right() - 26.0, r.center().y), vec2(40.0, 40.0)), &t.uri, true); }
    } else {
        ui.painter().rect_filled(pic, 4.0, bg(3));
        ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, ic::NOTE, FontId::proportional(20.0), MUTED);
        line_text(ui.painter(), pos2(pic.right() + 12.0, r.center().y), left.right() - pic.right() - 20.0, "Pick something to play", FontId::proportional(14.0), MUTED);
    }
    if narrow {
        let c = pos2(r.right() - 92.0, r.center().y);
        let b = Rect::from_center_size(c, vec2(48.0, 48.0));
        if app.starting { ui.put(b.shrink(12.0), egui::Spinner::new().size(24.0).color(accent())); }
        else if play_circle(ui, b, "play", if app.now.playing { ic::PAUSE } else { ic::PLAY }).clicked() { app.toggle(); }
        if round(ui, Rect::from_center_size(c + vec2(54.0, 0.0), vec2(44.0, 44.0)), "next", ic::NEXT, 17.0, TEXT, "Next").clicked() { app.skip(true); }
        if app.now.playing { ui.ctx().request_repaint_after(Duration::from_secs(1)); }
        return;
    }
    let mid = Rect::from_center_size(r.center(), vec2((r.width() - 2.0 * left_w - 16.0).clamp(240.0, 620.0), r.height()));
    buttons(ui, app, pos2(mid.center().x, r.top() + 29.0), 44.0);
    seek(ui, app, Rect::from_min_max(pos2(mid.left(), r.bottom() - 24.0), pos2(mid.right(), r.bottom() - 8.0)));

    let vol_w = if r.width() > 960.0 { 120.0 } else { 0.0 };
    let mut x = r.right() - 20.0 - vol_w;
    if vol_w > 0.0 {
        let v = app.volume();
        let line = Rect::from_center_size(pos2(x + vol_w / 2.0, r.center().y), vec2(vol_w, 16.0));
        let (at, done) = slider(ui, line, "volume", v.unwrap_or(100) as f32 / 100.0, v.is_some());
        if let Some(a) = at { app.set_volume((a * 100.0).round() as u8); }
        if done { app.s.save(); }
        x -= 28.0;
        let speaker = Rect::from_center_size(pos2(x + 8.0, r.center().y), vec2(36.0, 40.0));
        if round(ui, speaker, "mute", if v == Some(0) { ic::MUTE } else { ic::VOLUME }, 15.0, MUTED, if v == Some(0) { "Sound on" } else { "Mute" }).clicked() { app.toggle_mute(); }
        // the wheel over the slider or the speaker
        if let Some(v) = v && ui.rect_contains_pointer(line.union(speaker).expand(6.0)) {
            let d = ui.input(|i| i.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum::<f32>());
            if d != 0.0 { app.set_volume((v as i32 + if d > 0.0 { 4 } else { -4 }).clamp(0, 100) as u8); }
        }
        x -= 16.0;
    }
    let sq = |x: f32| Rect::from_center_size(pos2(x - 20.0, r.center().y), vec2(40.0, 40.0));
    let q = app.queue_open;
    if round(ui, sq(x), "queue", ic::QUEUE, 15.0, if q { accent_text() } else { MUTED }, "Queue").clicked() { app.queue_open = !q; app.now_open = false; if app.queue_open { app.api.queue(); } }
    let icon = app.on.as_ref().map_or(ic::DEVICES, |d| device_icon(&d.kind));
    if round(ui, sq(x - 44.0), "devices", icon, 15.0, if app.on.is_some() { accent_text() } else { MUTED }, "Where to play").clicked() { app.show_devices(); }
    if r.width() > 860.0 && round(ui, sq(x - 88.0), "sleep", ic::TIMER, 15.0, if app.sleep.is_some() { accent_text() } else { MUTED }, &sleep_tip(app)).clicked() { app.show_sleep(); }
}

fn sleep_tip(app: &App) -> String {
    match app.sleep {
        None => "Sleep timer".into(),
        Some(Sleep::EndOfSong) => "The music stops after this song".into(),
        Some(Sleep::At(t, _)) => format!("The music stops in {} min", t.saturating_duration_since(std::time::Instant::now()).as_secs().div_ceil(60)),
    }
}

/// The choices of the sleep timer, also shown in Settings.
pub fn sleep_choice(ui: &mut Ui, app: &mut App) {
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    ui.horizontal_wrapped(|ui| {
        if chip(ui, "Off", app.sleep.is_none()).clicked() { app.set_sleep(None); }
        for m in [15u32, 30, 45, 60, 90] {
            if chip(ui, &format!("{m} min"), matches!(app.sleep, Some(Sleep::At(_, x)) if x == m)).clicked() { app.set_sleep(Some(Sleep::At(std::time::Instant::now() + Duration::from_secs(m as u64 * 60), m))); }
        }
        if chip(ui, "End of song", app.sleep == Some(Sleep::EndOfSong)).clicked() { app.set_sleep(Some(Sleep::EndOfSong)); }
    });
}

pub fn sleep(ctx: &egui::Context, app: &mut App) {
    if app.sleep_open == 0 { return; }
    let s = ctx.content_rect();
    let a = egui::Area::new(egui::Id::unique("sleep")).order(egui::Order::Foreground).fixed_pos(pos2(s.right() - 20.0, s.bottom() - 108.0)).pivot(egui::Align2::RIGHT_BOTTOM).show(ctx, |ui| {
        modal_frame().inner_margin(20).show(ui, |ui| {
            ui.set_width(300.0);
            ui.label(bold("Sleep timer", 16.0));
            ui.add_space(8.0);
            sleep_choice(ui, app);
            if app.sleep.is_some() { ui.add_space(8.0); ui.label(RichText::new(sleep_tip(app)).size(13.0).color(MUTED)); }
        });
    });
    if a.response.clicked_elsewhere() && app.sleep_open < app.frame_no { app.sleep_open = 0; }
}

/// Cover, title and controls in large; the queue beside it when there is room.
pub fn now_playing(ui: &mut Ui, app: &mut App) {
    let Some(t) = app.now.track.clone() else { app.now_open = false; return };
    let r = ui.max_rect();
    let side = r.width() > 900.0;
    let main = if side { Rect::from_min_max(r.min, pos2(r.right() - 352.0, r.bottom())) } else { r };
    if let Some(c) = t.covers.pick(56.0).map(str::to_string).and_then(|u| app.images.get(&u)).map(|i| i.1) { tint_top(ui, r, c); }
    if round(ui, Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(44.0, 44.0)), "close now", ic::DOWN, 16.0, TEXT, "Close (Esc)").clicked() { app.now_open = false; }
    // a narrow window has only play and next in its bar, so the other controls are here
    let small = ui.ctx().content_rect().width() < super::NARROW;
    let (below, links) = if small { let l = main.height() > 460.0; (if l { 238.0 } else { 186.0 }, l) } else { (150.0, true) };
    let least = if small { 60.0 } else { 16.0 };
    let s = (main.height() - below - least - 8.0).min(main.width() - 64.0).clamp(96.0, 520.0);
    let top = main.top() + ((main.height() - s - below) / 2.0).max(least);
    let pic = Rect::from_min_size(pos2(main.center().x - s / 2.0, top), vec2(s, s));
    cover(ui, app, pic, &t.covers, ic::NOTE);
    let w = s.max(320.0).min(main.width() - 32.0);
    let col = Rect::from_min_size(pos2(main.center().x - w / 2.0, pic.bottom() + 16.0), vec2(w, 130.0));
    let (_, cut) = line_text(ui.painter(), pos2(col.left(), col.top() + 16.0), w - 56.0, &t.name, bold_font(24.0), TEXT);
    if cut { ui.interact(Rect::from_min_size(col.min, vec2(w - 56.0, 32.0)), ui.scope_id().with("title"), Sense::hover()).on_hover_text(&t.name); }
    let (ar, _) = line_text(ui.painter(), pos2(col.left(), col.top() + 44.0), w - 56.0, &t.artist_line(), FontId::proportional(15.0), MUTED);
    if let Some(a) = t.artists.first().filter(|a| !a.id.is_empty())
        && ui.interact(ar, ui.scope_id().with("now artist"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() { app.go(Page::Item(Kind::Artist, a.id.clone())); }
    if !t.is_local() {
        save_button(ui, app, Rect::from_center_size(pos2(col.right() - 22.0, col.top() + 28.0), vec2(44.0, 44.0)), &t.uri, true);
    }
    if small {
        seek(ui, app, Rect::from_min_size(pos2(col.left(), col.top() + 70.0), vec2(w, 16.0)));
        buttons(ui, app, pos2(main.center().x, col.top() + 126.0), 52.0);
    }
    if links && !t.is_local() {
        let y = col.top() + if small { 172.0 } else { 72.0 };
        if small {
            let at = |x: f32| Rect::from_center_size(pos2(x, y + 22.0), vec2(44.0, 44.0));
            if round(ui, at(col.left() + 22.0), "now devices", app.on.as_ref().map_or(ic::DEVICES, |d| device_icon(&d.kind)), 16.0, if app.on.is_some() { accent_text() } else { MUTED }, "Where to play").clicked() { app.show_devices(); }
            if round(ui, at(col.right() - 22.0), "now queue", ic::QUEUE, 16.0, MUTED, "Queue").clicked() { app.queue_open = true; app.now_open = false; app.api.queue(); }
        }
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(main.center().x - 76.0, y), vec2(152.0, 44.0))));
        open_spotify(&mut u, &t.uri);
    }
    if side {
        let q = Rect::from_min_max(pos2(main.right(), r.top() + 12.0), pos2(r.right() - 12.0, r.bottom()));
        let mut u = ui.new_child(egui::UiBuilder::new().max_rect(q));
        queue(&mut u, app);
    }
}

pub fn queue(ui: &mut Ui, app: &mut App) {
    egui::Frame::new().fill(bg(2)).corner_radius(CornerRadius { nw: 26, ne: 26, sw: 0, se: 0 }).inner_margin(12).show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(bold("Next up", 18.0));
            if app.queue_open { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                if round(ui, r, "close queue", ic::CLOSE, 13.0, MUTED, "Close").clicked() { app.queue_open = false; }
            }); }
        });
        ui.add_space(4.0);
        if app.queue.is_empty() || !app.connected() { return center_note(ui, ic::QUEUE, "Nothing in the queue", "Songs you add show up here."); }
        let songs: Vec<Track> = app.queue.clone();
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical().id_salt("queue").auto_shrink([false, false]).show_rows(ui, songs::ROW, songs.len(), |ui, range| {
            for i in range {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), songs::ROW), Sense::hover());
                let id = ui.scope_id().with(("queue", i));
                if songs::row(ui, app, r, id, None, &songs[i], songs::Look { cover: true, album: false }, None) { app.play_queue(i); }
            }
        });
    });
}

pub fn devices(ctx: &egui::Context, app: &mut App) {
    if app.devices_open == 0 { return; }
    let s = ctx.content_rect();
    let mine = app.player.device.clone();
    let others: Vec<Device> = app.devices.iter().filter(|d| !d.id.is_empty() && Some(&d.id) != mine.as_ref() && !d.restricted).cloned().collect();
    let mut pick: Option<Option<Device>> = None;
    let a = egui::Area::new(egui::Id::unique("devices")).order(egui::Order::Foreground).fixed_pos(pos2(s.right() - 20.0, s.bottom() - 108.0)).pivot(egui::Align2::RIGHT_BOTTOM).show(ctx, |ui| {
        modal_frame().inner_margin(12).show(ui, |ui| {
            ui.set_width(300.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| { ui.add_space(12.0); ui.label(bold("Where to play", 16.0)); });
            ui.add_space(6.0);
            let here = std::iter::once((ic::PC, "This PC".to_string(), app.on.is_none(), None));
            for (icon, name, on, d) in here.chain(others.into_iter().map(|d| (device_icon(&d.kind), d.name.clone(), app.on.as_ref().is_some_and(|o| o.id == d.id), Some(d)))) {
                let (r, resp) = ui.allocate_exact_size(vec2(300.0, 48.0), Sense::click());
                if on || resp.hovered() { ui.painter().rect_filled(r, PILL, if on { pal().accent_bg } else { bg(4) }); }
                let c = if on { accent_text() } else { TEXT };
                ui.painter().text(pos2(r.left() + 26.0, r.center().y), egui::Align2::CENTER_CENTER, icon, FontId::proportional(17.0), c);
                line_text(ui.painter(), pos2(r.left() + 50.0, r.center().y), 220.0, &name, FontId::proportional(15.0), c);
                if resp.clicked() { pick = Some(d); }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| { ui.add_space(12.0); ui.add(egui::Label::new(RichText::new("Open Spotify on another device to see it here.").size(13.0).color(MUTED)).wrap()); });
        });
    });
    match pick { Some(d) => app.use_device(d), None => if a.response.clicked_elsewhere() && app.devices_open < app.frame_no { app.devices_open = 0; } }
}
