//! Now Bar look (One UI 8/9): the pill on the bar and the card that grows out of it.
//!
//! Music pill: the cover's colour (songs blend into each other), the player's icon in
//! a ring that waves while playing (still when paused), the title as a marquee when it doesn't
//! fit (scrolls only while playing, pauses at both ends, never with reduced motion).
//! Card: morphs out of the pill (position, size, corner radius; 260 ms decelerate) and back into
//! it (200 ms); music shows the blurred, darkened cover behind the cover thumbnail, title/artist,
//! One UI's progress line with soft waves in the cover's colours (flat when paused), times and the player's
//! buttons. Frames are requested only while something moves.

use egui::{Align2, Color32, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};

use super::pal;
use crate::nowbar::{Activity, BtnState, Source};
use crate::sysload::Kind;

pub mod g {
    pub const PREV: &str = "\u{E892}";
    pub const NEXT: &str = "\u{E893}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const SHUFFLE: &str = "\u{E8B1}";
    pub const REPEAT_ALL: &str = "\u{E8EE}";
    pub const REPEAT_ONE: &str = "\u{E8ED}";
    pub const HEART: &str = "\u{EB51}";
    pub const HEART_FILL: &str = "\u{EB52}";
    pub const ADD: &str = "\u{E710}";
    pub const MUSIC: &str = "\u{E8D6}";
    /// The arrows with a 10 and a 30 in them.
    pub const BACK: &str = "\u{ED3C}";
    pub const AHEAD: &str = "\u{ED3D}";
    pub const MORE: &str = "\u{E712}";
}

// ------------------------------------------------------------------ from one song to the next

/// A new song has no cover for a moment: the last one stays that long, so that it can blend
/// straight into the new one.
const HOLD: f64 = 1.2;

#[derive(Clone)]
struct Blend<T> { layers: Vec<(T, f64)>, gap: Option<f64>, pass: u64 }

/// `val` and what it blends out of, oldest first, each with how far it has come in (0–1). The last
/// one is the newest; anything under a fully shown one is gone. `missing`: `val` only means
/// "not known yet". Doesn't blend when `snap`, or when it wasn't on screen just before.
fn blend<T: Clone + PartialEq + Send + Sync + 'static>(ctx: &egui::Context, id: Id, val: T, missing: bool, snap: bool, secs: f32) -> Vec<(T, f32)> {
    let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    let wake = |s: f64| ctx.request_repaint_after(std::time::Duration::from_secs_f64(s.max(0.0)));
    let mut b = ctx.data(|d| d.get_temp::<Blend<T>>(id)).filter(|b| !snap && pass <= b.pass + 1)
        .unwrap_or_else(|| Blend { layers: vec![(val.clone(), f64::MIN)], gap: None, pass });
    b.pass = pass;
    if b.layers.last().is_some_and(|l| l.0 == val) { b.gap = None; }
    else {
        let left = if missing { HOLD - (now - *b.gap.get_or_insert(now)) } else { 0.0 };
        if left > 0.0 { wake(left); } else { b.gap = None; b.layers.push((val, now)); }
    }
    let t = |at: f64| ((now - at) / secs.max(0.01) as f64).clamp(0.0, 1.0) as f32;
    let full = b.layers.iter().rposition(|l| t(l.1) >= 1.0).unwrap_or(0).max(b.layers.len().saturating_sub(5));
    b.layers.drain(..full);
    if b.layers.len() > 1 { wake(0.0); }
    let out = b.layers.iter().enumerate().map(|(i, l)| (l.0.clone(), if i == 0 { 1.0 } else { let t = t(l.1); t * t * (3.0 - 2.0 * t) })).collect();
    ctx.data_mut(|d| d.insert_temp(id, b));
    out
}

fn blend_s(reduced: bool) -> f32 { if reduced { 0.1 } else { 0.5 } }

fn faded(p: &egui::Painter, a: f32) -> egui::Painter { let mut p = p.clone(); p.multiply_opacity(a); p }

/// Pictures that lie over each other: an old one stays whole under a new one (else the background
/// would shine through halfway), and only fades out when there is no new picture.
fn pictures<T: Copy>(p: &egui::Painter, layers: &[(Option<T>, f32)], mut draw: impl FnMut(&egui::Painter, Option<T>)) {
    for (i, (tex, t)) in layers.iter().enumerate() {
        let out = match layers.get(i + 1) { Some((None, n)) => 1.0 - n, Some(_) if tex.is_none() => 1.0 - layers[i + 1].1, _ => 1.0 };
        draw(&faded(p, t * out), *tex);
    }
}

/// Texts can't lie over each other: the old one leaves to the left before the new one arrives
/// from the right. `draw` gets the text, whether it's the newest, and how far it is moved.
fn texts<T>(p: &egui::Painter, layers: &[(T, f32)], reduced: bool, mut draw: impl FnMut(&egui::Painter, &T, bool, f32)) {
    for (i, (text, t)) in layers.iter().enumerate() {
        let gone = layers.get(i + 1).map_or(0.0, |l| l.1);
        let come = if i == 0 { 1.0 } else { ((t - 0.35) / 0.65).max(0.0) };
        let a = come * (1.0 - gone / 0.55).max(0.0);
        if a > 0.0 { draw(&faded(p, a), text, i + 1 == layers.len(), if reduced { 0.0 } else { 14.0 * (1.0 - come) - 14.0 * gone }); }
    }
}

/// Which layout an item uses. Items with the same one blend piece by piece (cover, title …), others
/// as a whole: the old one leaves, the new one arrives.
fn layout_of(a: &Activity) -> String {
    if is_music(a) { "music".into() } else if a.media.is_some() { "media".into() } else if a.call() { "call".into() } else if a.rec.is_some() { "rec".into() } else if a.load.is_some() { "load".into() } else { format!("{:?}{}", a.source, a.id) }
}

/// Another item is shown than in the last frame (then its missing cover isn't waited for: the one
/// still there belongs to something else).
fn switched(ctx: &egui::Context, id: Id, a: &Activity) -> bool {
    let key = format!("{:?}{}", a.source, a.media.as_ref().map_or(&a.id, |m| &m.key));
    ctx.data_mut(|d| { let k = d.get_temp_mut_or_insert_with(id, || key.clone()); let c = *k != key; *k = key; c })
}

fn mixed(layers: &[(Color32, f32)]) -> Color32 { layers.iter().skip(1).fold(layers[0].0, |c, l| c.lerp_to_gamma(l.0, l.1)) }

/// The played part (0–1) on screen: around a change of song it glides to the new place.
#[derive(Clone)]
struct Glide { song: String, since: f64, raw: f32, shown: f32, off: f32, at: f64, known: bool, pass: u64 }

/// Returns the part to show and whether there is a position at all (a new song has none for a
/// moment; the line stays meanwhile).
fn glide(ctx: &egui::Context, id: Id, song: &str, now_at: Option<f32>, dragging: bool, look: &CardLook) -> (f32, bool) {
    let (now, pass) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    let raw = now_at.unwrap_or(0.0);
    let mut g = ctx.data(|d| d.get_temp::<Glide>(id)).filter(|g| !look.snap && pass <= g.pass + 1)
        .unwrap_or_else(|| Glide { song: song.into(), since: f64::MIN, raw, shown: raw, off: 0.0, at: 0.0, known: false, pass });
    g.pass = pass;
    if g.song != song { g.song = song.into(); g.since = now; }
    if dragging || look.reduced { g.off = 0.0; }
    else if g.known && (raw - g.raw).abs() > 0.02 && now - g.since < 2.0 { g.off = g.shown - raw; g.at = now; }
    g.raw = raw;
    g.known = now_at.is_some() || (g.known && now - g.since < HOLD);
    let t = ((now - g.at) / 0.6).clamp(0.0, 1.0) as f32;
    if t >= 1.0 { g.off = 0.0; }
    if g.off != 0.0 { ctx.request_repaint(); }
    else if now_at.is_none() && g.known { ctx.request_repaint_after(std::time::Duration::from_millis(100)); }
    g.shown = raw + g.off * (1.0 - crate::surface::motion::decelerate(t));
    let out = (g.shown.clamp(0.0, 1.0), g.known);
    ctx.data_mut(|d| d.insert_temp(id, g));
    out
}

fn accent(a: &Activity) -> Color32 {
    match (a.accent, &a.source) {
        (Some([r, g, b]), _) => Color32::from_rgb(r, g, b),
        (None, Source::PhoneCall(_)) => super::tok::SUCCESS,
        _ => pal().accent,
    }
}

/// The glyph on the accent disc: dark when the disc is One UI's white.
fn on_accent(a: &Activity) -> Color32 {
    if a.accent.is_none() && !matches!(a.source, Source::PhoneCall(_)) { pal().on_accent } else { Color32::WHITE }
}

/// While Cosmos AI works, the pill has only room for its step; "is working" stands in the card.
/// Afterwards, and when it has a question, the title says it all.
fn one_line(a: &Activity) -> String { if a.stoppable() && !a.text.is_empty() { a.text.clone() } else if a.agent() || a.text.is_empty() { a.title.clone() } else { format!("{} · {}", a.title, a.text) } }

/// A glyph for a phone player's own button, from its title (Android only gives a name and an
/// icon resource we can't draw).
pub fn custom_glyph(title: &str) -> &'static str {
    let t = title.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| t.contains(x));
    if has(&["like", "gefällt", "favorit", "heart", "lieblings", "save", "speicher", "liked"]) { g::HEART }
    else if has(&["add", "hinzu", "+"]) { g::ADD }
    else if has(&["shuffle", "zufall"]) { g::SHUFFLE }
    else if has(&["repeat", "wiederhol"]) { g::REPEAT_ALL }
    else if has(&["radio", "mix"]) { g::MUSIC }
    else { g::MORE }
}

/// A picture and its width / height.
pub type Pic = (TextureId, f32);

/// The middle part of a picture that fills `r` without stretching it.
fn fill_uv(aspect: f32, r: Rect) -> Rect {
    let k = aspect / (r.width() / r.height().max(1.0));
    let (w, h) = if k > 1.0 { (1.0 / k, 1.0) } else { (1.0, k) };
    Rect::from_center_size(pos2(0.5, 0.5), vec2(w, h))
}

/// How the app wants the pill drawn.
#[derive(Clone)]
pub struct PillLook {
    /// The player's / app's icon.
    pub icon: Option<TextureId>,
    /// Music: the cover's colour.
    pub fill: Option<Color32>,
    /// Reduced motion (Animation effects off / Battery saver): no wave, no marquee.
    pub reduced: bool,
    /// Cosmos Music and browsers: the cover, drawn instead of the icon.
    pub cover: Option<Pic>,
    /// The cover's colours for the waves, and how often they move per second (less on battery).
    pub waves: Option<[[u8; 3]; 2]>,
    pub fps: f64,
}

const MAX_W: f32 = 240.0;
/// A recorder button on the pill (its full height is the target).
const REC_BTN: f32 = 34.0;

fn count_w(count: usize) -> f32 { if count > 1 { 14.0 } else { 0.0 } }

/// Digits all as wide as "0", so the pill doesn't twitch every second.
fn clock_width(ctx: &egui::Context, clock: &str) -> f32 {
    let wide: String = clock.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
    ctx.fonts_mut(|f| f.layout_no_wrap(wide, FontId::proportional(13.0), Color32::WHITE).size().x)
}

fn rec_clock(a: &crate::nowbar::RecInfo) -> String { crate::nowbar::clock_text(a.elapsed_ms(crate::nowbar::unix_ms())) }

/// Where the recorder's buttons are on the pill `r`, in order.
pub fn rec_buttons(r: Rect, rec: &crate::nowbar::RecInfo, count: usize) -> Vec<Rect> {
    let n = rec.buttons.iter().filter(|b| b.pill).count();
    let x0 = r.right() - 6.0 - count_w(count) - n as f32 * REC_BTN;
    (0..n).map(|i| Rect::from_min_size(pos2(x0 + i as f32 * REC_BTN, r.top()), vec2(REC_BTN, r.height()))).collect()
}

fn is_browser(a: &Activity) -> bool { a.media.as_ref().and_then(|m| m.music.as_ref()).is_some_and(|m| !m.browser.is_empty()) }

/// Cosmos Music, or a browser: the big pill and card.
fn is_music(a: &Activity) -> bool { a.media.as_ref().is_some_and(|m| m.music.is_some()) }

