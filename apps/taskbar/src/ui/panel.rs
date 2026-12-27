//! Cosmos notification center (clock click): quick toggles, Windows + phone notifications grouped
//! by app (phone badge, actions, inline reply, swipe or X to dismiss, Clear all), and a month
//! calendar with an agenda from the phone's calendars (create / edit / delete events).

use std::collections::HashMap;

use egui::{Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, pos2, vec2};

use super::peek::MARGIN;
use super::{bold, pal};
use crate::link::{Calendar, Event, PhoneNotif};
use crate::winnotif::{Access, WinNotif};

pub const SIZE: egui::Vec2 = egui::vec2(420.0 + 2.0 * MARGIN, 700.0 + 2.0 * MARGIN);

// ---- dates (local time via the current UTC offset)

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

fn days_in_month(y: i64, m: u32) -> u32 { (days_from_civil(if m == 12 { y + 1 } else { y }, if m == 12 { 1 } else { m + 1 }, 1) - days_from_civil(y, m, 1)) as u32 }

/// An event being created or edited.
#[derive(Clone, Default)]
pub struct Editor { pub id: Option<String>, pub cal_id: String, pub title: String, pub date: String, pub start: String, pub end: String, pub all_day: bool, pub location: String }

#[derive(Default)]
pub struct State {
    pub month: (i64, u32),
    /// The week shown while collapsed (its Monday, as a day number).
    pub week: i64,
    /// Month grid shown (remembered in settings.json as `cal_expanded`).
    pub cal_expanded: bool,
    /// Measured last frame: the calendar's height and the whole content's (points), so the
    /// panel can be exactly as tall as its content (the app animates the window to it).
    pub cal_h: f32,
    pub content_h: f32,
    pub day: i64,
    pub editor: Option<Editor>,
    pub reply: HashMap<String, String>,
    pub reply_open: Option<String>,
    pub dnd: bool,
}

pub struct View<'a> {
    pub phone: &'a [PhoneNotif],
    pub phone_up: bool,
    pub phone_name: &'a str,
    pub win: &'a [WinNotif],
    pub win_access: Access,
    pub calendars: &'a [Calendar],
    pub events: &'a [Event],
    /// Local time offset from UTC (ms) and today's day number.
    pub offset_ms: i64,
    pub today: i64,
    pub toast: Option<&'a str>,
    /// Tallest the content may get (work area minus margins): beyond it the list scrolls.
    pub max_h: f32,
    /// Phone app icons by app name (Cosmos Link sends them once per app).
    pub phone_icons: &'a HashMap<String, egui::TextureId>,
    /// App icons of the Windows notifications, by app name.
    pub win_icons: &'a HashMap<String, egui::TextureId>,
}

/// The phone app's icon at `r`, or a One UI squircle with its initial in the app's colour.
pub fn app_badge(p: &egui::Painter, r: Rect, icon: Option<egui::TextureId>, name: &str, color: Option<u32>) {
    match icon {
        Some(t) => { p.add(egui::epaint::RectShape::filled(r, r.width() * 0.28, Color32::WHITE).with_texture(t, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))); }
        None => {
            let c = color.filter(|c| *c != 0).map(|c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).unwrap_or(pal().accent);
            p.rect_filled(r, r.width() * 0.28, c);
            p.text(r.center(), Align2::CENTER_CENTER, name.chars().next().unwrap_or('?').to_uppercase().to_string(), FontId::proportional(r.width() * 0.55), Color32::WHITE);
        }
    }
}

pub enum Act {
    DismissPhone(String),
    DismissWin(u32),
    /// Clicked: open what it points to.
    OpenWin(u32),
    ClearAll,
    PhoneAction { key: String, action: String, reply: Option<String> },
    SaveEvent(Editor),
    DeleteEvent(String),
    /// The calendar was expanded / collapsed (saved).
    CalExpanded(bool),
    Close,
}

/// Padding inside the panel card.
pub const PAD: f32 = 16.0;

/// The panel card (frosted glass, rounded); returns the inner area for the content and the card.
pub fn card_frame(ui: &mut egui::Ui) -> (egui::Ui, Rect) {
    let card = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), card, 28.0, super::Level::Panel);
    (ui.new_child(egui::UiBuilder::new().max_rect(card.shrink(PAD))), card)
}

