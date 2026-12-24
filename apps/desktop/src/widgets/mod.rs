//! The One UI widgets: shared data they draw from, the actions they ask for, the card frame and
//! the per-kind dispatch. Each widget module owns its data source (fetch) and its drawing.
//!
//! Widgets never poll on their own: the app schedules refreshes (weather every 30 min, the system
//! monitor every 2 s only while visible, the clock on the minute) and everything else is pushed
//! by Windows or Cosmos Share events.

pub mod apps;
pub mod battery;
pub mod calc;
pub mod clipboard;
pub mod clock;
pub mod countdown;
pub mod downloads;
pub mod internet;
pub mod links;
pub mod media;
pub mod month;
pub mod notes;
pub mod photo;
pub mod recent;
pub mod search;
pub mod sensors;
pub mod sysmon;
pub mod timer;
pub mod todo;
pub mod toggles;
pub mod weather;
pub mod weather_clock;

use std::collections::HashMap;

use egui::{Color32, Rect, Ui, pos2, vec2};

use crate::config::{Kind, WidgetCfg};
use crate::textures::Tex;
use crate::theme::{self, pal};

/// Phone state from Cosmos Share (Link pipe).
#[derive(Default)]
pub struct Phone {
    /// The pipe is there (Cosmos Share runs): the phone widgets exist.
    pub present: bool,
    pub connected: bool,
    pub name: String,
    pub battery: Option<(u8, bool)>,
    pub media: Option<(String, String, bool)>,
}

/// Everything the widgets draw from (owned by the desktop thread).
#[derive(Default)]
pub struct Data {
    pub weather: weather::State,
    pub power: crate::power::Power,
    pub phone: Phone,
    pub media: media::State,
    pub art: Option<Tex>,
    pub sys: sysmon::Monitor,
    pub photos: HashMap<u32, photo::Slot>,
    pub toggles: toggles::State,
    pub apps: Vec<apps::App>,
    pub mail_installed: bool,
    pub mail_unread: Option<u32>,
    pub agenda: crate::link::Agenda,
    pub recent: Vec<recent::Item>,
    /// Search widgets by id, and whether Cosmos Index is installed (else they hide).
    pub search: HashMap<u32, search::State>,
    pub index_installed: bool,
    /// App / file icons by key (launcher, recent files).
    pub icons: HashMap<String, Tex>,
    /// Connection is metered (phone hotspot): fewer downloads, "Using phone data" chip.
    pub metered: bool,
    /// Downloads widget: newest files of its folder.
    pub downloads: Vec<downloads::Item>,
    /// Clipboard history (memory only).
    pub clips: clipboard::Clips,
    /// Internet widget: ping samples.
    pub ping: internet::Ping,
}

/// What a widget asks the app to do (handled after the frame).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open a file, folder, URL or ms-settings: page.
    Open(String),
    /// Start a Cosmos Studio app with arguments.
    Sibling(&'static str, String),
    Media(media::Cmd),
    /// media_cmd to the phone (play/pause/next/prev).
    PhoneMedia(&'static str),
    RingPhone,
    NextPhoto(u32),
    Brightness(u8),
    Radio(toggles::RadioKind, bool),
    DarkMode(bool),
    RefreshWeather,
    Search { id: u32, seq: u32, query: String },
    /// Notes changed (save soon).
    Dirty,
    /// Right-click / long-press menu of a widget.
    Menu(u32),
    /// Open the in-app settings (optionally on a widget's options).
    Settings(Option<u32>),
    /// Copy clipboard-history entry i again / forget the history.
    CopyClip(usize),
    /// Put text on the clipboard (calculator answers).
    CopyText(String),
    ClearClips,
}

/// Can this widget be shown now? (Phone/Calendar need Cosmos Share's pipe, Mail needs Cosmos Mail,
/// Search needs Cosmos Index, Battery needs one: the PC's own or the phone's.)
pub fn available(k: Kind, d: &Data) -> bool {
    match k {
        Kind::Phone | Kind::Agenda => d.phone.present,
        Kind::Mail => d.mail_installed,
        Kind::Search => d.index_installed,
        Kind::Battery => d.power.percent.is_some() || d.phone.present,
        _ => true,
    }
}

/// Why a widget that is on the desktop isn't shown (Settings).
pub fn needs(k: Kind) -> &'static str {
    match k { Kind::Mail => "needs Cosmos Mail", Kind::Search => "needs Cosmos Index", _ => "needs Cosmos Share" }
}

