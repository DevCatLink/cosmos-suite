//! Which prices a chart needs: any stretch of time, in steps that suit its length. Zooming and moving only
//! change the stretch; the bars for it are fetched here.

use std::time::{Duration, Instant};

use cosmos_trade_core::time::{DAY, HOUR, MIN};
use cosmos_trade_core::{Bar, Class, gold, practice};

use crate::app::{App, Mode, Page};
use crate::feed::{Fault, Range, Req};

/// From and to in Unix seconds. `b` is infinite while the right end follows the newest price.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Span { pub a: f64, pub b: f64 }

#[derive(Default)]
pub struct Chart {
    pub bars: Vec<Bar>,
    /// The stretch of time that `bars` covers.
    pub from: i64,
    pub to: i64,
    pub at: Option<Instant>,
    pub asked: Option<Instant>,
    pub waiting: bool,
    pub error: Option<Fault>,
    /// There are no prices before the first bar.
    pub begins: bool,
}

const STEPS: [i64; 9] = [MIN, 5 * MIN, 15 * MIN, 30 * MIN, HOUR, 2 * HOUR, 4 * HOUR, DAY, 7 * DAY];
/// Most bars in the picture before a longer step is taken.
const MOST: f64 = 370.0;
/// Nobody has older prices than this.
pub const OLDEST: i64 = 10 * 366 * DAY;

impl App {
    /// The stretch of time a period shows.
    pub fn period(&self, r: Range, class: Class, now: i64) -> Span { Span { a: if r == Range::Day { self.day_from(class, now) } else { now - r.span() } as f64, b: f64::INFINITY } }
    /// What the open chart shows.
    pub fn span(&self, class: Class, now: i64) -> Span { self.view.unwrap_or_else(|| self.period(self.range, class, now)) }

    /// Seconds of trading between two moments.
    fn traded(&self, class: Class, a: i64, b: i64) -> f64 {
        if class.always_open() { return (b - a) as f64; }
        let part = if class == Class::Metal { 23.0 * 5.0 / 7.0 / 24.0 } else { 6.5 * 5.0 / 7.0 / 24.0 };
        if b - a > 40 * DAY { return (b - a) as f64 * part; }
        (a.div_euclid(DAY) - 1..=b.div_euclid(DAY) + 1).filter_map(|d| class.session(d, &self.hours)).map(|s| (s.close.min(b) - s.open.max(a)).max(0) as f64).sum()
    }
    /// Seconds a bar should cover for this stretch.
    pub fn step_for(&self, class: Class, v: Span, now: i64) -> i64 {
        let (a, b) = (v.a as i64, v.b.min(now as f64) as i64);
        let traded = self.traded(class, a, b);
        let days = (b - a) as f64 * if class.always_open() { 1.0 } else { 5.0 / 7.0 };
        STEPS.into_iter().filter(|s| (class != Class::Metal || a >= now - gold::reach(*s)) && (class != Class::Stock || *s != 4 * HOUR))
            .find(|s| if *s >= DAY { days } else { traded } / *s as f64 <= MOST).unwrap_or(7 * DAY)
    }

