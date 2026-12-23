//! Text fields. Android's keyboard edits a hidden `EditText` (see TextInput.java); egui only draws the
//! field and tells Java where the cursor is. That gives autocorrect, swipe typing and emoji for free.
//!
//! Positions are characters here and UTF-16 units on the Java side.

use egui::text::{CCursor, LayoutJob, TextFormat, TextWrapping};
use egui::text_selection::{visuals::paint_text_selection, CCursorRange};
use egui::{pos2, vec2, CornerRadius, Event, FontId, Key, Rect, Sense, Stroke, Ui};
use serde_json::{json, Value};

use crate::jvm::ui_call;
use crate::theme::*;
use crate::widgets::text1;

/// What kind of keyboard Android shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Text, Email, Password, Url, Number, Multiline, Search }

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Text => "text", Kind::Email => "email", Kind::Password => "password", Kind::Url => "url",
            Kind::Number => "number", Kind::Multiline => "multiline", Kind::Search => "search",
        }
    }
}

struct Active { id: String, text: String, sel: (usize, usize), typed: bool, seen: bool, reveal: bool }

/// The field being edited (at most one).
#[derive(Default)]
pub struct Text {
    active: Option<Active>,
    want: Option<String>,
    action: Option<(String, String)>,
}

/// Result of [`field`].
#[derive(Default, Debug)]
pub struct Field {
    /// The text changed this frame.
    pub changed: bool,
    /// The keyboard's action key: "next", "done", "send" or "search".
    pub action: Option<String>,
}

impl Text {
    /// Moves the keyboard to the field with this id the next time it's drawn.
    pub fn focus(&mut self, id: &str) { self.want = Some(id.to_string()); }

    pub fn is_active(&self) -> bool { self.active.is_some() }

    /// This field has the keyboard, or gets it when it's drawn next.
    pub fn editing(&self, id: &str) -> bool { self.active.as_ref().is_some_and(|a| a.id == id) || self.want.as_deref() == Some(id) }

    /// Closes the keyboard.
    pub fn end(&mut self) {
        self.want = None;
        if self.active.take().is_some() { ui_call("edit_end", json!({})); }
    }

    pub(crate) fn on_text(&mut self, ev: &Value) {
        let Some(a) = self.active.as_mut().filter(|a| ev["id"] == a.id.as_str()) else { return };
        let Some(t) = ev["text"].as_str() else { return };
        let n = |k: &str| ev[k].as_i64().map_or(usize::MAX, |v| v.max(0) as usize);
        a.sel = (from_utf16(t, n("sel_start")), from_utf16(t, n("sel_end")));
        a.typed |= a.text != t;
        a.text = t.to_string();
        a.reveal = true;
    }

    pub(crate) fn on_action(&mut self, ev: &Value) {
        if let (Some(id), Some(x)) = (ev["id"].as_str(), ev["action"].as_str()) { self.action = Some((id.into(), x.into())); }
    }

    /// Keys that reached the app's window instead of the hidden EditText go back to Java.
    pub(crate) fn begin(&mut self, ctx: &egui::Context) {
        let Some(a) = &mut self.active else { self.action = None; return };
        a.seen = false;
        let mut keys = Vec::new();
        ctx.input_mut(|i| i.events.retain(|e| match e {
            Event::Key { key: Key::Backspace, pressed, .. } => { if *pressed { keys.push(json!({ "key": "del" })); } false }
            Event::Key { key: Key::Enter, pressed, .. } => { if *pressed { keys.push(json!({ "key": "enter" })); } false }
            Event::Text(t) => { keys.push(json!({ "key": "text", "text": t })); false }
            _ => true,
        }));
        for k in keys { ui_call("edit_key", k); }
    }

    /// The keyboard opened or the window changed: keep the cursor in view.
    pub(crate) fn reveal(&mut self) { if let Some(a) = &mut self.active { a.reveal = true; } }