const MUSIC_BTN: f32 = 32.0;
/// Pause/play and next, right on the pill of Cosmos Music and browsers. A single video has no next
/// one: there the second button jumps ahead.
pub struct MusicButton { pub id: &'static str, pub label: &'static str, glyph: &'static str, pub at: Rect }

pub fn music_buttons(r: Rect, a: &Activity, count: usize) -> Vec<MusicButton> {
    // on a crowded bar the song wins over the buttons (the card has them too)
    if !is_music(a) || r.width() < 170.0 { return Vec::new(); }
    let play = if a.playing { ("toggle", "Pause", g::PAUSE) } else { ("toggle", "Play", g::PLAY) };
    let list = std::iter::once(play).chain(second_button(a));
    let x = r.right() - 7.0 - count_w(count) - music_buttons_n(a) * MUSIC_BTN;
    list.enumerate().map(|(i, (id, label, glyph))| MusicButton { id, label, glyph, at: Rect::from_min_size(pos2(x + i as f32 * MUSIC_BTN, r.top()), vec2(MUSIC_BTN, r.height())) }).collect()
}

fn second_button(a: &Activity) -> Option<(&'static str, &'static str, &'static str)> {
    let m = a.media.as_ref()?;
    if !is_browser(a) { Some(("next", "Next song", g::NEXT)) }
    else if m.caps.next { Some(("next", "Next", g::NEXT)) }
    else if m.caps.seek && m.dur_ms > 0 { Some(("skip:30000", "30 seconds ahead", g::AHEAD)) }
    else { None }
}

fn music_buttons_n(a: &Activity) -> f32 { if second_button(a).is_some() { 2.0 } else { 1.0 } }

pub fn music_button(pt: &egui::Painter, b: &MusicButton, hovered: bool, down: bool) {
    if hovered { pt.circle_filled(b.at.center(), if down { 13.0 } else { 14.5 }, Color32::from_white_alpha(46)); }
    pt.text(b.at.center(), Align2::CENTER_CENTER, b.glyph, FontId::proportional(13.5), Color32::WHITE);
}

/// Cosmos AI at work: Stop, right on the pill.
pub fn stop_button(r: Rect, a: &Activity, count: usize) -> Option<Rect> {
    a.stoppable().then(|| Rect::from_min_size(pos2(r.right() - 6.0 - count_w(count) - REC_BTN, r.top()), vec2(REC_BTN, r.height())))
}

pub fn draw_stop(pt: &egui::Painter, r: Rect, hovered: bool, down: bool) {
    rec_button(pt, r, &crate::nowbar::RecButton { id: "stop".into(), label: String::new(), icon: "\u{E71A}".into(), state: BtnState::Usual, pill: true }, hovered, down);
}

/// One of them: a glyph on a round highlight; a muted microphone is crossed out on red, the pen
/// sits on the accent colour while drawing, and hanging up is red.
pub fn rec_button(pt: &egui::Painter, r: Rect, b: &crate::nowbar::RecButton, hovered: bool, down: bool) {
    let p = pal();
    let rad = (r.height().min(r.width()) / 2.0 - 2.0).min(22.0) * if down { 0.92 } else { 1.0 };
    let red = super::tok::RECORD;
    let muted = b.state == BtnState::Muted;
    let on = b.state == BtnState::On;
    if muted { pt.circle_filled(r.center(), rad, red.gamma_multiply(if hovered { 0.45 } else { 0.3 })); }
    else if on { pt.circle_filled(r.center(), rad, p.accent); }
    else if hovered { pt.circle_filled(r.center(), rad, p.line); }
    pt.text(r.center(), Align2::CENTER_CENTER, &b.icon, FontId::proportional(14.0), if b.state == BtnState::End { super::tok::HANG_UP_GLYPH } else if b.id == "stop" { red } else if on { p.on_accent } else { p.text });
    if muted || b.state == BtnState::Off {
        let d = vec2(7.0, 7.0);
        pt.line_segment([r.center() - d, r.center() + d], Stroke::new(1.8, p.text));
    }
}

/// `count` = activities in the stack (more than one shows a number at the right end).
pub fn pill_width(ctx: &egui::Context, a: &Activity, count: usize) -> f32 {
    let number = count_w(count);
    if let Some(rec) = &a.rec {
        let live = if rec.live { 34.0 } else { 0.0 };
        return 30.0 + clock_width(ctx, &rec_clock(rec)) + live + 6.0 + rec.buttons.iter().filter(|b| b.pill).count() as f32 * REC_BTN + 6.0 + number;
    }
    if is_music(a) {
        let w = ctx.fonts_mut(|f| f.layout_no_wrap(one_line(a), FontId::proportional(13.0), Color32::WHITE).size().x);
        return (w + 54.0 + number).clamp(120.0, 230.0) + music_buttons_n(a) * MUSIC_BTN;
    }
    if a.media.is_some() {
        let w = ctx.fonts_mut(|f| f.layout_no_wrap(a.title.clone(), FontId::proportional(13.0), Color32::WHITE).size().x);
        return (w + 58.0 + number).clamp(110.0, MAX_W);
    }
    if let Some(l) = &a.load { return 38.0 + l.pins.iter().map(|k| load_width(ctx, *k)).sum::<f32>() + 4.0 + number; }
    let w = ctx.fonts_mut(|f| f.layout_no_wrap(one_line(a), FontId::proportional(12.5), Color32::WHITE).size().x);
    (w + 52.0 + number).clamp(96.0, 260.0) + if a.stoppable() { REC_BTN - 6.0 } else { 0.0 }
}

/// Names and numbers on the pill have one size and one line.
const LOAD_FONT: FontId = FontId::proportional(12.5);

/// Room for one value of the performance item: its short name, the widest number, a gap.
fn load_width(ctx: &egui::Context, k: Kind) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(k.short().into(), LOAD_FONT, Color32::WHITE).size().x + f.layout_no_wrap(k.widest().into(), LOAD_FONT, Color32::WHITE).size().x) + 16.0
}

/// A value on its way to the newest one.
fn gliding(ctx: &egui::Context, place: &str, k: Kind, v: f32, still: bool) -> f32 {
    ctx.animate_value_with_time(Id::unique((place, k.id())), v, if still { 0.0 } else { 0.3 })
}

/// The performance item: a ring for the first value, then the names and numbers.
fn load_item(ui: &egui::Ui, painter: &egui::Painter, r: Rect, l: &crate::sysload::Item, count: usize, look: &PillLook) {
    let p = pal();
    let ctx = ui.ctx();
    // (on battery the numbers just change: that is one frame instead of ten)
    let still = look.reduced || look.fps < 25.0;
    let c = pos2(r.left() + r.height() / 2.0, r.center().y);
    let rad = r.height() / 2.0 - 6.0;
    painter.circle_stroke(c, rad, Stroke::new(2.5, Color32::from_white_alpha(40)));
    if let Some((k, v)) = l.pins.first().and_then(|k| Some((*k, l.load.now(*k)?))) {
        wave_arc(painter, c, rad, 0.0, 0.0, gliding(ctx, "load-ring", k, k.part(v, 0.0), still), Stroke::new(2.5, if k.high(v) { super::ATTENTION } else { p.accent }));
    }
    let mut x = r.left() + 36.0;
    let pt = painter.with_clip_rect(Rect::from_min_max(r.min, pos2(r.right() - if count > 1 { 22.0 } else { 6.0 }, r.bottom())).intersect(painter.clip_rect()));
    for k in &l.pins {
        let name = pt.text(pos2(x, c.y), Align2::LEFT_CENTER, k.short(), LOAD_FONT, p.muted);
        let v = l.load.now(*k);
        let text = k.text(v.map(|v| gliding(ctx, "load-text", *k, v, still)));
        pt.text(pos2(name.right() + 4.0, c.y), Align2::LEFT_CENTER, text, LOAD_FONT, if v.is_some_and(|v| k.high(v)) { super::ATTENTION } else { p.text });
        x += load_width(ctx, *k);
    }
    if count > 1 { painter.text(pos2(r.right() - 14.0, c.y), Align2::CENTER_CENTER, format!("{count}"), FontId::proportional(11.0), p.muted); }
}

/// Marquee offset (points) for a text `over` points too wide: pause 1.5 s, scroll at 30 pt/s,
/// pause 1.5 s at the end, start again. Returns (offset, seconds until the next frame is needed).
fn marquee(t: f64, over: f32) -> (f32, f64) {
    const PAUSE: f64 = 1.5;
    const SPEED: f64 = 30.0;
    let run = over as f64 / SPEED;
    let cycle = PAUSE + run + PAUSE;
    let p = t.rem_euclid(cycle);
    if p < PAUSE { (0.0, PAUSE - p) }
    else if p < PAUSE + run { (((p - PAUSE) * SPEED) as f32, 1.0 / 30.0) }
    else { (over, cycle - p) }
}

/// Horizontal fade of `col` over `r` (opaque at `from_left` side) to hide marquee text edges.
fn edge_fade(p: &egui::Painter, r: Rect, col: Color32, opaque_left: bool) {
    let (a, b) = if opaque_left { (col, Color32::TRANSPARENT) } else { (Color32::TRANSPARENT, col) };
    let mut m = egui::Mesh::default();
    m.colored_vertex(r.left_top(), a);
    m.colored_vertex(r.right_top(), b);
    m.colored_vertex(r.right_bottom(), b);
    m.colored_vertex(r.left_bottom(), a);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(m));
}

/// The first `part` (0–1) of the ring `wave_ring` draws, clockwise from the top.
fn wave_arc(p: &egui::Painter, c: egui::Pos2, rad: f32, amp: f32, phase: f32, part: f32, stroke: Stroke) {
    let n = (part.clamp(0.0, 1.0) * 64.0).ceil() as usize;
    if n == 0 { return; }
    let pts: Vec<egui::Pos2> = (0..=n).map(|i| {
        let a = part.clamp(0.0, 1.0) * i as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        c + vec2(a.cos(), a.sin()) * (rad + amp * (6.0 * a + phase).sin())
    }).collect();
    p.add(egui::Shape::line(pts, stroke));
}

/// A circle that waves (`amp` > 0) or stays still: `lobes` bumps travelling with `phase`.
fn wave_ring(p: &egui::Painter, c: egui::Pos2, rad: f32, amp: f32, phase: f32, stroke: Stroke) {
    const N: usize = 64;
    let pts: Vec<egui::Pos2> = (0..N).map(|i| {
        let a = i as f32 / N as f32 * std::f32::consts::TAU;
        let r = rad + amp * (6.0 * a + phase).sin();
        c + vec2(a.cos(), a.sin()) * r
    }).collect();
    p.add(egui::Shape::closed_line(pts, stroke));
}

fn icon_in_circle(p: &egui::Painter, c: egui::Pos2, rad: f32, icon: Option<Pic>, glyph: &str, bg: Color32) {
    match icon {
        Some((t, aspect)) => {
            let r = Rect::from_center_size(c, vec2(rad, rad) * 2.0);
            p.add(egui::epaint::RectShape::filled(r, rad, Color32::WHITE).with_texture(t, fill_uv(aspect, r)));
        }
        None => {
            p.circle_filled(c, rad, bg);
            p.text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(rad * 1.0), Color32::WHITE);
        }
    }
}

/// The pill: a capsule whose colour blends from item to item, and in it what the item shows.
/// Returns how visible the item's buttons are (they are drawn with their input in bar.rs).
pub fn pill(ui: &mut egui::Ui, r: Rect, a: &Activity, count: usize, pulse: bool, hovered: bool, look: &PillLook) -> f32 {
    let p = pal();
    let ctx = ui.ctx().clone();
    // a clean capsule: nothing is ever painted outside it
    let painter = ui.painter_at(r);
    let secs = blend_s(look.reduced);
    let new = switched(&ctx, Id::unique("pill-item"), a);
    let [n0, n1, n2] = crate::art::NEUTRAL;
    let color = if a.media.is_some() { look.fill.unwrap_or(Color32::from_rgb(n0, n1, n2)) } else { p.item };
    let base = mixed(&blend(&ctx, Id::unique("pill-fill"), color, a.media.is_some() && look.fill.is_none() && !new, false, secs));
    let mut fill = if !hovered { base } else if a.media.is_some() { base.lerp_to_gamma(Color32::WHITE, 0.08) } else { p.hover };
    if pulse && a.media.is_none() && a.rec.is_none() && (a.urgent || matches!(a.source, Source::PhoneCall(_))) {
        // gentle One UI pulse for urgent items (only while one is shown, never when hidden)
        let t = ui.input(|i| i.time) as f32;
        fill = fill.lerp_to_gamma(accent(a), 0.18 + 0.12 * (t * 3.0).sin().abs());
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
    }
    painter.rect_filled(r, r.height() / 2.0, fill);
    let key = layout_of(a);
    let was = |k: &str| Id::unique(("pill-was", k));
    ctx.data_mut(|d| d.insert_temp(was(&key), (a.clone(), look.clone())));
    let items = blend(&ctx, Id::unique("pill-layout"), key, false, false, secs);
    let mut buttons = 0.0;
    texts(&painter, &items, look.reduced, |pt, k, newest, dx| {
        let at = r.translate(vec2(dx, 0.0));
        if newest { buttons = pt.opacity() / painter.opacity().max(0.001); return pill_item(ui, pt, at, a, count, fill, look, new); }
        let Some((a, look)) = ctx.data(|d| d.get_temp::<(Activity, PillLook)>(was(k))) else { return };
        pill_item(ui, pt, at, &a, count, fill, &look, false);
        for b in music_buttons(at, &a, count) { music_button(pt, &b, false, false); }
        if let Some(b) = stop_button(at, &a, count) { draw_stop(pt, b, false, false); }
        if let Some(rec) = &a.rec { for (i, b) in rec_buttons(at, rec, count).into_iter().zip(rec.buttons.iter().filter(|b| b.pill)) { rec_button(pt, i, b, false, false); } }
    });
    buttons
}