/// Notifications + calendar (the clock panel, or the lower half of the combined panel).
pub fn content(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) { out.push(Act::Close); }
    let top = ui.cursor().top();
    if st.month.0 == 0 { let (y, m, _) = civil_from_days(v.today); st.month = (y, m); st.day = v.today; }

    // (live activities such as exports live in the Now Bar only, not here)
    let total = v.phone.len() + v.win.len();
    ui.horizontal(|ui| {
        ui.label(bold("Notifications", 16.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if total > 0 && ui.button("Clear all").clicked() { out.push(Act::ClearAll); }
        });
    });
    let notes = match (&v.win_access, v.phone_up) {
        (Access::Allowed, true) => None,
        (Access::Allowed, false) => Some("Connect your phone in Cosmos Share to see its notifications."),
        (_, true) => Some("Allow Notification access in Windows Settings to see Windows notifications here."),
        _ => Some("Connect your phone in Cosmos Share to see its notifications."),
    };
    if let Some(n) = notes { ui.label(RichText::new(n).size(11.5).color(p.muted)); }
    else if !v.phone_name.is_empty() { ui.label(RichText::new(format!("\u{E8EA}  Connected to {}", v.phone_name)).size(11.5).color(p.muted)); }

    // the list grows with its notifications; only past the panel's maximum height does it scroll
    // (the calendar below always stays fully visible)
    let list_max = (v.max_h - st.cal_h - (ui.cursor().top() - top) - 24.0).max(96.0);
    egui::ScrollArea::vertical().id_salt("notifs").max_height(list_max).auto_shrink([false, true]).show(ui, |ui| {
        if total == 0 { ui.label(RichText::new("No new notifications").color(p.muted)); }
        // group by app, phone first (badge), then Windows
        let mut groups: Vec<(String, bool)> = Vec::new();
        for n in v.phone { if !groups.contains(&(n.app.clone(), true)) { groups.push((n.app.clone(), true)); } }
        for n in v.win { if !groups.contains(&(n.app.clone(), false)) { groups.push((n.app.clone(), false)); } }
        for (app, phone) in groups {
            if phone {
                // the phone app's own icon (WhatsApp, Instagram …) and a small phone mark
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
                    let color = v.phone.iter().find(|n| n.app == app).and_then(|n| n.color);
                    app_badge(ui.painter(), r, v.phone_icons.get(&app).copied(), &app, color);
                    ui.label(RichText::new(format!("{app}  \u{E8EA}")).size(12.0).color(p.accent_text));
                });
            } else {
                ui.horizontal(|ui| {
                    if let Some(t) = v.win_icons.get(&app) {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::hover());
                        ui.painter().image(*t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    ui.label(RichText::new(app.clone()).size(12.0).color(p.accent_text));
                });
            }
            if phone {
                for n in v.phone.iter().filter(|n| n.app == app) { phone_card(ui, st, n, out); }
            } else {
                for n in v.win.iter().filter(|n| n.app == app) {
                    match note_card(ui, Id::unique(("win", n.id)), &n.title, &n.text) {
                        Some(Note::Dismiss) => out.push(Act::DismissWin(n.id)),
                        Some(Note::Click) => out.push(Act::OpenWin(n.id)),
                        None => {}
                    }
                }
            }
            ui.add_space(4.0);
        }
    });
    ui.add_space(8.0);
    ui.separator();
    let cal_top = ui.cursor().top();
    calendar(ui, st, v, out);
    if let Some(t) = v.toast { ui.label(RichText::new(t).size(12.0).color(p.accent_text)); }
    st.cal_h = ui.cursor().top() - cal_top;
    st.content_h = ui.cursor().top() - top;
}

/// What was done with a notification card.
#[derive(PartialEq)]
enum Note { Dismiss, Click }