    /// End of the frame: a field that is no longer on the page loses the keyboard.
    pub(crate) fn finish(&mut self) {
        self.action = None;
        if self.active.as_ref().is_some_and(|a| !a.seen) && self.want.is_none() { self.end(); }
    }

    fn start(&mut self, id: &str, value: &str, sel: (usize, usize), kind: Kind, action: &str) {
        ui_call("edit_begin", json!({ "id": id, "text": value, "kind": kind.name(), "action": action,
                                      "sel_start": to_utf16(value, sel.0), "sel_end": to_utf16(value, sel.1) }));
        self.active = Some(Active { id: id.into(), text: value.into(), sel, typed: false, seen: true, reveal: true });
        self.want = None;
    }

    fn select(&mut self, sel: (usize, usize)) {
        if let Some(a) = &mut self.active {
            a.sel = sel;
            ui_call("edit_select", json!({ "id": a.id, "start": to_utf16(&a.text, sel.0), "end": to_utf16(&a.text, sel.1) }));
        }
    }
}

/// Character index → UTF-16 index.
fn to_utf16(s: &str, chars: usize) -> usize { s.chars().take(chars).map(char::len_utf16).sum() }

/// UTF-16 index → character index (an index inside a surrogate pair moves behind it).
fn from_utf16(s: &str, units: usize) -> usize {
    let (mut u, mut n) = (0, 0);
    for c in s.chars() { if u >= units { break; } u += c.len_utf16(); n += 1; }
    n
}

/// The word around a character position.
fn word_at(s: &str, at: usize) -> (usize, usize) {
    let c: Vec<char> = s.chars().collect();
    let w = |i: usize| c.get(i).is_some_and(|c| c.is_alphanumeric() || *c == '_');
    let (mut a, mut b) = (at.min(c.len()), at.min(c.len()));
    while a > 0 && w(a - 1) { a -= 1; }
    while w(b) { b += 1; }
    (a, b)
}

