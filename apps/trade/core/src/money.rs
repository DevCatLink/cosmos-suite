//! Amounts as whole numbers, so that thousands of trades add up exactly: one unit is 1/100,000,000 of a dollar or
//! of a share (small enough for bitcoin and for coins worth fractions of a cent).

use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

const ONE: i128 = 100_000_000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Serialize, Deserialize, Hash)]
#[serde(transparent)]
pub struct Fx(pub i64);

fn clamp(v: i128) -> i64 { v.clamp(i64::MIN as i128, i64::MAX as i128) as i64 }
/// Rounds to the nearest unit, halves away from zero.
fn div(a: i128, b: i128) -> i128 { if b == 0 { return 0; } let (q, r) = (a / b, a % b); if r.abs() * 2 >= b.abs() { q + (a.signum() * b.signum()) } else { q } }

impl Fx {
    pub const ZERO: Fx = Fx(0);
    pub fn whole(v: i64) -> Fx { Fx(clamp(v as i128 * ONE)) }
    pub fn from_f64(v: f64) -> Fx { if v.is_finite() { Fx((v * ONE as f64).round() as i64) } else { Fx(0) } }
    pub fn f64(self) -> f64 { self.0 as f64 / ONE as f64 }
    pub fn times(self, o: Fx) -> Fx { Fx(clamp(div(self.0 as i128 * o.0 as i128, ONE))) }
    pub fn over(self, o: Fx) -> Fx { Fx(clamp(div(self.0 as i128 * ONE, o.0 as i128))) }
    /// `self * a / b` without rounding in between.
    pub fn part(self, a: Fx, b: Fx) -> Fx { Fx(clamp(div(self.0 as i128 * a.0 as i128, b.0 as i128))) }
    /// Rounded to whole cents, for fees and cash.
    pub fn cents(self) -> Fx { Fx(clamp(div(self.0 as i128, ONE / 100) * (ONE / 100))) }
    /// The largest amount of whole units not above this one.
    pub fn floor(self) -> Fx { Fx((self.0 as i128).div_euclid(ONE) as i64 * ONE as i64) }
    pub fn positive(self) -> bool { self.0 > 0 }
    pub fn abs(self) -> Fx { Fx(self.0.saturating_abs()) }

    /// What a person types: "1234.5", "1,234.50", and the German "1.234,50" or "0,5".
    pub fn parse(s: &str) -> Option<Fx> {
        let s: String = s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '$' | '\'' | '_')).collect();
        if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') { return None; }
        let (dots, commas) = (s.matches('.').count(), s.matches(',').count());
        let grouped = |sep: char| { let mut p = s.split(sep); let first = p.next().unwrap_or(""); (1..=3).contains(&first.len()) && first != "0" && p.all(|g| g.len() == 3) };
        let decimal = match (dots, commas) {
            (0, 0) => None,
            (1, 0) => Some('.'),
            (0, 1) => if grouped(',') { return None } else { Some(',') }, // "1,234" could be either: ask again
            (_, 0) => if grouped('.') { None } else { return None },
            (0, _) => if grouped(',') { None } else { return None },
            _ => { // both: the last one is the decimal sign, and it may stand there only once
                let d = if s.rfind('.') > s.rfind(',') { '.' } else { ',' };
                if s.matches(d).count() != 1 { return None; }
                let o = if d == '.' { ',' } else { '.' };
                let int = s.split(d).next().unwrap_or("");
                let mut p = int.split(o);
                if !(1..=3).contains(&p.next().unwrap_or("").len()) || !p.all(|g| g.len() == 3) { return None; }
                Some(d)
            }
        };
        let (int, frac) = match decimal { Some(d) => s.split_once(d)?, None => (s.as_str(), "") };
        let int: String = int.chars().filter(char::is_ascii_digit).collect();
        if int.is_empty() && frac.is_empty() || int.len() > 11 || !frac.bytes().all(|b| b.is_ascii_digit()) { return None; }
        let i: i128 = if int.is_empty() { 0 } else { int.parse().ok()? };
        let f: String = frac.chars().chain(std::iter::repeat('0')).take(8).collect();
        i64::try_from(i * ONE + f.parse::<i128>().ok()?).ok().map(Fx)
    }

    /// As plain text without trailing zeros, for an input field or a CSV file.
    pub fn plain(self) -> String {
        let a = (self.0 as i128).abs();
        let mut s = format!("{}{}.{:08}", if self.0 < 0 { "-" } else { "" }, a / ONE, a % ONE);
        while s.ends_with('0') { s.pop(); }
        if s.ends_with('.') { s.pop(); }
        s
    }
}