    /// Ask for the bars of a stretch if they aren't there or are getting old. Returns the step that suits it.
    pub fn need_bars(&mut self, mode: Mode, sym: &str, class: Class, v: Span, now: i64) -> i64 {
        let step = self.step_for(class, v, now);
        let (a, b) = (v.a as i64, v.b.min(now as f64) as i64);
        let live = v.b >= now as f64;
        let open = self.is_open(class);
        let fresh = Duration::from_secs(if class == Class::Practice { 20 } else if step <= 5 * MIN && open { if self.metered { 300 } else { 60 } } else { 900 });
        if self.charts.len() > 60 { self.charts.retain(|k, c| c.waiting || (k.0 == mode && k.1 == sym)); }
        let c = self.charts.entry((mode, sym.to_string(), step)).or_default();
        let covered = c.at.is_some() && c.error.is_none() && (c.begins || c.from <= a) && c.to >= b.min(now - fresh.as_secs() as i64 - 2 * step);
        let old = live && c.at.is_none_or(|t| t.elapsed() > fresh);
        if (covered && !old) || c.waiting && c.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) { return step; }
        if c.error.is_some() && c.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) { return step; }
        // a stretch as long again on both sides, so that there is something to move into; half as long where the source
        // needs many answers for it (feed::bars)
        let more = if mode == Mode::Real && step < DAY && b - a > 14 * DAY { (b - a) / 2 } else { b - a };
        let days = if class.always_open() || step >= DAY { 0 } else { 4 * DAY };
        let from = (a - more.max(days).max(60 * step)).max(now - OLDEST);
        let to = (b + more.max(days)).min(now);
        c.asked = Some(Instant::now());
        if class == Class::Practice {
            *c = Chart { bars: practice::bars(sym, from, to, step), from, to, at: c.asked, asked: c.asked, ..Chart::default() };
            return step;
        }
        c.waiting = true;
        self.feed.ask(Req::Bars { sym: sym.into(), class, step, from, to, now });
        step
    }

    pub fn charts_tick(&mut self, now: i64) {
        let Page::Symbol(sym, class) = self.page.clone() else { return };
        if !self.visible { return; }
        let v = self.span(class, now);
        self.need_bars(self.s.mode, &sym, class, v, now);
    }

    pub fn got_bars(&mut self, sym: String, step: i64, from: i64, to: i64, bars: Result<Vec<Bar>, Fault>) {
        let hours = self.hours.clone();
        let c = self.charts.entry((Mode::Real, sym.clone(), step)).or_default();
        c.waiting = false;
        c.at = Some(Instant::now());
        match bars {
            Ok(mut b) => {
                // the chart of a share shows the exchange's opening hours
                if !sym.contains('/') && step < DAY { b.retain(|b| Class::Stock.next(b.t, &hours).is_some_and(|s| b.t + step > s.open)); }
                let first = b.first().map_or(to, |b| b.t);
                // gold in small steps ends early because of the source, not because there is nothing before
                c.begins = first > from + (10 * step).max(8 * DAY) && (sym != gold::SYMBOL || step >= DAY);
                (c.bars, c.from, c.to, c.error) = (b, from, to, None);
            }
            Err(f) => c.error = Some(f),
        }
    }

    /// The bars to draw for a stretch: in the right step, or while they are on their way the closest there are.
    /// With the newest price at the end.
    pub fn bars(&self, mode: Mode, sym: &str, class: Class, v: Span, now: i64) -> Option<(i64, &Chart, Vec<Bar>)> {
        let want = self.step_for(class, v, now);
        let (a, b) = (v.a, v.b.min(now as f64));
        let seen = |c: &Chart| ((c.to as f64).min(b) - (c.from as f64).max(a)).max(0.0) / (b - a).max(1.0);
        let (step, c) = self.charts.iter().filter(|(k, c)| k.0 == mode && k.1 == sym && c.bars.len() > 1).map(|(k, c)| (k.2, c)).max_by(|x, y| {
            let rank = |s: i64, c: &Chart| ((seen(c) * 20.0).round(), -((s as f64 / want as f64).ln().abs()));
            rank(x.0, x.1).partial_cmp(&rank(y.0, y.1)).unwrap_or(std::cmp::Ordering::Equal)
        })?;
        let mut bars = c.bars.clone();
        let q = if mode == Mode::Real { self.real.quotes.get(sym) } else { self.practice.quotes.get(sym) };
        // the newest price is the end of the line, if these bars reach up to now
        if let (Some(q), Some(l)) = (q, bars.last().copied()) && q.at >= l.t && c.to >= now - 1800 - 2 * step {
            if q.at < l.t + step { let b = bars.last_mut().unwrap(); b.c = q.last; b.h = b.h.max(q.last); b.l = b.l.min(q.last); }
            else { bars.push(Bar { t: l.t + (q.at - l.t) / step * step, o: l.c, h: q.last.max(l.c), l: q.last.min(l.c), c: q.last, v: 0.0 }); }
        }
        Some((step, c, bars))
    }
}