/// What an item shows on the pill. Non-music activities: accent dot with the app glyph, one line,
/// thin progress.
#[allow(clippy::too_many_arguments)]
fn pill_item(ui: &egui::Ui, painter: &egui::Painter, r: Rect, a: &Activity, count: usize, fill: Color32, look: &PillLook, new: bool) {
    let p = pal();
    let ctx = ui.ctx().clone();
    let secs = blend_s(look.reduced);
    let item = layout_of(a);
    let ac = accent(a);
    if let Some(m) = &a.media {
        let c = pos2(r.left() + r.height() / 2.0, r.center().y);
        // inside the capsule from the edge in: 1 pt free, the ring (with its wave), then the icon
        let ring = r.height() / 2.0 - 2.75;
        let ri = ring - 2.75;
        let music = is_music(a);
        let pic = blend(&ctx, Id::unique("pill-pic"), look.cover.filter(|_| music).or(look.icon.map(|i| (i, 1.0))), music && look.cover.is_none() && !new, false, secs);
        pictures(painter, &pic, |p, t| icon_in_circle(p, c, ri, t, g::MUSIC, Color32::from_black_alpha(60)));
        let t = ui.input(|i| i.time);
        let moving = a.playing && !look.reduced;
        // the card's waves, low along the bottom edge: they end below the text, and the straight
        // part of the capsule is as far as they go
        let l = blend(&ctx, Id::unique(("pill-waves", &item)), look.waves, look.waves.is_none() && !new, false, secs);
        let up = ctx.animate_value_with_time(Id::unique(("pill-wave", &item)), if a.playing { 1.0 } else { 0.0 }, 0.35);
        let (x0, x1) = (r.left() + r.height() * 0.6, r.right() - r.height() * 0.45);
        waves(&painter.with_clip_rect(r.intersect(painter.clip_rect())), x0, x1 - x0, r.bottom(), up * r.height() * 0.024, if moving { t } else { 0.0 }, wave_mix(&l), 0.6);
        let amp = ui.ctx().animate_value_with_time(Id::unique(("now-ring", m.phone)), if a.playing { 0.8 } else { 0.0 }, 0.3);
        let phase = if moving { t as f32 * 4.0 } else { 0.0 };
        if music && m.dur_ms > 0 {
            // Cosmos Music: the ring is the song's progress, clockwise from the top
            wave_ring(painter, c, ring, amp, phase, Stroke::new(1.5, Color32::from_white_alpha(60)));
            let (part, _) = glide(&ctx, Id::unique("pill-part"), &a.title, Some(m.position(a.playing) as f32 / m.dur_ms as f32), false, &CardLook { reduced: look.reduced, ..Default::default() });
            wave_arc(painter, c, ring, amp, phase, part, Stroke::new(1.8, Color32::from_white_alpha(if a.playing { 240 } else { 170 })));
        } else {
            wave_ring(painter, c, ring, amp, phase, Stroke::new(1.5, Color32::from_white_alpha(if a.playing { 210 } else { 140 })));
        }
        let mut next: Option<f64> = moving.then_some(1.0 / look.fps); // the waves and the ring
        // title (marquee)
        let tx = c.x + r.height() / 2.0 + 4.0;
        let right = music_buttons(r, a, count).first().map_or(r.right() - if count > 1 { 26.0 } else { 14.0 }, |b| b.at.left() - 2.0);
        let font = FontId::proportional(13.0);
        // Cosmos Music: "song · artist", the artist dimmer
        let job = |title: &str, text: &str| {
            let mut j = egui::text::LayoutJob::simple_singleline(title.to_string(), font.clone(), Color32::WHITE);
            if music && !text.is_empty() { j.append(&format!("  {text}"), 0.0, egui::TextFormat::simple(font.clone(), Color32::from_white_alpha(170))); }
            j
        };
        let galley = ui.ctx().fonts_mut(|f| f.layout_job(job(&a.title, &a.text)));
        let avail = (right - tx).max(10.0);
        let over = galley.size().x - avail;
        let mut off = 0.0;
        if over > 0.5 && moving {
            // each track starts its marquee from the beginning
            let start_id = Id::unique(("marquee", &a.title));
            let start = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(start_id, || t));
            let (o, wait) = marquee(t - start, over);
            off = o;
            next = Some(next.map_or(wait, |n| n.min(wait)));
        }
        let clip = Rect::from_min_max(pos2(tx, r.top()), pos2(right, r.bottom()));
        let tp = painter.with_clip_rect(clip.intersect(painter.clip_rect()));
        let th = galley.size().y; // (the waves under the text stay whole)
        let y = r.center().y - th / 2.0;
        let titles = blend(&ctx, Id::unique("pill-title"), (a.title.clone(), a.text.clone()), false, false, secs);
        let still = over > 0.5 && !moving;
        texts(&tp, &titles, look.reduced, |p, (title, text), newest, dx| {
            // the last song leaves from where its text was; paused or reduced motion: truncated
            let was = Id::unique(("pill-off", title));
            if newest { ctx.data_mut(|d| d.insert_temp(was, (off, still))); }
            let (off, still) = ctx.data(|d| d.get_temp(was)).unwrap_or((off, still));
            let g = if newest && !still { galley.clone() } else if !still { ctx.fonts_mut(|f| f.layout_job(job(title, text))) } else {
                ctx.fonts_mut(|f| {
                    let mut job = job(title, text);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(avail);
                    f.layout_job(job)
                })
            };
            p.galley(pos2(tx + dx - off, y), g, Color32::WHITE);
        });
        if !still {
            if over > 0.5 {
                if off > 0.5 { edge_fade(painter, Rect::from_min_size(pos2(tx, y), vec2(10.0, th)), fill, true); }
                if off < over - 0.5 { edge_fade(painter, Rect::from_min_size(pos2(right - 10.0, y), vec2(10.0, th)), fill, false); }
            }
        }
        if count > 1 { painter.text(pos2(r.right() - 14.0, r.center().y), Align2::CENTER_CENTER, format!("{count}"), FontId::proportional(11.0), Color32::from_white_alpha(200)); }
        if let Some(s) = next { ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(s.max(crate::surface::motion::frame_s() as f64))); }
        return;
    }
    if let Some(rec) = &a.rec {
        // ● 3:07 [LIVE] (a green signal for a call) and the buttons (drawn with their input in bar.rs)
        let cy = r.center().y;
        let dot = pos2(r.left() + 17.0, cy);
        if rec.call { signal(painter, dot, 17.0, super::tok::CALL); }
        else if rec.paused { painter.circle_stroke(dot, 4.0, Stroke::new(1.5, p.muted)); } else { painter.circle_filled(dot, 4.5, super::tok::RECORD); }
        // on a crowded bar the buttons win over the text
        let end = rec_buttons(r, rec, count).first().map_or(r.right() - 12.0, |b| b.left());
        let tp = painter.with_clip_rect(Rect::from_min_max(r.min, pos2(end, r.bottom())).intersect(painter.clip_rect()));
        let clock = rec_clock(rec);
        let x = r.left() + 28.0;
        tp.text(pos2(x, cy), Align2::LEFT_CENTER, &clock, FontId::proportional(13.0), if rec.paused { p.muted } else { p.text });
        if rec.live {
            let b = Rect::from_min_size(pos2(x + clock_width(ui.ctx(), &clock) + 7.0, cy - 7.5), vec2(28.0, 15.0));
            tp.rect_filled(b, 4.0, super::tok::RECORD);
            tp.text(b.center(), Align2::CENTER_CENTER, "LIVE", FontId::proportional(9.5), Color32::WHITE);
        }
        if count > 1 { painter.text(pos2(r.right() - 12.0, cy), Align2::CENTER_CENTER, format!("{count}"), FontId::proportional(11.0), p.muted); }
        return;
    }
    if let Some(l) = &a.load { return load_item(ui, painter, r, l, count, look); }
    let c = pos2(r.left() + r.height() / 2.0, r.center().y);
    match look.icon {
        Some(_) => icon_in_circle(painter, c, r.height() / 2.0 - 5.0, look.icon.map(|i| (i, 1.0)), &a.icon, ac),
        None => {
            painter.circle_filled(c, r.height() / 2.0 - 5.0, ac);
            painter.text(c, Align2::CENTER_CENTER, &a.icon, FontId::proportional(12.0), on_accent(a));
        }
    }
    let tx = c.x + r.height() / 2.0 - 2.0;
    let end = stop_button(r, a, count).map_or(r.right() - if count > 1 { 26.0 } else { 12.0 }, |b| b.left() - 2.0);
    let line = |pt: &egui::Painter, text: &str, dx: f32| {
        let g = super::line_trunc(&ctx, text, FontId::proportional(12.5), p.text, (end - tx).max(10.0));
        pt.galley(pos2(tx + dx, r.center().y - g.size().y / 2.0), g, p.text);
    };
    if a.agent() {
        // its steps blend into each other
        let steps = blend(&ctx, Id::unique("pill-step"), one_line(a), false, new, secs);
        texts(&painter.with_clip_rect(Rect::from_min_max(pos2(tx, r.top()), pos2(end, r.bottom())).intersect(painter.clip_rect())), &steps, look.reduced, |pt, t, _, dx| line(pt, t, dx));
    } else { line(painter, &one_line(a), 0.0); }
    if count > 1 { painter.text(pos2(r.right() - 14.0, r.center().y), Align2::CENTER_CENTER, format!("{count}"), FontId::proportional(11.0), p.muted); }
    progress_bar(&ctx, painter, "pill", a, Rect::from_min_max(pos2(tx, r.bottom() - 5.0), pos2(end - 4.0, r.bottom() - 2.5)), look.reduced, look.fps);
}

/// Where the moving bar is (0-1, start and end): it comes in at the left, crosses, and leaves at the right.
fn busy_span(t: f64) -> (f32, f32) {
    let k = ((t / 1.7).fract()) as f32;
    let k = k * k * (3.0 - 2.0 * k);
    let at = -0.35 + 1.35 * k;
    (at.max(0.0), (at + 0.35).min(1.0))
}

/// How far an item is. A known value glides to the next one; without one, but at work, a piece of the
/// bar moves along. Each fades into the other, and out when the work is done.
fn progress_bar(ctx: &egui::Context, painter: &egui::Painter, place: &str, a: &Activity, r: Rect, still: bool, fps: f64) {
    let id = |what: &str| Id::unique(("progress", place, a.id.as_str(), what));
    let there = ctx.animate_bool_with_time(id("there"), a.progress.is_some() || a.busy, 0.4);
    if there <= 0.0 || r.width() < 8.0 { return; }
    let known = ctx.animate_bool_with_time(id("known"), a.progress.is_some() || !a.busy, 0.4);
    // the last value stays while it fades; a bar that comes new doesn't glide from an old one
    let last = ctx.data(|d| d.get_temp::<f32>(id("last")));
    let to = a.progress.or(last).unwrap_or(0.0);
    ctx.data_mut(|d| d.insert_temp(id("last"), to));
    let part = ctx.animate_value_with_time(id("part"), to, if known <= 0.0 || last.is_none() { 0.0 } else { 0.7 });
    let (p, ac, round) = (faded(painter, there), accent(a), r.height() / 2.0);
    p.rect_filled(r, round, pal().line);
    let span = |p: &egui::Painter, x0: f32, x1: f32| {
        let w = (x1 - x0) * r.width();
        if w > 0.5 { p.rect_filled(Rect::from_min_size(pos2(r.left() + x0 * r.width(), r.top()), vec2(w.max(r.height()), r.height())).intersect(r), round, ac); }
    };
    if known > 0.0 { span(&faded(&p, known), 0.0, part); }
    if known < 1.0 {
        let p = faded(&p, 1.0 - known);
        if still { span(&faded(&p, 0.45), 0.0, 1.0); } else {
            let (x0, x1) = busy_span(ctx.input(|i| i.time));
            span(&p, x0, x1);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(1.0 / fps));
        }
    }
}

// ------------------------------------------------------------------ the card

pub enum CardAct { Select(usize), Action(usize, String), Dismiss(usize), Seek(usize, i64), Close }

/// The morph: from the pill's rect to the card's (window points), `e` 0 (pill) … 1 (card).
#[derive(Clone, Copy)]
pub struct Morph { pub from: Rect, pub to: Rect, pub e: f32, pub fade_only: bool }

/// Textures and state the card shows for the selected activity.
#[derive(Clone, Default)]
pub struct CardLook {
    pub thumb: Option<Pic>,
    pub bg: Option<TextureId>,
    pub icon: Option<TextureId>,
    /// Spotify heart (Windows, Web API connected): Some(liked).
    pub liked: Option<bool>,
    /// The cover's colours for the waves (line, second colour); without a cover One UI's red.
    pub waves: Option<[[u8; 3]; 2]>,
    /// Set by `card`: another item than before (see `switched`), and its layout.
    pub new: bool,
    pub layout: String,
    /// Show everything as it is (the card is only just opening), else songs blend.
    pub snap: bool,
    pub reduced: bool,
    /// Cosmos Music: which list is open, and the covers of the next songs.
    pub expand: Expand,
    pub queue: Vec<Option<TextureId>>,
    /// Performance: Windows' power mode (None = can't be switched now) and whether Cosmos Tasks is here.
    pub mode: Option<crate::perfmode::Now>,
    pub tasks: bool,
}

/// The list open at the bottom of Cosmos Music's card.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Expand { #[default] None, Queue, Devices }

pub const CARD_W: f32 = 392.0;
const MEDIA_H: f32 = 208.0;
const PLAIN_H: f32 = 160.0;
const ROW: f32 = 48.0;
/// A call: symbol, title and hang-up, then one row of wide buttons.
const CALL_H: f32 = 176.0;

/// Card height (points) for the activities.
pub fn card_h(acts: &[Activity], sel: usize, expand: Expand) -> f32 {
    let main = if let Some(mi) = acts.get(sel).and_then(|a| a.media.as_ref()).and_then(|m| m.music.as_ref()) { music_h(mi, expand) }
        else if acts.get(sel).is_some_and(|a| a.media.is_some()) { MEDIA_H } else { plain_h(acts.get(sel)) };
    main + acts.len().saturating_sub(1) as f32 * ROW + if acts.len() > 1 { 8.0 } else { 0.0 }
}

/// With a second row for the pen while recording.
fn plain_h(a: Option<&Activity>) -> f32 {
    if let Some(l) = a.and_then(|a| a.load.as_ref()) { return load_h(&l.load); }
    if a.is_some_and(|a| a.call()) { return CALL_H; }
    PLAIN_H + if a.and_then(|a| a.rec.as_ref()).is_some_and(|r| r.pen.is_some()) { 52.0 } else { 0.0 } }

const TILE_H: f32 = 82.0;
/// Under the title: the values, two in a row, then the power mode.
fn load_h(l: &crate::sysload::Load) -> f32 { 64.0 + l.has.iter().filter(|h| **h).count().div_ceil(2) as f32 * (TILE_H + 8.0) + 56.0 }

