//! Countdown to one date: a name and a date in the widget's options.

use egui::{Align2, Rect, Ui, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::month::{civil_from_days, days_from_civil};
use crate::widgets::{Action, Data, MONTHS, local_parts};

/// "YYYY-M-D" (leading zeros optional) that names a real day.
pub fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let mut it = s.trim().split('-');
    let y: i32 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 { return None; }
    // a real day survives the round trip
    (civil_from_days(days_from_civil(y, m, d)) == (y, m, d)).then_some((y, m, d))
}

pub fn days_until(today: (i32, u32, u32), t: (i32, u32, u32)) -> i64 { days_from_civil(t.0, t.1, t.2) - days_from_civil(today.0, today.1, today.2) }

/// Big number and the words under it.
pub fn phrase(days: i64) -> (String, &'static str) {
    match days {
        0 => ("Today".into(), ""),
        1 => ("1".into(), "day to go"),
        -1 => ("1".into(), "day ago"),
        n if n > 0 => (n.to_string(), "days to go"),
        n => ((-n).to_string(), "days ago"),
    }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, _d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let name = if w.opts.text.trim().is_empty() { "Countdown" } else { w.opts.text.trim() };
    painter.text(r.left_top(), Align2::LEFT_TOP, super::elide(name, r.width(), 13.0), theme::font_bold(13.0), p.accent_text);
    let Some(t) = parse_date(&w.opts.date) else {
        let resp = ui.interact(r, ui.scope_id().with(("countdown-set", w.id)), egui::Sense::click());
        painter.text(r.left_top() + vec2(0.0, 26.0), Align2::LEFT_TOP, "Set a date in the\nwidget's options", theme::font(13.0), p.muted);
        if resp.clicked() { out.push(Action::Settings(Some(w.id))); }
        return;
    };
    let (y, m, d, ..) = local_parts(crate::util::now_ms());
    let days = days_until((y as i32, m as u32, d as u32), t);
    let (big, small) = phrase(days);
    let size = if big.len() > 3 { 44.0 } else { 60.0 };
    painter.text(r.left_top() + vec2(-2.0, 16.0), Align2::LEFT_TOP, &big, theme::font_light(size), if days == 0 { theme::GOOD } else { p.text });
    if !small.is_empty() { painter.text(r.left_top() + vec2(0.0, 18.0 + size * 1.25), Align2::LEFT_TOP, small, theme::font(13.0), p.text); }
    let wd = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][crate::widgets::month::weekday(t.0, t.1, t.2) as usize];
    painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, format!("{wd}, {} {} {}", t.2, MONTHS[t.1 as usize - 1], t.0), theme::font(12.0), p.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_days_over_the_new_year() {
        assert_eq!(days_until((2026, 12, 24), (2027, 1, 1)), 8);
        assert_eq!(days_until((2026, 12, 24), (2026, 12, 21)), -3);
    }

    #[test]
    fn phrases() {
        assert_eq!(phrase(0), ("Today".to_string(), ""));
        assert_eq!(phrase(1), ("1".to_string(), "day to go"));
        assert_eq!(phrase(8), ("8".to_string(), "days to go"));
        assert_eq!(phrase(-3), ("3".to_string(), "days ago"));
        assert_eq!(phrase(-1), ("1".to_string(), "day ago"));
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        for (date, name) in [("2027-01-01", "countdown-2x2"), ("", "countdown-empty-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Countdown, 2, 2);
            c.opts.text = "New Year".into();
            c.opts.date = date.into();
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
            crate::snapshot::save(name, iw, ih, &img);
        }
    }

    #[test]
    fn parses_only_real_dates() {
        assert_eq!(parse_date("2027-1-1"), Some((2027, 1, 1)));
        assert_eq!(parse_date(" 2027-01-01 "), Some((2027, 1, 1)));
        assert_eq!(parse_date("2027-02-30"), None);
        assert_eq!(parse_date("2028-02-29"), Some((2028, 2, 29)));
        assert_eq!(parse_date("2027-13-01"), None);
        assert_eq!(parse_date(""), None);
        assert_eq!(parse_date("soon"), None);
    }
}
