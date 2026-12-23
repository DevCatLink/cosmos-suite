//! Weather and clock in one, like the widget on a Galaxy phone's home screen: white text and a flat
//! white weather symbol straight on the wallpaper, without a card behind them.
//!
//! All measures are in the units of the phone's widget (853 x 420), scaled to the size it has here.

use egui::{Color32, FontId, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme;
use crate::widgets::{Action, clock, weather};

const SIZE: Vec2 = vec2(853.0, 420.0);
const BIG: f32 = 125.0;
const SMALL: f32 = 42.0;
const WHITE: Color32 = Color32::WHITE;

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &super::Data, out: &mut Vec<Action>) {
    let u = (r.width() / SIZE.x).min(r.height() / SIZE.y);
    let p = ui.painter().clone();
    let german = clock::is_german();
    let (big, small) = (theme::font_semibold(BIG * u), theme::font(SMALL * u));

    // bottom right: date and time
    let st = clock::now();
    // (some Windows versions write the German weekday with its dot, some without)
    let date = if german { clock::date_with(&st, "ddd'.', d. MMMM").replacen("..", ".", 1) } else { clock::date_with(&st, "ddd, d MMMM") };
    line(&p, &date, &small, WHITE, r.right(), Side::Right, r.bottom() - 148.0 * u, f32::INFINITY);
    let time = clock::time_with(&st, if clock::is_24h() { "HH:mm" } else { "h:mm" });
    let base = r.bottom() - 8.0 * u;
    if let Some((h, m)) = time.split_once(':') {
        // the colon stands at half the height of the digits
        let x = line(&p, m, &big, WHITE, r.right(), Side::Right, base, f32::INFINITY).left() - 12.0 * u;
        let x = line(&p, ":", &big, WHITE, x, Side::Right, base - 12.0 * u, f32::INFINITY).left() - 12.0 * u;
        line(&p, h, &big, WHITE, x, Side::Right, base, f32::INFINITY);
    } else {
        line(&p, &time, &big, WHITE, r.right(), Side::Right, base, f32::INFINITY);
    }

    let text_w = 440.0 * u;
    let Some(wd) = &d.weather.data else {
        let msg = d.weather.error.as_deref().unwrap_or(if d.weather.loading { "Loading weather…" } else { "Choose your city in Settings" });
        sentence(&p, msg, &small, r.left(), base, text_w, u);
        if ui.interact(Rect::from_min_max(r.left_top(), pos2(r.left() + text_w, r.bottom())), ui.scope_id().with("wx"), Sense::click()).clicked() {
            out.push(Action::Settings(Some(w.id)));
        }
        return;
    };
    // top left: temperature and place
    line(&p, &format!("{}°", wd.temp.round() as i32), &big, WHITE, r.left(), Side::Left, r.top() + 112.0 * u, f32::INFINITY);
    let soft = Color32::from_white_alpha(205);
    let base2 = r.top() + 185.0 * u;
    pin(&p, pos2(r.left() + 20.0 * u, base2 - 17.0 * u), u, soft);
    line(&p, &wd.place, &small, soft, r.left() + 44.0 * u, Side::Left, base2, 560.0 * u);
    // top right: the symbol
    let c = pos2(r.right() - 107.0 * u, r.top() + 75.0 * u);
    symbol(ui, w.id, c, u, wd.code, wd.is_day);
    sentence(&p, &today(wd, german), &small, r.left(), base, text_w, u);

    let top = Rect::from_min_max(r.left_top(), pos2(r.right(), r.top() + 200.0 * u));
    let left = Rect::from_min_max(top.left_bottom(), pos2(r.left() + text_w, r.bottom()));
    for (i, area) in [top, left].into_iter().enumerate() {
        let resp = ui.interact(area, ui.scope_id().with(("wx", i)), Sense::click());
        if resp.clicked() { out.push(Action::RefreshWeather); }
        resp.on_hover_text(weather::details(wd, d.metered));
    }
}

/// The sentence under the weather: rain or snow first, else today against yesterday.
fn today(d: &weather::Data, german: bool) -> String {
    let Some(t) = d.days.first() else { return if german { String::new() } else { weather::describe(d.code).into() } };
    let (en, de) = match (t.code, d.yesterday_hi.map(|y| t.hi - y)) {
        (95..=99, _) => ("Thunderstorms expected today", "Heute werden Gewitter erwartet"),
        (71..=77 | 85 | 86, _) => ("Snow expected today", "Heute wird Schnee erwartet"),
        (51..=67 | 80..=82, _) => ("Rain expected today", "Heute wird Regen erwartet"),
        (_, Some(x)) if x <= -1.0 => ("Colder today than yesterday", "Heute wird es kälter als gestern"),
        (_, Some(x)) if x >= 1.0 => ("Warmer today than yesterday", "Heute wird es wärmer als gestern"),
        (_, Some(_)) => ("About as warm today as yesterday", "Heute wird es so warm wie gestern"),
        (_, None) => return format!("{} {:.0}° / {:.0}°", if german { "Heute" } else { "Today" }, t.hi, t.lo),
    };
    if german { de } else { en }.into()
}

