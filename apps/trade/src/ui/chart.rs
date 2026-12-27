//! The price chart: a line or candles, with the values on the right, times below and a cross hair that reads them.

use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::charts::{Span, moved, place};
use cosmos_trade_core::{Bar, lines};
use cosmos_trade_core::money::usd;
use cosmos_trade_core::time::DAY;

pub struct Look<'a> {
    pub candles: bool,
    /// Dashed line across, with its name: "Close before", "You paid".
    pub mark: Option<(f64, &'a str)>,
    /// More such lines, drawn only where they fall into the picture.
    pub also: Vec<(f64, &'a str)>,
    /// The averages of the last 20 and 50 bars, and the RSI in a strip of its own below.
    pub averages: bool,
    pub rsi: bool,
    pub color: Color32,
    pub value: fn(f64) -> String,
    /// Seconds a bar covers and the stretch that is shown, for a chart that can be zoomed and moved.
    pub zoom: Option<Zoom>,
}
#[derive(Clone, Copy)]
pub struct Zoom {
    pub step: i64,
    pub span: Span,
    /// Nothing comes before the first bar; the last bar is the newest there is.
    pub begins: bool,
    pub live: bool,
    /// Asked for by a button or key: a factor for the width, and widths to move by.
    pub by: f64,
    pub now: i64,
}
/// What the hand did to the chart.
pub enum Did { Nothing, Moved(Span), Whole }

/// Round steps for the scale: 1, 2 or 5 times a power of ten.
pub fn steps(lo: f64, hi: f64, n: f64) -> Vec<f64> {
    let raw = (hi - lo) / n;
    if !raw.is_finite() || raw <= 0.0 { return Vec::new(); }
    let p = 10f64.powf(raw.log10().floor());
    let s = [1.0, 2.0, 5.0, 10.0].into_iter().map(|k| k * p).find(|s| *s >= raw).unwrap_or(10.0 * p);
    let (mut v, mut x) = (Vec::new(), (lo / s).ceil() * s);
    while x <= hi && v.len() < 20 { v.push(x); x += s; }
    v
}

/// Colours of the averages and the RSI, told apart by colour-blind people on #171717. Their names stand next to them.
const AVERAGES: [(usize, &str, Color32); 2] = [(20, "Average 20", Color32::from_rgb(0xCB, 0x90, 0x1A)), (50, "Average 50", Color32::from_rgb(0x8F, 0x7C, 0xF7))];
const RSI_LINE: Color32 = Color32::from_rgb(0xC9, 0xC9, 0xCE);
/// Height of the strip with the RSI, and of the row with the names of the averages.
const STRIP: f32 = 92.0;
const NAMES: f32 = 22.0;

/// A line that may begin late.
fn curve(p: &egui::Painter, v: &[Option<f64>], x: impl Fn(usize) -> f32, y: impl Fn(f64) -> f32, s: Stroke) {
    p.add(egui::Shape::line(v.iter().enumerate().filter_map(|(i, v)| Some(pos2(x(i), y((*v)?)))).collect(), s));
}

fn dashed(p: &egui::Painter, a: Pos2, b: Pos2) {
    p.extend(egui::Shape::dashed_line(&[a, b], Stroke::new(1.5, MUTED.gamma_multiply(0.7)), 6.0, 4.0));
}

pub fn draw(ui: &mut Ui, h: f32, all: &[Bar], k: Look) -> Did {
    let (names, strip) = (if k.averages { NAMES } else { 0.0 }, if k.rsi { STRIP } else { 0.0 });
    let h = h + names + strip;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), if k.zoom.is_some() { Sense::click_and_drag() } else { Sense::hover() });
    // which part of the bars is in the picture, counted in bars
    let (from, to) = k.zoom.map_or((0.0, all.len() as f64), |z| { let a = place(all, z.step, z.span.a); (a, place(all, z.step, z.span.b.min(z.now as f64)).max(a + 1.0)) });
    let first = (from.floor().max(0.0) as usize).min(all.len().saturating_sub(1));
    let bars = &all[first..(to.ceil().max(0.0) as usize).clamp(first, all.len())];
    let p = ui.painter_at(r);
    let font = FontId::proportional(12.0);
    if bars.len() < 2 { p.text(r.center(), Align2::CENTER_CENTER, "Not enough prices for a chart yet", FontId::proportional(14.0), MUTED); return k.zoom.map_or(Did::Nothing, |z| hand(ui, &resp, r, all, z)); }

    let (mut lo, mut hi) = bars.iter().fold((f64::MAX, f64::MIN), |a, b| if k.candles { (a.0.min(b.l), a.1.max(b.h)) } else { (a.0.min(b.c), a.1.max(b.c)) });
    let closes: Vec<f64> = if k.averages || k.rsi { all.iter().map(|b| b.c).collect() } else { Vec::new() };
    let part = |v: Vec<Option<f64>>| v[first..first + bars.len()].to_vec();
    let averages: Vec<_> = if k.averages { AVERAGES.iter().map(|a| (a, part(lines::averages(&closes, a.0)))).collect() } else { Vec::new() };
    let rsi = if k.rsi { part(lines::rsi(&closes)) } else { Vec::new() };
    // averages belong in the picture, but not at the price of a flat line
    let room = (hi - lo) * 0.6;
    let (low, high) = averages.iter().flat_map(|a| a.1.iter().flatten()).fold((lo, hi), |a, v| (a.0.min(*v), a.1.max(*v)));
    (lo, hi) = (low.max(lo - room), high.min(hi + room));
    // the marked price belongs in the picture unless it would squeeze the line flat
    if let Some((m, _)) = k.mark && (m - lo).abs().max((m - hi).abs()) < (hi - lo) * 2.5 { lo = lo.min(m); hi = hi.max(m); }
    let pad = ((hi - lo) * 0.07).max(hi.abs() * 0.0002).max(1e-9);
    (lo, hi) = (lo - pad, hi + pad);
    let ticks = steps(lo, hi, ((h - names - strip) as f64 / 64.0).clamp(2.0, 7.0));
    let labels: Vec<_> = ticks.iter().map(|t| p.layout_no_wrap((k.value)(*t), font.clone(), MUTED)).collect();
    let axis = labels.iter().map(|g| g.size().x).fold(40.0, f32::max) + 12.0;
    let plot = Rect::from_min_max(r.min + vec2(0.0, 6.0 + names), pos2(r.right() - axis, r.bottom() - 26.0 - strip));
    let n = bars.len();
    let slot = plot.width() / if k.zoom.is_some() { (to - from) as f32 } else { n as f32 };
    let x = |i: usize| if k.zoom.is_some() { plot.left() + slot * ((first + i) as f64 + 0.5 - from) as f32 } else if k.candles { plot.left() + slot * (i as f32 + 0.5) } else { plot.left() + 2.0 + (plot.width() - 8.0) * i as f32 / (n - 1) as f32 };
    let y = |v: f64| plot.bottom() - ((v - lo) / (hi - lo)) as f32 * plot.height();

    for (t, g) in ticks.iter().zip(labels) {
        p.hline(plot.x_range(), y(*t).round(), Stroke::new(1.0, line()));
        p.galley(pos2(plot.right() + 10.0, y(*t) - g.size().y / 2.0), g, MUTED);
    }
    let below = Rect::from_min_max(pos2(plot.left(), plot.bottom() + 16.0), pos2(plot.right(), r.bottom() - 26.0));
    let level = |v: f64| below.bottom() - (v / 100.0) as f32 * below.height();
    if k.rsi {
        p.rect_filled(Rect::from_x_y_ranges(plot.x_range(), level(70.0)..=level(30.0)), 0.0, line().gamma_multiply(0.45));
        for v in [30.0, 70.0] { p.hline(plot.x_range(), level(v).round(), Stroke::new(1.0, line())); p.text(pos2(plot.right() + 10.0, level(v)), Align2::LEFT_CENTER, format!("{v}"), font.clone(), MUTED); }
    }
    times(&p, &font, Rect::from_min_max(plot.min, pos2(plot.right(), r.bottom() - 26.0)), bars, x);
    // the bar under the pointer
    let hover = resp.hover_pos().filter(|a| a.x <= plot.right() + 4.0 && !resp.dragged()).map(|at| if k.candles || k.zoom.is_some() { (((at.x - plot.left()) / slot) as f64 + from - first as f64).floor() as f32 } else { ((at.x - plot.left() - 2.0) / (plot.width() - 8.0) * (n - 1) as f32).round() }.clamp(0.0, (n - 1) as f32) as usize);
    // names and values of the lines, for the bar under the pointer or the newest
    let at = hover.unwrap_or(n - 1);
    let mut left = plot.left() + 2.0;
    for ((_, name, col), v) in &averages {
        let y = r.top() + 11.0;
        p.line_segment([pos2(left, y), pos2(left + 14.0, y)], Stroke::new(2.0, *col));
        let g = p.layout_no_wrap(format!("{name}  {}", v[at].map_or("not enough prices before".into(), k.value)), font.clone(), TEXT);
        let w = g.size().x;
        p.galley(pos2(left + 20.0, y - g.size().y / 2.0), g, TEXT);
        left += w + 40.0;
    }
    if k.rsi { p.text(pos2(plot.left() + 2.0, below.top() - 8.0), Align2::LEFT_CENTER, format!("RSI 14  {}", rsi[at].map_or("not enough prices before".into(), |v| format!("{v:.0}"))), font.clone(), TEXT); }
    // bars at the edges are cut off there
    let outer = p;
    let p = outer.with_clip_rect(if k.zoom.is_some() { r.intersect(Rect::from_min_max(pos2(plot.left(), r.top()), pos2(plot.right() + 6.0, r.bottom()))) } else { r });
    if k.candles {
        // a rising bar is hollow, a falling one is filled: readable without the colours
        let w = (slot - 2.0).clamp(1.0, 14.0);
        for (i, b) in bars.iter().enumerate() {
            let (up, cx) = (b.c >= b.o, x(i));
            let col = if up { UP } else { DOWN };
            let body = Rect::from_min_max(pos2(cx - w / 2.0, y(b.o.max(b.c))), pos2(cx + w / 2.0, y(b.o.min(b.c)).max(y(b.o.max(b.c)) + 1.0)));
            p.vline(cx, y(b.h)..=body.top(), Stroke::new(1.0, col));
            p.vline(cx, body.bottom()..=y(b.l), Stroke::new(1.0, col));
            if up && w >= 4.0 { p.rect_stroke(body, 1.0, Stroke::new(1.2, col), egui::StrokeKind::Inside); } else { p.rect_filled(body, 1.0, col); }
        }
    } else {
        let pts: Vec<Pos2> = bars.iter().enumerate().map(|(i, b)| pos2(x(i), y(b.c))).collect();
        // fades with the height in the picture, not below each point, or it would look striped
        let wash = |y: f32| k.color.gamma_multiply(0.02 + 0.16 * (plot.bottom() - y) / plot.height());
        let mut m = egui::Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            m.colored_vertex(*q, wash(q.y));
            m.colored_vertex(pos2(q.x, plot.bottom()), wash(plot.bottom()));
            if i > 0 { let j = i as u32 * 2; m.add_triangle(j - 2, j - 1, j); m.add_triangle(j - 1, j, j + 1); }
        }
        p.add(egui::Shape::mesh(m));
        let last = *pts.last().unwrap();
        p.add(egui::Shape::line(pts, Stroke::new(2.0, k.color)));
        if k.zoom.is_none_or(|z| z.live && first + n == all.len()) { p.circle_filled(last, 6.0, bg(2)); p.circle_filled(last, 4.0, k.color); }
    }

    for ((_, _, col), v) in &averages { curve(&p.with_clip_rect(p.clip_rect().intersect(plot)), v, x, y, Stroke::new(1.5, *col)); }
    if k.rsi { curve(&p, &rsi, x, level, Stroke::new(1.5, RSI_LINE)); }
    let mut taken: Vec<Rect> = Vec::new();
    for (m, name) in k.mark.into_iter().chain(k.also) {
        if !(lo..hi).contains(&m) { continue; }
        dashed(&p, pos2(plot.left(), y(m)), pos2(plot.right(), y(m)));
        let g = p.layout_no_wrap(format!("{name} {}", (k.value)(m)), font.clone(), MUTED);
        // at the end of the dashes and on the side of them where it covers the fewest prices
        let spots = [plot.left() + 6.0, plot.right() - g.size().x - 14.0, plot.center().x - g.size().x / 2.0].map(|x| [y(m) - g.size().y - 3.0, y(m) + 3.0].map(|y| pos2(x, y)));
        let covers = |at: &Pos2| { let r = Rect::from_min_size(*at, g.size()).expand(3.0); if plot.contains_rect(r) && !taken.iter().any(|t| t.intersects(r)) { (0..n).filter(|i| r.contains(pos2(x(*i), y(bars[*i].c)))).count() } else { usize::MAX } };
        let at = spots.into_iter().flatten().min_by_key(covers).unwrap();
        // lines close together: a name that would cover another one is left out
        if covers(&at) == usize::MAX { continue; }
        taken.push(Rect::from_min_size(at, g.size()));
        p.galley(at, g, MUTED);
    }

    let did = k.zoom.map_or(Did::Nothing, |z| hand(ui, &resp, plot, all, z));
    let p = outer;
    let Some(i) = hover else { return did };
    let b = &bars[i];
    p.vline(x(i), plot.y_range(), Stroke::new(1.0, MUTED.gamma_multiply(0.6)));
    if let Some(v) = rsi.get(i).copied().flatten() { p.vline(x(i), below.y_range(), Stroke::new(1.0, MUTED.gamma_multiply(0.6))); p.circle_filled(pos2(x(i), level(v)), 3.0, RSI_LINE); }
    if !k.candles { p.circle_filled(pos2(x(i), y(b.c)), 6.0, bg(2)); p.circle_filled(pos2(x(i), y(b.c)), 4.0, k.color); }
    let step = k.zoom.map_or(bars[1].t - bars[0].t, |z| z.step);
    let when = if step >= DAY { crate::sys::day(b.t + DAY / 2) } else { format!("{}, {}", crate::sys::day(b.t), crate::sys::clock(b.t)) };
    let mut rows = vec![(String::new(), when)];
    if k.candles { for (a, v) in [("Open", b.o), ("High", b.h), ("Low", b.l), ("Close", b.c)] { rows.push((a.into(), (k.value)(v))); } } else { rows.push((String::new(), (k.value)(b.c))); }
    let g: Vec<_> = rows.iter().enumerate().map(|(i, (a, v))| (p.layout_no_wrap(a.clone(), font.clone(), MUTED), p.layout_no_wrap(v.clone(), if i == 0 { font.clone() } else { bold_font(13.0) }, if i == 0 { MUTED } else { TEXT }))).collect();
    let left = g.iter().map(|g| g.0.size().x).fold(0.0, f32::max);
    let w = g.iter().map(|g| g.1.size().x).fold(0.0, f32::max) + if left > 0.0 { left + 14.0 } else { 0.0 };
    let size = vec2(w + 24.0, g.len() as f32 * 19.0 + 14.0);
    let tx = if x(i) + 14.0 + size.x < plot.right() { x(i) + 14.0 } else { (x(i) - 14.0 - size.x).max(plot.left()) };
    let card = Rect::from_min_size(pos2(tx, plot.top() + 6.0), size);
    p.rect_filled(card, 12.0, MENU_FILL);
    p.rect_stroke(card, 12.0, Stroke::new(1.0, MENU_EDGE), egui::StrokeKind::Inside);
    for (i, (a, v)) in g.into_iter().enumerate() {
        let cy = card.top() + 7.0 + 19.0 * (i as f32 + 0.5);
        p.galley(pos2(card.left() + 12.0, cy - a.size().y / 2.0), a, MUTED);
        let vx = if left > 0.0 { card.right() - 12.0 - v.size().x } else { card.left() + 12.0 };
        p.galley(pos2(vx, cy - v.size().y / 2.0), v, TEXT);
    }
    did
}