/// A notification card: dismissed (X or a sideways swipe) or clicked.
fn note_card(ui: &mut egui::Ui, id: Id, title: &str, text: &str) -> Option<Note> {
    let p = pal();
    let dx = ui.ctx().data(|d| d.get_temp::<f32>(id).unwrap_or(0.0));
    let mut dismissed = false;
    let mut close = Rect::NOTHING;
    let fr = egui::Frame::new().fill(p.item).corner_radius(18).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // ✕ first (right), the title gets what's left and ends with "…"
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let b = ui.add(egui::Button::new(RichText::new(super::ic::CLOSE).size(10.0)).frame(false));
                close = b.rect.expand(6.0);
                if b.clicked() { dismissed = true; }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(title).strong().size(13.5)).truncate());
                });
            });
        });
        if !text.is_empty() { ui.label(RichText::new(text).size(12.5).color(p.muted)); }
    });
    // swipe to dismiss (touch or mouse drag)
    let r = ui.interact(fr.response.rect, id.with("swipe"), Sense::click_and_drag());
    // (the card lies over its ✕ and takes the click: tell them apart by where it was)
    let mut clicked = false;
    if r.clicked() { if r.interact_pointer_pos().is_some_and(|p| close.contains(p)) { dismissed = true; } else { clicked = true; } }
    let mut ndx = dx + r.drag_delta().x;
    if r.drag_stopped() { if ndx.abs() > 110.0 { dismissed = true; } ndx = 0.0; }
    if ndx != dx { ui.ctx().data_mut(|d| d.insert_temp(id, ndx)); ui.ctx().request_repaint(); }
    if ndx != 0.0 { ui.painter().rect_filled(fr.response.rect, 18.0, Color32::from_black_alpha((ndx.abs().min(160.0)) as u8)); }
    ui.add_space(4.0);
    if dismissed { Some(Note::Dismiss) } else { clicked.then_some(Note::Click) }
}

fn phone_card(ui: &mut egui::Ui, st: &mut State, n: &PhoneNotif, out: &mut Vec<Act>) {
    if note_card(ui, Id::unique(("phone", &n.key)), &n.title, &n.text) == Some(Note::Dismiss) { out.push(Act::DismissPhone(n.key.clone())); return; }
    if n.actions.is_empty() { return; }
    ui.horizontal_wrapped(|ui| {
        for a in &n.actions {
            if ui.button(&a.title).clicked() {
                if a.reply { st.reply_open = Some(format!("{}\u{1}{}", n.key, a.id)); }
                else { out.push(Act::PhoneAction { key: n.key.clone(), action: a.id.clone(), reply: None }); }
            }
        }
    });
    if let Some(open) = st.reply_open.clone()
        && let Some((k, action)) = open.split_once('\u{1}')
            && k == n.key {
                let text = st.reply.entry(n.key.clone()).or_default();
                let mut send = false;
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(text).hint_text("Reply").desired_width(ui.available_width() - 70.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { send = true; }
                    if ui.button("Send").clicked() { send = true; }
                });
                if send && !text.trim().is_empty() {
                    out.push(Act::PhoneAction { key: n.key.clone(), action: action.to_string(), reply: Some(std::mem::take(text)) });
                    st.reply_open = None;
                }
            }
}

static FIRST_DAY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);

/// The first day of the week from the user's regional format (Windows' LOCALE_IFIRSTDAYOFWEEK,
/// kept in HKCU\Control Panel\International\iFirstDayOfWeek): 0 = Monday … 6 = Sunday.
fn first_day() -> i64 {
    use std::sync::atomic::Ordering::Relaxed;
    let v = FIRST_DAY.load(Relaxed);
    if v != u8::MAX { return v as i64; }
    let read = || -> Option<u8> {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
        let mut buf = [0u16; 8];
        let mut n = (buf.len() * 2) as u32;
        unsafe { RegGetValueW(HKEY_CURRENT_USER, windows::core::w!(r"Control Panel\International"), windows::core::w!("iFirstDayOfWeek"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)).ok().ok()?; }
        let d = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]).trim().parse::<u8>().ok()?;
        (d <= 6).then_some(d)
    };
    let d = read().unwrap_or(0);
    FIRST_DAY.store(d, Relaxed);
    d as i64
}

/// The regional format changed: read the first day of the week again.
pub fn refresh_first_day() { FIRST_DAY.store(u8::MAX, std::sync::atomic::Ordering::Relaxed); }