/// One text field, full width. `id` must be unique in the app. `action` is the keyboard's action key:
/// "next", "done", "send", "search" or "none" (a new line in multi-line fields).
pub fn field(ui: &mut Ui, t: &mut Text, id: &str, value: &mut String, kind: Kind, hint: &str, action: &str) -> Field {
    let mut out = Field::default();
    if t.want.as_deref() == Some(id) {
        let n = value.chars().count();
        t.start(id, value, (n, n), kind, action);
    }
    if let Some(a) = t.active.as_mut().filter(|a| a.id == id) {
        a.seen = true;
        if std::mem::take(&mut a.typed) {
            out.changed = *value != a.text;
            value.clone_from(&a.text);
        } else if *value != a.text {
            // the app replaced the text while it was being edited
            let n = value.chars().count();
            t.start(id, value, (n, n), kind, action);
        }
    }
    if t.action.as_ref().is_some_and(|a| a.0 == id) { out.action = t.action.take().map(|a| a.1); }

    let multi = kind == Kind::Multiline;
    let (pad, font) = (16.0, FontId::proportional(17.0));
    let w = ui.available_width();
    let shown = if kind == Kind::Password { "•".repeat(value.chars().count()) } else { value.clone() };
    let mut job = LayoutJob::single_section(shown, TextFormat::simple(font.clone(), TEXT));
    job.wrap = TextWrapping { max_width: if multi { w - 2.0 * pad } else { f32::INFINITY }, ..Default::default() };
    job.break_on_newline = multi;
    let mut galley = ui.painter().layout_job(job);
    let active = t.active.as_ref().filter(|a| a.id == id).map(|a| a.sel);
    // single line: the hint moves up as a small label once there is text
    let label = !multi && (!value.is_empty() || active.is_some());
    let top = if multi { 14.0 } else if label { 25.0 } else { 17.0 };
    let h = if multi { (galley.size().y + 28.0).max(180.0) } else { 58.0 };
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let inner = Rect::from_min_max(pos2(r.left() + pad, r.top()), pos2(r.right() - pad, r.bottom()));

    let cur = |i: usize| CCursor::new(i);
    // a long single line scrolls so the cursor stays visible
    let shift = match active {
        Some((_, e)) if !multi => (galley.pos_from_cursor(cur(e)).left() - inner.width() + 2.0).max(0.0),
        _ => 0.0,
    };
    let origin = pos2(inner.left() - shift, r.top() + top);

    if resp.clicked() || resp.double_clicked() {
        let n = value.chars().count();
        let at = resp.interact_pointer_pos().map_or(n, |p| usize::from(galley.cursor_from_pos(p - origin).index).min(n));
        let sel = if resp.double_clicked() && kind != Kind::Password { word_at(value, at) } else { (at, at) };
        if active.is_some() { t.select(sel); } else { t.start(id, value, sel, kind, action); }
        ui.ctx().request_repaint(); // the label and cursor appear on the next frame
    }

    let p = ui.painter();
    p.rect(r, CornerRadius::same(R_ITEM), INNER, if active.is_some() { Stroke::new(2.0, ACCENT) } else { Stroke::NONE }, egui::StrokeKind::Inside);
    if label { text1(p, pos2(inner.left(), r.top() + 8.0), hint, 12.5, if active.is_some() { ACCENT_TEXT } else { MUTED }, inner.width()); }
    if value.is_empty() && !label { text1(p, origin, hint, 17.0, MUTED, inner.width()); }
    let clip = p.with_clip_rect(inner.expand2(vec2(2.0, 0.0)).intersect(p.clip_rect()));
    if let Some((s, e)) = active {
        if s != e { paint_text_selection(&mut galley, ui.visuals(), &CCursorRange::two(cur(s), cur(e)), None); }
        // no blinking: that would redraw the screen all the time
        let c = galley.pos_from_cursor(cur(e)).translate(origin.to_vec2());
        clip.vline(c.left(), (c.top() - 1.0)..=(c.bottom() + 1.0), Stroke::new(2.0, ACCENT));
        if t.active.as_mut().is_some_and(|a| std::mem::take(&mut a.reveal)) {
            ui.scroll_to_rect(if multi { c.expand2(vec2(0.0, 40.0)) } else { r.expand(12.0) }, None);
        }
    }
    clip.galley(origin, galley, TEXT);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions() {
        let s = "a😀ü!"; // the emoji takes two units
        assert_eq!([0, 1, 2, 3, 4].map(|i| to_utf16(s, i)), [0, 1, 3, 4, 5]);
        assert_eq!([0, 1, 3, 4, 5, 99].map(|i| from_utf16(s, i)), [0, 1, 2, 3, 4, 4]);
        assert_eq!(from_utf16(s, 2), 2);
    }

    #[test]
    fn words() {
        assert_eq!(word_at("Hallo schöne Welt", 8), (6, 12));
        assert_eq!(word_at("a  b", 2), (2, 2));
        assert_eq!(word_at("", 5), (0, 0));
    }

    #[test]
    fn typing_reaches_only_the_active_field() {
        let mut t = Text { active: Some(Active { id: "to".into(), text: String::new(), sel: (0, 0), typed: false, seen: true, reveal: false }), ..Default::default() };
        t.on_text(&json!({ "id": "other", "text": "x", "sel_start": 1, "sel_end": 1 }));
        assert!(!t.active.as_ref().unwrap().typed);
        t.on_text(&json!({ "id": "to", "text": "😀", "sel_start": 2, "sel_end": 2 }));
        let a = t.active.as_ref().unwrap();
        assert!(a.typed && a.text == "😀" && a.sel == (1, 1));
        // a pure cursor move is not typing
        t.active.as_mut().unwrap().typed = false;
        t.on_text(&json!({ "id": "to", "text": "😀", "sel_start": 0, "sel_end": 0 }));
        assert!(!t.active.as_ref().unwrap().typed && t.active.as_ref().unwrap().sel == (0, 0));
    }
}
