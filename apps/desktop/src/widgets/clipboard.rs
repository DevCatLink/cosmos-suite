//! Clipboard history: the last eight texts copied, kept in memory only (never on
//! disk). Password managers mark their copies; those are skipped. A click copies an entry again.

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::w;

use crate::config::WidgetCfg;
use crate::theme::{self, pal};
use crate::widgets::{Action, Data};

pub const MAX_ITEMS: usize = 8;
pub const MAX_CHARS: usize = 2_000;
/// Read at most this many UTF-16 units: only what is kept, so a 10 MB copy costs nothing.
pub const MAX_READ: usize = MAX_CHARS * 2 + 2;

/// One copy. `cut`: it was longer than MAX_CHARS and only its start is kept (no ellipsis in `text`).
#[derive(Clone, PartialEq, Debug)]
pub struct Clip { pub text: String, pub cut: bool }

#[derive(Default, Debug)]
pub struct Clips { pub items: Vec<Clip>, ignore_next: Option<String> }

impl Clips {
    /// A new copy (as read from the clipboard).
    pub fn push(&mut self, text: &str) {
        if text.trim().is_empty() { return; }
        let t = cut(text);
        if self.ignore_next.as_deref() == Some(t.text.as_str()) { self.ignore_next = None; return; }
        self.ignore_next = None;
        self.items.retain(|x| x.text != t.text);
        self.items.insert(0, t);
        self.items.truncate(MAX_ITEMS);
    }
    /// We put `text` on the clipboard ourselves: to the front, and its update message is not a new copy.
    pub fn copied_by_us(&mut self, text: &str) {
        let mut t = cut(text);
        // a shortened entry copied again stays marked as shortened
        if let Some(old) = self.items.iter().find(|x| x.text == t.text) { t.cut |= old.cut; }
        self.items.retain(|x| x.text != t.text);
        self.ignore_next = Some(t.text.clone());
        self.items.insert(0, t);
        self.items.truncate(MAX_ITEMS);
    }
    pub fn clear(&mut self) { self.items.clear(); self.ignore_next = None; }
    #[cfg(test)]
    pub fn texts(&self) -> Vec<&str> { self.items.iter().map(|c| c.text.as_str()).collect() }
}

fn cut(text: &str) -> Clip {
    if text.chars().count() <= MAX_CHARS { return Clip { text: text.to_string(), cut: false }; }
    Clip { text: text.chars().take(MAX_CHARS).collect(), cut: true }
}

/// The small line under an entry.
fn meta(c: &Clip, lines: usize) -> String {
    if c.cut { return "cut at 2,000 characters".into(); } // MAX_CHARS
    let n = c.text.chars().count();
    if lines > 1 { format!("{lines} lines · {n} characters") } else { format!("{n} characters") }
}

/// May this clipboard content be kept? (`exclude_marker`: ExcludeClipboardContentFromMonitorProcessing is present;
/// `can_include`: the DWORD of CanIncludeInClipboardHistory, if present.)
pub fn allowed(exclude_marker: bool, can_include: Option<u32>) -> bool { !exclude_marker && can_include != Some(0) }

