//! The play-money race: Cosmos AI against a simple rule against just holding. Three accounts of their own, the same
//! markets, days, prices and cost. Everything is worked out again from the list of decisions, so that is all there
//! is to save. The rule and the arithmetic are those of the trial on past prices (27 December 2026).

use serde::{Deserialize, Serialize};

use crate::time::DAY;
use crate::{Class, gold};

/// Play money for each racer, a third of it for each market. Nothing is moved between the markets.
pub const START: f64 = 10_000.0;
/// Fee and spread of a trade, as a part of its value.
pub const COST: f64 = 0.0015;
pub const MARKETS: [(&str, &str, Class); 3] = [("BTC/USD", "Bitcoin", Class::Crypto), ("ETH/USD", "Ether", Class::Crypto), (gold::SYMBOL, "Gold", Class::Metal)];
pub const RACERS: [&str; 3] = ["Cosmos AI", "Rule", "Hold"];

/// One finished day (days since 1970) and its last price.
pub type Close = (i64, f64);

/// What happened on one day.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Round {
    pub at: i64,
    /// The finished day (UTC) that was decided on.
    pub day: i64,
    /// The finished day of each market; None: it was closed or had nothing new, and nobody traded it.
    pub bars: [Option<i64>; 3],
    /// Everybody's price.
    pub price: [f64; 3],
    /// Percent of a market's third, by racer and market.
    pub targets: [[u8; 3]; 3],
    /// The AI's answer couldn't be used, so it changed nothing.
    #[serde(default)]
    pub unreadable: bool,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub model: String,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Race { pub started: i64, pub rounds: Vec<Round> }

#[derive(Clone, Debug, PartialEq)]
pub struct Book { pub cash: [f64; 3], pub held: [f64; 3], pub target: [u8; 3], pub trades: u32, pub cost: f64 }
impl Default for Book { fn default() -> Self { Book { cash: [START / 3.0; 3], held: [0.0; 3], target: [0; 3], trades: 0, cost: 0.0 } } }
impl Book {
    fn fill(&mut self, m: usize, target: u8, price: f64) {
        if target == self.target[m] || price <= 0.0 { return; }
        let mut by = (self.cash[m] + self.held[m] * price) * target as f64 / 100.0 - self.held[m] * price;
        if by > 0.0 { by = by.min(self.cash[m] / (1.0 + COST)); }
        let fee = by.abs() * COST;
        self.held[m] += by / price;
        self.cash[m] -= by + fee;
        if target == 0 { self.cash[m] += self.held[m] * price; self.held[m] = 0.0; }
        self.target[m] = target;
        self.trades += 1;
        self.cost += fee;
    }
    pub fn value(&self, price: [f64; 3]) -> f64 { (0..3).map(|m| self.cash[m] + self.held[m] * price[m]).sum() }
}

