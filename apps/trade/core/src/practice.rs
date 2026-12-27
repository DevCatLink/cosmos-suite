//! The practice market: made-up companies whose prices are pure arithmetic. The price is a function of the time
//! alone, so it goes on while the app is closed, is the same on every PC, and needs no internet.

use crate::{Bar, Quote, time::DAY};

/// Symbol, name, what it does, price in dollars at the start of 2026, how much it moves, growth a year.
pub const COMPANIES: [(&str, &str, &str, f64, f64, f64); 8] = [
    ("NOVA", "Nova Motors", "Electric cars", 184.0, 1.5, 0.10),
    ("ORBT", "Orbit Systems", "Chips and phones", 212.0, 1.0, 0.12),
    ("LUNA", "Luna Foods", "Snacks and drinks", 58.0, 0.45, 0.05),
    ("PLSR", "Pulsar Games", "Video games", 36.0, 1.8, 0.08),
    ("HELI", "Helios Energy", "Solar power", 91.0, 1.3, 0.04),
    ("ATLS", "Atlas Freight", "Ships and trains", 127.0, 0.7, 0.06),
    ("COMT", "Comet Biotech", "Medicine", 14.0, 2.4, -0.03),
    ("STAR", "Starfund 8", "A bit of all of them", 100.0, 0.0, 0.0),
];
const START: i64 = 1_767_225_600; // 2026-01-01

fn hash(mut x: u64) -> f64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}
/// Smooth random curve through a random value every `step` seconds.
fn noise(seed: u64, step: f64, t: f64) -> f64 {
    let x = t / step;
    let (i, f) = (x.floor(), x - x.floor());
    let at = |i: f64| hash((i as i64 as u64).wrapping_add(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
    at(i) + (at(i + 1.0) - at(i)) * f * f * (3.0 - 2.0 * f)
}
/// Step in seconds and how far the price moves in it. Movement grows with the root of the time, as in real markets.
const LAYERS: [(f64, f64); 9] = [(10.0, 0.00025), (45.0, 0.0005), (240.0, 0.0011), (1500.0, 0.0026), (9000.0, 0.006), (50000.0, 0.014), (400000.0, 0.035), (2600000.0, 0.075), (15000000.0, 0.14)];

pub fn price(sym: &str, t: i64) -> Option<f64> {
    let i = COMPANIES.iter().position(|c| c.0 == sym)?;
    if sym == "STAR" { return Some(cents(COMPANIES[..7].iter().map(|c| raw(COMPANIES.iter().position(|x| x.0 == c.0).unwrap(), t) / c.3).sum::<f64>() / 7.0 * 100.0)); }
    Some(cents(raw(i, t)))
}
fn cents(v: f64) -> f64 { ((v * 100.0).round() / 100.0).max(0.01) }
fn raw(i: usize, t: i64) -> f64 {
    let (.., base, wild, grow) = COMPANIES[i];
    let s = (t - START) as f64;
    // a part of every move is shared by all companies: the mood of the market
    let moves: f64 = LAYERS.iter().enumerate().map(|(k, (step, amp))| amp * (0.85 * noise((i * 16 + k + 1) as u64, *step, s) + 0.45 * noise((900 + k) as u64, *step, s))).sum();
    // years ahead it must not run off: growth fades out
    let years = s / (365.25 * DAY as f64);
    base * (moves * wild + grow * years.min(8.0)).exp()
}

pub fn quote(sym: &str, now: i64) -> Option<Quote> {
    let last = price(sym, now)?;
    let half = (last * 0.0002).max(0.01);
    let day = now.div_euclid(DAY) * DAY;
    Some(Quote { last, bid: cents(last - half), ask: cents(last + half), at: now, prev_close: price(sym, day)?, day_start: day })
}

/// Bars of `step` seconds from `from` (rounded down) up to `now`.
pub fn bars(sym: &str, from: i64, now: i64, step: i64) -> Vec<Bar> {
    let mut out = Vec::new();
    let mut t = from.div_euclid(step) * step;
    let n = if step <= 60 { 6 } else { 24 };
    while t < now && out.len() < 20_000 {
        let end = (t + step).min(now);
        let p: Vec<f64> = (0..=n).filter_map(|k| price(sym, t + (end - t) * k / n)).collect();
        let Some((&o, &c)) = p.first().zip(p.last()) else { return out };
        out.push(Bar { t, o, h: p.iter().copied().fold(o, f64::max), l: p.iter().copied().fold(o, f64::min), c, v: 0.0 });
        t += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn behaves_like_a_market() {
        let now = START + 360 * DAY;
        for c in COMPANIES {
            assert_eq!(price(c.0, now), price(c.0, now));
            let mut moves = Vec::new();
            for d in 0..360 {
                let (a, b) = (price(c.0, START + d * DAY).unwrap(), price(c.0, START + (d + 1) * DAY).unwrap());
                assert!(a > 0.5 && a < 3000.0, "{} {a}", c.0);
                moves.push((b / a - 1.0).abs());
            }
            let avg = moves.iter().sum::<f64>() / 360.0;
            assert!((0.002..0.06).contains(&avg), "{} moves {avg} a day", c.0);
            let q = quote(c.0, now).unwrap();
            assert!(q.bid < q.last && q.last < q.ask);
        }
        assert!(price("AAPL", now).is_none());
    }
    #[test]
    fn bars_join_up() {
        let b = bars("NOVA", START + 1000, START + 1000 + 40 * 300, 300);
        for w in b.windows(2) { assert_eq!(w[0].c, w[1].o); assert_eq!(w[1].t - w[0].t, 300); }
        for x in &b { assert!(x.l <= x.o.min(x.c) && x.h >= x.o.max(x.c)); }
    }
}