/// Where a moment is in a row of bars, counted in bars. A pause of the market takes no room.
pub fn place(bars: &[Bar], step: i64, t: f64) -> f64 {
    let i = bars.partition_point(|b| b.t as f64 <= t);
    if i == 0 { return (t - bars[0].t as f64) / step as f64; }
    (i - 1) as f64 + ((t - bars[i - 1].t as f64) / step as f64).min(1.0)
}
/// The other way round.
pub fn moment(bars: &[Bar], step: i64, x: f64) -> f64 {
    let i = (x.floor().max(0.0) as usize).min(bars.len() - 1);
    bars[i].t as f64 + (x - i as f64) * step as f64
}

/// Fewest bars that may fill the picture.
const FEWEST: f64 = 6.0;
/// Zoomed by `by` (below 1: closer) around `at` (0 left, 1 right), then moved by `shift` widths.
pub fn moved(bars: &[Bar], c: (i64, bool, bool), v: Span, by: f64, at: f64, shift: f64, now: i64) -> Span {
    let (step, begins, live) = c;
    let n = bars.len() as f64;
    let (a, b) = (place(bars, step, v.a), place(bars, step, v.b.min(now as f64)));
    let w = (b - a).max(1.0);
    let wide = (w * by).max(FEWEST.min(w));
    let mut a = a + (w - wide) * at + shift * wide;
    let mut b = a + wide;
    if b > n { if shift != 0.0 { a -= b - n; } b = n; }
    if begins && a < 0.0 { if shift != 0.0 { b = (b - a).min(n); } a = 0.0; }
    let oldest = (now - OLDEST) as f64;
    Span { a: moment(bars, step, a).max(oldest), b: if live && b >= n - 0.01 { f64::INFINITY } else { moment(bars, step, b).max(oldest + DAY as f64) } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> Vec<Bar> { (0..100).map(|i| Bar { t: 10_000 + i * 300 + if i >= 50 { 50_000 } else { 0 }, o: 1.0, h: 1.0, l: 1.0, c: 1.0, v: 0.0 }).collect() }
    #[test]
    fn there_and_back() {
        let b = row();
        for x in [-3.0, 0.0, 12.25, 49.5, 50.0, 99.0, 99.5] { assert!((place(&b, 300, moment(&b, 300, x)) - x).abs() < 1e-6, "{x}"); }
        // the pause between bar 49 and 50 takes no room
        assert_eq!(place(&b, 300, 10_000.0 + 50.0 * 300.0 + 20_000.0), 50.0);
    }
    #[test]
    fn zoom_and_move() {
        let b = row();
        let now = b[99].t + 300;
        let all = Span { a: b[0].t as f64, b: f64::INFINITY };
        let c = (300, true, true);
        // closer around the right end: it goes on following the newest price
        let v = moved(&b, c, all, 0.5, 1.0, 0.0, now);
        assert!(v.b.is_infinite() && (place(&b, 300, v.a) - 50.0).abs() < 1e-6);
        // moved back, then as far as it goes: same width, no further than the first bar
        let v = moved(&b, c, v, 1.0, 0.5, -0.5, now);
        assert!((place(&b, 300, v.a) - 25.0).abs() < 1e-6 && (place(&b, 300, v.b) - 75.0).abs() < 1e-6);
        let v = moved(&b, c, v, 1.0, 0.5, -9.0, now);
        assert!(place(&b, 300, v.a).abs() < 1e-6 && (place(&b, 300, v.b) - 50.0).abs() < 1e-6);
        // the point under the pointer stays where it is
        let z = moved(&b, c, Span { a: moment(&b, 300, 20.0), b: moment(&b, 300, 40.0) }, 0.5, 0.25, 0.0, now);
        assert!((place(&b, 300, z.a) - 22.5).abs() < 1e-6 && (place(&b, 300, z.b) - 32.5).abs() < 1e-6);
        // never closer than a few bars, and out again
        let mut v = all;
        for _ in 0..40 { v = moved(&b, c, v, 0.7, 0.3, 0.0, now); }
        assert!((place(&b, 300, v.b) - place(&b, 300, v.a) - FEWEST).abs() < 1e-6);
        for _ in 0..40 { v = moved(&b, c, v, 1.4, 0.3, 0.0, now); }
        assert!(v.b.is_infinite() && place(&b, 300, v.a).abs() < 1e-6);
    }
}
