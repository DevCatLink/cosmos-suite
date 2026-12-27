//! Gold in dollars for an ounce (XAU/USD), from https://xaus.com/api: free, without a key, for any use. It only
//! has a middle price, no bid and ask. What its answers look like and when gold is traded.

use serde_json::Value;

use crate::time::{DAY, HOUR, Hours, MIN, Session, date, days, ny_day, ny_time, parse_rfc3339, parse_ymd, weekday};
use crate::{Bar, Class, Quote};

pub const HOST: &str = "xaus.com";
pub const SYMBOL: &str = "XAU/USD";
pub const SPOT: &str = "/api/v1/spot?compact=1";
pub const HISTORY: &str = "/api/v1/history?days=1825";
/// The spot price of the last hours, noted every 5 minutes.
pub fn points(hours: i64) -> String { format!("/api/v1/intraday?symbol=xau&hours={}", hours.clamp(1, 96)) }
/// The last days in steps of five minutes, for when the record of the spot price is empty.
pub const POINTS_CHART: &str = "/api/v1/chart?symbol=xau&range=5d&interval=5m";
/// Prices without an unbroken record of the spot price come from this chart, and how far back each step goes.
pub fn chart(step: i64) -> Option<&'static str> {
    Some(match step {
        MIN => "/api/v1/chart?symbol=xau&range=1d&interval=1m",
        900 => "/api/v1/chart?symbol=xau&range=5d&interval=15m",
        1800 => "/api/v1/chart?symbol=xau&range=1mo&interval=30m",
        HOUR | 7200 | 14400 => "/api/v1/chart?symbol=xau&range=3mo&interval=1h",
        _ => return None,
    })
}
/// Do these bars come from futures? The record of the spot price has no volumes.
pub fn futures(step: i64, bars: &[Bar]) -> bool { chart(step).is_some() || (step == 300 && bars.iter().any(|b| b.v > 0.0)) }
/// Seconds back from now that bars of `step` seconds are to be had.
pub fn reach(step: i64) -> i64 {
    match step { MIN => 20 * HOUR, 300 => 95 * HOUR, 900 => 6 * DAY, 1800 => 28 * DAY, HOUR | 7200 | 14400 => 88 * DAY, _ => 1820 * DAY }
}

/// Easter Sunday (the anonymous Gregorian rule).
fn easter(y: i64) -> i64 {
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    days(y, n / 31, n % 31 + 1)
}
/// Gold is traded around the clock from Sunday to Friday, 18:00 to 17:00 in New York, with an hour's break a day.
/// A session has the date it ends on. Closed all day: New Year, Good Friday, Christmas.
pub fn session(day: i64) -> Option<Session> {
    let (y, m, d) = date(day);
    if !(1..=5).contains(&weekday(day)) || (m, d) == (1, 1) || (m, d) == (12, 25) || day == easter(y) - 2 { return None; }
    Some(Session { day, open: ny_time(day - 1, 18 * HOUR), close: ny_time(day, 17 * HOUR) })
}
/// The session that is running, or the last one.
pub fn last_session(t: i64) -> Session {
    let d = ny_day(t) + 1;
    (0..12).filter_map(|i| session(d - i)).find(|s| s.open <= t).unwrap_or(Session { day: d - 1, open: t - DAY, close: t })
}

/// Start of the last full day of trading, without the pauses: right after an opening it reaches into the session before.
pub fn day_back(now: i64) -> i64 {
    let s = last_session(now);
    let gone = (now.min(s.close) - s.open).max(0);
    let before = last_session(s.open - 1);
    (before.open + gone).min(before.close)
}

fn num(v: &Value) -> f64 { v.as_f64().unwrap_or(0.0) }

