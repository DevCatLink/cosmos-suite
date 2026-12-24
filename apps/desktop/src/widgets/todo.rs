//! To-do list: a short checklist saved with the layout; ticked items stay
//! (struck through) for a day, then go.

use egui::{Align2, Rect, Ui, vec2};
use serde::{Deserialize, Serialize};

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::Action;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Todo {
    pub text: String,
    #[serde(default)] pub done_at: Option<i64>,
}

pub const MAX_ITEMS: usize = 50;
pub const MAX_CHARS: usize = 200;
const DAY: i64 = 86_400_000;

/// Adds a trimmed item (cut to MAX_CHARS characters). False if empty or the list is full.
pub fn add(list: &mut Vec<Todo>, text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || list.len() >= MAX_ITEMS { return false; }
    list.push(Todo { text: t.chars().take(MAX_CHARS).collect(), done_at: None });
    true
}

pub fn toggle(list: &mut [Todo], i: usize, now: i64) {
    if let Some(t) = list.get_mut(i) { t.done_at = if t.done_at.is_some() { None } else { Some(now) }; }
}

/// Drops items ticked more than a day ago. True if any went.
pub fn prune(list: &mut Vec<Todo>, now: i64) -> bool {
    let n = list.len();
    list.retain(|t| t.done_at.is_none_or(|d| now - d <= DAY));
    list.len() != n
}

pub fn open_count(list: &[Todo]) -> usize { list.iter().filter(|t| t.done_at.is_none()).count() }

pub fn draw(ui: &mut Ui, r: Rect, w: &mut WidgetCfg, out: &mut Vec<Action>) {
    let p = pal();
    let now = crate::util::now_ms();
    let before = w.opts.todos.clone();
    prune(&mut w.opts.todos, now);
    let open = open_count(&w.opts.todos);
    let painter = ui.painter().clone();
    if w.w < 3 || w.h < 3 {
        painter.text(r.left_top(), Align2::LEFT_TOP, "TO-DO", theme::font_bold(11.0), p.accent_text);
        painter.text(r.left_top() + vec2(-2.0, 12.0), Align2::LEFT_TOP, open.to_string(), theme::font_light(56.0), if open == 0 { theme::GOOD } else { p.text });
        painter.text(r.left_top() + vec2(0.0, 84.0), Align2::LEFT_TOP, if open == 1 { "thing to do" } else { "things to do" }, theme::font(13.0), p.text);
        let next = w.opts.todos.iter().find(|t| t.done_at.is_none()).map(|t| t.text.as_str()).unwrap_or(if w.opts.todos.is_empty() { "Make it bigger to add some" } else { "All done" });
        painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, super::elide(next, r.width(), 12.0), theme::font(12.0), p.muted);
    } else {
        painter.text(r.left_top(), Align2::LEFT_TOP, "TO-DO", theme::font_bold(11.0), p.accent_text);
        painter.text(r.right_top(), Align2::RIGHT_TOP, if open == 0 && !w.opts.todos.is_empty() { "all done".to_string() } else { format!("{open} open") }, theme::font(11.0), p.muted);
        let input_h = 32.0;
        let list = Rect::from_min_max(r.left_top() + vec2(0.0, 22.0), egui::pos2(r.right(), r.bottom() - input_h - 6.0));
        // open first, ticked ones after (struck through)
        let mut order: Vec<usize> = (0..w.opts.todos.len()).filter(|&i| w.opts.todos[i].done_at.is_none()).collect();
        order.extend((0..w.opts.todos.len()).filter(|&i| w.opts.todos[i].done_at.is_some()));
        let mut toggle_i = None;
        let mut remove_i = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list).id_salt(("todo-list", w.id)));
        egui::ScrollArea::vertical().id_salt(("todo-scroll", w.id)).max_height(list.height()).auto_shrink([false, false]).show(&mut child, |ui| {
            if order.is_empty() { ui.label(egui::RichText::new("Nothing yet. Type below and press Enter.").color(p.muted).size(13.0)); }
            for &i in &order {
                let t = &w.opts.todos[i];
                let (row, resp) = ui.allocate_exact_size(vec2(list.width() - 4.0, 28.0), egui::Sense::click());
                let painter = ui.painter();
                if resp.hovered() { painter.rect_filled(row, 8.0, egui::Color32::from_white_alpha(12)); }
                let c = row.left_center() + vec2(10.0, 0.0);
                let done = t.done_at.is_some();
                if done { painter.circle_filled(c, 8.0, p.accent); painter.text(c, Align2::CENTER_CENTER, "\u{E73E}", theme::font(10.0), p.on_accent); }
                else { painter.circle_stroke(c, 8.0, egui::Stroke::new(1.5, p.muted)); }
                let max_w = row.width() - 30.0 - if resp.hovered() { 24.0 } else { 0.0 };
                let g = painter.layout_no_wrap(super::elide(&t.text, max_w, 14.0), theme::font(14.0), if done { p.muted } else { p.text });
                let pos = egui::pos2(row.left() + 26.0, row.center().y - g.size().y / 2.0);
                let tw = g.size().x;
                painter.galley(pos, g, p.text);
                if done { painter.hline(pos.x..=pos.x + tw, row.center().y - 1.5, egui::Stroke::new(1.2, p.muted)); }
                if resp.hovered() {
                    let x = egui::pos2(row.right() - 12.0, row.center().y);
                    let xr = Rect::from_center_size(x, vec2(20.0, 20.0));
                    let hover_x = ui.rect_contains_pointer(xr);
                    ui.painter().text(x, Align2::CENTER_CENTER, "\u{E711}", theme::font(10.0), if hover_x { theme::DANGER } else { p.muted });
                    if resp.clicked() { if hover_x { remove_i = Some(i); } else { toggle_i = Some(i); } }
                } else if resp.clicked() { toggle_i = Some(i); }
            }
        });
        if let Some(i) = toggle_i { toggle(&mut w.opts.todos, i, now); }
        if let Some(i) = remove_i { w.opts.todos.remove(i); }
        // input row
        let key = ui.scope_id().with(("todo-input", w.id));
        let mut draft: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
        let ir = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - input_h), r.right_bottom());
        painter.rect_filled(ir, 12.0, egui::Color32::from_white_alpha(14));
        let full = w.opts.todos.len() >= MAX_ITEMS;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(ir.shrink2(vec2(12.0, 6.0))).id_salt(("todo-in", w.id)));
        let edit = egui::TextEdit::singleline(&mut draft).frame(egui::Frame::NONE).char_limit(MAX_CHARS)
            .hint_text(egui::RichText::new(if full { "The list is full (50)" } else { "Add a task…" }).color(p.muted))
            .font(theme::font(14.0)).desired_width(ir.width() - 24.0).background_color(egui::Color32::TRANSPARENT);
        let resp = child.add_enabled(!full, edit);
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && add(&mut w.opts.todos, &draft) {
            draft.clear();
            resp.request_focus();
        }
        ui.data_mut(|d| d.insert_temp(key, draft));
    }
    if w.opts.todos != before { out.push(Action::Dirty); }
}

