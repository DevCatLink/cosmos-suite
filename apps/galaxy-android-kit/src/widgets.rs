//! Touch-sized One UI widgets. No hover states: pressed is the only feedback on a phone.

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Response, RichText, Sense, Stroke, Ui};

use crate::icons::{self, Icon};
use crate::theme::*;

pub fn card() -> egui::Frame {
    egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(R_CARD)).inner_margin(egui::Margin::same(18))
}

/// Centres content in a column of at most `max_w` points (tablets, unfolded screens).
pub fn column<R>(ui: &mut Ui, max_w: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let full = ui.available_rect_before_wrap();
    let w = full.width().min(max_w);
    let r = Rect::from_min_size(pos2(full.center().x - w / 2.0, full.top()), vec2(w, full.height()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(r), |ui| { ui.set_width(w); f(ui) }).inner
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(title).color(ACCENT_TEXT).size(15.0).strong());
}

/// Small wrapped explanation text.
pub fn muted(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(MUTED).size(14.5)).wrap());
}

/// Single-line text, ellipsised at `max_w`.
pub fn text1(p: &egui::Painter, pos: egui::Pos2, s: &str, size: f32, color: Color32, max_w: f32) {
    let mut job = LayoutJob::single_section(s.to_string(), TextFormat::simple(FontId::proportional(size), color));
    job.wrap = TextWrapping::truncate_at_width(max_w.max(10.0));
    let g = p.layout_job(job);
    p.galley(pos, g, color);
}

/// Page title; with `back` a back arrow in front. True when the arrow was tapped.
pub fn header(ui: &mut Ui, title: &str, back: bool) -> bool {
    let tapped = ui.horizontal(|ui| {
        let b = back && icon_button(ui, Icon::Back, 44.0).clicked();
        ui.label(RichText::new(title).size(if back { 24.0 } else { 28.0 }).strong());
        b
    }).inner;
    ui.add_space(8.0);
    tapped
}

pub fn icon_button(ui: &mut Ui, icon: Icon, s: f32) -> Response { icon_button_col(ui, icon, s, TEXT) }

pub fn icon_button_col(ui: &mut Ui, icon: Icon, s: f32, col: Color32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(s, s), Sense::click());
    if resp.is_pointer_button_down_on() { ui.painter().circle_filled(r.center(), s / 2.0, HOVER); }
    icons::paint(ui.painter(), r.shrink(s * 0.25), icon, col);
    resp
}

fn pill(ui: &mut Ui, text: &str, h: f32, pad: f32, min_w: f32, size: f32, bg: Color32, down: Color32, fg: Color32) -> Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), FontId::proportional(size), fg);
    let w = (g.size().x + 2.0 * pad).max(min_w);
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    ui.painter().rect_filled(r, CornerRadius::same((h / 2.0) as u8), if resp.is_pointer_button_down_on() { down } else { bg });
    ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
    resp
}

/// The one main action of a page.
pub fn primary(ui: &mut Ui, text: &str) -> Response {
    pill(ui, text, 54.0, 30.0, 180.0, 17.0, ACCENT, ACCENT.gamma_multiply(0.8), Color32::WHITE)
}

pub fn flat_button(ui: &mut Ui, text: &str) -> Response { pill(ui, text, 48.0, 20.0, 96.0, 16.0, INNER, HOVER, ACCENT_TEXT) }

pub fn chip(ui: &mut Ui, text: &str) -> Response { pill(ui, text, 40.0, 16.0, 0.0, 14.5, ACCENT_BG, HOVER, ACCENT_TEXT) }

/// Icon above a label, `w` wide (rows of actions).
pub fn action_button(ui: &mut Ui, icon: Icon, label: &str, w: f32) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 64.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(R_ITEM), if resp.is_pointer_button_down_on() { HOVER } else { INNER });
    icons::paint(p, Rect::from_center_size(pos2(r.center().x, r.top() + 23.0), vec2(22.0, 22.0)), icon, ACCENT_TEXT);
    p.text(pos2(r.center().x, r.bottom() - 15.0), Align2::CENTER_CENTER, label, FontId::proportional(14.0), TEXT);
    resp
}

/// Row that opens something: icon, title, optional second line, chevron.
pub fn nav_row(ui: &mut Ui, icon: Icon, title: &str, sub: &str) -> Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, if sub.is_empty() { ROW } else { 64.0 }), Sense::click());
    let p = ui.painter();
    if resp.is_pointer_button_down_on() { p.rect_filled(r, CornerRadius::same(R_ITEM), HOVER); }
    icons::paint(p, Rect::from_min_size(pos2(r.left() + 6.0, r.center().y - 13.0), vec2(26.0, 26.0)), icon, ACCENT_TEXT);
    let tx = r.left() + 44.0;
    let tw = r.right() - tx - 30.0;
    if sub.is_empty() {
        text1(p, pos2(tx, r.center().y - 11.0), title, 17.0, TEXT, tw);
    } else {
        text1(p, pos2(tx, r.top() + 10.0), title, 17.0, TEXT, tw);
        text1(p, pos2(tx, r.top() + 35.0), sub, 14.0, MUTED, tw);
    }
    icons::paint(p, Rect::from_min_size(pos2(r.right() - 26.0, r.center().y - 9.0), vec2(18.0, 18.0)), Icon::Chevron, MUTED);
    resp
}

