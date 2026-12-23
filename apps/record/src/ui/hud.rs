//! Small on-screen layers around a recording:
//! - the 3-2-1 countdown (click-through, not captured),
//! - the keystroke overlay (click-through, *captured*: it is meant to be in the video),
//! - the webcam bubble preview (draggable; not captured: the recorder draws the camera into the
//!   video itself at the same spot, which also works when recording a single window),
//! - the drawing layer (pen/finger strokes on a transparent full-screen window, captured).

use std::time::{Duration, Instant};

use egui::{Color32, Pos2, Shape, Stroke, vec2};

use super::pal;

// ---------- countdown ----------

/// `hint`: a line under the number (how to cancel when the toolbar isn't there).
pub fn countdown(ui: &mut egui::Ui, n: u32, hint: Option<&str>) {
    let r = ui.max_rect();
    let c = r.center();
    let rad = r.width().min(r.height()) / 2.0 - 4.0;
    // frosted-tint disc (the countdown window is click-through, so no blur behind it) with the
    // accent ring, like One UI's screen recorder countdown
    ui.painter().circle_filled(c, rad, Color32::from_rgba_premultiplied(9, 9, 12, 215));
    ui.painter().circle_stroke(c, rad - 0.5, Stroke::new(1.0, Color32::from_rgba_premultiplied(23, 23, 23, 23)));
    ui.painter().circle_stroke(c, rad - 6.0, Stroke::new(3.0, pal().accent));
    ui.painter().text(c, egui::Align2::CENTER_CENTER, n.to_string(), egui::FontId::new(rad * 0.9, egui::FontFamily::Name("bold".into())), Color32::WHITE);
    if let Some(h) = hint {
        ui.painter().text(c + vec2(0.0, rad * 0.66), egui::Align2::CENTER_CENTER, h, egui::FontId::proportional(rad * 0.14), Color32::from_gray(200));
    }
}

// ---------- keystrokes ----------

pub struct Keys { chips: Vec<(String, Instant, bool)> }

const KEY_LIFE: Duration = Duration::from_millis(2200);

impl Keys {
    pub fn new() -> Self { Keys { chips: Vec::new() } }

    /// A key went down (vk, modifier bits: 1 Ctrl, 2 Alt, 4 Shift, 8 Win).
    pub fn push(&mut self, vk: u32, mods: u32) {
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 | 0x14) { return; } // modifiers alone
        let typed = mods & 0b1011 == 0 && matches!(vk, 0x30..=0x39 | 0x41..=0x5A | 0x20);
        let now = Instant::now();
        if typed {
            let ch = match vk { 0x20 => ' ', 0x41..=0x5A if mods & 4 == 0 => (vk as u8 + 32) as char, _ => vk as u8 as char };
            if let Some(last) = self.chips.last_mut().filter(|c| c.2 && c.0.chars().count() < 28) {
                last.0.push(ch);
                last.1 = now;
                return;
            }
            self.chips.push((ch.to_string(), now, true));
        } else {
            let mut s = String::new();
            if mods & 8 != 0 { s.push_str("Win + "); }
            if mods & 1 != 0 { s.push_str("Ctrl + "); }
            if mods & 2 != 0 { s.push_str("Alt + "); }
            if mods & 4 != 0 { s.push_str("Shift + "); }
            s.push_str(&crate::config::key_name(vk));
            self.chips.push((s, now, false));
        }
        if self.chips.len() > 4 { self.chips.remove(0); }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let now = Instant::now();
        self.chips.retain(|c| now.duration_since(c.1) < KEY_LIFE);
        let r = ui.max_rect();
        let font = egui::FontId::new(22.0, egui::FontFamily::Name("bold".into()));
        let galleys: Vec<_> = self.chips.iter().map(|c| {
            let a = 1.0 - (now.duration_since(c.1).as_secs_f32() / KEY_LIFE.as_secs_f32()).powi(3);
            (ui.painter().layout_no_wrap(c.0.clone(), font.clone(), Color32::WHITE.gamma_multiply(a)), a)
        }).collect();
        let total: f32 = galleys.iter().map(|(g, _)| g.size().x + 36.0).sum::<f32>() + 10.0 * galleys.len().saturating_sub(1) as f32;
        let mut x = r.center().x - total / 2.0;
        for (g, a) in galleys {
            let w = g.size().x + 36.0;
            let chip = egui::Rect::from_min_size(Pos2::new(x, r.center().y - 26.0), vec2(w, 52.0));
            ui.painter().rect_filled(chip, 26.0, Color32::from_black_alpha((200.0 * a) as u8));
            ui.painter().galley(chip.center() - g.size() / 2.0, g, Color32::WHITE);
            x += w + 10.0;
        }
        if !self.chips.is_empty() { ui.ctx().request_repaint_after(Duration::from_millis(50)); }
    }
}