/// Price and when it was taken.
pub fn read_spot(v: &Value) -> Option<(f64, i64)> {
    let (x, p) = (&v["xau"], num(&v["xau"]["price"]));
    if x["currency"] != "USD" || p <= 0.0 || v["data_state"]["status"] == "unavailable" { return None; }
    // without its time a price can't be told from an old one
    Some((p, v["price_as_of"].as_str().or(v["data_state"]["as_of"].as_str()).and_then(parse_rfc3339)?))
}
pub fn read_points(v: &Value) -> Vec<(i64, f64)> {
    let mut p: Vec<(i64, f64)> = v["points"].as_array().into_iter().flatten().filter_map(|x| Some((x["t"].as_i64()?, x["p"].as_f64()?))).filter(|x| x.0 > 0 && x.1 > 0.0).collect();
    p.sort_by_key(|x| x.0);
    p.dedup_by_key(|x| x.0);
    p
}
pub fn read_chart(v: &Value) -> Vec<Bar> {
    let mut b: Vec<Bar> = v["points"].as_array().into_iter().flatten().filter_map(|b| {
        let x = Bar { t: b["t"].as_i64()?, o: num(&b["o"]), h: num(&b["h"]), l: num(&b["l"]), c: num(&b["c"]), v: num(&b["v"]) };
        (x.o > 0.0 && x.c > 0.0 && x.l > 0.0 && x.h >= x.l).then_some(x)
    }).collect();
    b.sort_by_key(|x| x.t);
    b.dedup_by_key(|x| x.t);
    b
}
/// Days with their close, high and low; a day opens where the one before closed.
pub fn read_history(v: &Value) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for p in v["points"].as_array().into_iter().flatten() {
        let (Some(d), Some(c)) = (p["d"].as_str().and_then(parse_ymd), p["c"].as_f64().filter(|c| *c > 0.0)) else { continue };
        // there is no opening price: the last close stands in for it, but not beyond what the day really reached
        let o = out.last().map_or(c, |b| b.c);
        let (h, l, o) = match (p["h"].as_f64(), p["l"].as_f64().filter(|l| *l > 0.0)) {
            (Some(h), Some(l)) => { let (h, l) = (h.max(c), l.min(c)); (h, l, o.clamp(l, h)) }
            _ => (o.max(c), o.min(c), o),
        };
        out.push(Bar { t: d * DAY, o, h, l, c, v: 0.0 });
    }
    out
}

/// Bars between the noted prices. Over a pause of the market no bar is drawn.
pub fn point_bars(p: &[(i64, f64)]) -> Vec<Bar> {
    p.windows(2).map(|w| {
        let ((t, a), (u, b)) = (w[0], w[1]);
        let (t, a) = if u - t > 15 * MIN { (u - 5 * MIN, b) } else { (t, a) };
        Bar { t, o: a, h: a.max(b), l: a.min(b), c: b, v: 0.0 }
    }).collect()
}
/// The charts follow gold futures, whose price is some dollars away from spot. Moves them by the distance
/// where both are known, so that they end at the price that is traded here.
/// False: there is no moment where both are known.
pub fn align(bars: &mut [Bar], step: i64, p: &[(i64, f64)]) -> bool {
    let mut off: Vec<f64> = p.iter().filter_map(|(t, v)| { let i = bars.partition_point(|b| b.t + step <= *t + step / 2).checked_sub(1)?; ((bars[i].t + step - t).abs() <= step / 2).then(|| v - bars[i].c) }).collect();
    if off.is_empty() { return false; }
    off.sort_by(f64::total_cmp);
    let by = off[off.len() / 2];
    for b in bars { b.o += by; b.h += by; b.l += by; b.c += by; }
    true
}
/// Several bars as one of `step` seconds.
pub fn group(bars: &[Bar], step: i64) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for b in bars {
        // weeks begin on a Monday; 1970 began on a Thursday
        let shift = if step == 7 * DAY { 4 * DAY } else { 0 };
        let t = (b.t - shift).div_euclid(step) * step + shift;
        match out.last_mut().filter(|l| l.t == t) { Some(l) => { l.h = l.h.max(b.h); l.l = l.l.min(b.l); l.c = b.c; l.v += b.v; } None => out.push(Bar { t, ..*b }) }
    }
    out
}
pub fn quote(spot: (f64, i64), history: &[Bar], now: i64) -> Quote {
    let s = last_session(now);
    let before = history.iter().rev().find(|b| b.t < s.day * DAY).map_or(0.0, |b| b.c);
    Quote { last: spot.0, at: spot.1, prev_close: before, day_start: s.open, ..Quote::default() }
}