/// Glass card background of a widget.
pub fn card(ui: &Ui, rect: Rect) {
    theme::shadow(ui.painter(), rect, theme::CARD_RADIUS);
    ui.painter().rect(rect, theme::CARD_RADIUS, theme::glass(), egui::Stroke::new(1.0, Color32::from_white_alpha(22)), egui::StrokeKind::Inside);
}

/// Draw one widget's content inside `rect` (the card is drawn by the caller).
pub fn draw(ui: &mut Ui, rect: Rect, w: &mut WidgetCfg, d: &mut Data, out: &mut Vec<Action>) {
    let inner = rect.shrink(16.0);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)).id_salt(("widget", w.id)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    let ui = &mut child;
    match w.kind {
        Kind::Clock => clock::draw(ui, inner, w),
        Kind::Weather => weather::draw(ui, inner, w, d, out),
        Kind::WeatherClock => weather_clock::draw(ui, inner, w, d, out),
        Kind::Battery => battery::draw_battery(ui, inner, w, d),
        Kind::Phone => battery::draw_phone(ui, inner, w, d, out),
        Kind::Media => media::draw(ui, inner, w, d, out),
        Kind::System => sysmon::draw(ui, inner, w, d),
        Kind::Notes => notes::draw(ui, rect, w, out),
        Kind::Photo => photo::draw(ui, rect, w, d, out),
        Kind::Toggles => toggles::draw(ui, inner, w, d, out),
        Kind::Apps => apps::draw(ui, inner, w, d, out),
        Kind::Mail => apps::draw_mail(ui, inner, w, d, out),
        Kind::Agenda => draw_agenda(ui, inner, w, d, out),
        Kind::Recent => recent::draw(ui, inner, w, d, out),
        Kind::Search => search::draw(ui, inner, w, d, out),
        Kind::Month => month::draw(ui, inner, w, d, out),
        Kind::Countdown => countdown::draw(ui, inner, w, d, out),
        Kind::Timer => timer::draw(ui, inner, w, out),
        Kind::Todo => todo::draw(ui, inner, w, out),
        Kind::Downloads => downloads::draw(ui, inner, w, d, out),
        Kind::Clipboard => clipboard::draw(ui, inner, w, d, out),
        Kind::Internet => internet::draw(ui, inner, w, d, out),
        Kind::Calc => calc::draw(ui, inner, w, out),
        Kind::Links => links::draw(ui, inner, w, out),
    }
}

/// Small title row: icon glyph + label in the accent colour.
pub fn header(ui: &mut Ui, glyph: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(egui::RichText::new(glyph).size(13.0).color(pal().accent_text));
        ui.label(theme::bold(title, 13.0).color(pal().accent_text));
    });
}

/// A round icon button (media controls, actions).
pub fn round_button(ui: &mut Ui, center: egui::Pos2, r: f32, glyph: &str, filled: bool) -> egui::Response {
    let rect = Rect::from_center_size(center, vec2(r * 2.0, r * 2.0));
    let resp = ui.interact(rect, ui.scope_id().with(("rb", glyph, center.x as i32, center.y as i32)), egui::Sense::click());
    let p = pal();
    let fill = if filled { p.accent } else if resp.hovered() { Color32::from_white_alpha(30) } else { Color32::from_white_alpha(14) };
    ui.painter().circle_filled(center, r, fill);
    let col = if filled { p.on_accent } else { p.text };
    ui.painter().text(center, egui::Align2::CENTER_CENTER, glyph, theme::font(r * 0.8), col);
    resp
}

/// Local wall-clock of a unix-ms timestamp → (y, m, d, h, min, weekday).
pub fn local_parts(ms: i64) -> (u16, u16, u16, u16, u16, u16) {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft_val = (ms.max(0) as u64) * 10_000 + 116_444_736_000_000_000;
    let ft = FILETIME { dwLowDateTime: ft_val as u32, dwHighDateTime: (ft_val >> 32) as u32 };
    let mut utc = SYSTEMTIME::default();
    let mut loc = SYSTEMTIME::default();
    unsafe {
        let _ = FileTimeToSystemTime(&ft, &mut utc);
        let _ = SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc);
    }
    (loc.wYear, loc.wMonth, loc.wDay, loc.wHour, loc.wMinute, loc.wDayOfWeek)
}