/// The clipboard's text, if it may be kept (see `allowed`). Reads at most MAX_READ units.
pub fn read_text(owner: HWND) -> Option<String> {
    unsafe {
        let mut opened = false;
        for _ in 0..3 {
            if OpenClipboard(Some(owner)).is_ok() { opened = true; break; }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if !opened { return None; }
        let excl = [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")]
            .iter().any(|f| IsClipboardFormatAvailable(RegisterClipboardFormatW(*f)).is_ok());
        let can_fmt = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let mut can = None;
        if IsClipboardFormatAvailable(can_fmt).is_ok() && let Ok(h) = GetClipboardData(can_fmt) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u32;
            if !p.is_null() { if GlobalSize(g) >= 4 { can = Some(*p); } let _ = GlobalUnlock(g); }
        }
        let mut out = None;
        if allowed(excl, can) && let Ok(h) = GetClipboardData(13 /* CF_UNICODETEXT */) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let max = (GlobalSize(g) / 2).min(MAX_READ);
                let mut n = 0;
                while n < max && *p.add(n) != 0 { n += 1; }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &Data, out: &mut Vec<Action>) {
    let p = pal();
    super::header(ui, "\u{E77F}", "Clipboard");
    let painter = ui.painter().clone();
    let key = ui.scope_id().with(("clip-copied", w.id));
    let copied: Option<(usize, f64)> = ui.data(|m| m.get_temp(key));
    let now = ui.input(|i| i.time);
    if !d.clips.items.is_empty() {
        let cr = Rect::from_min_size(pos2(r.right() - 44.0, r.top() - 2.0), vec2(44.0, 20.0));
        let resp = ui.interact(cr, key.with("clear"), egui::Sense::click());
        painter.text(cr.right_center(), Align2::RIGHT_CENTER, "Clear", theme::font(12.0), if resp.hovered() { p.text } else { p.muted });
        if resp.clicked() { out.push(Action::ClearClips); }
    }
    let top = r.top() + 26.0;
    if d.clips.items.is_empty() {
        painter.text(pos2(r.left(), top + 6.0), Align2::LEFT_TOP, "Copy some text and it shows up here.\nKept only until you sign out.", theme::font(13.0), p.muted);
        return;
    }
    let small = w.h < 3;
    let row_h = if small { 30.0 } else { 44.0 };
    let n = (((r.bottom() - top) / row_h).floor() as usize).max(1);
    for (i, c) in d.clips.items.iter().take(n).enumerate() {
        let t = &c.text;
        let row = Rect::from_min_size(pos2(r.left() - 6.0, top + i as f32 * row_h), vec2(r.width() + 12.0, row_h - 4.0));
        let resp = ui.interact(row, key.with(i), egui::Sense::click());
        painter.rect_filled(row, 10.0, if resp.hovered() { Color32::from_white_alpha(26) } else { Color32::from_white_alpha(12) });
        let lines: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let first = lines.first().copied().unwrap_or("");
        let x = row.left() + 10.0;
        if small {
            painter.text(pos2(x, row.center().y), Align2::LEFT_CENTER, super::elide(first, row.width() - 20.0, 13.0), theme::font(13.0), p.text);
        } else {
            painter.text(pos2(x, row.top() + 5.0), Align2::LEFT_TOP, super::elide(first, row.width() - 20.0, 13.0), theme::font(13.0), p.text);
            painter.text(pos2(x, row.top() + 23.0), Align2::LEFT_TOP, meta(c, lines.len()), theme::font(11.0), if c.cut { theme::ATTN } else { p.muted });
        }
        if copied.is_some_and(|(ci, at)| ci == i && now - at < 1.2) {
            painter.text(pos2(row.right() - 10.0, row.center().y), Align2::RIGHT_CENTER, "Copied", theme::font_bold(11.0), theme::GOOD);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        if resp.clicked() {
            out.push(Action::CopyClip(i));
            ui.data_mut(|m| m.insert_temp(key, (0usize, now)));
        }
        resp.on_hover_text(if c.cut { "Click to copy the first 2,000 characters (the rest was not kept)" } else { "Click to copy again" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_duplicates() {
        let mut c = Clips::default();
        for t in ["a", "b", "c", "b"] { c.push(t); }
        assert_eq!(c.texts(), ["b", "c", "a"]);
        for i in 0..20 { c.push(&format!("x{i}")); }
        assert_eq!(c.items.len(), MAX_ITEMS);
        assert_eq!(c.items[0].text, "x19");
    }

    #[test]
    fn whitespace_is_ignored_and_long_text_cut() {
        let mut c = Clips::default();
        c.push("   \n\t ");
        assert!(c.items.is_empty());
        c.push(&"ä".repeat(5000));
        assert_eq!(c.items[0].text.chars().count(), MAX_CHARS);
        assert!(c.items[0].cut, "the row must say it was shortened");
        assert!(!c.items[0].text.ends_with('…'), "copy again must not paste an ellipsis into someone's text");
        c.push("  keep my spaces  ");
        assert_eq!(c.items[0].text, "  keep my spaces  ", "what was copied is kept as it was");
        assert!(!c.items[0].cut);
        assert_eq!(meta(&c.items[1], 1), "cut at 2,000 characters");
        assert_eq!(meta(&c.items[0], 1), "18 characters");
    }

    #[test]
    fn our_own_copy_moves_to_the_front_once() {
        let mut c = Clips::default();
        for t in ["a", "b", "c"] { c.push(t); }
        c.copied_by_us("a");
        assert_eq!(c.texts(), ["a", "c", "b"]);
        c.push("a"); // the WM_CLIPBOARDUPDATE of our own copy
        assert_eq!(c.texts(), ["a", "c", "b"]);
        c.push("b"); // a real copy afterwards counts again
        assert_eq!(c.texts(), ["b", "a", "c"]);
    }

    #[test]
    fn snapshot() {
        let mut data = crate::widgets::Data::default();
        for t in ["https://github.com/DevCatLink/cosmos-suite", "Meeting moved to 14:30, room 2", "fn main() {\n    println!(\"hello\");\n}", "IBAN check later"] { data.clips.push(t); }
        let mut c = crate::snapshot::cfg(crate::config::Kind::Clipboard, 4, 3);
        let (iw, ih, img) = crate::snapshot::widget(&mut c, &mut data);
        crate::snapshot::save("clipboard-4x3", iw, ih, &img);
    }

    #[test]
    fn marked_content_is_skipped() {
        assert!(!allowed(true, None));
        assert!(!allowed(false, Some(0)));
        assert!(allowed(false, Some(1)));
        assert!(allowed(false, None));
    }
}