/// One UI switch row; true when toggled (`on` already has the new value).
pub fn switch_row(ui: &mut Ui, title: &str, desc: &str, on: &mut bool) -> bool {
    let w = ui.available_width();
    let text_w = w - 70.0;
    let desc_g = (!desc.is_empty()).then(|| ui.painter().layout(desc.to_string(), FontId::proportional(14.0), MUTED, text_w));
    let h = 30.0 + desc_g.as_ref().map_or(0.0, |g| g.size().y + 6.0);
    let (r, resp) = ui.allocate_exact_size(vec2(w, h.max(ROW)), Sense::click());
    let p = ui.painter();
    let ty = if desc.is_empty() { r.center().y - 11.0 } else { r.top() + 6.0 };
    text1(p, pos2(r.left(), ty), title, 17.0, TEXT, text_w);
    if let Some(g) = desc_g { p.galley(pos2(r.left(), r.top() + 32.0), g, MUTED); }
    let track = Rect::from_center_size(pos2(r.right() - 28.0, ty + 12.0), vec2(50.0, 28.0));
    let t = ui.ctx().animate_bool(resp.id, *on);
    p.rect_filled(track, CornerRadius::same(14), Color32::from(egui::lerp(egui::Rgba::from(INNER)..=egui::Rgba::from(ACCENT), t)));
    p.circle_filled(pos2(egui::lerp(track.left() + 14.0..=track.right() - 14.0, t), track.center().y), 10.0, Color32::WHITE);
    ui.add_space(4.0);
    if resp.clicked() { *on = !*on; true } else { false }
}

pub fn radio_row(ui: &mut Ui, label: &str, sub: &str, on: bool) -> Response {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, if sub.is_empty() { 50.0 } else { 62.0 }), Sense::click());
    let p = ui.painter();
    if resp.is_pointer_button_down_on() { p.rect_filled(r, CornerRadius::same(R_ITEM), HOVER); }
    let c = pos2(r.left() + 16.0, r.center().y);
    p.circle_stroke(c, 10.0, Stroke::new(2.0, if on { ACCENT } else { MUTED }));
    if on { p.circle_filled(c, 5.0, ACCENT); }
    let tx = r.left() + 40.0;
    let ty = if sub.is_empty() { r.center().y - 11.0 } else { r.top() + 9.0 };
    text1(p, pos2(tx, ty), label, 16.5, TEXT, r.right() - tx - 8.0);
    if !sub.is_empty() { text1(p, pos2(tx, r.top() + 33.0), sub, 14.0, MUTED, r.right() - tx - 8.0); }
    resp
}

/// Placeholder for an empty list.
pub fn empty(ui: &mut Ui, icon: Icon, title: &str, text: &str) {
    ui.add_space(36.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 36.0, ACCENT_BG);
        icons::paint(ui.painter(), r.shrink(20.0), icon, ACCENT_TEXT);
        ui.add_space(6.0);
        ui.label(RichText::new(title).size(20.0).strong());
        ui.add(egui::Label::new(RichText::new(text).color(MUTED).size(15.0)).wrap());
    });
}

/// Bottom bar with the app's sections. Returns the tapped one.
pub fn nav_bar(ui: &mut Ui, items: &[(Icon, &str)], active: usize) -> Option<usize> {
    let w = ui.available_width() / items.len().max(1) as f32;
    let mut out = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (ic, label)) in items.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
            let pill = Rect::from_center_size(r.center() - vec2(0.0, 10.0), vec2(56.0, 30.0));
            if i == active { ui.painter().rect_filled(pill, CornerRadius::same(15), ACCENT_BG); }
            let col = if i == active { ACCENT_TEXT } else { MUTED };
            icons::paint(ui.painter(), Rect::from_center_size(pill.center(), vec2(22.0, 22.0)), *ic, col);
            ui.painter().text(pos2(r.center().x, r.bottom() - 9.0), Align2::CENTER_CENTER, *label, FontId::proportional(13.0), col);
            if resp.clicked() { out = Some(i); }
        }
    });
    out
}

// ---- words for numbers

/// File size.
pub fn size(b: u64) -> String {
    let b = b as f64;
    if b < 1024.0 { format!("{b:.0} B") } else if b < 1048576.0 { format!("{:.0} KB", b / 1024.0) }
    else if b < 1073741824.0 { format!("{:.1} MB", b / 1048576.0) } else { format!("{:.2} GB", b / 1073741824.0) }
}

/// A duration in seconds.
pub fn dur(s: u64) -> String {
    if s < 60 { format!("{s} s") } else if s < 3600 { format!("{} min", s / 60) }
    else if s < 86400 { format!("{} h {} min", s / 3600, s % 3600 / 60) } else { format!("{} d {} h", s / 86400, s % 86400 / 3600) }
}

/// How long ago `t` was (both in milliseconds since 1970).
pub fn ago(t: i64, now: i64) -> String {
    let s = (now - t).max(0) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        86_400..=172_799 => "yesterday".into(),
        _ => format!("{} days ago", s / 86_400),
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!([size(0), size(2048), size(5 << 20), size(3 << 30)], ["0 B", "2 KB", "5.0 MB", "3.00 GB"]);
        assert_eq!([dur(5), dur(90), dur(3700), dur(90_000)], ["5 s", "1 min", "1 h 1 min", "1 d 1 h"]);
        let n = 1_000_000_000_000;
        assert_eq!([ago(n + 5, n), ago(n - 120_000, n), ago(n - 90_000_000, n), ago(n - 200_000_000, n)], ["just now", "2 min ago", "yesterday", "2 days ago"]);
    }
}