/// UTC calendar parts of a unix-ms timestamp → (y, m, d, h, min, weekday).
pub fn utc_parts(ms: i64) -> (u16, u16, u16, u16, u16, u16) {
    let days = ms.div_euclid(86_400_000);
    let rem = ms.rem_euclid(86_400_000) / 1000;
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let wd = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    (y as u16, m as u16, d as u16, (rem / 3600) as u16, (rem % 3600 / 60) as u16, wd as u16)
}

pub const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Calendar (phone calendars via Cosmos Share): the next events, grouped by day.
fn draw_agenda(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let now = crate::util::now_ms();
    let (y, m, day, ..) = local_parts(now);
    let painter = ui.painter().clone();
    painter.text(r.left_top(), egui::Align2::LEFT_TOP, crate::theme::ic::CALENDAR, theme::font(13.0), p.accent_text);
    painter.text(r.left_top() + vec2(20.0, -1.0), egui::Align2::LEFT_TOP, "Calendar", theme::font_bold(13.0), p.accent_text);
    let rows = ((r.height() - 26.0) / 40.0).floor().max(1.0) as usize;
    let rows = if w.h <= 1 { 1 } else { rows };
    let mut yy = r.top() + 26.0;
    let mut last_day = None;
    let mut shown = 0;
    for e in d.agenda.upcoming(now, rows * 2) {
        if shown >= rows || yy + 34.0 > r.bottom() + 4.0 { break; }
        // all-day events are stored at UTC midnight: read their date without a time-zone shift
        let (ey, em, ed, eh, emin, wd) = if e.all_day { utc_parts(e.start_ms) } else { local_parts(e.start_ms) };
        let key = (ey, em, ed);
        if last_day != Some(key) && w.h > 2 {
            let label = if key == (y, m, day) { "Today".to_string() } else { format!("{}, {} {}", WEEKDAYS[wd as usize % 7], ed, MONTHS[(em as usize).clamp(1, 12) - 1]) };
            painter.text(pos2(r.left(), yy), egui::Align2::LEFT_TOP, label, theme::font_bold(12.0), p.muted);
            yy += 18.0;
            last_day = Some(key);
        }
        let row = Rect::from_min_size(pos2(r.left(), yy), vec2(r.width(), 34.0));
        painter.rect_filled(Rect::from_min_size(row.left_top() + vec2(0.0, 3.0), vec2(4.0, 28.0)), 2.0, d.agenda.color_of(&e.cal_id));
        let time = if e.all_day { "All day".to_string() } else { format!("{eh:02}:{emin:02}") };
        let when = if w.h <= 2 && key != (y, m, day) { format!("{} {}", WEEKDAYS[wd as usize % 7], time) } else { time };
        painter.text(row.left_top() + vec2(12.0, 1.0), egui::Align2::LEFT_TOP, elide(&e.title, row.width() - 12.0, 14.0), theme::font(14.0), p.text);
        let sub = if e.location.is_empty() { when } else { format!("{when} · {}", e.location) };
        painter.text(row.left_top() + vec2(12.0, 18.0), egui::Align2::LEFT_TOP, elide(&sub, row.width() - 12.0, 12.0), theme::font(12.0), p.muted);
        yy += 40.0;
        shown += 1;
    }
    if shown == 0 {
        let msg = if d.agenda.events.is_empty() && !d.phone.connected { "Connect your phone in Cosmos Share" } else { "Nothing planned" };
        painter.text(pos2(r.left(), r.top() + 30.0), egui::Align2::LEFT_TOP, msg, theme::font(14.0), p.muted);
    }
    let resp = ui.interact(r, ui.scope_id().with("agenda"), egui::Sense::click());
    if resp.clicked() { out.push(Action::Sibling("GalaxyShare", String::new())); }
}

/// Cut text to fit a width (approximate: average glyph ≈ 0.52 × font size).
pub fn elide(s: &str, width: f32, size: f32) -> String {
    let max = ((width / (size * 0.52)).floor() as usize).max(3);
    if s.chars().count() <= max { return s.to_string(); }
    let mut t: String = s.chars().take(max - 1).collect();
    t.push('…');
    t
}
