//! Month calendar: works without a phone, with ISO week numbers and the
//! public holidays kept everywhere in Germany. 4×3 and larger: the month; 2×2: today.

use egui::{Align2, Rect, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::{Action, Data, MONTHS, local_parts};

/// Easter Sunday (month, day), Gregorian calendar (anonymous Gregorian algorithm).
pub fn easter(y: i32) -> (u32, u32) {
    let a = y % 19;
    let (b, c) = (y / 100, y % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let month = (h + l - 7 * m + 114) / 31;
    let day = (h + l - 7 * m + 114) % 31 + 1;
    (month as u32, day as u32)
}

/// Days since 1970-01-01 of a civil date (Howard Hinnant's days_from_civil).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y as i64 - 1 } else { y as i64 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Civil date of a day number since 1970-01-01.
pub fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32)
}

/// 0 = Monday … 6 = Sunday.
pub fn weekday(y: i32, m: u32, d: u32) -> u32 { (days_from_civil(y, m, d) + 3).rem_euclid(7) as u32 }

/// ISO 8601 week number: the week of the Thursday of that week, counted in that Thursday's year.
pub fn iso_week(y: i32, m: u32, d: u32) -> u32 {
    let z = days_from_civil(y, m, d);
    let thursday = z - weekday(y, m, d) as i64 + 3;
    let (ty, _, _) = civil_from_days(thursday);
    ((thursday - days_from_civil(ty, 1, 1)) / 7 + 1) as u32
}

/// Germany-wide public holidays of a year: (month, day, name), in date order.
pub fn holidays(y: i32) -> Vec<(u32, u32, &'static str)> {
    let (em, ed) = easter(y);
    let e = days_from_civil(y, em, ed);
    let at = |off: i64| { let (_, m, d) = civil_from_days(e + off); (m, d) };
    let mut v = vec![(1, 1, "New Year's Day"), (5, 1, "Labour Day"), (10, 3, "German Unity Day"), (12, 25, "Christmas Day"), (12, 26, "2nd Christmas Day")];
    for (off, name) in [(-2, "Good Friday"), (1, "Easter Monday"), (39, "Ascension Day"), (50, "Whit Monday")] {
        let (m, d) = at(off);
        v.push((m, d, name));
    }
    v.sort();
    v
}

/// The weeks shown for a month, Monday first, with the neighbour months' days filling the edges.
pub fn grid(y: i32, m: u32) -> Vec<[(i32, u32, u32); 7]> {
    let first = days_from_civil(y, m, 1);
    let start = first - weekday(y, m, 1) as i64;
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    let end = days_from_civil(ny, nm, 1); // exclusive
    let mut weeks = Vec::new();
    let mut z = start;
    while z < end {
        let mut w = [(0, 0, 0); 7];
        for (i, c) in w.iter_mut().enumerate() { *c = civil_from_days(z + i as i64); }
        weeks.push(w);
        z += 7;
    }
    weeks
}

/// The next holiday from a date on (this year or next): (month, day, name, days away).
pub fn next_holiday(y: i32, m: u32, d: u32) -> Option<(u32, u32, &'static str, i64)> {
    let today = days_from_civil(y, m, d);
    [y, y + 1].into_iter().flat_map(|yy| holidays(yy).into_iter().map(move |h| (yy, h)))
        .map(|(yy, (hm, hd, n))| (hm, hd, n, days_from_civil(yy, hm, hd) - today))
        .find(|h| h.3 >= 0)
}

fn is_holiday(y: i32, m: u32, d: u32) -> Option<&'static str> { holidays(y).into_iter().find(|h| (h.0, h.1) == (m, d)).map(|h| h.2) }

