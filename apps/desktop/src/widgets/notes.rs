//! Sticky notes, saved in desktop.json (a second after the last keystroke).

use egui::{Color32, Rect, Ui};

use crate::config::WidgetCfg;
use crate::theme::pal;
use crate::widgets::Action;

/// Note tints (One UI notes colours, dark): none, yellow, green, blue, pink.
pub const TINTS: [(u8, u8, u8); 5] = [(0, 0, 0), (0x5a, 0x4a, 0x10), (0x16, 0x4a, 0x2a), (0x10, 0x2c, 0x5a), (0x5a, 0x1c, 0x40)];

pub fn tint(i: u8) -> Option<Color32> {
    (i > 0).then(|| { let (r, g, b) = TINTS[(i as usize).min(TINTS.len() - 1)]; Color32::from_rgba_unmultiplied(r, g, b, 200) })
}

pub fn draw(ui: &mut Ui, card: Rect, w: &mut WidgetCfg, out: &mut Vec<Action>) {
    if let Some(c) = tint(w.opts.tint) { ui.painter().rect_filled(card.shrink(1.0), crate::theme::CARD_RADIUS - 1.0, c); }
    let inner = card.shrink2(egui::vec2(14.0, 12.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt(("note", w.id)));
    egui::ScrollArea::vertical().id_salt(("note-scroll", w.id)).max_height(inner.height()).show(&mut child, |ui| {
        let edit = egui::TextEdit::multiline(&mut w.opts.text)
            .frame(egui::Frame::NONE)
            .hint_text(egui::RichText::new("Write a note…").color(pal().muted))
            .font(egui::FontId::proportional(15.0))
            .desired_width(inner.width())
            .desired_rows(((inner.height() - 4.0) / 20.0).max(1.0) as usize)
            .background_color(Color32::TRANSPARENT);
        if ui.add(edit).changed() { out.push(Action::Dirty); }
    });
}
