//! The battery next to the clock, like One UI 9's status bar: a filled pill with the number in it
//! (the empty part is dimmer), or only the number with a small "%". While it charges the pill gets
//! wider for a bolt before the number, and the bolt takes the place of the "%"; the colour stays.

use egui::{Align2, Color32, FontFamily, FontId, Rect, Shape, Stroke, pos2, vec2};

use super::{pal, tok};
use crate::config::BatteryStyle;
use crate::power::Power;

const H: f32 = 16.0;
const W: f32 = 27.0;
/// Width and height of the bolt.
const BOLT: egui::Vec2 = vec2(6.4, 9.0);

pub struct Look { style: BatteryStyle, percent: u8, number: bool, bolt: bool, fill: Color32, pub width: f32 }

/// The numbers' font: medium weight, see `apply_theme`.
fn font(size: f32) -> FontId { FontId::new(size, FontFamily::Name("medium".into())) }

/// Red when nearly empty, amber in energy saver, else the bar's text colour (also while charging).
fn colour(p: &Power, percent: u8, text: Color32) -> Color32 {
    if p.charging { text } else if percent <= 15 && !p.on_ac { tok::DESTRUCTIVE } else if p.saver { tok::WARNING } else { text }
}

/// What is drawn and how wide it is; None without a battery.
pub fn look(ctx: &egui::Context, p: &Power, style: BatteryStyle, number: bool) -> Option<Look> {
    let percent = p.percent?.min(100);
    let bolt = p.charging || p.on_ac;
    let width = match style {
        BatteryStyle::Pill => match (bolt && number, percent) { (true, 100) => 39.0, (true, _) => 34.0, _ => W },
        BatteryStyle::Number => {
            let w = |t: String, s: f32| ctx.fonts_mut(|f| f.layout_no_wrap(t, font(s), Color32::WHITE).size().x);
            w(percent.to_string(), 15.0) + if bolt { 3.0 + BOLT.x } else { 1.0 + w("%".into(), 10.0) }
        }
    };
    Some(Look { style, percent, number, bolt, fill: colour(p, percent, pal().text), width })
}

/// Where the filled part ends: never a full pill below 100 %, never an empty one above 0 %.
fn filled(percent: u8, w: f32) -> f32 {
    if percent == 0 { 0.0 } else if percent >= 100 { w } else { (w * percent as f32 / 100.0).clamp(2.0, w - 1.5) }
}

/// Dark numbers on a bright pill, white ones on a dark pill.
fn digits(fill: Color32) -> Color32 {
    let l = 0.3 * fill.r() as f32 + 0.59 * fill.g() as f32 + 0.11 * fill.b() as f32;
    if l > 110.0 { Color32::from_rgb(0x30, 0x30, 0x34) } else { Color32::WHITE }
}

/// One UI's slanted bolt: two triangles that overlap in the middle.
fn bolt(pt: &egui::Painter, left: f32, cy: f32, col: Color32) {
    let at = |x: f32, y: f32| pos2(left + x * BOLT.x, cy + (y - 0.5) * BOLT.y);
    pt.add(Shape::convex_polygon(vec![at(0.80, 0.0), at(0.66, 0.62), at(0.0, 0.62)], col, Stroke::NONE));
    pt.add(Shape::convex_polygon(vec![at(0.20, 1.0), at(0.34, 0.38), at(1.0, 0.38)], col, Stroke::NONE));
}

pub fn draw(pt: &egui::Painter, left: f32, cy: f32, l: &Look) {
    let px = pt.ctx().pixels_per_point();
    let snap = |v: f32| (v * px).round() / px;
    match l.style {
        BatteryStyle::Pill => {
            let r = Rect::from_min_size(pos2(snap(left), snap(cy - H / 2.0)), vec2(l.width, H));
            pt.rect_filled(r, H / 2.0, l.fill.gamma_multiply(0.5));
            let end = snap(r.left() + filled(l.percent, r.width()));
            // numbers dark on the filled part, white on the dim one, so that a nearly empty battery is readable
            let part = |from: f32, to: f32| pt.with_clip_rect(Rect::from_min_max(pos2(from, r.top() - 1.0), pos2(to, r.bottom() + 1.0)).intersect(pt.clip_rect()));
            let (full, rest) = (part(r.left() - 1.0, end), part(end, r.right() + 1.0));
            full.rect_filled(r, H / 2.0, l.fill);
            let ink = digits(l.fill);
            let text = if l.number { l.percent.to_string() } else { String::new() };
            let g = pt.layout_no_wrap(text, font(if l.percent == 100 { 11.5 } else { 13.0 }), ink);
            let w = g.size().x;
            let before = match (l.bolt, l.number) { (true, true) => BOLT.x + 1.5, (true, false) => BOLT.x, _ => 0.0 };
            let x = r.center().x - (w + before) / 2.0;
            for (pt, col) in [(full, ink), (rest, Color32::WHITE)] {
                if l.bolt { bolt(&pt, x, r.center().y, col); }
                pt.galley_with_override_text_color(pos2(x + before, r.center().y - g.size().y / 2.0), g.clone(), col);
            }
        }
        BatteryStyle::Number => {
            let g = pt.layout_no_wrap(l.percent.to_string(), font(15.0), l.fill);
            let w = g.size().x;
            pt.galley(pos2(left, cy - g.size().y / 2.0), g, l.fill);
            if l.bolt { bolt(pt, left + w + 3.0, cy, l.fill); }
            else { pt.text(pos2(left + w + 1.0, cy + 0.5), Align2::LEFT_CENTER, "%", font(10.0), l.fill); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filled_part_tells_the_truth() {
        assert_eq!((filled(0, 27.0), filled(100, 27.0)), (0.0, 27.0));
        assert!(filled(1, 27.0) >= 2.0 && filled(99, 27.0) <= 25.5);
        assert!((filled(50, 27.0) - 13.5).abs() < 0.01);
    }

    #[test]
    fn colours_follow_the_state() {
        let p = Power { percent: Some(10), ..Default::default() };
        assert_eq!(colour(&p, 10, Color32::WHITE), tok::DESTRUCTIVE);
        assert_eq!(colour(&Power { on_ac: true, charging: true, ..p }, 10, Color32::WHITE), Color32::WHITE);
        assert_eq!(colour(&Power { saver: true, ..p }, 60, Color32::WHITE), tok::WARNING);
        assert_eq!(colour(&Power { on_ac: true, ..p }, 85, Color32::WHITE), Color32::WHITE);
        assert_eq!(digits(Color32::BLACK), Color32::WHITE);
        assert_ne!(digits(tok::DESTRUCTIVE), Color32::WHITE);
    }
}