pub fn sma(c: &[f64], n: usize) -> Option<f64> { (c.len() >= n).then(|| c[c.len() - n..].iter().sum::<f64>() / n as f64) }
fn ema(c: &[f64], n: usize) -> Option<f64> {
    let k = 2.0 / (n as f64 + 1.0);
    (c.len() >= n).then(|| c[n..].iter().fold(c[..n].iter().sum::<f64>() / n as f64, |e, x| e + k * (x - e)))
}
/// The 12-day less the 26-day average.
pub fn macd(c: &[f64]) -> Option<f64> { Some(ema(c, 12)? - ema(c, 26)?) }
/// Wilder's. The start matters for months, so give it all days there are.
pub fn rsi(c: &[f64]) -> Option<f64> {
    const N: usize = 14;
    if c.len() <= N { return None; }
    let d: Vec<f64> = c.windows(2).map(|w| w[1] - w[0]).collect();
    let (mut up, mut down) = (d[..N].iter().map(|d| d.max(0.0)).sum::<f64>() / N as f64, d[..N].iter().map(|d| (-d).max(0.0)).sum::<f64>() / N as f64);
    for d in &d[N..] { up = (up * (N - 1) as f64 + d.max(0.0)) / N as f64; down = (down * (N - 1) as f64 + (-d).max(0.0)) / N as f64; }
    Some(if down == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + up / down) })
}
/// Highest and lowest price of the last `n` days, from each day's high and low.
pub fn reach(d: &[(f64, f64)], n: usize) -> Option<(f64, f64)> { (d.len() >= n).then(|| d[d.len() - n..].iter().fold((f64::MIN, f64::MAX), |a, x| (a.0.max(x.0), a.1.min(x.1)))) }
/// How far the price swings in a day on average, in per cent of the close: high less low over the last `n` days.
pub fn swing(d: &[(f64, f64)], c: &[f64], n: usize) -> Option<f64> { (d.len() >= n && c.len() >= n).then(|| d[d.len() - n..].iter().zip(&c[c.len() - n..]).map(|(d, c)| (d.0 - d.1) / c).sum::<f64>() / n as f64 * 100.0) }
/// In when the price is above its 20-day average and RSI above 50, out when it is below the average, else as it is.
pub fn rule(c: &[f64], now: u8) -> Option<u8> {
    let (last, avg) = (*c.last()?, sma(c, 20)?);
    Some(if last < avg { 0 } else if rsi(c)? > 50.0 { 100 } else { now })
}

/// The last finished day in UTC.
pub fn last_day(now: i64) -> i64 { now.div_euclid(DAY) - 1 }
/// The last session of gold that is over.
pub fn gold_done(now: i64) -> i64 {
    let s = gold::last_session(now);
    if s.close <= now { s.day } else { gold::last_session(s.open - 1).day }
}

