//! Dates, and when the US stock exchanges are open. Times are Unix seconds; exchange time is New York's.

use serde::{Deserialize, Serialize};

pub const MIN: i64 = 60;
pub const HOUR: i64 = 3600;
pub const DAY: i64 = 86400;

/// Days since 1970 for a date (Howard Hinnant's civil calendar formula).
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}
pub fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}
/// 0 = Sunday.
pub fn weekday(days: i64) -> i64 { (days + 4).rem_euclid(7) }

pub fn ymd(days: i64) -> String { let (y, m, d) = date(days); format!("{y:04}-{m:02}-{d:02}") }
pub fn parse_ymd(s: &str) -> Option<i64> {
    let mut p = s.get(..10)?.split('-');
    let (y, m, d) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days(y, m, d))
}
pub fn rfc3339(t: i64) -> String { let s = t.rem_euclid(DAY); format!("{}T{:02}:{:02}:{:02}Z", ymd(t.div_euclid(DAY)), s / HOUR, s / 60 % 60, s % 60) }
/// "2026-12-24T14:30:00.123Z" or with an offset like "-05:00".
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let d = parse_ymd(s)?;
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let t = d * DAY + n(11..13)? * HOUR + n(14..16)? * 60 + n(17..19)?;
    let rest = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    match rest.as_bytes().first() {
        Some(b'Z') | None => Some(t),
        Some(c @ (b'+' | b'-')) => { let o = rest.get(1..3)?.parse::<i64>().ok()? * HOUR + rest.get(4..6)?.parse::<i64>().ok()? * 60; Some(if *c == b'+' { t - o } else { t + o }) }
        _ => None,
    }
}

/// New York's distance from UTC on a day: summer time from the second Sunday in March to the first in November.
fn ny_offset(day: i64) -> i64 {
    let (y, ..) = date(day);
    let sunday = |m: i64, nth: i64| { let f = days(y, m, 1); f + (7 - weekday(f)) % 7 + (nth - 1) * 7 };
    if day >= sunday(3, 2) && day < sunday(11, 1) { -4 * HOUR } else { -5 * HOUR }
}
/// The date in New York.
pub fn ny_day(t: i64) -> i64 { (t - 5 * HOUR + (ny_offset((t - 5 * HOUR).div_euclid(DAY)) + 5 * HOUR)).div_euclid(DAY) }
/// A time of day (seconds) in New York as Unix time.
pub fn ny_time(day: i64, secs: i64) -> i64 { day * DAY + secs - ny_offset(day) }

/// One trading day; open and close in Unix seconds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Session { pub day: i64, pub open: i64, pub close: i64 }

/// The exchange's calendar, with holidays and short days. Days it doesn't cover: Monday to Friday, 9:30 to 16:00.
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Hours { pub from: i64, pub to: i64, pub sessions: Vec<Session> }

impl Hours {
    pub fn covers(&self, day: i64) -> bool { !self.sessions.is_empty() && (self.from..=self.to).contains(&day) }
    pub fn session(&self, day: i64) -> Option<Session> {
        if self.covers(day) { return self.sessions.iter().find(|s| s.day == day).copied(); }
        (1..=5).contains(&weekday(day)).then(|| Session { day, open: ny_time(day, 9 * HOUR + 30 * MIN), close: ny_time(day, 16 * HOUR) })
    }
    pub fn is_open(&self, t: i64) -> bool { self.session(ny_day(t)).is_some_and(|s| (s.open..s.close).contains(&t)) }
    /// The session that is running, or the next one.
    pub fn next(&self, t: i64) -> Option<Session> { let d = ny_day(t); (d..d + 14).filter_map(|d| self.session(d)).find(|s| s.close > t) }
    /// Whether any trading happened between two moments.
    pub fn traded_between(&self, a: i64, b: i64) -> bool { self.next(a).is_some_and(|s| s.open.max(a) < b) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates() {
        for d in [-1000, 0, 59, 60, 11016, 20000, 20813] { let (y, m, dd) = date(d); assert_eq!(days(y, m, dd), d); }
        assert_eq!(ymd(days(2028, 2, 29)), "2028-02-29");
        assert_eq!(weekday(days(2026, 12, 26)), 6);
        assert_eq!(parse_rfc3339("2026-12-24T14:30:00.123456Z"), Some(days(2026, 12, 24) * DAY + 14 * HOUR + 1800));
        assert_eq!(parse_rfc3339("2026-12-24T09:30:00-05:00"), parse_rfc3339("2026-12-24T14:30:00Z"));
        assert_eq!(parse_rfc3339("nonsense"), None);
        assert_eq!(rfc3339(parse_rfc3339("2026-03-08T07:01:02Z").unwrap()), "2026-03-08T07:01:02Z");
    }
    #[test]
    fn new_york() {
        let t = |s| parse_rfc3339(s).unwrap();
        let h = Hours::default();
        // winter: 14:30 UTC, summer: 13:30 UTC
        assert!(!h.is_open(t("2026-12-23T14:29:59Z")) && h.is_open(t("2026-12-23T14:30:00Z")) && !h.is_open(t("2026-12-23T21:00:00Z")));
        assert!(!h.is_open(t("2026-07-06T13:29:59Z")) && h.is_open(t("2026-07-06T13:30:00Z")) && !h.is_open(t("2026-07-06T20:00:00Z")));
        // the week in which only the US has changed its clocks
        assert!(h.is_open(t("2026-03-09T13:30:00Z")) && !h.is_open(t("2026-03-06T13:30:00Z")));
        assert!(!h.is_open(t("2026-12-26T15:00:00Z")));
        assert_eq!(ny_day(t("2026-12-24T04:59:00Z")), days(2026, 12, 23));
        assert_eq!(ny_day(t("2026-07-24T04:01:00Z")), days(2026, 7, 24));
    }
    #[test]
    fn holidays() {
        let d = days(2026, 12, 24);
        let h = Hours { from: d, to: d + 6, sessions: vec![Session { day: d, open: ny_time(d, 34200), close: ny_time(d, 13 * HOUR) }, Session { day: d + 4, open: ny_time(d + 4, 34200), close: ny_time(d + 4, 16 * HOUR) }] };
        assert!(!h.is_open(ny_time(d, 14 * HOUR)));       // half day
        assert!(!h.is_open(ny_time(d + 1, 12 * HOUR)));   // Christmas, a Friday
        assert_eq!(h.next(ny_time(d, 14 * HOUR)).unwrap().day, d + 4);
        assert!(!h.traded_between(ny_time(d, 14 * HOUR), ny_time(d + 4, 9 * HOUR)));
        assert!(h.traded_between(ny_time(d, 12 * HOUR), ny_time(d + 1, 9 * HOUR)));
    }
}