// ---------- webcam bubble ----------

/// The preview texture id in the bubble window's painter.
pub const CAM_TEXTURE: u64 = 3;

pub enum BubbleCmd { DragStart, Drag }

pub fn bubble(ui: &mut egui::Ui, have_preview: bool) -> Vec<BubbleCmd> {
    let mut out = Vec::new();
    let r = ui.max_rect().shrink(3.0);
    let resp = ui.allocate_rect(r, egui::Sense::drag());
    if have_preview {
        ui.painter().image(egui::TextureId::User(CAM_TEXTURE), r, egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
    } else {
        ui.painter().circle_filled(r.center(), r.width() / 2.0, pal().item);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, super::ic::WEBCAM, egui::FontId::proportional(28.0), pal().muted);
    }
    ui.painter().circle_stroke(r.center(), r.width() / 2.0 - 1.0, Stroke::new(2.0, Color32::WHITE));
    if resp.drag_started() { out.push(BubbleCmd::DragStart); }
    if resp.dragged() { out.push(BubbleCmd::Drag); }
    out
}

// ---------- drawing ----------

pub struct Drawing { strokes: Vec<(Color32, Vec<Pos2>)>, pub pen: usize, active: bool }

impl Drawing {
    pub fn new(pen: usize) -> Self { Drawing { strokes: Vec::new(), pen, active: false } }
    pub fn clear(&mut self) { self.strokes.clear(); self.active = false; }
    /// Take back the last stroke.
    pub fn undo(&mut self) { self.strokes.pop(); self.active = false; }
    /// The layer moved: keep the strokes where they are on the screen.
    pub fn shift(&mut self, d: egui::Vec2) { for p in self.strokes.iter_mut().flat_map(|s| s.1.iter_mut()) { *p += d; } }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let r = ui.max_rect();
        // a near-invisible fill: some drivers skip hit-testing fully transparent composition
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(1));
        let resp = ui.allocate_rect(r, egui::Sense::drag());
        let color = super::pill::PENS[self.pen.min(super::pill::PENS.len() - 1)];
        if resp.drag_started()
            && let Some(p) = resp.interact_pointer_pos() { self.strokes.push((color, vec![p])); self.active = true; }
        if resp.dragged() && self.active
            && let (Some(p), Some(s)) = (resp.interact_pointer_pos(), self.strokes.last_mut())
                && s.1.last().is_none_or(|l| l.distance(p) > 1.5) { s.1.push(p); }
        if resp.drag_stopped() { self.active = false; }
        for (c, pts) in &self.strokes {
            if pts.len() == 1 { ui.painter().circle_filled(pts[0], 3.0, *c); } else {
                ui.painter().add(Shape::line(pts.clone(), Stroke::new(6.0, *c)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_clear_and_a_moved_layer() {
        let mut d = Drawing::new(0);
        d.strokes = vec![(Color32::WHITE, vec![Pos2::new(1.0, 2.0)]), (Color32::WHITE, vec![Pos2::new(5.0, 5.0)])];
        d.active = true;
        d.undo();
        assert_eq!((d.strokes.len(), d.active), (1, false), "the rest of an undone stroke must not join the one before");
        d.shift(vec2(10.0, -2.0));
        assert_eq!(d.strokes[0].1[0], Pos2::new(11.0, 0.0));
        d.clear();
        d.undo();
        assert!(d.strokes.is_empty());
    }
}