#[cfg(test)]
mod tests {
    use super::*;
    const H: i64 = 3_600_000;

    #[test]
    fn adds_trimmed_text_within_limits() {
        let mut l = Vec::new();
        assert!(!add(&mut l, "   "));
        assert!(add(&mut l, "  Call the tax office  "));
        assert_eq!(l[0].text, "Call the tax office");
        assert!(add(&mut l, &"x".repeat(500)));
        assert_eq!(l[1].text.chars().count(), MAX_CHARS);
        assert!(add(&mut l, &"ä".repeat(300)), "cut on characters, not bytes");
        while l.len() < MAX_ITEMS { assert!(add(&mut l, "more")); }
        assert!(!add(&mut l, "the 51st"));
        assert_eq!(l.len(), MAX_ITEMS);
    }

    #[test]
    fn toggles_and_counts() {
        let mut l = Vec::new();
        add(&mut l, "a");
        add(&mut l, "b");
        assert_eq!(open_count(&l), 2);
        toggle(&mut l, 0, 5 * H);
        assert_eq!((l[0].done_at, open_count(&l)), (Some(5 * H), 1));
        toggle(&mut l, 0, 6 * H);
        assert_eq!((l[0].done_at, open_count(&l)), (None, 2));
        toggle(&mut l, 9, 6 * H); // out of range: nothing
    }

    #[test]
    fn snapshots() {
        let mut d = crate::widgets::Data::default();
        let now = crate::util::now_ms();
        let mut l = Vec::new();
        for t in ["Call the tax office", "Buy batteries for the scale", "Send the invoice to the printer", "Renew the domain"] { add(&mut l, t); }
        toggle(&mut l, 1, now);
        for (w, h, name) in [(4, 3, "todo-4x3"), (2, 2, "todo-2x2")] {
            let mut c = crate::snapshot::cfg(crate::config::Kind::Todo, w, h);
            c.opts.todos = l.clone();
            let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut d);
            crate::snapshot::save(name, iw, ih, &img);
        }
    }

    #[test]
    fn done_items_go_after_a_day() {
        let mut l = Vec::new();
        add(&mut l, "a");
        add(&mut l, "b");
        toggle(&mut l, 0, 0);
        assert!(!prune(&mut l, 23 * H));
        assert_eq!(l.len(), 2);
        assert!(prune(&mut l, 25 * H));
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text, "b");
    }
}