#[derive(Clone, Copy, PartialEq)]
enum Side { Left, Right }

/// One line of text whose visible edge (not the glyph's empty margin) is at `x`, standing on `base`.
#[allow(clippy::too_many_arguments)]
fn line(p: &Painter, text: &str, font: &FontId, color: Color32, x: f32, side: Side, base: f32, max_w: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font.clone(), color);
    job.wrap = egui::text::TextWrapping { max_width: max_w, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let g = p.layout_job(job);
    let Some(gl) = g.rows.first().and_then(|r| r.glyphs.first()) else { return Rect::from_min_size(pos2(x, base), Vec2::ZERO) };
    let ink = g.mesh_bounds;
    let pos = pos2(if side == Side::Left { x - ink.left() } else { x - ink.right() }, base - g.rows[0].pos.y - gl.pos.y);
    paint(p, pos, g);
    ink.translate(pos.to_vec2())
}

/// Up to two lines, the last one standing on `base`.
fn sentence(p: &Painter, text: &str, font: &FontId, x: f32, base: f32, max_w: f32, u: f32) {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font.clone(), WHITE, max_w);
    for s in &mut job.sections { s.format.line_height = Some(53.0 * u); }
    job.wrap.max_rows = 2;
    job.wrap.overflow_character = Some('…');
    let g = p.layout_job(job);
    let Some((row, gl)) = g.rows.last().and_then(|r| Some((r.pos.y, r.glyphs.first()?.pos.y))) else { return };
    let pos = pos2(x - g.mesh_bounds.left(), base - row - gl);
    paint(p, pos, g);
}

/// White text with a faint shadow, so that it can be read on a light wallpaper too.
fn paint(p: &Painter, pos: Pos2, g: std::sync::Arc<egui::Galley>) {
    p.galley_with_override_text_color(pos + vec2(0.0, 1.0), g.clone(), Color32::from_black_alpha(70));
    p.galley(pos, g, WHITE);
}

/// The outlined map pin before the place (32 x 38 units).
fn pin(p: &Painter, c: Pos2, u: f32, col: Color32) {
    let head = c + vec2(0.0, -3.0 * u);
    let mut pts: Vec<Pos2> = (0..=24).map(|i| {
        let a = (150.0 + i as f32 * 10.0).to_radians();
        head + vec2(a.cos(), a.sin()) * 13.0 * u
    }).collect();
    pts.push(c + vec2(0.0, 17.0 * u));
    p.add(Shape::closed_line(pts, Stroke::new(3.0 * u, col)));
    p.circle_stroke(head, 5.0 * u, Stroke::new(3.0 * u, col));
}

// ---------------------------------------------------------------- the weather symbol

/// Half the size of the picture a symbol is drawn into.
const HALF: Vec2 = vec2(96.0, 86.0);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sym { Clear, Partly, Cloud, Fog, Drizzle, Rain, Snow, Thunder }

fn sym_of(code: u8) -> Sym {
    match code {
        0 => Sym::Clear, 1 | 2 => Sym::Partly, 45 | 48 => Sym::Fog, 51..=57 => Sym::Drizzle, 61..=67 | 80..=82 => Sym::Rain,
        71..=77 | 85 | 86 => Sym::Snow, 95..=99 => Sym::Thunder, _ => Sym::Cloud,
    }
}

type Key = (Sym, bool, [usize; 2]);

/// The symbol is one picture, made once per size: shapes cut out of each other (the moon, the gap
/// between sun and cloud) can't be painted over a transparent window.
fn symbol(ui: &Ui, id: u32, c: Pos2, u: f32, code: u8, day: bool) {
    let ppp = ui.ctx().pixels_per_point();
    let px = [(HALF.x * 2.0 * u * ppp).round().clamp(1.0, 1024.0) as usize, (HALF.y * 2.0 * u * ppp).round().clamp(1.0, 1024.0) as usize];
    let key: Key = (sym_of(code), day, px);
    let mem = egui::Id::unique(("weather-symbol", id));
    let tex = match ui.ctx().data(|m| m.get_temp::<(Key, egui::TextureHandle)>(mem)) {
        Some((k, t)) if k == key => t,
        _ => {
            let t = ui.ctx().load_texture("weather-symbol", picture(key.0, day, px), egui::TextureOptions::LINEAR);
            ui.ctx().data_mut(|m| m.insert_temp(mem, (key, t.clone())));
            t
        }
    };
    // on whole pixels, or it gets blurred
    let size = vec2(px[0] as f32, px[1] as f32) / ppp;
    let min = c - size / 2.0;
    let r = Rect::from_min_size(pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp), size);
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    ui.painter().image(tex.id(), r.translate(vec2(0.0, 1.0)), uv, Color32::from_black_alpha(70));
    ui.painter().image(tex.id(), r, uv, WHITE);
}

fn picture(s: Sym, day: bool, px: [usize; 2]) -> egui::ColorImage {
    let k = px[0] as f32 / (HALF.x * 2.0);
    let pixels = (0..px[0] * px[1]).map(|i| {
        let q = vec2((i % px[0]) as f32 + 0.5, (i / px[0]) as f32 + 0.5) / k - HALF;
        Color32::from_white_alpha(((0.5 - distance(s, day, q) * k).clamp(0.0, 1.0) * 255.0).round() as u8)
    }).collect();
    egui::ColorImage::new(px, pixels)
}