/// The performance card: a tile with the last minute for each value (a tap puts it on the bar or
/// takes it off), Windows' power mode, Cosmos Tasks. Returns the action.
fn load_card(ui: &mut egui::Ui, l: &crate::sysload::Item, look: &CardLook, card: Rect, interactive: bool) -> Option<String> {
    use crate::sysload::SPAN;
    let p = pal();
    let pt = ui.painter().clone();
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let mut out = None;
    pt.text(pos2(card.left() + 22.0, card.top() + 24.0), Align2::LEFT_CENTER, "Performance", FontId::new(16.0, egui::FontFamily::Name("bold".into())), p.text);
    pt.text(pos2(card.left() + 22.0, card.top() + 44.0), Align2::LEFT_CENTER, "Tap a value to show it in the bar", FontId::proportional(12.0), p.muted);
    if look.tasks {
        let r = Rect::from_center_size(pos2(card.right() - 62.0, card.top() + 24.0), vec2(32.0, 32.0));
        let resp = ui.interact(r, Id::unique("load-tasks"), sense);
        if resp.hovered() { pt.circle_filled(r.center(), 15.0, Color32::from_white_alpha(30)); }
        pt.text(r.center(), Align2::CENTER_CENTER, "\u{E8A7}", FontId::proportional(13.0), Color32::from_white_alpha(180));
        if resp.on_hover_text("Open Cosmos Tasks").clicked() { out = Some("tasks".into()); }
    }
    let (x0, y0) = (card.left() + 16.0, card.top() + 64.0);
    let w = (card.width() - 32.0 - 8.0) / 2.0;
    let kinds: Vec<Kind> = Kind::ALL.into_iter().filter(|k| l.load.has[*k as usize]).collect();
    for (i, k) in kinds.iter().copied().enumerate() {
        // (an odd last one takes the whole row)
        let wide = i + 1 == kinds.len() && i % 2 == 0;
        let r = Rect::from_min_size(pos2(x0 + (i % 2) as f32 * (w + 8.0), y0 + (i / 2) as f32 * (TILE_H + 8.0)), vec2(if wide { 2.0 * w + 8.0 } else { w }, TILE_H));
        let resp = ui.interact(r, Id::unique(("load-tile", k.id())), sense);
        pt.rect_filled(r, 16.0, Color32::from_white_alpha(if resp.hovered() { 28 } else { 18 }));
        let on = l.pins.contains(&k);
        let t = ui.ctx().animate_bool_with_time(Id::unique(("load-pin", k.id())), on, 0.15);
        if t > 0.0 { pt.rect_stroke(r, 16.0, Stroke::new(1.5, p.accent.gamma_multiply(0.8 * t)), egui::StrokeKind::Inside); }
        let v = l.load.now(k);
        let col = if v.is_some_and(|v| k.high(v)) { super::ATTENTION } else { p.accent };
        // the last minute, moving to the left; a pause in the measuring stays empty
        let h = &l.load.history[k as usize];
        let top = h.iter().map(|v| v.1.abs()).fold(0.0, f32::max);
        let g = Rect::from_min_max(pos2(r.left() + 1.5, r.top() + 44.0), pos2(r.right() - 1.5, r.bottom() - 8.0));
        let at = |(when, v): &(std::time::Instant, f32)| pos2(g.right() - (when.elapsed().as_secs_f32() - if look.reduced { 0.0 } else { 1.0 }).max(0.0) / SPAN.as_secs_f32() * g.width(), g.bottom() - k.part(*v, top) * g.height());
        let gp = pt.with_clip_rect(g.expand2(vec2(0.0, 2.0)).intersect(pt.clip_rect()));
        let mut run: Vec<egui::Pos2> = Vec::new();
        let mut last: Option<std::time::Instant> = None;
        let draw = |run: &mut Vec<egui::Pos2>| {
            let run = std::mem::take(run);
            if run.len() < 2 { return; }
            let mut m = egui::Mesh::default();
            for (i, q) in run.iter().enumerate() {
                m.colored_vertex(*q, col.gamma_multiply(0.30));
                m.colored_vertex(pos2(q.x, g.bottom() + 2.0), col.gamma_multiply(0.02));
                if i > 0 { let b = i as u32 * 2; m.add_triangle(b - 2, b - 1, b); m.add_triangle(b - 1, b, b + 1); }
            }
            gp.add(egui::Shape::mesh(m));
            gp.add(egui::Shape::line(run, Stroke::new(1.5, col.gamma_multiply(0.85))));
        };
        for s in h {
            if last.is_some_and(|l| s.0.duration_since(l).as_secs() >= 5) { draw(&mut run); }
            run.push(at(s));
            last = Some(s.0);
        }
        draw(&mut run);
        pt.text(pos2(r.left() + 14.0, r.top() + 17.0), Align2::LEFT_CENTER, k.name(), FontId::proportional(12.5), p.muted);
        let text = match k {
            Kind::Memory if l.load.memory_gb.1 > 0.0 => { let (used, all) = l.load.memory_gb; format!("{used:.1} of {all:.0} GB") }
            Kind::Power if v.is_some_and(|v| v > 0.05) => "charging".into(),
            Kind::Power if v.is_some_and(|v| v < -0.05) => "in use".into(),
            _ => String::new(),
        };
        pt.text(pos2(r.right() - 14.0, r.top() + 17.0), Align2::RIGHT_CENTER, text, FontId::proportional(11.5), p.muted);
        let shown = v.map(|v| gliding(ui.ctx(), "load-card", k, v, look.reduced || look.snap));
        pt.text(pos2(r.left() + 14.0, r.top() + 38.0), Align2::LEFT_CENTER, k.text(shown), FontId::new(18.0, egui::FontFamily::Name("bold".into())), p.text);
        if resp.on_hover_text(if on { "Shown in the bar" } else { "Show in the bar" }).clicked() { out = Some(format!("pin:{}", k.id())); }
    }
    let y = y0 + kinds.len().div_ceil(2) as f32 * (TILE_H + 8.0) + 2.0;
    let row = Rect::from_min_size(pos2(x0, y), vec2(card.width() - 32.0, 36.0));
    if let Some(n) = look.mode {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(row));
        // (an unknown mode of the maker's: nothing is marked as chosen)
        let cur = n.mode.and_then(|m| crate::perfmode::Mode::ALL.iter().position(|x| *x == m)).unwrap_or(usize::MAX);
        if cur != usize::MAX && let Some(i) = super::control::choices(&mut c, "now-mode", cur, &n.short_names())
            && interactive { out = Some(format!("mode:{i}")); }
    } else {
        pt.text(row.center(), Align2::CENTER_CENTER, "Energy saver is on or this PC has no power modes", FontId::proportional(12.0), p.muted);
    }
    // the graphs move while the card is open
    if interactive && !look.reduced { ui.ctx().request_repaint_after(std::time::Duration::from_millis(33)); }
    out
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(a.min + (b.min - a.min) * t, a.max + (b.max - a.max) * t)
}

fn fmt_time(ms: i64) -> String { let s = ms.max(0) / 1000; format!("{:02}:{:02}", s / 60, s % 60) }

/// Round button with a glyph; `big` = the play/pause disc.
fn round_button(ui: &mut egui::Ui, c: egui::Pos2, glyph: &str, big: bool, on: bool, id: Id, active: bool) -> bool {
    let rad = if big { 26.0 } else { 20.0 };
    let r = Rect::from_center_size(c, vec2(rad, rad) * 2.0);
    let resp = ui.interact(r, id, if active { Sense::click() } else { Sense::hover() });
    let fill = if big { Color32::from_white_alpha(46) } else if resp.hovered() { Color32::from_white_alpha(30) } else { Color32::TRANSPARENT };
    if big || resp.hovered() { ui.painter().circle_filled(c, rad, fill); }
    // "on" (shuffle, repeat, liked): a white disc with a dark glyph
    if on && !big { ui.painter().circle_filled(c, rad - 2.0, Color32::from_white_alpha(230)); }
    let col = if on && !big { Color32::from_rgb(0x11, 0x11, 0x11) } else { Color32::WHITE };
    ui.painter().text(c, Align2::CENTER_CENTER, glyph, FontId::proportional(if big { 20.0 } else { 16.0 }), col);
    resp.clicked()
}

/// One hump train of the progress waves: height and distance between humps (points), where a hump
/// stands when the loop starts, how pointed the humps are and how quickly they die off to the ends. `white`: how much lighter than
/// the line.
struct Wave { h: f32, len: f32, at: f32, sharp: f32, ends: f32, white: f32, alpha: f32 }

/// One UI's player, measured from a recording of the phone (1080 px = 360 points). Drawn in this
/// order; the second one changes between white and the cover's second colour during the loop.
const WAVES: [Wave; 5] = [
    Wave { h: 8.3, len: 90.0, at: 65.0, sharp: 1.0, ends: 1.1, white: 0.8, alpha: 0.32 },
    Wave { h: 5.7, len: 83.3, at: 63.3, sharp: 1.2, ends: 1.1, white: 0.93, alpha: 0.92 },
    Wave { h: 12.0, len: 96.7, at: 106.7, sharp: 1.3, ends: 2.2, white: 0.2, alpha: 0.92 },
    Wave { h: 8.3, len: 78.3, at: 100.7, sharp: 1.1, ends: 1.1, white: 0.45, alpha: 0.88 },
    Wave { h: 5.0, len: 63.3, at: 90.0, sharp: 0.8, ends: 1.1, white: 0.64, alpha: 0.5 },
];
/// All waves are back where they started after this many seconds.
const WAVE_LOOP: f32 = 1.4;
/// One UI's red line and orange wave, for songs without a cover.
const WAVE_RED: [[u8; 3]; 2] = [[234, 64, 70], [255, 100, 62]];

type WavePair = Option<[[u8; 3]; 2]>;

fn wave_mix(l: &[(WavePair, f32)]) -> [Color32; 2] {
    std::array::from_fn(|i| mixed(&l.iter().map(|(w, t)| { let [r, g, b] = w.unwrap_or(WAVE_RED)[i]; (Color32::from_rgb(r, g, b), *t) }).collect::<Vec<_>>()))
}

/// Height of a wave `x` points into a played part `w` points long; `t` = 0..1 through the loop.
fn wave_height(v: &Wave, x: f32, w: f32, t: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let ends = (PI * (x / w).clamp(0.0, 1.0)).sin().max(0.0).powf(v.ends);
    // a song that has just begun: small waves on the short line
    v.h * (w / 110.0).min(1.0) * ends * (0.5 + 0.5 * (TAU * ((x - v.at) / v.len - t)).cos()).max(0.0).powf(v.sharp)
}

/// The waves over `x0 .. x0 + w`, standing on `base`. `up` scales their height, `time` in seconds.
#[allow(clippy::too_many_arguments)]
fn waves(pt: &egui::Painter, x0: f32, w: f32, base: f32, up: f32, time: f64, [main, second]: [Color32; 2], alpha: f32) {
    if up < 0.01 || w <= 2.0 { return; }
    let t = time.rem_euclid(WAVE_LOOP as f64) as f32 / WAVE_LOOP;
    let edge = 1.0 / pt.ctx().pixels_per_point(); // a soft upper edge
    let n = (w / 2.0).ceil() as usize;
    for (k, v) in WAVES.iter().enumerate() {
        let o = if k == 1 { 0.5 - 0.5 * (std::f32::consts::TAU * (t + 0.07)).cos() } else { 0.0 };
        let col = main.lerp_to_gamma(Color32::WHITE, v.white).lerp_to_gamma(second, o).gamma_multiply(v.alpha * alpha);
        let mut m = egui::Mesh::default();
        for i in 0..=n {
            let x = w * i as f32 / n as f32;
            let y = base - up * wave_height(v, x, w, t);
            m.colored_vertex(pos2(x0 + x, y - edge), Color32::TRANSPARENT);
            m.colored_vertex(pos2(x0 + x, y), col);
            m.colored_vertex(pos2(x0 + x, base + 0.5), col);
            if i > 0 {
                let q = 3 * i as u32;
                for j in [q, q + 1] { m.add_triangle(j - 3, j, j - 2); m.add_triangle(j, j + 1, j - 2); }
            }
        }
        pt.add(egui::Shape::mesh(m));
    }
}

/// The played part like One UI's player: a line in the song's colour with soft, see-through waves
/// rising from it (they sink into it when paused), the knob with its glow, then the rest of the song.
fn wave_line(ui: &egui::Ui, x0: f32, x1: f32, py: f32, kx: f32, playing: bool, look: &CardLook) {
    const HALF: f32 = 2.35;
    const KNOB: f32 = 8.0;
    let pt = ui.painter();
    let l = blend(ui.ctx(), Id::unique(("card-waves", &look.layout)), look.waves, look.waves.is_none() && !look.new, look.snap, blend_s(look.reduced));
    let [main, second] = wave_mix(&l);
    let up = ui.ctx().animate_value_with_time(Id::unique("now-wave"), if playing { 1.0 } else { 0.0 }, 0.35);
    waves(pt, x0, kx - x0, py - HALF, up, if look.reduced { 0.0 } else { ui.input(|i| i.time) }, [main, second], 1.0);
    let line = |a: f32, b: f32, col: Color32| if b - a > 1.0 { pt.rect_filled(Rect::from_min_max(pos2(a, py - HALF), pos2(b, py + HALF)), HALF, col); };
    line(kx + KNOB + 3.7, x1, Color32::from_white_alpha(100));
    line(x0, kx, main);
    for i in 0..4 { pt.circle_filled(pos2(kx, py), KNOB + 5.0 - i as f32 * 1.4, main.gamma_multiply(0.1)); }
    pt.circle_filled(pos2(kx, py), KNOB, Color32::WHITE);
    pt.circle_filled(pos2(kx, py), KNOB - 2.0, main);
}