/// Wheel, two fingers, pinch and dragging. The point under the pointer stays where it is.
fn hand(ui: &Ui, resp: &egui::Response, plot: Rect, all: &[Bar], z: Zoom) -> Did {
    if resp.double_clicked() { return Did::Whole; }
    let (mut by, mut at, mut shift) = (z.by, if z.span.b.is_infinite() { 1.0 } else { 0.5 }, 0.0);
    if resp.dragged() { shift -= resp.drag_delta().x as f64 / plot.width() as f64; }
    if resp.contains_pointer() || resp.dragged() {
        // the wheel belongs to the chart while the pointer is on it, so the page must not scroll as well
        let (pinch, wheel, pos) = ui.input_mut(|i| (i.zoom_delta(), std::mem::take(&mut i.smooth_scroll_delta), i.pointer.latest_pos()));
        if pinch != 1.0 || wheel.y != 0.0 {
            by *= (-wheel.y as f64 * 0.004).exp() / pinch as f64;
            // close to the right end it stays with the newest price
            if let Some(p) = pos { let f = ((p.x - plot.left()) / plot.width()).clamp(0.0, 1.0) as f64; at = if f > 0.93 { 1.0 } else { f }; }
        }
        shift -= wheel.x as f64 / plot.width() as f64;
    }
    if resp.hovered() { ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Crosshair }); }
    if by == 1.0 && shift == 0.0 { return Did::Nothing; }
    Did::Moved(moved(all, (z.step, z.begins, z.live), z.span, by, at, shift, z.now))
}