impl Race {
    pub fn new(now: i64) -> Race { Race { started: now, rounds: Vec::new() } }
    /// The finished day of a market that waits for a decision. `closes`: what is known of it.
    pub fn due(&self, m: usize, closes: &[Close], open: bool, now: i64) -> Option<i64> {
        let want = if MARKETS[m].2 == Class::Metal { gold_done(now) } else { last_day(now) };
        let used = self.rounds.iter().rev().find_map(|r| r.bars[m]);
        (open && used.is_none_or(|u| u < want) && closes.iter().any(|c| c.0 == want)).then_some(want)
    }
    pub fn decided(&self) -> Option<i64> { self.rounds.last().map(|r| r.day) }
    /// The price at which a racer went into a market it is still in. Buying more later doesn't change it.
    pub fn entry(&self, who: usize, m: usize) -> Option<f64> {
        let mut at = None;
        for r in &self.rounds { if r.targets[who][m] == 0 { at = None; } else if at.is_none() && r.bars[m].is_some() { at = Some(r.price[m]); } }
        at
    }
    pub fn books(&self) -> [Book; 3] { self.books_at(i64::MAX) }
    fn books_at(&self, t: i64) -> [Book; 3] {
        let mut b: [Book; 3] = Default::default();
        for r in self.rounds.iter().take_while(|r| r.at < t) { for (who, b) in b.iter_mut().enumerate() { for m in 0..3 { if r.bars[m].is_some() { b.fill(m, r.targets[who][m], r.price[m]); } } } }
        b
    }
    /// What each racer had at the start, at the end of every day since, and now. `now`: time and prices.
    pub fn curve(&self, closes: &[Vec<Close>; 3], now: (i64, [Option<f64>; 3])) -> Vec<(i64, [f64; 3])> {
        let mut out = vec![(self.started, [START; 3])];
        let mut price: [Option<f64>; 3] = [None; 3];
        for d in self.started.div_euclid(DAY)..now.0.div_euclid(DAY) {
            let end = (d + 1) * DAY;
            let b = self.books_at(end);
            for m in 0..3 {
                // a market that was closed keeps its last price; the first day may have only the price of the trade
                let traded = self.rounds.iter().rev().find(|r| r.at < end && r.bars[m].is_some());
                let close = closes[m].iter().rev().find(|c| c.0 <= d);
                price[m] = match (traded, close) { (Some(r), Some(c)) if (c.0 + 1) * DAY <= r.at => Some(r.price[m]), (_, Some(c)) => Some(c.1), (Some(r), None) => Some(r.price[m]), _ => price[m] };
            }
            // a point without a price would be a wrong one
            if b.iter().all(|b| (0..3).all(|m| b.held[m] == 0.0 || price[m].is_some())) { out.push((end, std::array::from_fn(|i| b[i].value(price.map(|p| p.unwrap_or(0.0)))))); }
        }
        let b = self.books();
        let last: [Option<f64>; 3] = std::array::from_fn(|m| now.1[m].or(price[m]).or_else(|| self.rounds.iter().rev().find(|r| r.bars[m].is_some()).map(|r| r.price[m])));
        if b.iter().all(|b| (0..3).all(|m| b.held[m] == 0.0 || last[m].is_some())) { out.push((now.0.max(out.last().unwrap().0), std::array::from_fn(|i| b[i].value(last.map(|p| p.unwrap_or(0.0)))))); }
        out
    }
}
/// The deepest fall from a high, in percent (0 or less).
pub fn worst(curve: &[(i64, [f64; 3])], who: usize) -> f64 {
    let (mut top, mut low) = (START, 0.0f64);
    for (_, v) in curve { top = top.max(v[who]); low = low.min(v[who] / top - 1.0); }
    low * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{days, parse_rfc3339};
    fn t(s: &str) -> i64 { parse_rfc3339(s).unwrap() }
    /// The same made-up prices as in the check of race.py.
    fn made_up(m: usize) -> Vec<f64> { (0..300).map(|i| { let x = i as f64; (100.0 + 20.0 * (x / 17.0 + m as f64).sin() + 7.0 * (x / 3.3).sin() + 0.05 * x) * [500.0, 20.0, 35.0][m] }).collect() }
    #[test]
    fn like_the_trial() {
        let c: Vec<Vec<f64>> = (0..3).map(made_up).collect();
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} {b}");
        near(sma(&c[0], 20).unwrap(), SMA);
        near(rsi(&c[0]).unwrap(), RSI);
        near(macd(&c[0]).unwrap(), MACD);
        let mut r = Race::new(0);
        let (mut ai, mut rl) = ([0u8; 3], [0u8; 3]);
        for i in 60..299 {
            for m in 0..3 { ai[m] = [0, 50, 100, 50, 0, 100][(i / 5 + m) % 6]; rl[m] = rule(&c[m][..=i], rl[m]).unwrap(); }
            r.rounds.push(Round { at: i as i64 * DAY, day: i as i64, bars: [Some(i as i64); 3], price: std::array::from_fn(|m| c[m][i + 1] * 1.01), targets: [ai, rl, [100; 3]], unreadable: false, why: String::new(), model: String::new() });
        }
        let end = std::array::from_fn(|m| c[m][299]);
        for (b, (v, n, cost)) in r.books().iter().zip(TRIAL) { near(b.value(end), v); assert_eq!(b.trades, n); near(b.cost, cost); }
    }
    // Made with race.py of the trial.
    const SMA: f64 = 48064.449504218166;
    const RSI: f64 = 44.29828595918995;
    const MACD: f64 = -884.7479051637129;
    const TRIAL: [(f64, u32, f64); 3] = [(10736.995859729679, 143, 520.176848844162), (15983.328115956025, 33, 207.2487260557665), (13127.125495792949, 3, 14.977533699450824)];

    #[test]
    fn days_that_are_due() {
        let closes: [Vec<Close>; 3] = [(18, 27), (18, 27), (18, 24)].map(|(a, b)| (a..=b).map(|d| (days(2026, 12, d), 100.0)).collect());
        let mut r = Race::new(t("2026-12-27T10:00:00Z"));
        let now = t("2026-12-27T10:00:00Z");
        assert_eq!(r.due(0, &closes[0], true, now), Some(days(2026, 12, 26)));
        // gold is closed, then opens on Sunday evening with Thursday's bar (Friday was Christmas)
        assert_eq!(r.due(2, &closes[2], false, now), None);
        let evening = t("2026-12-27T23:30:00Z");
        assert_eq!(r.due(2, &closes[2], true, evening), Some(days(2026, 12, 24)));
        r.rounds.push(Round { at: evening, day: days(2026, 12, 26), bars: [Some(days(2026, 12, 26)), Some(days(2026, 12, 26)), Some(days(2026, 12, 24))], price: [100.0; 3], targets: [[50; 3], [0; 3], [100; 3]], unreadable: false, why: String::new(), model: String::new() });
        assert_eq!(r.due(0, &closes[0], true, evening), None);
        // after midnight UTC the coins are due again, gold isn't: Monday isn't over
        let next = t("2026-12-28T00:05:00Z");
        assert_eq!((r.due(0, &closes[0], true, next), r.due(2, &closes[2], true, next)), (Some(days(2026, 12, 27)), None));
        assert_eq!(gold_done(t("2026-12-28T22:30:00Z")), days(2026, 12, 28));
        // no price of the day, no decision
        assert_eq!(r.due(1, &closes[1][..9], true, next), None);
    }
    #[test]
    fn curve_over_days() {
        let start = t("2026-12-20T10:00:00Z");
        let d = |n| days(2026, 12, n);
        let closes: [Vec<Close>; 3] = [vec![(d(19), 90.0), (d(20), 100.0), (d(21), 110.0)], vec![(d(19), 10.0), (d(20), 10.0), (d(21), 10.0)], vec![(d(18), 50.0), (d(21), 50.0)]];
        let mut r = Race::new(start);
        r.rounds.push(Round { at: start + 60, day: d(19), bars: [Some(d(19)), Some(d(19)), None], price: [100.0, 10.0, 0.0], targets: [[0; 3], [0; 3], [100; 3]], unreadable: false, why: String::new(), model: String::new() });
        let c = r.curve(&closes, (t("2026-12-22T09:00:00Z"), [Some(120.0), Some(10.0), None]));
        assert_eq!(c.len(), 4);
        assert_eq!((c[0].1, c[3].1[0]), ([START; 3], START));
        // held since the first day: two thirds are in, gold was closed and is still cash
        let fee = START / 3.0 * (1.0 - 1.0 / (1.0 + COST));
        assert!((c[1].1[2] - (START - 2.0 * fee)).abs() < 1e-6);
        assert!((c[2].1[2] - (START - 2.0 * fee + (START / 3.0 - fee) * 0.1)).abs() < 1e-6);
        assert!((c[3].1[2] - (START - 2.0 * fee + (START / 3.0 - fee) * 0.2)).abs() < 1e-6);
        assert!(worst(&c, 2) < 0.0 && worst(&c, 2) > -0.2);
    }
    #[test]
    fn highs_swings_and_entry() {
        let (c, d) = (vec![10.0, 20.0, 40.0], vec![(11.0, 9.0), (22.0, 20.0), (44.0, 36.0)]);
        assert_eq!(reach(&d, 2), Some((44.0, 20.0)));
        assert!((swing(&d, &c, 2).unwrap() - 15.0).abs() < 1e-9);
        assert_eq!((reach(&d, 4), swing(&d, &c, 4)), (None, None));
        let round = |t: u8, p: f64, due: bool| Round { at: 0, day: 0, bars: [due.then_some(0); 3], price: [p; 3], targets: [[t; 3]; 3], unreadable: false, why: String::new(), model: String::new() };
        let mut r = Race { started: 0, rounds: vec![round(50, 5.0, true)] };
        assert_eq!(r.entry(0, 1), Some(5.0));
        r.rounds.push(round(100, 6.0, true));
        assert_eq!(r.entry(0, 1), Some(5.0));
        r.rounds.push(round(0, 7.0, true));
        assert_eq!(r.entry(0, 1), None);
        r.rounds.push(round(100, 8.0, true));
        r.rounds.push(round(100, 0.0, false));
        assert_eq!(r.entry(0, 1), Some(8.0));
    }
}