/// The cover in the card, blending from song to song. Without one: the player's icon if `icon`
/// (better than an empty tile), else a note.
fn cover_tile(ui: &egui::Ui, r: Rect, rad: f32, icon: bool, look: &CardLook) {
    let l = blend(ui.ctx(), Id::unique(("card-cover", &look.layout)), look.thumb, look.thumb.is_none() && !look.new, look.snap, blend_s(look.reduced));
    pictures(ui.painter(), &l, |p, t| match (t, look.icon.filter(|_| icon)) {
        (Some((t, aspect)), _) => { p.add(egui::epaint::RectShape::filled(r, rad, Color32::WHITE).with_texture(t, fill_uv(aspect, r))); }
        (None, Some(i)) => {
            p.rect_filled(r, rad, Color32::from_white_alpha(30));
            p.add(egui::epaint::RectShape::filled(Rect::from_center_size(r.center(), vec2(0.55, 0.55) * r.height()), 8.0, Color32::WHITE).with_texture(i, FULL_UV));
        }
        (None, None) => { p.rect_filled(r, rad, Color32::from_white_alpha(30)); p.text(r.center(), Align2::CENTER_CENTER, g::MUSIC, FontId::proportional(r.height() * 0.37), Color32::WHITE); }
    });
}

/// A video's title on up to two lines and its channel, around the height of `mid`.
fn video_lines(ui: &egui::Ui, a: &Activity, mid: egui::Pos2, w: f32, look: &CardLook) {
    let l = blend(ui.ctx(), Id::unique(("card-title", &look.layout)), (a.title.clone(), a.text.clone()), false, look.snap, blend_s(look.reduced));
    let (white, dim) = (Color32::WHITE, Color32::from_white_alpha(180));
    texts(ui.painter(), &l, look.reduced, |p, (title, text), _, dx| {
        let t1 = ui.ctx().fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::simple(title.replace('\n', " "), FontId::new(16.0, egui::FontFamily::Name("bold".into())), white, w);
            job.wrap.max_rows = 2;
            f.layout_job(job)
        });
        let t2 = super::line_trunc(ui.ctx(), text, FontId::proportional(13.5), dim, w);
        let h = t1.size().y + if text.is_empty() { 0.0 } else { 3.0 + t2.size().y };
        let at = pos2(mid.x + dx, mid.y - h / 2.0);
        let y2 = at.y + t1.size().y + 3.0;
        p.galley(at, t1, white);
        if !text.is_empty() { p.galley(pos2(at.x, y2), t2, dim); }
    });
}

/// Title and artist in the card, from the top left corners `at` of each line.
fn song_lines(ui: &egui::Ui, a: &Activity, at: [egui::Pos2; 2], size: [f32; 2], w: f32, look: &CardLook) {
    let l = blend(ui.ctx(), Id::unique(("card-title", &look.layout)), (a.title.clone(), a.text.clone()), false, look.snap, blend_s(look.reduced));
    let (white, dim) = (Color32::WHITE, Color32::from_white_alpha(180));
    texts(ui.painter(), &l, look.reduced, |p, (title, text), _, dx| {
        p.galley(at[0] + vec2(dx, 0.0), super::line_trunc(ui.ctx(), title, FontId::new(size[0], egui::FontFamily::Name("bold".into())), white, w), white);
        p.galley(at[1] + vec2(dx, 0.0), super::line_trunc(ui.ctx(), text, FontId::proportional(size[1]), dim, w), dim);
    });
}

const FULL_UV: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
const MUSIC_H: f32 = 252.0;
const MUSIC_ROW: f32 = 48.0;

/// Volume and device row, "next" row and the open list come on top of the fixed part.
fn music_h(m: &crate::musicbar::MusicInfo, expand: Expand) -> f32 {
    let list = match expand { Expand::None => 0, Expand::Queue => m.queue.len().saturating_sub(1), Expand::Devices => m.devices.len() };
    MUSIC_H + if has_output(m) { 48.0 } else { 0.0 } + if m.queue.is_empty() { 0.0 } else { MUSIC_ROW + 6.0 } + list as f32 * MUSIC_ROW + if list > 0 { 6.0 } else { 0.0 } + 8.0
}

fn has_output(m: &crate::musicbar::MusicInfo) -> bool { m.volume.is_some() || !m.devices.is_empty() }

enum MusicAct { Do(String), Seek(i64) }