/// Times below the plot, as many as fit without touching.
fn times(p: &egui::Painter, font: &FontId, plot: Rect, bars: &[Bar], x: impl Fn(usize) -> f32) {
    let span = bars[bars.len() - 1].t - bars[0].t;
    let text = |b: &Bar| if span <= 30 * 3600 { crate::sys::clock(b.t) } else if span <= 4 * DAY && bars[1].t - bars[0].t < DAY { format!("{}, {}", crate::sys::day(b.t), crate::sys::clock(b.t)) } else if span <= 120 * DAY { crate::sys::day(b.t + if bars[1].t - bars[0].t >= DAY { DAY / 2 } else { 0 }) } else { crate::sys::month(b.t + DAY / 2) };
    let count = ((plot.width() / 118.0) as usize).clamp(2, 8);
    let (mut end, mut before) = (f32::MIN, String::new());
    for j in 0..count {
        let i = (bars.len() - 1) * (2 * j + 1) / (2 * count);
        let s = text(&bars[i]);
        if s == before { continue; }
        let g = p.layout_no_wrap(s.clone(), font.clone(), MUTED);
        let left = (x(i) - g.size().x / 2.0).clamp(plot.left(), plot.right() - g.size().x);
        if left < end + 16.0 { continue; }
        end = left + g.size().x;
        p.galley(pos2(left, plot.bottom() + 8.0), g, MUTED);
        before = s;
    }
}

pub fn money(v: f64) -> String { usd(v) }