/// The first day of the week on or before `day` (day numbers since 1970-01-01, a Thursday).
fn week_start(day: i64) -> i64 { day - (day + 3 - first_day()).rem_euclid(7) }

/// The calendar: collapsed it is one row, the current (or chosen) week from the regional first day; the
/// header, its chevron, the handle or the wheel expand it to the month, the chosen week staying
/// in place while the others fade in around it (200 ms decelerate; reduced motion: 80 ms fade).
/// ‹ › move by a week (collapsed) or a month (expanded); "Today" appears once you've moved away.
fn calendar(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    if st.week == 0 { st.week = week_start(v.today); }
    let (y, m) = st.month;
    let away = if st.cal_expanded { civil_from_days(v.today).0 != y || civil_from_days(v.today).1 != m } else { st.week != week_start(v.today) };
    let mut toggle = false;
    ui.horizontal(|ui| {
        // the month of the shown week (collapsed) or the shown month (expanded)
        let (hy, hm) = if st.cal_expanded { (y, m) } else { let (a, b, _) = civil_from_days(st.week + 3); (a, b) };
        let title = ui.add(egui::Label::new(bold(format!("{} {hy}  {}", MONTHS[hm as usize - 1], if st.cal_expanded { "\u{E70E}" } else { "\u{E70D}" }), 16.0)).sense(Sense::click()));
        if title.on_hover_text(if st.cal_expanded { "Show this week" } else { "Show the month" }).clicked() { toggle = true; }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let step = |st: &mut State, d: i32| {
                if st.cal_expanded {
                    let (y, m) = st.month;
                    st.month = match (m as i32 + d, y) { (13, y) => (y + 1, 1), (0, y) => (y - 1, 12), (mm, y) => (y, mm as u32) };
                    // keep the chosen week inside the shown month
                    st.week = week_start(days_from_civil(st.month.0, st.month.1, 1));
                } else {
                    st.week += 7 * d as i64;
                    let (y, m, _) = civil_from_days(st.week + 3);
                    st.month = (y, m);
                }
            };
            if ui.button("\u{E76C}").clicked() { step(st, 1); }
            if ui.button("\u{E76B}").clicked() { step(st, -1); }
            if away && ui.add(egui::Button::new(RichText::new("Today").size(12.0)).corner_radius(255)).clicked() {
                st.week = week_start(v.today);
                let (y, m, _) = civil_from_days(v.today);
                st.month = (y, m);
                st.day = v.today;
            }
            if !v.calendars.is_empty() && ui.button("+").on_hover_text("New event").clicked() {
                let (yy, mm, dd) = civil_from_days(st.day);
                let cal = v.calendars.iter().find(|c| c.writable).map(|c| c.id.clone()).unwrap_or_default();
                st.editor = Some(Editor { cal_id: cal, date: format!("{yy:04}-{mm:02}-{dd:02}"), start: "09:00".into(), end: "10:00".into(), ..Default::default() });
            }
        });
    });
    let (y, m) = st.month;
    // the month grid (weeks from the regional first day), and which of its rows is the chosen week
    let first = days_from_civil(y, m, 1);
    let grid0 = week_start(first);
    let n = days_in_month(y, m) as i64;
    let rows = ((first - grid0 + n) as usize).div_ceil(7);
    let cur = ((st.week - grid0) / 7).clamp(0, rows as i64 - 1) as usize;
    let day_of = |ms: i64| (ms + v.offset_ms).div_euclid(86_400_000);
    const ROW: f32 = 34.0;
    let full = crate::surface::motion::full();
    let k = ui.ctx().animate_value_with_time(Id::unique("cal-k"), if st.cal_expanded { 1.0 } else { 0.0 }, if full { 0.2 } else { 0.08 });
    let k = if full { 1.0 - (1.0 - k).powi(3) } else { k }; // decelerate
    let h = ROW + (rows as f32 - 1.0) * ROW * k;
    let w = (ui.available_width() / 7.0).floor();
    let (rect, area) = ui.allocate_exact_size(vec2(w * 7.0, 18.0 + h), Sense::click_and_drag());
    const DAYS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
    for (i, d) in (0..7).map(|i| DAYS[(i + first_day() as usize) % 7]).enumerate() {
        ui.painter().text(pos2(rect.left() + w * (i as f32 + 0.5), rect.top() + 8.0), Align2::CENTER_CENTER, d, FontId::proportional(11.0), p.muted);
    }
    let grid = Rect::from_min_max(pos2(rect.left(), rect.top() + 18.0), rect.max);
    let gp = ui.painter().with_clip_rect(grid.intersect(ui.clip_rect()));
    // collapsed: the chosen row at the top; expanded: every row in its place
    let shift = -(cur as f32) * ROW * (1.0 - k);
    for row in 0..rows {
        let alpha = if row == cur { 1.0 } else if full { k } else { k.round() };
        if alpha <= 0.01 { continue; }
        for col in 0..7 {
            let day = grid0 + (row * 7 + col) as i64;
            let in_month = day >= first && day < first + n;
            // collapsed shows the whole week (also days of the next/previous month)
            if !in_month && st.cal_expanded && k > 0.99 { continue; }
            let c = pos2(rect.left() + w * (col as f32 + 0.5), grid.top() + ROW * row as f32 + ROW / 2.0 + shift);
            if !grid.contains(c) { continue; }
            let r = Rect::from_center_size(c, vec2(30.0, 30.0));
            let resp = ui.interact(r.intersect(grid), Id::unique(("day", day)), Sense::click());
            let mut gp = gp.clone();
            gp.multiply_opacity(alpha * if in_month { 1.0 } else { 0.45 });
            if day == v.today { gp.circle_filled(c, 15.0, p.accent); }
            else if day == st.day { gp.circle_stroke(c, 14.0, Stroke::new(1.5, p.accent)); }
            else if resp.hovered() { gp.circle_filled(c, 15.0, p.hover); }
            let (_, _, dd) = civil_from_days(day);
            gp.text(c, Align2::CENTER_CENTER, format!("{dd}"), FontId::proportional(13.0), if day == v.today { p.on_accent } else { p.text });
            if v.events.iter().any(|e| day_of(e.start_ms) <= day && day <= day_of(e.end_ms - 1).max(day_of(e.start_ms))) {
                gp.circle_filled(c + vec2(0.0, 11.0), 2.0, if day == v.today { p.on_accent } else { p.accent_text });
            }
            if resp.clicked() { st.day = day; }
        }
    }
    if k > 0.0 && k < 1.0 { ui.ctx().request_repaint(); }
    // the handle under the grid; a vertical swipe or the wheel over it does the same
    let (hr, hresp) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::click_and_drag());
    ui.painter().rect_filled(Rect::from_center_size(hr.center(), vec2(32.0, 4.0)), 2.0, if hresp.hovered() { p.text } else { p.muted });
    let wheel = if area.hovered() || hresp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
    let swipe = hresp.drag_delta().y + area.drag_delta().y;
    let want = if hresp.clicked() || toggle { Some(!st.cal_expanded) } else if wheel < -1.0 || swipe > 4.0 { Some(true) } else if wheel > 1.0 || swipe < -4.0 { Some(false) } else { None };
    if let Some(e) = want.filter(|e| *e != st.cal_expanded) {
        st.cal_expanded = e;
        if e { let (y, m, _) = civil_from_days(st.week + 3); st.month = (y, m); }
        out.push(Act::CalExpanded(e));
    }

    // agenda for the selected day
    let mut evs: Vec<&Event> = v.events.iter().filter(|e| day_of(e.start_ms) <= st.day && st.day <= day_of(e.end_ms - 1).max(day_of(e.start_ms))).collect();
    evs.sort_by_key(|e| e.start_ms);
    egui::ScrollArea::vertical().id_salt("agenda").max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
        if v.calendars.is_empty() { ui.label(RichText::new("Your phone's calendar shows here once Cosmos Share is connected.").size(12.0).color(p.muted)); }
        else if evs.is_empty() { ui.label(RichText::new("No events").size(12.0).color(p.muted)); }
        for e in evs {
            let hm = |ms: i64| { let t = (ms + v.offset_ms).rem_euclid(86_400_000) / 60_000; format!("{:02}:{:02}", t / 60, t % 60) };
            let when = if e.all_day { "All day".to_string() } else { format!("{}–{}", hm(e.start_ms), hm(e.end_ms)) };
            let col = v.calendars.iter().find(|c| c.id == e.cal_id).and_then(|c| c.color).map(|c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).unwrap_or(p.accent);
            let r = egui::Frame::new().fill(p.item).corner_radius(14).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(4.0, 30.0), Sense::hover());
                    ui.painter().rect_filled(dot, 2.0, col);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&e.title).size(13.0).strong());
                        ui.label(RichText::new(if e.location.is_empty() { when.clone() } else { format!("{when} · {}", e.location) }).size(11.5).color(p.muted));
                    });
                });
            }).response.interact(Sense::click());
            if r.clicked() && v.calendars.iter().any(|c| c.id == e.cal_id && c.writable) {
                let (yy, mm, dd) = civil_from_days(day_of(e.start_ms));
                st.editor = Some(Editor { id: Some(e.id.clone()), cal_id: e.cal_id.clone(), title: e.title.clone(), date: format!("{yy:04}-{mm:02}-{dd:02}"),
                    start: hm(e.start_ms), end: hm(e.end_ms), all_day: e.all_day, location: e.location.clone() });
            }
            ui.add_space(3.0);
        }
    });

    // event editor
    if let Some(ed) = &mut st.editor {
        egui::Frame::new().fill(p.item).corner_radius(18).inner_margin(12).show(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut ed.title).hint_text("Title"));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut ed.date).desired_width(96.0).hint_text("YYYY-MM-DD"));
                ui.checkbox(&mut ed.all_day, "All day");
                if !ed.all_day {
                    ui.add(egui::TextEdit::singleline(&mut ed.start).desired_width(48.0));
                    ui.label("–");
                    ui.add(egui::TextEdit::singleline(&mut ed.end).desired_width(48.0));
                }
            });
            ui.add(egui::TextEdit::singleline(&mut ed.location).hint_text("Location"));
            let name = v.calendars.iter().find(|c| c.id == ed.cal_id).map(|c| format!("{} ({})", c.name, c.account)).unwrap_or_else(|| "Calendar".into());
            egui::ComboBox::from_id_salt("cal").selected_text(name).show_ui(ui, |ui| {
                for c in v.calendars.iter().filter(|c| c.writable) { ui.selectable_value(&mut ed.cal_id, c.id.clone(), format!("{} ({})", c.name, c.account)); }
            });
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() { out.push(Act::SaveEvent(ed.clone())); }
                if let Some(id) = &ed.id && ui.button("Delete").clicked() { out.push(Act::DeleteEvent(id.clone())); }
                if ui.button("Cancel").clicked() { out.push(Act::Close); }
            });
        });
    }
}