impl Add for Fx { type Output = Fx; fn add(self, o: Fx) -> Fx { Fx(self.0.saturating_add(o.0)) } }
impl Sub for Fx { type Output = Fx; fn sub(self, o: Fx) -> Fx { Fx(self.0.saturating_sub(o.0)) } }
impl Neg for Fx { type Output = Fx; fn neg(self) -> Fx { Fx(self.0.saturating_neg()) } }
impl AddAssign for Fx { fn add_assign(&mut self, o: Fx) { *self = *self + o; } }
impl SubAssign for Fx { fn sub_assign(&mut self, o: Fx) { *self = *self - o; } }
impl std::iter::Sum for Fx { fn sum<I: Iterator<Item = Fx>>(i: I) -> Fx { i.fold(Fx::ZERO, |a, b| a + b) } }

fn group(i: u128) -> String {
    let s = i.to_string();
    let mut o = String::new();
    for (n, c) in s.chars().enumerate() { if n > 0 && (s.len() - n) % 3 == 0 { o.push(','); } o.push(c); }
    o
}

/// "$1,234.50"; prices under a dollar show the digits that matter.
pub fn usd(v: f64) -> String {
    let a = v.abs();
    let d = if a == 0.0 || a >= 1.0 { 2 } else if a >= 0.01 { 4 } else { 8 };
    let s = format!("{a:.d$}");
    let (i, f) = s.split_once('.').unwrap_or((&s, "00"));
    let zero = s.bytes().all(|b| matches!(b, b'0' | b'.'));
    format!("{}${}.{f}", if v < 0.0 && !zero { "\u{2212}" } else { "" }, group(i.parse().unwrap_or(0)))
}
/// An amount of money (not a price): always two decimals.
pub fn cash(v: f64) -> String {
    let c = (v * 100.0).round() / 100.0;
    if c.abs() < 0.005 { "$0.00".into() } else if c.abs() < 1.0 { format!("{}${:.2}", if c < 0.0 { "\u{2212}" } else { "" }, c.abs()) } else { usd(c) }
}
/// With a sign in front: "+$12.00", "−$3.10".
pub fn signed(v: f64) -> String { let s = cash(v); if v >= 0.005 { format!("+{s}") } else { s } }
pub fn pct(v: f64) -> String { if v.abs() < 0.005 { "0.00%".into() } else { format!("{}{}%", if v > 0.0 { "+" } else { "\u{2212}" }, grouped(v.abs(), 2)) } }
fn grouped(v: f64, d: usize) -> String { let s = format!("{v:.d$}"); match s.split_once('.') { Some((i, f)) => format!("{}.{f}", group(i.parse().unwrap_or(0))), None => group(s.parse().unwrap_or(0)) } }
/// A number of shares: "1,200", "0.0525".
pub fn shares(q: Fx) -> String { let p = q.plain(); let (n, p) = match p.strip_prefix('-') { Some(r) => ("\u{2212}", r.to_string()), None => ("", p) }; match p.split_once('.') { Some((i, f)) => format!("{n}{}.{f}", group(i.parse().unwrap_or(0))), None => format!("{n}{}", group(p.parse().unwrap_or(0))) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_numbers() {
        let p = |s: &str| Fx::parse(s).map(|f| f.plain());
        for (a, b) in [("5", "5"), ("0.5", "0.5"), ("0,5", "0.5"), ("0,125", "0.125"), ("1234.5", "1234.5"), ("1,234.50", "1234.5"), ("1.234,50", "1234.5"), ("$ 12", "12"), (".5", "0.5"), ("1,234,567", "1234567"), ("1.234.567", "1234567"), ("0.000000019", "0.00000001")] { assert_eq!(p(a).as_deref(), Some(b), "{a}"); }
        for bad in ["", "abc", "-5", "1,234", "1.2.3", "1,2,3", "1e5", ".", "12,34.5", "999999999999"] { assert_eq!(p(bad), None, "{bad}"); }
    }
    #[test]
    fn shown_numbers() {
        assert_eq!(usd(1234567.891), "$1,234,567.89");
        assert_eq!(usd(0.1234), "$0.1234");
        assert_eq!(usd(0.00001234), "$0.00001234");
        assert_eq!(cash(-0.001), "$0.00");
        assert_eq!(signed(-1234.5), "\u{2212}$1,234.50");
        assert_eq!(signed(0.5), "+$0.50");
        assert_eq!(pct(-1.234), "\u{2212}1.23%");
        assert_eq!(shares(Fx::parse("1234.5").unwrap()), "1,234.5");
        assert_eq!(shares(Fx::whole(1200)), "1,200");
    }
    #[test]
    fn rounding() {
        assert_eq!(Fx::whole(10).over(Fx::whole(3)).times(Fx::whole(3)).cents(), Fx::whole(10));
        assert_eq!(Fx::parse("2.005").unwrap().cents().plain(), "2.01");
        assert_eq!(Fx::parse("7.9").unwrap().floor(), Fx::whole(7));
    }
}