/// The card of Cosmos Music and (with what they have) browsers: a big cover (opens the app), heart, seeking with a preview, all controls,
/// volume, the playing device and the next songs.
fn music_card(ui: &mut egui::Ui, a: &Activity, md: &crate::nowbar::MediaInfo, m: &crate::musicbar::MusicInfo, look: &CardLook, card: Rect, interactive: bool) -> Option<MusicAct> {
    let pt = ui.painter().clone();
    let (white, dim) = (Color32::WHITE, Color32::from_white_alpha(180));
    let click = if interactive { Sense::click() } else { Sense::hover() };
    let drag = if interactive { Sense::click_and_drag() } else { Sense::hover() };
    let bold = |s: f32| FontId::new(s, egui::FontFamily::Name("bold".into()));
    let (l, r) = (card.left() + 22.0, card.right() - 22.0);
    let mut out = None;
    let mut act = |c: String| out = Some(MusicAct::Do(c));

    // where it comes from
    let top = card.top() + 24.0;
    let mut x = l;
    if let Some(i) = look.icon { pt.add(egui::epaint::RectShape::filled(Rect::from_center_size(pos2(x + 8.0, top), vec2(16.0, 16.0)), 4.0, white).with_texture(i, FULL_UV)); x += 24.0; }
    let src = if m.context.is_empty() { md.app_name.clone() } else { format!("{} · {}", md.app_name, m.context) };
    let g = super::line_trunc(ui.ctx(), &src, FontId::proportional(12.5), dim, card.right() - 60.0 - x);
    pt.galley(pos2(x, top - g.size().y / 2.0), g, dim);

    // cover, song, artist, heart
    // (a video's picture is wide; between two songs of different shape the tile glides)
    let web = !m.browser.is_empty();
    let shape = blend(ui.ctx(), Id::unique(("music-shape", &look.layout)), look.thumb.map(|t| t.1), look.thumb.is_none() && !look.new, look.snap, 0.0).last().and_then(|l| l.0).unwrap_or(1.0);
    let wide = 84.0 * if web { shape.clamp(1.0, 16.0 / 9.0) } else { 1.0 };
    let wide = ui.ctx().animate_value_with_time(Id::unique("music-wide"), wide, if look.snap || look.reduced { 0.0 } else { 0.35 });
    let cover = Rect::from_min_size(pos2(l, card.top() + 48.0), vec2(wide, 84.0));
    let cr = ui.interact(cover, Id::unique("music-cover"), click);
    cover_tile(ui, cover, 14.0, web, look);
    if cr.hovered() {
        pt.rect_filled(cover, 14.0, Color32::from_black_alpha(110));
        pt.text(cover.center(), Align2::CENTER_CENTER, "\u{E8A7}", FontId::proportional(22.0), white);
    }
    if cr.on_hover_text(if web { format!("Show {}", md.app_name) } else { "Open in Cosmos Music".into() }).clicked() { act("music:open".into()); }
    // (while Cosmos Music still reports the last song its heart isn't this one's)
    let fresh = m.title == a.title;
    let heart = ui.ctx().animate_bool_with_time(Id::unique("music-heart-fresh"), fresh, if look.reduced { 0.0 } else { 0.2 });
    let tx = cover.right() + 16.0;
    let tw = r - tx - if m.liked.is_some() { 48.0 } else { 0.0 };
    let th = ui.ctx().fonts_mut(|f| f.row_height(&bold(18.0)));
    if web { video_lines(ui, a, pos2(tx, cover.center().y), tw, look); }
    else { song_lines(ui, a, [pos2(tx, cover.center().y - 2.0 - th), pos2(tx, cover.center().y + 4.0)], [18.0, 14.0], tw, look); }
    if let Some(on) = m.liked.filter(|_| heart > 0.0) {
        let pt = faded(&pt, heart);
        let c = pos2(r - 16.0, cover.center().y);
        let h = ui.interact(Rect::from_center_size(c, vec2(40.0, 40.0)), Id::unique("music-heart"), if fresh { click } else { Sense::hover() });
        if h.hovered() { pt.circle_filled(c, 20.0, Color32::from_white_alpha(30)); }
        // a small bounce when it is switched on
        let t = ui.ctx().animate_bool_with_time(Id::unique("music-heart-on"), on, if look.reduced { 0.0 } else { 0.25 });
        let size = 19.0 * (1.0 + 0.35 * (t * std::f32::consts::PI).sin() * if on { 1.0 } else { 0.0 });
        pt.text(c, Align2::CENTER_CENTER, if on { g::HEART_FILL } else { g::HEART }, FontId::proportional(size), if on { Color32::from_rgb(0xff, 0x5a, 0x6e) } else { white });
        if h.on_hover_text(if on { "Remove from Liked Songs" } else { "Save to Liked Songs" }).clicked() { act(if on { "music:unlike" } else { "music:like" }.into()); }
    }

    // progress; while dragging, the knob and the time follow the pointer
    let py = card.top() + 156.0;
    let seek_id = Id::unique("music-seek");
    let (part, known) = glide(ui.ctx(), Id::unique("music-part"), &a.title, (md.dur_ms > 0).then(|| md.position(a.playing) as f32 / md.dur_ms.max(1) as f32), ui.ctx().is_being_dragged(seek_id), look);
    if known {
        let sk = ui.interact(Rect::from_min_max(pos2(l, py - 14.0), pos2(r, py + 14.0)), seek_id, if md.caps.seek && md.dur_ms > 0 { drag } else { Sense::hover() });
        let at = sk.interact_pointer_pos().map(|q| ((q.x - l) / (r - l)).clamp(0.0, 1.0));
        let pos = match at { Some(f) if sk.dragged() => (f * md.dur_ms as f32) as i64, _ => md.position(a.playing) };
        wave_line(ui, l, r, py, l + (r - l) * at.filter(|_| sk.dragged()).unwrap_or(part), a.playing && !sk.dragged(), look);
        if let Some(f) = at && (sk.clicked() || sk.drag_stopped()) { out = Some(MusicAct::Seek((f * md.dur_ms as f32) as i64)); }
        pt.text(pos2(l, py + 18.0), Align2::LEFT_CENTER, fmt_time(pos), FontId::proportional(12.0), if sk.dragged() { white } else { dim });
        if md.dur_ms > 0 { pt.text(pos2(r, py + 18.0), Align2::RIGHT_CENTER, format!("-{}", fmt_time(md.dur_ms - pos)), FontId::proportional(12.0), dim); }
    }
    // a live stream has no end: the line is full
    else if web { wave_line(ui, l, r, py, r - 8.0, a.playing, look); }
    let mut act = |c: String| out = Some(MusicAct::Do(c));

    // shuffle, previous, play, next, repeat
    let by = card.top() + 212.0;
    let shuffle = format!("music:shuffle:{}", if m.shuffle { "off" } else { "on" });
    let repeat = format!("music:repeat:{}", match m.repeat { 0 => "context", 2 => "track", _ => "off" });
    let play = ("toggle", if a.playing { g::PAUSE } else { g::PLAY }, true, false, if a.playing { "Pause" } else { "Play" });
    // (action, glyph, big, on, tooltip); a browser's buttons keep their places when one is missing
    let btns: [Option<(&str, &str, bool, bool, &str)>; 5] = if web {
        let seek = md.caps.seek && md.dur_ms > 0;
        [md.caps.prev.then_some(("prev", g::PREV, false, false, "Previous")), seek.then_some(("skip:-10000", g::BACK, false, false, "10 seconds back")), Some(play),
            seek.then_some(("skip:30000", g::AHEAD, false, false, "30 seconds ahead")), md.caps.next.then_some(("next", g::NEXT, false, false, "Next"))]
    } else {
        [Some((&shuffle, g::SHUFFLE, false, m.shuffle, if m.shuffle { "Shuffle is on" } else { "Shuffle" })), Some(("prev", g::PREV, false, false, "Previous")),
            Some(play), Some(("next", g::NEXT, false, false, "Next song")),
            Some((&repeat, if m.repeat == 1 { g::REPEAT_ONE } else { g::REPEAT_ALL }, false, m.repeat > 0, match m.repeat { 0 => "Repeat", 2 => "Repeats the list", _ => "Repeats this song" }))]
    };
    for (i, (id, glyph, big, on, tip)) in btns.into_iter().enumerate().filter_map(|(i, b)| Some((i, b?))) {
        let c = pos2(card.center().x + (i as f32 - 2.0) * 66.0, by);
        if round_button(ui, c, glyph, big, on, Id::unique(("music-btn", i)), interactive) { act(id.to_string()); }
        ui.interact(Rect::from_center_size(c, vec2(40.0, 40.0)), Id::unique(("music-tip", i)), Sense::hover()).on_hover_text(tip);
    }
    let mut y = card.top() + MUSIC_H;

    // volume (drag or wheel) and the device that plays
    if has_output(m) {
        let cy = y + 20.0;
        let name = m.device_name();
        let mut vol_r = r;
        if !m.devices.is_empty() {
            let gl = super::line_trunc(ui.ctx(), if name.is_empty() { "Choose a device" } else { name }, FontId::proportional(13.0), white, 118.0);
            let w = gl.size().x + 54.0;
            let chip = Rect::from_min_max(pos2(if m.volume.is_some() { r - w } else { l }, cy - 17.0), pos2(if m.volume.is_some() { r } else { l + w }, cy + 17.0));
            let resp = ui.interact(chip, Id::unique("music-device"), click);
            pt.rect_filled(chip, 17.0, Color32::from_white_alpha(if look.expand == Expand::Devices { 60 } else if resp.hovered() { 46 } else { 28 }));
            pt.text(pos2(chip.left() + 18.0, cy), Align2::CENTER_CENTER, device_glyph(m.devices.iter().find(|d| d.id == m.device).map_or("", |d| &d.kind)), FontId::proportional(14.0), white);
            pt.galley(pos2(chip.left() + 32.0, cy - gl.size().y / 2.0), gl, white);
            pt.text(pos2(chip.right() - 13.0, cy), Align2::CENTER_CENTER, if look.expand == Expand::Devices { "\u{E70E}" } else { "\u{E70D}" }, FontId::proportional(9.0), dim);
            if resp.on_hover_text("Play on another device").clicked() { act("expand:devices".into()); }
            vol_r = chip.left() - 18.0;
        }
        if let Some(v) = m.volume {
            let (x0, x1) = (l + 30.0, vol_r);
            let sl = ui.interact(Rect::from_min_max(pos2(x0 - 8.0, cy - 17.0), pos2(x1 + 8.0, cy + 17.0)), Id::unique("music-volume"), drag);
            // the last volume sent (while dragging at most every 150 ms), and the one before muting
            let (sent_id, mute_id) = (Id::unique("music-vol-sent"), Id::unique("music-vol-mute"));
            let now = ui.input(|i| i.time);
            let mut shown = v;
            if let Some(q) = sl.interact_pointer_pos() && (sl.dragged() || sl.clicked() || sl.drag_stopped()) {
                shown = (((q.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * 100.0).round() as u8;
                let last = ui.ctx().data(|d| d.get_temp::<(f64, u8)>(sent_id)).unwrap_or((0.0, 255));
                if last.1 != shown && (now - last.0 >= 0.15 || !sl.dragged()) {
                    ui.ctx().data_mut(|d| d.insert_temp(sent_id, (now, shown)));
                    act(format!("music:volume:{shown}"));
                }
            } else {
                ui.ctx().data_mut(|d| d.remove::<(f64, u8)>(sent_id));
                let wheel = if sl.hovered() && interactive { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
                if wheel.abs() > 0.5 {
                    let n = (v as i32 + if wheel > 0.0 { 2 } else { -2 }).clamp(0, 100);
                    if n != v as i32 { act(format!("music:volume:{n}")); }
                }
            }
            let sp = pos2(l + 8.0, cy);
            let mu = ui.interact(Rect::from_center_size(sp, vec2(32.0, 34.0)), Id::unique("music-mute"), click);
            if mu.hovered() { pt.circle_filled(sp, 16.0, Color32::from_white_alpha(30)); }
            pt.text(sp, Align2::CENTER_CENTER, match shown { 0 => "\u{E74F}", 1..=33 => "\u{E993}", 34..=66 => "\u{E994}", _ => "\u{E995}" }, FontId::proportional(16.0), white);
            if mu.on_hover_text(if v == 0 { "Sound on" } else { "Mute" }).clicked() {
                if v > 0 { ui.ctx().data_mut(|d| d.insert_temp(mute_id, v)); act("music:volume:0".into()); }
                else { act(format!("music:volume:{}", ui.ctx().data(|d| d.get_temp::<u8>(mute_id)).unwrap_or(40))); }
            }
            let kx = x0 + (x1 - x0) * shown as f32 / 100.0;
            pt.line_segment([pos2(x0, cy), pos2(x1, cy)], Stroke::new(4.0, Color32::from_white_alpha(60)));
            pt.line_segment([pos2(x0, cy), pos2(kx, cy)], Stroke::new(4.0, white));
            pt.circle_filled(pos2(kx, cy), if sl.dragged() { 8.0 } else if sl.hovered() { 7.0 } else { 6.0 }, white);
            if sl.dragged() || sl.hovered() { sl.on_hover_text(format!("{shown} %")); }
        }
        y += 48.0;
        if look.expand == Expand::Devices {
            for d in &m.devices {
                let on = d.id == m.device;
                if music_row(ui, Rect::from_min_size(pos2(card.left() + 12.0, y), vec2(card.width() - 24.0, MUSIC_ROW)), &d.id, &format!("d{}", d.id), look, Err(device_glyph(&d.kind)), &d.name, if on { "Playing here" } else { "" }, on, interactive) && !on {
                    act(format!("music:device:{}", d.id));
                }
                y += MUSIC_ROW;
            }
            y += 6.0;
        }
    }

    // the next song; a tap on the arrow shows more of them
    for (i, q) in m.queue.iter().enumerate().take(if look.expand == Expand::Queue { usize::MAX } else { 1 }) {
        if i == 0 { pt.hline(l..=r, y + 1.0, Stroke::new(1.0, Color32::from_white_alpha(28))); y += 6.0; }
        let more = i == 0 && m.queue.len() > 1;
        let row = Rect::from_min_size(pos2(card.left() + 12.0, y), vec2(card.width() - 24.0 - if more { 44.0 } else { 0.0 }, MUSIC_ROW));
        let icon = look.queue.get(i).copied().flatten().ok_or(g::MUSIC);
        let sub = if i == 0 { if q.artist.is_empty() { "Up next".into() } else { format!("Up next · {}", q.artist) } } else { q.artist.clone() };
        if music_row(ui, row, &format!("{i}{}", q.uri), &format!("q{i}"), look, icon, &q.title, &sub, false, interactive) { act(format!("music:queue:{}", q.uri)); }
        if more {
            let open = look.expand == Expand::Queue;
            let c = pos2(row.right() + 20.0, row.center().y);
            let e = ui.interact(Rect::from_center_size(c, vec2(40.0, 40.0)), Id::unique("music-more"), click);
            if e.hovered() { pt.circle_filled(c, 18.0, Color32::from_white_alpha(30)); }
            pt.text(c, Align2::CENTER_CENTER, if open { "\u{E70E}" } else { "\u{E70D}" }, FontId::proportional(12.0), white);
            if e.on_hover_text(if open { "Show less" } else { "Show the next songs" }).clicked() { act("expand:queue".into()); }
        }
        y += MUSIC_ROW;
    }
    // the wave and the time while playing; paused: only look whether something changed
    let next = if a.playing && !look.reduced { 33 } else { 500 };
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(next));
    out
}

fn device_glyph(kind: &str) -> &'static str {
    match kind { "phone" => "\u{E8EA}", "speaker" => "\u{E7F5}", "tv" => "\u{E7F4}", "computer" => "\u{E7F8}", _ => "\u{E772}" }
}

/// A picture (or glyph), a title and a dim line; true = clicked. `place`: what comes next in the
/// same place blends in.
#[allow(clippy::too_many_arguments)]
fn music_row(ui: &mut egui::Ui, r: Rect, id: &str, place: &str, look: &CardLook, icon: Result<TextureId, &str>, title: &str, sub: &str, on: bool, interactive: bool) -> bool {
    let pt = ui.painter().clone();
    let (white, dim) = (Color32::WHITE, Color32::from_white_alpha(180));
    let resp = ui.interact(r, Id::unique(("music-row", id)), if interactive { Sense::click() } else { Sense::hover() });
    if resp.hovered() { pt.rect_filled(r, 14.0, Color32::from_white_alpha(20)); }
    let pic = Rect::from_center_size(pos2(r.left() + 28.0, r.center().y), vec2(36.0, 36.0));
    let secs = blend_s(look.reduced);
    let glyph = icon.err();
    // (a cover that isn't there yet; devices only have a glyph)
    let pics = blend(ui.ctx(), Id::unique(("music-row-pic", place)), icon.ok(), glyph == Some(g::MUSIC) && !look.new, look.snap, secs);
    pictures(&pt, &pics, |pt, t| match t {
        Some(t) => { pt.add(egui::epaint::RectShape::filled(pic, 8.0, white).with_texture(t, FULL_UV)); }
        None => { pt.rect_filled(pic, 8.0, Color32::from_white_alpha(if on { 230 } else { 26 })); pt.text(pic.center(), Align2::CENTER_CENTER, glyph.unwrap_or(g::MUSIC), FontId::proportional(15.0), if on { Color32::from_rgb(0x11, 0x11, 0x11) } else { white }); }
    });
    let (x, w) = (pic.right() + 12.0, r.right() - pic.right() - 20.0);
    let names = blend(ui.ctx(), Id::unique(("music-row-name", place)), (title.to_string(), sub.to_string()), false, look.snap, secs);
    texts(&pt, &names, look.reduced, |pt, (title, sub), _, dx| {
        let x = x + dx;
        let t1 = super::line_trunc(ui.ctx(), title, FontId::proportional(14.0), white, w);
        if sub.is_empty() { pt.galley(pos2(x, r.center().y - t1.size().y / 2.0), t1, white); }
        else {
            let t2 = super::line_trunc(ui.ctx(), sub, FontId::proportional(12.0), dim, w);
            pt.galley(pos2(x, r.center().y - t1.size().y), t1, white);
            pt.galley(pos2(x, r.center().y + 1.0), t2, dim);
        }
    });
    resp.clicked()
}

/// The recorder's buttons in the card, and under them the pen: colours, undo, clear.
/// Returns the action to send.
fn rec_card(ui: &mut egui::Ui, rec: &crate::nowbar::RecInfo, at: egui::Pos2, interactive: bool) -> Option<String> {
    let p = pal();
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let mut out = None;
    let mut x = at.x;
    for b in &rec.buttons {
        let r = Rect::from_min_size(pos2(x, at.y), vec2(48.0, 44.0));
        let resp = ui.interact(r, Id::unique(("rec-card", b.id.as_str())), sense);
        ui.painter().circle_filled(r.center(), 20.0, p.item);
        rec_button(ui.painter(), r, b, resp.hovered(), resp.is_pointer_button_down_on());
        if resp.on_hover_text(&b.label).clicked() { out = Some(b.id.clone()); }
        x += 54.0;
    }
    let Some((colors, sel)) = &rec.pen else { return out };
    let y = at.y + 72.0;
    let mut x = at.x + 20.0;
    for (i, c) in colors.iter().enumerate() {
        let c = Color32::from_rgb(c[0], c[1], c[2]);
        let q = pos2(x, y);
        let resp = ui.interact(Rect::from_center_size(q, vec2(34.0, 40.0)), Id::unique(("rec-pen", i)), sense);
        ui.painter().circle_filled(q, if resp.hovered() { 11.0 } else { 10.0 }, c);
        if i == *sel { ui.painter().circle_stroke(q, 14.0, Stroke::new(2.0, p.text)); }
        if resp.on_hover_text("Draw with this colour").clicked() { out = Some(format!("pen_color:{i}")); }
        x += 34.0;
    }
    x += 2.0;
    for (id, label) in [("pen_undo", "Undo"), ("pen_clear", "Clear")] {
        let r = Rect::from_min_size(pos2(x, y - 18.0), vec2(72.0, 36.0));
        let resp = ui.interact(r, Id::unique(("rec-pen", id)), sense);
        ui.painter().rect_filled(r, 18.0, if resp.hovered() { p.hover } else { p.item });
        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.5), p.text);
        if resp.clicked() { out = Some(id.into()); }
        x = r.right() + 8.0;
    }
    out
}

/// The sign of a running call: a dot with three arcs, `size` wide.
fn signal(pt: &egui::Painter, c: egui::Pos2, size: f32, col: Color32) {
    let u = size / 24.0;
    let at = c + vec2(-7.0, 7.0) * u;
    pt.circle_filled(at, 1.7 * u, col);
    for r in [6.0, 10.5, 15.0] {
        let arc: Vec<_> = (0..=16).map(|i| at + r * u * egui::Vec2::angled(-std::f32::consts::FRAC_PI_2 * i as f32 / 16.0)).collect();
        pt.add(egui::Shape::line(arc, Stroke::new(1.8 * u, col)));
    }
}

/// A Discord call: where it is and since when, hang up at the top right, and a row of wide buttons.
/// A click on the title opens Cosmos Lounge.
fn call_card(ui: &mut egui::Ui, a: &Activity, rec: &crate::nowbar::RecInfo, card: Rect, interactive: bool) -> Option<String> {
    use super::tok;
    let p = pal();
    let pt = ui.painter().clone();
    let sense = if interactive { Sense::click() } else { Sense::hover() };
    let mut out = None;
    // (under it: the rest of the stack)
    let inner = Rect::from_min_size(card.min, vec2(card.width(), CALL_H)).shrink(20.0);
    let tile = Rect::from_min_size(inner.min, vec2(48.0, 48.0));
    let end = rec.buttons.iter().find(|b| b.state == BtnState::End);
    let right = inner.right() - if end.is_some() { 48.0 + 14.0 } else { 0.0 };
    if let Some(open) = rec.buttons.iter().find(|b| b.id == "open") {
        let r = Rect::from_min_max(tile.min, pos2(right, tile.bottom()));
        let resp = ui.interact(r, Id::unique("call-open"), sense);
        if resp.hovered() { pt.rect_filled(r, 16.0, p.line); }
        if resp.on_hover_text(&open.label).clicked() { out = Some(open.id.clone()); }
    }
    pt.rect_filled(tile, 16.0, tok::CALL_BG);
    signal(&pt, tile.center(), 25.0, tok::CALL);
    // title and clock, and the place under them (alone in the middle without one)
    let tx = tile.right() + 14.0;
    let y = tile.center().y - if a.text.is_empty() { 0.0 } else { 11.0 };
    let clock = rec_clock(rec);
    let cw = clock_width(ui.ctx(), &clock);
    let t = super::line_trunc(ui.ctx(), &a.title, FontId::new(17.0, egui::FontFamily::Name("bold".into())), tok::CALL, right - tx - cw - 16.0);
    let cx = tx + t.size().x + 8.0;
    pt.galley(pos2(tx, y - t.size().y / 2.0), t, tok::CALL);
    pt.text(pos2(cx, y + 1.5), Align2::LEFT_CENTER, clock, FontId::proportional(13.0), p.muted);
    if !a.text.is_empty() {
        let g = super::line_trunc(ui.ctx(), &a.text, FontId::proportional(14.0), p.text, right - tx - 8.0);
        pt.galley(pos2(tx, tile.center().y + 11.0 - g.size().y / 2.0), g, p.text);
    }
    if !rec.paused { ui.ctx().request_repaint_after(std::time::Duration::from_millis(rec.next_ms(crate::nowbar::unix_ms()) as u64 + 5)); }
    if let Some(b) = end {
        let r = Rect::from_min_size(pos2(inner.right() - 48.0, inner.top()), vec2(48.0, 48.0));
        let resp = ui.interact(r, Id::unique("call-end"), sense);
        pt.circle_filled(r.center(), if resp.is_pointer_button_down_on() { 22.5 } else { 24.0 }, if resp.hovered() { tok::HANG_UP.lerp_to_gamma(Color32::WHITE, 0.12) } else { tok::HANG_UP });
        pt.text(r.center(), Align2::CENTER_CENTER, &b.icon, FontId::proportional(20.0), Color32::WHITE);
        if resp.on_hover_text(&b.label).clicked() { out = Some(b.id.clone()); }
    }
    let row: Vec<_> = rec.buttons.iter().filter(|b| b.state != BtnState::End && b.id != "open").collect();
    let gap = 10.0;
    let w = (inner.width() - gap * (row.len().max(1) - 1) as f32) / row.len().max(1) as f32;
    for (i, b) in row.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(inner.left() + i as f32 * (w + gap), inner.bottom() - 48.0), vec2(w, 48.0));
        // (by place: the id changes with every click)
        let resp = ui.interact(r, Id::unique(("call-btn", i)), sense);
        let (fill, ink) = match b.state { BtnState::On => (Color32::WHITE, tok::BG), BtnState::Muted => (tok::MUTED_BG, Color32::WHITE), _ => (tok::CALL_BTN, Color32::WHITE) };
        let fill = if resp.hovered() { fill.lerp_to_gamma(if b.state == BtnState::On { tok::BG } else { Color32::WHITE }, 0.1) } else { fill };
        pt.rect_filled(if resp.is_pointer_button_down_on() { r.shrink(1.5) } else { r }, 24.0, fill);
        pt.text(r.center(), Align2::CENTER_CENTER, &b.icon, FontId::proportional(20.0), ink);
        if matches!(b.state, BtnState::Muted | BtnState::Off) {
            let d = vec2(9.0, 9.0);
            pt.line_segment([r.center() - d, r.center() + d], Stroke::new(5.0, fill));
            pt.line_segment([r.center() - d, r.center() + d], Stroke::new(1.8, ink));
        }
        if resp.on_hover_text(&b.label).clicked() { out = Some(b.id.clone()); }
    }
    out
}

