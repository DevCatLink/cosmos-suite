//! Clock + date: the big One UI clock, a one-line digital clock or an analog face, with an optional
//! second time zone. Redraws once a minute (once a second only if seconds are shown).

use std::cell::RefCell;
use std::collections::HashMap;

use egui::{Align2, Color32, Rect, Stroke, Ui, pos2, vec2};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::*;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::*;
use windows::core::PCWSTR;

use crate::config::{ClockStyle, WidgetCfg};
use crate::theme::{self, pal};

fn fmt(f: impl Fn(&mut [u16]) -> i32) -> String {
    let mut buf = [0u16; 96];
    let n = f(&mut buf);
    if n <= 1 { return String::new(); }
    String::from_utf16_lossy(&buf[..n as usize - 1])
}

/// The user's regional settings use a 24-hour clock (Germany: yes).
pub fn is_24h() -> bool {
    thread_local! { static H24: bool = {
        let s = fmt(|b| unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_STIMEFORMAT, Some(b)) });
        s.is_empty() || s.contains('H')
    }; }
    H24.with(|h| *h)
}

pub fn time_with(st: &SYSTEMTIME, pattern: &str) -> String {
    let p = crate::util::wide(pattern);
    fmt(|b| unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), Some(st), PCWSTR(p.as_ptr()), Some(b)) })
}

pub fn date_with(st: &SYSTEMTIME, pattern: &str) -> String {
    let p = crate::util::wide(pattern);
    fmt(|b| unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(st), PCWSTR(p.as_ptr()), Some(b), PCWSTR::null()) })
}

/// The user's regional settings are German (dates come out in German then).
pub fn is_german() -> bool {
    thread_local! { static DE: bool = fmt(|b| unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SISO639LANGNAME, Some(b)) }) == "de"; }
    DE.with(|d| *d)
}

pub fn now() -> SYSTEMTIME { unsafe { GetLocalTime() } }

/// Milliseconds until the next minute (or second) starts.
pub fn ms_to_next(seconds: bool) -> u64 {
    let st = now();
    if seconds { (1000 - st.wMilliseconds as u64).max(20) + 5 } else { (60_000 - (st.wSecond as u64 * 1000 + st.wMilliseconds as u64)).max(50) + 30 }
}

// ---------------------------------------------------------------- second time zone

thread_local! {
    static ZONES: RefCell<HashMap<String, DYNAMIC_TIME_ZONE_INFORMATION>> = RefCell::new(HashMap::new());
}

/// Every Windows time zone: (key name, "UTC+01:00 Key name").
pub fn zones() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut i = 0u32;
    loop {
        let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut d) } != 0 { break; }
        let key = crate::util::from_wide(&d.TimeZoneKeyName);
        let off = -d.Bias;
        let label = format!("UTC{}{:02}:{:02}  {}", if off < 0 { '-' } else { '+' }, off.abs() / 60, off.abs() % 60, key.trim_end_matches(" Standard Time"));
        ZONES.with(|z| z.borrow_mut().insert(key.clone(), d));
        out.push((key, label));
        i += 1;
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn zone_time(key: &str) -> Option<SYSTEMTIME> {
    if ZONES.with(|z| z.borrow().is_empty()) { zones(); }
    ZONES.with(|z| {
        let z = z.borrow();
        let d = z.get(key)?;
        let utc = unsafe { GetSystemTime() };
        let mut out = SYSTEMTIME::default();
        unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(d), &utc, &mut out).ok()?; }
        Some(out)
    })
}