/// Signed distance from `q` to the symbol's edge (negative inside).
fn distance(s: Sym, day: bool, q: Vec2) -> f32 {
    let circle = |c: Vec2, r: f32| (q - c).length() - r;
    let bar = |a: Vec2, b: Vec2, r: f32| {
        let ab = b - a;
        let t = ((q - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
        (q - a - ab * t).length() - r
    };
    // flat-bottomed cloud: a big, a small left and a wide right lobe
    let cloud = |at: Vec2| {
        let q = q - at;
        let lobe = |x: f32, y: f32, r: f32| (q - vec2(x, y)).length() - r;
        let base = (-64.0 - q.x).max(q.x - 44.0).max(-11.0 - q.y);
        let body = lobe(-9.0, -20.0, 53.0).min(lobe(-64.0, -11.0, 19.0)).min(lobe(44.0, 7.0, 39.0)).min(base);
        // cut off at the bottom, with a slightly rounded corner on the right (the left lobe is round already)
        if q.x < 0.0 { return body.max(q.y - 7.0); }
        let c = vec2(body, q.y - 7.0) + Vec2::splat(6.0);
        c.x.max(c.y).min(0.0) + c.max(Vec2::ZERO).length() - 6.0
    };
    let star = |c: Vec2, r: f32| if day {
        (0..8).map(|i| {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            let d = vec2(a.cos(), a.sin());
            bar(c + d * r * 1.5, c + d * r * 1.85, r * 0.17)
        }).fold(circle(c, r), f32::min)
    } else {
        circle(c, r * 1.5).max(-circle(c + vec2(r * 0.75, -r * 0.6), r * 1.25))
    };
    let mid = vec2(0.0, 33.0);
    let top = Vec2::ZERO;
    match s {
        Sym::Clear => star(Vec2::ZERO, 38.0),
        Sym::Partly => {
            let c = cloud(vec2(-8.0, 48.0));
            c.min(star(vec2(38.0, -30.0), 25.0).max(9.0 - c))
        }
        Sym::Cloud => cloud(mid),
        Sym::Fog => cloud(top).min(bar(vec2(-62.0, 32.0), vec2(73.0, 32.0), 7.5)).min(bar(vec2(-47.0, 64.0), vec2(57.0, 64.0), 7.5)),
        Sym::Drizzle => (0..3).map(|i| vec2(-42.0 + i as f32 * 42.0, 36.0)).map(|a| bar(a, a + vec2(-5.0, 14.0), 6.5)).fold(cloud(top), f32::min),
        Sym::Rain => (0..3).map(|i| vec2(-38.0 + i as f32 * 42.0, 32.0)).map(|a| bar(a, a + vec2(-13.0, 36.0), 7.0)).fold(cloud(top), f32::min),
        Sym::Snow => [vec2(-42.0, 34.0), vec2(0.0, 34.0), vec2(42.0, 34.0), vec2(-21.0, 62.0), vec2(21.0, 62.0)].into_iter()
            .map(|c| circle(c, 9.0)).fold(cloud(top), f32::min),
        Sym::Thunder => {
            let b = [vec2(8.0, 22.0), vec2(-14.0, 48.0), vec2(10.0, 48.0), vec2(-10.0, 74.0)];
            b.windows(2).map(|w| bar(w[0], w[1], 6.0)).fold(cloud(top), f32::min)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_compares_with_yesterday() {
        let day = |code, hi| weather::Data { days: vec![weather::Day { weekday: 2, code, hi, lo: -1.0 }], yesterday_hi: Some(5.0), ..Default::default() };
        assert_eq!(today(&day(45, 3.0), true), "Heute wird es kälter als gestern");
        assert_eq!(today(&day(3, 7.0), false), "Warmer today than yesterday");
        assert_eq!(today(&day(3, 5.4), false), "About as warm today as yesterday");
        assert_eq!(today(&day(61, 3.0), false), "Rain expected today");
        // a forecast saved by an older version knows nothing about yesterday
        assert_eq!(today(&weather::Data { yesterday_hi: None, ..day(3, 7.0) }, true), "Heute 7° / -1°");
    }

    #[test]
    fn every_symbol_fits_its_picture() {
        for s in [Sym::Clear, Sym::Partly, Sym::Cloud, Sym::Fog, Sym::Drizzle, Sym::Rain, Sym::Snow, Sym::Thunder] {
            for day in [true, false] {
                let img = picture(s, day, [192, 172]);
                let a = |x: usize, y: usize| img.pixels()[y * 192 + x].a();
                assert!(img.pixels().iter().filter(|c| c.a() == 255).count() > 2000, "{s:?} is empty");
                assert!((0..192).all(|x| a(x, 0) == 0 && a(x, 171) == 0) && (0..172).all(|y| a(0, y) == 0 && a(191, y) == 0), "{s:?} is cut off");
            }
        }
    }
}
