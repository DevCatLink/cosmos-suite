//! Battery: the Galaxy Book (pushed by Windows power notifications, never polled) and the phone
//! (from Cosmos Share's Link pipe). The Phone widget adds "Ring" and "Send files".

use egui::{Align2, Color32, Pos2, Rect, Stroke, Ui, pos2, vec2};

use crate::config::WidgetCfg;
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

fn level_color(pct: u8, charging: bool) -> Color32 {
    if charging { theme::GOOD } else if pct <= 15 { theme::DANGER } else { pal().accent }
}

/// One UI battery ring with the device glyph in the middle.
fn ring(p: &egui::Painter, c: Pos2, r: f32, pct: u8, charging: bool, glyph: &str) {
    p.circle_stroke(c, r, Stroke::new(r * 0.16, Color32::from_white_alpha(28)));
    let frac = pct as f32 / 100.0;
    let n = (64.0 * frac).ceil().max(1.0) as usize;
    let pts: Vec<Pos2> = (0..=n).map(|i| {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 / n as f32 * frac * std::f32::consts::TAU;
        c + vec2(a.cos(), a.sin()) * r
    }).collect();
    p.add(egui::Shape::line(pts, Stroke::new(r * 0.16, level_color(pct, charging))));
    p.text(c, Align2::CENTER_CENTER, glyph, theme::font(r * 0.75), pal().text);
}

pub fn draw_battery(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data) {
    let p = pal();
    let painter = ui.painter().clone();
    let mut devices: Vec<(&str, String, u8, bool)> = Vec::new();
    if let Some(pct) = d.power.percent { devices.push((ic::LAPTOP, "Galaxy Book".into(), pct, d.power.charging || (d.power.on_ac && pct >= 99))); }
    if d.phone.connected && let Some((pct, ch)) = d.phone.battery { devices.push((ic::PHONE, d.phone.name.clone(), pct, ch)); }
    if devices.is_empty() {
        painter.text(r.left_top(), Align2::LEFT_TOP, super::elide("Phone not connected", r.width(), 14.0), theme::font(14.0), p.muted);
        return;
    }
    let n = devices.len() as f32;
    if w.w >= 3 && w.h <= 2 || w.h == 1 {
        // side by side
        let colw = r.width() / n;
        for (i, (g, name, pct, ch)) in devices.iter().enumerate() {
            let cx = r.left() + colw * i as f32;
            let rad = (r.height() * 0.3).min(colw * 0.22).max(10.0);
            ring(&painter, pos2(cx + rad + 4.0, r.center().y), rad, *pct, *ch, g);
            let x = cx + rad * 2.0 + 16.0;
            painter.text(pos2(x, r.center().y - 2.0), Align2::LEFT_BOTTOM, format!("{pct}%"), theme::font_bold(22.0), p.text);
            painter.text(pos2(x, r.center().y + 2.0), Align2::LEFT_TOP, super::elide(name, colw - rad * 2.0 - 20.0, 12.0), theme::font(12.0), p.muted);
        }
    } else {
        // stacked rows
        let rowh = r.height() / n;
        for (i, (g, name, pct, ch)) in devices.iter().enumerate() {
            let cy = r.top() + rowh * (i as f32 + 0.5);
            let rad = (rowh * 0.32).min(28.0);
            ring(&painter, pos2(r.left() + rad + 2.0, cy), rad, *pct, *ch, g);
            let x = r.left() + rad * 2.0 + 14.0;
            painter.text(pos2(x, cy - 1.0), Align2::LEFT_BOTTOM, format!("{pct}%"), theme::font_bold(20.0), p.text);
            let sub = if *ch { format!("{name} · charging") } else { name.clone() };
            painter.text(pos2(x, cy + 1.0), Align2::LEFT_TOP, super::elide(&sub, r.right() - x, 12.0), theme::font(12.0), p.muted);
        }
    }
    if d.power.saver {
        painter.text(r.right_top(), Align2::RIGHT_TOP, ic::SAVER, theme::font(14.0), theme::GOOD);
    }
}

pub fn draw_phone(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let name = if d.phone.name.is_empty() { "Phone" } else { &d.phone.name };
    painter.text(r.left_top(), Align2::LEFT_TOP, super::elide(name, r.width(), 15.0), theme::font_bold(15.0), p.text);
    let status = if !d.phone.connected { "Not connected".to_string() } else {
        match d.phone.battery { Some((b, true)) => format!("{b}% · charging"), Some((b, false)) => format!("{b}%"), None => "Connected".into() }
    };
    painter.text(r.left_top() + vec2(0.0, 20.0), Align2::LEFT_TOP, status, theme::font(13.0), p.muted);
    if let (true, Some((pct, ch))) = (d.phone.connected, d.phone.battery) && (w.w >= 3 || w.h >= 2) {
        let rad = (r.height() * 0.22).min(26.0);
        ring(&painter, pos2(r.right() - rad - 4.0, r.top() + rad + 4.0), rad, pct, ch, ic::PHONE);
    }
    if w.h >= 2 {
        let by = r.bottom() - 20.0;
        let ring_btn = super::round_button(ui, pos2(r.left() + 20.0, by), 20.0, ic::RING, false);
        if ring_btn.clicked() { out.push(Action::RingPhone); }
        ring_btn.on_hover_text("Ring my phone");
        let send = super::round_button(ui, pos2(r.left() + 68.0, by), 20.0, "\u{E724}", true);
        if send.clicked() { out.push(Action::Sibling("GalaxyShare", String::new())); }
        send.on_hover_text("Open Cosmos Share");
    }
}