// ---------------------------------------------------------------- drawing

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg) {
    let p = pal();
    let st = now();
    let h24 = is_24h();
    let painter = ui.painter().clone();
    let small = w.h <= 1;
    let date = date_with(&st, "ddd, d. MMMM");
    let second = (!w.opts.tz2.is_empty()).then(|| zone_time(&w.opts.tz2)).flatten();
    let tz_label = w.opts.tz2.trim_end_matches(" Standard Time").to_string();
    match w.opts.clock_style {
        ClockStyle::OneUi if !small => {
            // One UI lock-screen style: hours over minutes, big and light, date beside
            let hh = time_with(&st, if h24 { "HH" } else { "hh" });
            let mm = time_with(&st, "mm");
            let size = (r.height() / 2.0 * 1.05).min(r.width() * 0.42);
            painter.text(r.left_top() + vec2(-2.0, -size * 0.12), Align2::LEFT_TOP, hh, theme::font_light(size), p.text);
            painter.text(r.left_top() + vec2(-2.0, size * 0.78), Align2::LEFT_TOP, mm, theme::font_light(size), p.accent_text);
            let x = r.left() + size * 1.25;
            let mut y = r.top() + 8.0;
            // the date wraps (weekday, then day and month) instead of running past the card
            let g = painter.layout(date.clone(), theme::font_bold(16.0), p.text, (r.right() - x).max(40.0));
            y += g.size().y + 4.0;
            painter.galley(pos2(x, r.top() + 8.0), g, p.text);
            if w.opts.seconds {
                painter.text(pos2(x, y), Align2::LEFT_TOP, format!(":{:02}", st.wSecond), theme::font(15.0), p.muted);
                y += 22.0;
            }
            if let Some(t2) = second {
                y = y.max(r.bottom() - 40.0);
                painter.text(pos2(x, y), Align2::LEFT_TOP, &tz_label, theme::font(12.0), p.muted);
                painter.text(pos2(x, y + 16.0), Align2::LEFT_TOP, time_with(&t2, if h24 { "HH:mm" } else { "h:mm tt" }), theme::font_bold(17.0), p.text);
            }
        }
        ClockStyle::Analog if !small => {
            let rad = (r.height().min(r.width() * 0.5) / 2.0) - 2.0;
            let c = pos2(r.left() + rad, r.center().y);
            painter.circle_filled(c, rad, Color32::from_white_alpha(16));
            for i in 0..12 {
                let a = i as f32 / 12.0 * std::f32::consts::TAU;
                let (s, co) = a.sin_cos();
                let len = if i % 3 == 0 { 0.16 } else { 0.08 };
                painter.line_segment([c + vec2(s, -co) * rad * (0.92 - len), c + vec2(s, -co) * rad * 0.92], Stroke::new(if i % 3 == 0 { 3.0 } else { 1.5 }, p.muted));
            }
            let hand = |frac: f32, len: f32, width: f32, col: Color32| {
                let a = frac * std::f32::consts::TAU;
                painter.line_segment([c, c + vec2(a.sin(), -a.cos()) * rad * len], Stroke::new(width, col));
            };
            let mins = st.wMinute as f32 + st.wSecond as f32 / 60.0;
            hand(((st.wHour % 12) as f32 + mins / 60.0) / 12.0, 0.5, 5.0, p.text);
            hand(mins / 60.0, 0.75, 3.5, p.text);
            if w.opts.seconds { hand(st.wSecond as f32 / 60.0, 0.82, 1.5, p.accent); }
            painter.circle_filled(c, 5.0, p.accent);
            let x = c.x + rad + 16.0;
            painter.text(pos2(x, r.top() + 8.0), Align2::LEFT_TOP, time_with(&st, if h24 { "HH:mm" } else { "h:mm tt" }), theme::font_bold(26.0), p.text);
            painter.text(pos2(x, r.top() + 42.0), Align2::LEFT_TOP, &date, theme::font(14.0), p.muted);
            if let Some(t2) = second {
                painter.text(pos2(x, r.bottom() - 36.0), Align2::LEFT_TOP, &tz_label, theme::font(12.0), p.muted);
                painter.text(pos2(x, r.bottom() - 20.0), Align2::LEFT_TOP, time_with(&t2, if h24 { "HH:mm" } else { "h:mm tt" }), theme::font_bold(15.0), p.text);
            }
        }
        _ => {
            // digital (also the 1-row size of every style)
            let pat = match (h24, w.opts.seconds) { (true, false) => "HH:mm", (true, true) => "HH:mm:ss", (false, false) => "h:mm", (false, true) => "h:mm:ss" };
            let size = (r.height() * if small { 0.8 } else { 0.5 }).min(r.width() / 3.6);
            painter.text(r.left_top(), Align2::LEFT_TOP, time_with(&st, pat), theme::font_light(size), p.text);
            if !small {
                painter.text(pos2(r.left(), r.top() + size * 1.15), Align2::LEFT_TOP, &date, theme::font_bold(15.0), p.muted);
            }
            if let Some(t2) = second {
                let s = format!("{}  {}", tz_label, time_with(&t2, if h24 { "HH:mm" } else { "h:mm tt" }));
                painter.text(r.right_bottom(), Align2::RIGHT_BOTTOM, s, theme::font(13.0), p.muted);
            }
        }
    }
}