const WD: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const WD_LONG: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS_LONG: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, _d: &Data, _out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let (ty, tm, td, ..) = local_parts(crate::util::now_ms());
    let (ty, tm, td) = (ty as i32, tm as u32, td as u32);
    if w.w < 3 || w.h < 3 {
        // today: weekday, big day, month and week, next holiday
        let wd = weekday(ty, tm, td) as usize;
        painter.text(r.left_top(), Align2::LEFT_TOP, WD_LONG[wd], theme::font_bold(13.0), p.accent_text);
        painter.text(r.left_top() + vec2(-2.0, 14.0), Align2::LEFT_TOP, td.to_string(), theme::font_light(60.0), p.text);
        painter.text(r.left_top() + vec2(0.0, 92.0), Align2::LEFT_TOP, format!("{} · Week {}", MONTHS_LONG[tm as usize - 1], iso_week(ty, tm, td)), theme::font(14.0), p.text);
        if let Some((hm, hd, name, days)) = next_holiday(ty, tm, td) && days <= 30 {
            let when = match days { 0 => "Today".to_string(), 1 => "Tomorrow".to_string(), _ => format!("{} {}", hd, MONTHS[hm as usize - 1]) };
            painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, super::elide(&format!("{when}: {name}"), r.width(), 12.0), theme::font(12.0), theme::ATTN);
        }
        return;
    }
    // month view, with ‹ › to page (kept per widget in egui memory)
    let key = ui.scope_id().with(("month-offset", w.id));
    let mut off: i32 = ui.data(|m| m.get_temp(key)).unwrap_or(0);
    let mi = ty * 12 + tm as i32 - 1 + off;
    let (y, m) = (mi.div_euclid(12), mi.rem_euclid(12) as u32 + 1);
    painter.text(r.left_top(), Align2::LEFT_TOP, format!("{} {}", MONTHS_LONG[m as usize - 1], y), theme::font_bold(13.0), p.accent_text);
    for (i, (glyph, step)) in [("\u{E76B}", -1), ("\u{E76C}", 1)].into_iter().enumerate() {
        let c = pos2(r.right() - 34.0 + i as f32 * 24.0, r.top() + 8.0);
        let resp = ui.interact(Rect::from_center_size(c, vec2(22.0, 22.0)), key.with(i), egui::Sense::click());
        if resp.hovered() { painter.circle_filled(c, 11.0, egui::Color32::from_white_alpha(24)); }
        painter.text(c, Align2::CENTER_CENTER, glyph, theme::font(12.0), p.muted);
        if resp.clicked() { off += step; }
    }
    if off != 0 {
        let resp = ui.interact(Rect::from_min_size(r.left_top(), vec2(140.0, 18.0)), key.with("today"), egui::Sense::click());
        if resp.clicked() { off = 0; }
    }
    ui.data_mut(|d| d.insert_temp(key, off));
    let weeks = grid(y, m);
    let top = r.top() + 26.0;
    let footer = 18.0;
    let col = r.width() / 8.0;
    let row = ((r.bottom() - footer - top - 18.0) / weeks.len() as f32).min(36.0);
    painter.text(pos2(r.left() + col * 0.5, top), Align2::CENTER_TOP, "Wk", theme::font(11.0), p.muted);
    for (i, n) in WD.iter().enumerate() {
        painter.text(pos2(r.left() + col * (i as f32 + 1.5), top), Align2::CENTER_TOP, *n, theme::font(11.0), p.muted);
    }
    for (wi, wk) in weeks.iter().enumerate() {
        let cy = top + 18.0 + row * (wi as f32 + 0.5);
        let (a, b, c) = wk[3]; // the Thursday names the week
        painter.text(pos2(r.left() + col * 0.5, cy), Align2::CENTER_CENTER, iso_week(a, b, c).to_string(), theme::font(11.0), p.muted);
        for (i, &(dy, dm, dd)) in wk.iter().enumerate() {
            let c = pos2(r.left() + col * (i as f32 + 1.5), cy);
            let today = (dy, dm, dd) == (ty, tm, td);
            if today { painter.circle_filled(c, (row * 0.5 - 2.0).min(col * 0.5 - 2.0).max(8.0), p.accent); }
            let colr = if today { p.on_accent } else if dm != m { crate::theme::DISABLED } else if is_holiday(dy, dm, dd).is_some() { theme::ATTN } else if i >= 5 { p.muted } else { p.text };
            let font = if today || (dm == m && is_holiday(dy, dm, dd).is_some()) { theme::font_bold(13.0) } else { theme::font(13.0) };
            painter.text(c, Align2::CENTER_CENTER, dd.to_string(), font, colr);
        }
    }
    let names: Vec<String> = holidays(y).into_iter().filter(|h| h.0 == m).map(|h| format!("{} {} {}", h.1, MONTHS[m as usize - 1], h.2)).collect();
    if !names.is_empty() {
        painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, super::elide(&names.join(" · "), r.width(), 12.0), theme::font(12.0), theme::ATTN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easter_dates() {
        assert_eq!(easter(2026), (4, 5));
        assert_eq!(easter(2027), (3, 28));
        assert_eq!(easter(2024), (3, 31));
    }

    #[test]
    fn iso_weeks() {
        assert_eq!(iso_week(2026, 12, 24), 52);
        assert_eq!(iso_week(2026, 12, 31), 53);
        assert_eq!(iso_week(2027, 1, 1), 53);
        assert_eq!(iso_week(2027, 1, 4), 1);
        assert_eq!(iso_week(2024, 12, 30), 1);
        assert_eq!(weekday(2026, 12, 24), 3, "Thursday");
    }

    #[test]
    fn holidays_2026() {
        let h = holidays(2026);
        for (m, d) in [(1, 1), (4, 3), (4, 6), (5, 1), (5, 14), (5, 25), (10, 3), (12, 25), (12, 26)] {
            assert!(h.iter().any(|x| (x.0, x.1) == (m, d)), "{d}.{m}.");
        }
        assert_eq!(h.len(), 9);
    }

    #[test]
    fn next_holiday_wraps_the_year() {
        assert_eq!(next_holiday(2026, 12, 24).map(|h| (h.0, h.1, h.3)), Some((12, 25, 1)));
        assert_eq!(next_holiday(2026, 12, 27).map(|h| (h.0, h.1, h.3)), Some((1, 1, 5)));
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        for (w, h, name) in [(4, 3, "month-4x3"), (2, 2, "month-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Month, w, h);
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
            crate::snapshot::save(name, iw, ih, &img);
        }
    }

    #[test]
    fn december_2026_grid() {
        let g = grid(2026, 12);
        assert_eq!(g.len(), 5);
        assert_eq!(g[0][0], (2026, 11, 30));
        assert_eq!(g[4][6], (2027, 1, 3));
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 24)), (2026, 12, 24));
    }
}