/// Editor fields → (start_ms, end_ms) in UTC, or None if the date/time text is invalid.
pub fn editor_times(ed: &Editor, offset_ms: i64) -> Option<(i64, i64)> {
    let mut d = ed.date.split('-').map(|x| x.trim().parse::<i64>().ok());
    let (y, m, dd) = (d.next()??, d.next()?? as u32, d.next()?? as u32);
    if !(1..=12).contains(&m) || dd == 0 || dd > 31 { return None; }
    let day_ms = days_from_civil(y, m, dd) * 86_400_000 - offset_ms;
    if ed.all_day { return Some((day_ms, day_ms + 86_400_000)); }
    let hm = |s: &str| -> Option<i64> { let (h, mi) = s.trim().split_once(':')?; Some(h.parse::<i64>().ok()? * 3_600_000 + mi.parse::<i64>().ok()? * 60_000) };
    let (s, e) = (day_ms + hm(&ed.start)?, day_ms + hm(&ed.end)?);
    Some((s, if e > s { e } else { s + 3_600_000 }))
}

pub enum CallClick { Open, Silence }

pub const CALL_SIZE: egui::Vec2 = egui::vec2(380.0, 136.0);

/// A ringing call: the caller, and what can be done about it.
pub fn draw_call(ui: &mut egui::Ui, app: &str, caller: &str, text: &str, icon: Option<egui::TextureId>, call: &crate::toast_logic::Call) -> Option<CallClick> {
    let p = pal();
    let r = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), r, 28.0, super::Level::Panel);
    let mut out = ui.interact(r, Id::unique("call"), Sense::click()).clicked().then_some(CallClick::Open);
    let badge = Rect::from_min_size(r.min + egui::vec2(18.0, 16.0), egui::vec2(44.0, 44.0));
    app_badge(ui.painter(), badge, icon, app, None);
    let x = badge.right() + 14.0;
    let w = r.right() - x - 18.0;
    let name = super::line_trunc(ui.ctx(), caller, FontId::new(16.0, egui::FontFamily::Name("bold".into())), p.text, w);
    ui.painter().galley(pos2(x, badge.center().y - 11.0 - name.size().y / 2.0), name, p.text);
    let line = super::line_trunc(ui.ctx(), &text.replace('\n', " "), FontId::proportional(13.0), p.muted, w);
    ui.painter().galley(pos2(x, badge.center().y + 11.0 - line.size().y / 2.0), line, p.muted);
    // the buttons: Silence left, Open right, as on a phone
    let row = Rect::from_min_max(pos2(r.left() + 16.0, r.bottom() - 56.0), pos2(r.right() - 16.0, r.bottom() - 16.0));
    let button = |rect: Rect, name: &str, fill: Color32, over: Color32, ink: Color32| {
        let b = ui.interact(rect, Id::unique(("call", name)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().rect_filled(rect, rect.height() / 2.0, if b.hovered() { over } else { fill });
        let g = super::line_trunc(ui.ctx(), name, FontId::proportional(14.0), ink, rect.width() - 20.0);
        ui.painter().galley(rect.center() - g.size() / 2.0, g, ink);
        b.clicked()
    };
    let (green, light) = (Color32::from_rgb(0x12, 0x82, 0x42), Color32::from_rgb(0x18, 0x97, 0x4E));
    let mut open = row;
    if let Some((name, _)) = &call.silence {
        let half = (row.width() - 10.0) / 2.0;
        if button(Rect::from_min_size(row.min, egui::vec2(half, row.height())), name, Color32::from_white_alpha(30), Color32::from_white_alpha(46), p.text) { out = Some(CallClick::Silence); }
        open.min.x = row.right() - half;
    }
    if button(open, &call.open.0, green, light, Color32::WHITE) { out = Some(CallClick::Open); }
    out
}

/// One UI banner pill for a new notification (shown above the taskbar for 5 s).
pub fn draw_banner(ui: &mut egui::Ui, app: &str, phone: bool, title: &str, text: &str, icon: Option<egui::TextureId>) -> bool {
    let p = pal();
    let r = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), r, r.height() / 2.0, super::Level::Chip);
    let c = pos2(r.left() + r.height() / 2.0, r.center().y);
    if icon.is_some() {
        app_badge(ui.painter(), Rect::from_center_size(c, egui::vec2(32.0, 32.0)), icon, app, None);
    } else {
        ui.painter().circle_filled(c, r.height() / 2.0 - 8.0, p.accent);
        ui.painter().text(c, Align2::CENTER_CENTER, if phone { "\u{E8EA}" } else { "\u{EA8F}" }, FontId::proportional(15.0), p.on_accent);
    }
    let x = c.x + r.height() / 2.0;
    let head = super::line_trunc(ui.ctx(), &format!("{app} · {title}"), FontId::proportional(13.0), p.text, r.right() - x - 18.0);
    ui.painter().galley(pos2(x, r.center().y - 9.0 - head.size().y / 2.0), head, p.text);
    let galley = ui.ctx().fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), FontId::proportional(12.0), p.muted);
        job.wrap = egui::text::TextWrapping::truncate_at_width(r.right() - x - 18.0);
        f.layout_job(job)
    });
    ui.painter().galley(pos2(x, r.center().y + 2.0), galley, p.muted);
    ui.interact(r, Id::unique("banner"), Sense::click()).clicked()
}