impl Class {
    /// Coins and the practice market never close.
    pub fn always_open(self) -> bool { matches!(self, Class::Crypto | Class::Practice) }
    pub fn session(self, day: i64, h: &Hours) -> Option<Session> { if self == Class::Metal { session(day) } else { h.session(day) } }
    /// The session that is running, or the next one.
    pub fn next(self, t: i64, h: &Hours) -> Option<Session> {
        if self != Class::Metal { return h.next(t); }
        let d = ny_day(t);
        (d..d + 14).filter_map(session).find(|s| s.close > t)
    }
    pub fn is_open(self, t: i64, h: &Hours) -> bool { self.always_open() || self.next(t, h).is_some_and(|s| s.open <= t) }
    /// Whether any trading happened between two moments.
    pub fn traded_between(self, a: i64, b: i64, h: &Hours) -> bool { self.always_open() || self.next(a, h).is_some_and(|s| s.open.max(a) < b) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn t(s: &str) -> i64 { parse_rfc3339(s).unwrap() }
    #[test]
    fn hours() {
        let h = Hours::default();
        let open = |s: &str| Class::Metal.is_open(t(s), &h);
        // Sunday 18:00 in New York is 23:00 UTC in winter and 22:00 in summer
        assert!(!open("2026-12-27T22:59:59Z") && open("2026-12-27T23:00:00Z"));
        assert!(!open("2026-07-05T21:59:59Z") && open("2026-07-05T22:00:00Z"));
        // the break of an hour, and Friday evening
        assert!(open("2026-12-21T21:59:59Z") && !open("2026-12-21T22:00:00Z") && open("2026-12-21T23:00:00Z"));
        assert!(open("2026-12-18T21:00:00Z") && !open("2026-12-18T22:00:00Z") && !open("2026-12-19T12:00:00Z"));
        // Christmas on a Friday, and Good Friday
        assert!(!open("2026-12-25T12:00:00Z") && !open("2026-04-03T12:00:00Z"));
        assert_eq!((easter(2026), easter(2027), easter(2024)), (days(2026, 4, 5), days(2027, 3, 28), days(2024, 3, 31)));
        assert_eq!(Class::Metal.next(t("2026-12-26T23:00:00Z"), &h).unwrap().open, t("2026-12-27T23:00:00Z"));
        assert_eq!(last_session(t("2026-12-26T23:00:00Z")).day, days(2026, 12, 24));
        assert_eq!(last_session(t("2026-12-21T23:30:00Z")).day, days(2026, 12, 22));
        // an hour after the opening on Sunday the day began an hour into Thursday's session (Friday was Christmas)
        assert_eq!(day_back(t("2026-12-28T00:00:00Z")), t("2026-12-24T00:00:00Z"));
        assert_eq!(day_back(t("2026-12-26T12:00:00Z")), t("2026-12-23T22:00:00Z"));
        assert!(!Class::Metal.traded_between(t("2026-12-24T22:30:00Z"), t("2026-12-27T22:00:00Z"), &h));
    }
    #[test]
    fn answers() {
        let s = json!({"xau":{"price":3636.99,"currency":"USD","unit":"troy_oz"},"price_as_of":"2026-12-25T23:15:45.579Z","data_state":{"status":"fresh"}});
        assert_eq!(read_spot(&s), Some((3636.99, t("2026-12-25T23:15:45Z"))));
        assert_eq!(read_spot(&json!({"xau":{"price":3636.99,"currency":"EUR"},"price_as_of":"2026-12-25T23:15:45Z"})), None);
        let h = read_history(&json!({"points":[{"d":"2026-12-23","c":3624.84,"h":3624.84,"l":3573.55},{"d":"2026-12-24","c":3636.99,"h":3652.81,"l":3608.57}]}));
        assert_eq!((h[1].o, h[1].h, h[1].l), (3624.84, 3652.81, 3608.57));
        let q = quote((3636.99, 0), &h, t("2026-12-26T23:00:00Z"));
        assert_eq!((q.prev_close, q.buy_price()), (3624.84, 3636.99));
        assert_eq!(quote((3640.0, 0), &h, t("2026-12-28T00:00:00Z")).prev_close, 3636.99);
        let p = read_points(&json!({"points":[{"t":1300,"p":101.0},{"t":1000,"p":100.0},{"t":9000,"p":99.0}]}));
        let b = point_bars(&p);
        assert_eq!((b.len(), b[0].t, b[0].o, b[0].c), (2, 1000, 100.0, 101.0));
        assert_eq!((b[1].t, b[1].o), (8700, 99.0));
        assert_eq!(read_chart(&json!({"points":[{"t":1798122600,"o":3651.8,"h":3653.4,"l":3646.1,"c":3646.5,"v":562}]})).len(), 1);
    }
    #[test]
    fn futures_to_spot() {
        let bar = |t: i64, c: f64| Bar { t, o: c, h: c + 1.0, l: c - 1.0, c, v: 0.0 };
        let mut b: Vec<Bar> = (0..10).map(|i| bar(i * 900, 110.0 + i as f64)).collect();
        align(&mut b, 900, &[(8 * 900, 107.0), (9 * 900 + 60, 108.0)]);
        assert!((b[9].c - 109.0).abs() < 1e-9 && (b[0].l - 99.0).abs() < 1e-9);
        let g = group(&b, 3600);
        assert_eq!((g.len(), g[0].o, g[0].c, g[0].h), (3, 100.0, 103.0, 104.0));
        assert_eq!(weekday(group(&[bar(days(2026, 12, 24) * DAY, 1.0)], 7 * DAY)[0].t / DAY), 1);
    }
}
