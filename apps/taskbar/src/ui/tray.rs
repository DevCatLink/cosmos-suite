//! The notification-area icons (from our tray host) in a One UI card above "^".

use egui::{Color32, Id, Rect, Sense, TextureId, pos2, vec2};

use super::peek::MARGIN;
use super::pal;
use crate::tray::Click;

const CELL: f32 = 48.0;
const PAD: f32 = 12.0;
/// The line under the icons with the name of the one under the pointer.
const NAME_H: f32 = 24.0;
const COLS: usize = 5;

pub fn size(n: usize) -> egui::Vec2 {
    let cols = if n == 0 { COLS } else { n.clamp(4, COLS) } as f32;
    let rows = n.div_ceil(COLS).max(1) as f32;
    vec2(cols * CELL + 2.0 * (PAD + MARGIN), rows * CELL + NAME_H + 2.0 * (PAD + MARGIN))
}

/// Returns (icon index, kind of click) when an icon was clicked.
pub fn draw(ui: &mut egui::Ui, icons: &[(Option<TextureId>, String)]) -> Option<(usize, Click)> {
    let p = pal();
    let card = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), card, 24.0, super::Level::Menu);
    let mut out = None;
    // names go on their own line: a tooltip would be cut off at this small window's edge
    let mut name = if icons.is_empty() { "No apps in the background" } else { "Hidden icons" };
    for (i, (tex, tip)) in icons.iter().enumerate() {
        let r = Rect::from_min_size(card.min + vec2(PAD + (i % COLS) as f32 * CELL, PAD + (i / COLS) as f32 * CELL), vec2(CELL, CELL)).shrink(4.0);
        let resp = ui.interact(r, Id::unique(("tray", i)), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 14.0, p.hover);
            if !tip.is_empty() { name = tip.lines().next().unwrap_or(tip); }
        }
        match tex {
            Some(t) => { ui.painter().image(*t, Rect::from_center_size(r.center(), vec2(24.0, 24.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
            None => { ui.painter().circle_filled(r.center(), 8.0, p.muted); }
        }
        if resp.double_clicked() { out = Some((i, Click::Double)); } else if resp.clicked() { out = Some((i, Click::Left)); }
        if resp.secondary_clicked() || resp.long_touched() { out = Some((i, Click::Right)); }
    }
    let g = super::line_trunc(ui.ctx(), name, egui::FontId::proportional(12.5), p.muted, card.width() - 2.0 * PAD);
    ui.painter().galley(pos2(card.center().x - g.size().x / 2.0, if icons.is_empty() { card.center().y } else { card.bottom() - PAD - NAME_H / 2.0 + 2.0 } - g.size().y / 2.0), g, p.muted);
    out
}

/// One UI OSD pill (volume / mic) shown above the bar in shell mode.
pub fn draw_osd(ui: &mut egui::Ui, glyph: &str, label: &str, level: Option<f32>) {
    let p = pal();
    let r = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), r, r.height() / 2.0, super::Level::Chip);
    ui.painter().text(pos2(r.left() + 30.0, r.center().y), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(18.0), p.text);
    match level {
        Some(l) => {
            let bar = Rect::from_min_max(pos2(r.left() + 56.0, r.center().y - 4.0), pos2(r.right() - 56.0, r.center().y + 4.0));
            ui.painter().rect_filled(bar, 4.0, p.line);
            ui.painter().rect_filled(Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * l.clamp(0.0, 1.0), bar.bottom())), 4.0, p.accent);
            ui.painter().text(pos2(r.right() - 28.0, r.center().y), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(13.0), p.text);
        }
        None => { ui.painter().text(pos2(r.left() + 56.0, r.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(14.0), p.text); }
    }
}