/// Behind a song: its blurred, darkened cover, or without one a grey gradient over the blur.
fn card_bg(painter: &egui::Painter, shape: Rect, rad: f32, cover: Option<TextureId>) {
    if let Some(bgt) = cover {
        // the 28 px blurred cover, stretched (bilinear) and cropped to the card's aspect
        let aspect = shape.width() / shape.height().max(1.0);
        let uv = if aspect > 1.0 { let h = 1.0 / aspect; Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0)) } else { FULL_UV };
        painter.add(egui::epaint::RectShape::filled(shape, rad, Color32::from_gray(185)).with_texture(bgt, uv));
        return;
    }
    let [r, g, b] = crate::art::NEUTRAL;
    let c = Color32::from_rgb(r, g, b);
    let (top, bot) = (c.gamma_multiply(0.55), c.lerp_to_gamma(Color32::BLACK, 0.5).gamma_multiply(0.55));
    // a plain gradient quad clipped to the rounded card: draw it inset by the radius vertically
    // and fill the rounded ends with the matching solid colours
    let inner = Rect::from_min_max(pos2(shape.left(), shape.top() + rad), pos2(shape.right(), shape.bottom() - rad));
    if inner.height() <= 0.0 { painter.rect_filled(shape, rad, top); return; }
    let mut mesh = egui::Mesh::default();
    for (q, col) in [(inner.left_top(), top), (inner.right_top(), top), (inner.right_bottom(), bot), (inner.left_bottom(), bot)] { mesh.colored_vertex(q, col); }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(egui::epaint::RectShape::filled(Rect::from_min_max(shape.min, pos2(shape.right(), inner.top())), egui::CornerRadius { nw: rad as u8, ne: rad as u8, sw: 0, se: 0 }, top));
    painter.add(egui::Shape::mesh(mesh));
    painter.add(egui::epaint::RectShape::filled(Rect::from_min_max(pos2(shape.left(), inner.bottom()), shape.max), egui::CornerRadius { nw: 0, ne: 0, sw: rad as u8, se: rad as u8 }, bot));
}

/// What the card showed in the last frame.
#[derive(Clone)]
struct Shown { acts: Vec<Activity>, sel: usize, look: CardLook, pass: u64 }

/// An item of the stack was chosen: its bubble rises from its row and becomes the card.
#[derive(Clone)]
struct Rise { key: String, row: usize, from: f32, since: f64, old: std::sync::Arc<Shown> }
const RISE_S: f64 = 0.42;

fn item_key(a: &Activity) -> String { format!("{:?}{}", a.source, a.media.as_ref().map_or(&a.id, |m| &m.key)) }

/// Which item of the old stack is the card now, and its row's upper edge above the card's lower one.
fn risen_from(keys: &[String], sel: usize, key: &str) -> Option<(usize, f32)> {
    if keys.get(sel).is_none_or(|k| k == key) { return None; }
    let mut rows = keys.iter().enumerate().filter(|(i, _)| *i != sel);
    let (at, row) = rows.clone().enumerate().find(|(_, r)| r.1 == key).map(|(at, r)| (at, r.0))?;
    Some((row, 8.0 + (rows.by_ref().count() - at) as f32 * ROW))
}

/// The change to an item of the stack, if one is running.
fn rising(ctx: &egui::Context, acts: &[Activity], sel: usize, look: &CardLook, quiet: bool) -> Option<(Rise, f32)> {
    let (last_id, rise_id) = (Id::unique("card-shown"), Id::unique("card-rise"));
    let (now, pass, key) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr(), item_key(&acts[sel]));
    if let Some(old) = ctx.data(|d| d.get_temp::<std::sync::Arc<Shown>>(last_id)).filter(|o| !quiet && pass <= o.pass + 1)
        && let Some((row, from)) = risen_from(&old.acts.iter().map(item_key).collect::<Vec<_>>(), old.sel, &key) {
        ctx.data_mut(|d| d.insert_temp(rise_id, Rise { key: key.clone(), row, from, since: now, old }));
    }
    ctx.data_mut(|d| d.insert_temp(last_id, std::sync::Arc::new(Shown { acts: acts.to_vec(), sel, look: look.clone(), pass })));
    let r = ctx.data(|d| d.get_temp::<Rise>(rise_id))?;
    let t = ((now - r.since) / RISE_S) as f32;
    if quiet || t >= 1.0 || r.key != key { ctx.data_mut(|d| d.remove::<Rise>(rise_id)); return None; }
    ctx.request_repaint();
    Some((r, crate::surface::motion::decelerate(t)))
}

/// One frame of it: the bubble's lower edge stays, its upper edge rises and takes the new content
/// along, over the old card.
fn rise(ui: &mut egui::Ui, acts: &[Activity], sel: usize, shape: Rect, rad: f32, look: &CardLook, r: &Rise, e: f32) {
    let row = Rect::from_min_size(pos2(shape.left() + 10.0, shape.bottom() - r.from), vec2(shape.width() - 20.0, 44.0));
    let g = lerp_rect(row, shape, e);
    let grad = egui::lerp(14.0..=rad, e);
    let above = Rect::from_min_max(shape.min, pos2(shape.right(), g.top().max(shape.top())));
    let window = ui.clip_rect();
    let mut part = |clip: Rect, a: f32| {
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(shape));
        c.set_clip_rect(clip.intersect(window));
        c.multiply_opacity(a);
        c
    };
    // what was there, as far as the bubble hasn't covered it
    let mut u = part(above, 1.0);
    if r.old.acts[r.old.sel].media.is_some() { card_bg(u.painter(), shape, rad, r.old.look.bg); }
    u.multiply_opacity(1.0 - 0.6 * e);
    let old = &r.old;
    // (its height is its own while the card's changes: it hangs at the upper edge)
    card_item(&mut u, &old.acts, old.sel, shape, &CardLook { new: false, snap: true, ..old.look.clone() }, false);
    // the bubble
    let u = part(window, 1.0);
    if acts[sel].media.is_some() { card_bg(&faded(u.painter(), (e * 2.5).min(1.0)), g, grad, look.bg); }
    u.painter().rect_filled(g, grad, Color32::from_white_alpha((20.0 * (1.0 - e)) as u8));
    // its row's text goes, the card's content comes
    let gone = 1.0 - e / 0.45;
    if gone > 0.0 { stack_row(&part(g, gone), Rect::from_min_size(g.min, vec2(g.width(), 44.0)), &old.acts[r.row], old.acts[old.sel].media.is_some()); }
    let come = ((e - 0.3) / 0.6).clamp(0.0, 1.0);
    if come > 0.0 { card_item(&mut part(g, come), acts, sel, shape.translate(vec2(0.0, g.top() - shape.top())), &CardLook { new: true, snap: true, ..look.clone() }, false); }
}

/// An item in the stack: icon, title, text.
fn stack_row(ui: &egui::Ui, row: Rect, o: &Activity, on_media: bool) {
    let p = pal();
    let pt = ui.painter();
    pt.circle_filled(pos2(row.left() + 22.0, row.center().y), 12.0, accent(o));
    pt.text(pos2(row.left() + 22.0, row.center().y), Align2::CENTER_CENTER, &o.icon, FontId::proportional(11.0), on_accent(o));
    let lx = row.left() + 44.0;
    let cp = pt.with_clip_rect(Rect::from_min_max(pos2(lx, row.top()), pos2(row.right() - 16.0, row.bottom())).intersect(pt.clip_rect()));
    let (title, text) = if on_media { (Color32::WHITE, Color32::from_white_alpha(180)) } else { (p.text, p.muted) };
    super::title_artist(&cp, ui.ctx(), pos2(lx, row.center().y), row.right() - 16.0 - lx, &o.title, &o.text, 13.0, title, text);
}

/// The expanded card (window = card + the pill area + shadow margins).
pub fn card(ui: &mut egui::Ui, acts: &[Activity], sel: usize, m: Morph, look: &CardLook) -> Option<CardAct> {
    let Some(a) = acts.get(sel) else { return None };
    let ctx = ui.ctx().clone();
    let look = &CardLook { new: switched(&ctx, Id::unique("card-item"), a), layout: layout_of(a), ..look.clone() };
    let shape = if m.fade_only { m.to } else { lerp_rect(m.from, m.to, m.e) };
    let rad = if m.fade_only { 28.0 } else { egui::lerp(m.from.height() / 2.0..=28.0, m.e) };
    let painter = ui.painter().clone();
    if m.fade_only { ui.multiply_opacity(m.e.max(0.02)); }
    let interactive = m.e >= 0.99;
    let mut out = None;
    // a click on the window outside the card (e.g. on the pill again) closes it
    let bg = ui.interact(ui.max_rect(), Id::unique("now-bg"), Sense::click());
    if bg.clicked() && interactive && !bg.interact_pointer_pos().is_some_and(|q| shape.contains(q)) { out = Some(CardAct::Close); }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) { out = Some(CardAct::Close); }

    // background: always the panels' glass (live blur + tint, or the solid card), then for music
    // the blurred, darkened cover over it
    let media = a.media.as_ref();
    super::glass(&painter, shape, rad, super::Level::Panel);
    if let Some((r, e)) = rising(&ctx, acts, sel, look, !interactive || look.reduced) {
        rise(ui, acts, sel, shape, rad, look, &r, e);
        return out;
    }
    // (outer None: not music, only the glass)
    let bg = media.map(|_| look.bg);
    let l = blend(&ctx, Id::unique("card-bg"), bg, bg == Some(None) && !look.new, look.snap, blend_s(look.reduced));
    pictures(&painter, &l, |p, t| if let Some(t) = t { card_bg(p, shape, rad, t) });
    // content fades in after 60 % of the morph
    let ca = if m.fade_only { 1.0 } else { ((m.e - 0.6) / 0.4).clamp(0.0, 1.0) };
    if ca <= 0.0 { return out; }
    let mut cui = ui.new_child(egui::UiBuilder::new().max_rect(shape));
    cui.multiply_opacity(ca);
    cui.set_clip_rect(shape.intersect(ui.clip_rect())); // (while the card grows its lists are longer)
    let was = |k: &str| Id::unique(("card-was", k));
    ctx.data_mut(|d| d.insert_temp(was(&look.layout), std::sync::Arc::new((acts.to_vec(), sel, look.clone()))));
    let items = blend(&ctx, Id::unique("card-layout"), look.layout.clone(), false, look.snap, blend_s(look.reduced));
    let full = cui.painter().opacity().max(0.001);
    texts(&cui.painter().clone(), &items, look.reduced, |pt, k, newest, dx| {
        let mut ui = cui.new_child(egui::UiBuilder::new().max_rect(shape));
        ui.multiply_opacity(pt.opacity() / full);
        let at = m.to.translate(vec2(dx, 0.0));
        if newest { if let Some(act) = card_item(&mut ui, acts, sel, at, look, interactive) { out = Some(act); } }
        else if let Some(o) = ctx.data(|d| d.get_temp::<std::sync::Arc<(Vec<Activity>, usize, CardLook)>>(was(k))) {
            card_item(&mut ui, &o.0, o.1, at, &CardLook { new: false, snap: false, ..o.2.clone() }, false);
        }
    });
    out
}

/// What an item shows in the card, and the rest of the stack under it.
fn card_item(ui: &mut egui::Ui, acts: &[Activity], sel: usize, card: Rect, look: &CardLook, interactive: bool) -> Option<CardAct> {
    let p = pal();
    let a = acts.get(sel)?;
    let media = a.media.as_ref();
    let mut out = None;
    let pt = ui.painter().clone();
    let white = Color32::WHITE;
    let dim = Color32::from_white_alpha(180);
    // ✕ (hide this activity); not for a recording or a working Cosmos AI, whose only controls these are
    if a.rec.is_none() && !a.stoppable() {
    let xr = ui.interact(Rect::from_center_size(pos2(card.right() - 26.0, card.top() + 24.0), vec2(32.0, 32.0)), Id::unique("now-x"), if interactive { Sense::click() } else { Sense::hover() });
    if xr.hovered() { pt.circle_filled(xr.rect.center(), 15.0, Color32::from_white_alpha(30)); }
    pt.text(xr.rect.center(), Align2::CENTER_CENTER, super::ic::CLOSE, FontId::proportional(10.0), dim);
    if xr.clicked() { out = Some(CardAct::Dismiss(sel)); }
    }

    let stack_top;
    if let Some((md, mi)) = media.and_then(|m| Some((m, m.music.as_ref()?))) {
        if let Some(act) = music_card(ui, a, md, mi, look, card, interactive) { out = Some(match act { MusicAct::Do(c) => CardAct::Action(sel, c), MusicAct::Seek(ms) => CardAct::Seek(sel, ms) }); }
        stack_top = card.top() + music_h(mi, look.expand);
    } else if let Some(md) = media {
        // source line: player icon + "This PC · Spotify" / "Phone · Spotify"
        let top = card.top() + 24.0;
        let mut x = card.left() + 22.0;
        if let Some(i) = look.icon {
            pt.add(egui::epaint::RectShape::filled(Rect::from_center_size(pos2(x + 8.0, top), vec2(16.0, 16.0)), 4.0, white).with_texture(i, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))));
            x += 24.0;
        }
        let place = if md.phone { "Phone" } else { "This PC" };
        let src = if md.app_name.is_empty() { place.to_string() } else { format!("{place} · {}", md.app_name) };
        let g = super::line_trunc(ui.ctx(), &src, FontId::proportional(12.5), dim, card.right() - 60.0 - x);
        pt.galley(pos2(x, top - g.size().y / 2.0), g, dim);
        // cover thumbnail + title / artist
        let row = card.top() + 48.0;
        let th = Rect::from_min_size(pos2(card.left() + 22.0, row), vec2(56.0, 56.0));
        cover_tile(ui, th, 12.0, true, look);
        let tx = th.right() + 14.0;
        let tw = card.right() - tx - 22.0;
        song_lines(ui, a, [pos2(tx, row + 6.0), pos2(tx, row + 30.0)], [16.0, 13.5], tw, look);
        // progress: waves up to the knob (moving while playing, flat when paused), then a
        // line. Hidden while the player doesn't tell the position (no stuck dot at 0).
        let py = card.top() + 128.0;
        let (x0, x1) = (card.left() + 22.0, card.right() - 22.0);
        let pos = md.position(a.playing);
        let (part, known) = glide(ui.ctx(), Id::unique("now-part"), &a.title, (md.dur_ms > 0).then(|| pos as f32 / md.dur_ms.max(1) as f32), false, look);
        if known { wave_line(ui, x0, x1, py, x0 + (x1 - x0) * part, a.playing, look); }
        let seek = ui.interact(Rect::from_min_max(pos2(x0, py - 14.0), pos2(x1, py + 14.0)), Id::unique("now-seek"), if interactive && md.caps.seek && md.dur_ms > 0 { Sense::click_and_drag() } else { Sense::hover() });
        if (seek.clicked() || seek.drag_stopped()) && let Some(q) = seek.interact_pointer_pos() {
            out = Some(CardAct::Seek(sel, (((q.x - x0) / (x1 - x0)).clamp(0.0, 1.0) * md.dur_ms as f32) as i64));
        }
        if md.dur_ms > 0 {
            pt.text(pos2(x0, py + 18.0), Align2::LEFT_CENTER, fmt_time(pos), FontId::proportional(12.0), dim);
            pt.text(pos2(x1, py + 18.0), Align2::RIGHT_CENTER, fmt_time(md.dur_ms), FontId::proportional(12.0), dim);
        }
        // the buttons: [heart / phone action] [shuffle] prev play next [repeat] [phone action]
        let mut btns: Vec<(String, &str, bool, bool)> = Vec::new(); // (action id, glyph, big, on)
        // (Spotify tells a moment later whether the new song is liked; the buttons don't jump)
        let liked = blend(ui.ctx(), Id::unique(("card-liked", &look.layout)), look.liked, look.liked.is_none() && !look.new, look.snap, 0.0).last().and_then(|l| l.0);
        if let Some(l) = liked { btns.push(("like".into(), if l { g::HEART_FILL } else { g::HEART }, false, l)); }
        else if let Some((id, title)) = md.custom.first() { btns.push((format!("custom:{id}"), custom_glyph(title), false, false)); }
        if md.caps.shuffle { btns.push(("shuffle".into(), g::SHUFFLE, false, md.shuffle == Some(true))); }
        if md.caps.prev || md.phone { btns.push(("prev".into(), g::PREV, false, false)); }
        btns.push(("toggle".into(), if a.playing { g::PAUSE } else { g::PLAY }, true, false));
        if md.caps.next || md.phone { btns.push(("next".into(), g::NEXT, false, false)); }
        if md.caps.repeat { btns.push(("repeat".into(), if md.repeat == Some(1) { g::REPEAT_ONE } else { g::REPEAT_ALL }, false, md.repeat.is_some_and(|r| r > 0))); }
        if let Some((id, title)) = md.custom.get(if liked.is_some() { 0 } else { 1 }) { btns.push((format!("custom:{id}"), custom_glyph(title), false, false)); }
        let by = card.top() + if known { 176.0 } else { 148.0 };
        let gap = 56.0;
        let total = (btns.len() as f32 - 1.0) * gap;
        let mut bx = card.center().x - total / 2.0;
        for (id, glyph, big, on) in &btns {
            let tip = md.custom.iter().find(|c| format!("custom:{}", c.0) == *id).map(|c| c.1.clone());
            if round_button(ui, pos2(bx, by), glyph, *big, *on, Id::unique(("now-btn", id.as_str())), interactive) { out = Some(CardAct::Action(sel, id.clone())); }
            if let Some(t) = tip { let _ = ui.interact(Rect::from_center_size(pos2(bx, by), vec2(40.0, 40.0)), Id::unique(("now-tip", id.as_str())), Sense::hover()).on_hover_text(t); }
            bx += gap;
        }
        // the wave moves: ~30 fps while playing and open (only while the card is visible)
        if a.playing && !look.reduced { ui.ctx().request_repaint_after(std::time::Duration::from_millis(33)); }
        else if a.playing { ui.ctx().request_repaint_after(std::time::Duration::from_millis(1000)); } // the time
        stack_top = card.top() + MEDIA_H;
    } else if let Some(l) = &a.load {
        if let Some(act) = load_card(ui, l, look, card, interactive) { out = Some(CardAct::Action(sel, act)); }
        stack_top = card.top() + load_h(&l.load);
    } else if let Some(rec) = a.rec.as_ref().filter(|r| r.call) {
        if let Some(act) = call_card(ui, a, rec, card, interactive) { out = Some(CardAct::Action(sel, act)); }
        stack_top = card.top() + CALL_H;
    } else {
        let ac = accent(a);
        let top = card.top() + 18.0;
        pt.circle_filled(pos2(card.left() + 40.0, top + 22.0), 22.0, ac);
        pt.text(pos2(card.left() + 40.0, top + 22.0), Align2::CENTER_CENTER, &a.icon, FontId::proportional(18.0), on_accent(a));
        let tw = card.right() - 60.0 - (card.left() + 76.0);
        let t1 = super::line_trunc(ui.ctx(), &a.title, FontId::new(15.0, egui::FontFamily::Name("bold".into())), p.text, tw);
        pt.galley(pos2(card.left() + 76.0, top + 12.0 - t1.size().y / 2.0), t1, p.text);
        // a recorder's own clock runs on here; its text is only the quality
        let text = match &a.rec {
            Some(r) => {
                if !r.paused { ui.ctx().request_repaint_after(std::time::Duration::from_millis(r.next_ms(crate::nowbar::unix_ms()) as u64 + 5)); }
                if a.text.is_empty() { rec_clock(r) } else { format!("{} · {}", rec_clock(r), a.text) }
            }
            None => a.text.clone(),
        };
        let t2 = super::line_trunc(ui.ctx(), &text, FontId::proportional(13.0), p.muted, tw + 40.0);
        pt.galley(pos2(card.left() + 76.0, top + 33.0 - t2.size().y / 2.0), t2, p.muted);
        progress_bar(ui.ctx(), &pt, "card", a, Rect::from_min_max(pos2(card.left() + 20.0, top + 58.0), pos2(card.right() - 20.0, top + 63.0)), look.reduced, 30.0);
        // action buttons: pills, the first one in the accent colour
        let mut bx = card.left() + 20.0;
        let by = top + 78.0;
        if let Some(rec) = &a.rec
            && let Some(act) = rec_card(ui, rec, pos2(bx, by), interactive) { out = Some(CardAct::Action(sel, act)); }
        for (i, (id, label)) in a.actions.iter().enumerate().filter(|_| a.rec.is_none()) {
            let w = ui.ctx().fonts_mut(|f| f.layout_no_wrap(label.clone(), FontId::proportional(14.0), p.text).size().x) + 36.0;
            let br = Rect::from_min_size(pos2(bx, by), vec2(w.max(64.0), 44.0));
            let r = ui.interact(br, Id::unique(("now-act", i)), if interactive { Sense::click() } else { Sense::hover() });
            let (fill, col) = if i == 0 { (ac, on_accent(a)) } else { (if r.hovered() { p.hover } else { p.item }, p.text) };
            pt.rect_filled(br, 22.0, fill);
            pt.text(br.center(), Align2::CENTER_CENTER, label, FontId::proportional(14.0), col);
            if r.clicked() { out = Some(CardAct::Action(sel, id.clone())); }
            bx = br.right() + 8.0;
        }
        stack_top = card.top() + plain_h(Some(a));
    }
    // the rest of the stack, under a thin divider
    let mut y = stack_top;
    if acts.len() > 1 { pt.hline((card.left() + 20.0)..=(card.right() - 20.0), y - 2.0, Stroke::new(1.0, Color32::from_white_alpha(28))); }
    for (i, o) in acts.iter().enumerate().filter(|(i, _)| *i != sel) {
        let row = Rect::from_min_size(pos2(card.left() + 10.0, y), vec2(card.width() - 20.0, 44.0));
        let r = ui.interact(row, Id::unique(("now-row", i)), if interactive { Sense::click() } else { Sense::hover() });
        if r.hovered() { pt.rect_filled(row, 14.0, Color32::from_white_alpha(20)); }
        stack_row(ui, row, o, media.is_some());
        if r.clicked() { out = Some(CardAct::Select(i)); }
        y += ROW;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{WAVES, wave_height};

    #[test]
    fn waves_stay_on_the_line_and_loop() {
        for v in &WAVES {
            for w in [3.0, 60.0, 348.0] {
                assert!(wave_height(v, 0.0, w, 0.3) < 0.01 && wave_height(v, w, w, 0.3) < 0.01);
                for x in 0..=w as usize {
                    let h = wave_height(v, x as f32, w, 0.4);
                    assert!((0.0..=v.h).contains(&h));
                    assert!((wave_height(v, x as f32, w, 0.0) - wave_height(v, x as f32, w, 1.0)).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn a_bubble_rises_from_its_own_row() {
        let k: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        // three items: two rows of 48 and 8 below; "c" is the lower one
        assert_eq!(super::risen_from(&k, 0, "b"), Some((1, 104.0)));
        assert_eq!(super::risen_from(&k, 0, "c"), Some((2, 56.0)));
        assert_eq!(super::risen_from(&k, 1, "a"), Some((0, 104.0)));
        // the same item, or one that wasn't in the stack
        assert_eq!((super::risen_from(&k, 1, "b"), super::risen_from(&k, 1, "x")), (None, None));
    }

    #[test]
    fn songs_blend_and_wait_for_the_cover() {
        let ctx = egui::Context::default();
        let run = |time: f64, val: Option<u8>| {
            let mut out = Vec::new();
            let mut full = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| out = super::blend(ui.ctx(), egui::Id::unique("t"), val, val.is_none(), false, 0.5));
            full.textures_delta.clear(); // (nothing is drawn here)
            out
        };
        assert_eq!(run(0.0, Some(1)), [(Some(1), 1.0)]);
        // the next song's cover isn't there yet: the last one stays
        assert_eq!(run(1.0, None), [(Some(1), 1.0)]);
        assert_eq!(run(1.5, None), [(Some(1), 1.0)]);
        // then one blends straight into the other
        assert_eq!(run(1.6, Some(2)), [(Some(1), 1.0), (Some(2), 0.0)]);
        assert!((run(1.85, Some(2))[1].1 - 0.5).abs() < 0.01);
        assert_eq!(run(2.2, Some(2)), [(Some(2), 1.0)]);
        // a song without a cover: after a moment it is believed
        run(3.0, None);
        assert_eq!(run(4.3, None).last().unwrap().0, None);
    }

    #[test]
    fn the_moving_bar_stays_inside() {
        for i in 0..200 { let (a, b) = super::busy_span(i as f64 * 0.017); assert!((0.0..=1.0).contains(&a) && (0.0..=1.0).contains(&b) && b >= a - 1e-4 && b - a <= 0.351); }
    }

    #[test]
    fn marquee_pauses_at_both_ends() {
        let (o, w) = super::marquee(0.0, 60.0);
        assert_eq!(o, 0.0);
        assert!(w > 1.4);
        let (o, _) = super::marquee(1.5 + 1.0, 60.0);
        assert!((o - 30.0).abs() < 0.01);
        let (o, w) = super::marquee(1.5 + 2.0 + 0.5, 60.0);
        assert_eq!(o, 60.0);
        assert!((w - 1.0).abs() < 0.01);
    }
}
