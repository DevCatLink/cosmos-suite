//! The text of an input box that we draw ourselves: caret, selection and editing. Places count UTF-16 units, as
//! DirectWrite does.

const MOST: usize = 20_000;
const UNDO: usize = 100;

#[derive(Default)]
pub struct Field {
    pub text: Vec<u16>,
    /// The caret, and where the selection began (the same place: nothing is selected).
    pub at: usize,
    pub from: usize,
    undo: Vec<(Vec<u16>, usize)>,
}

/// Belongs to the sign before it: the second half of a pair, accents, and what holds an emoji together.
fn tail(u: u16) -> bool { matches!(u, 0xDC00..=0xDFFF | 0x300..=0x36F | 0x200D | 0xFE0E | 0xFE0F) }
fn letter(u: u16) -> bool { u >= 0x80 || (u as u8 as char).is_ascii_alphanumeric() || u == b'_' as u16 }

impl Field {
    pub fn string(&self) -> String { String::from_utf16_lossy(&self.text) }
    pub fn range(&self) -> (usize, usize) { (self.at.min(self.from), self.at.max(self.from)) }
    pub fn selected(&self) -> String { let (a, b) = self.range(); String::from_utf16_lossy(&self.text[a..b]) }

    fn remember(&mut self) {
        if self.undo.len() == UNDO { self.undo.remove(0); }
        self.undo.push((self.text.clone(), self.at));
    }
    pub fn undo(&mut self) { if let Some((t, at)) = self.undo.pop() { (self.text, self.at, self.from) = (t, at, at); } }

    /// Puts it in place of the selection. Control characters other than the line break are left out.
    pub fn insert(&mut self, s: &[u16]) {
        let (a, b) = self.range();
        let room = MOST.saturating_sub(self.text.len() - (b - a));
        let new: Vec<u16> = s.iter().filter(|&&u| u != 13).map(|&u| if u == 9 { 32 } else { u }).filter(|&u| u == 10 || u >= 32 && u != 127).take(room).collect();
        if new.is_empty() && a == b { return; }
        self.remember();
        let end = a + new.len();
        self.text.splice(a..b, new);
        (self.at, self.from) = (end, end);
    }

    pub fn delete(&mut self, back: bool, word: bool) {
        if self.at == self.from { self.from = self.beside(self.at, !back, word); }
        if self.at != self.from { self.insert(&[]); }
    }

    /// The place one sign or one word further.
    pub fn beside(&self, mut i: usize, right: bool, word: bool) -> usize {
        let t = &self.text;
        if right {
            if i >= t.len() { return i; }
            if !word { i += 1; while i < t.len() && (tail(t[i]) || t[i - 1] == 0x200D) { i += 1; } return i; }
            while i < t.len() && letter(t[i]) { i += 1; }
            while i < t.len() && !letter(t[i]) { i += 1; }
        } else {
            if i == 0 { return 0; }
            if !word { i -= 1; while i > 0 && (tail(t[i]) || t[i - 1] == 0x200D) { i -= 1; } return i; }
            while i > 0 && !letter(t[i - 1]) { i -= 1; }
            while i > 0 && letter(t[i - 1]) { i -= 1; }
        }
        i
    }

    /// Moves the caret; `keep` stretches the selection.
    pub fn go(&mut self, to: usize, keep: bool) { self.at = to.min(self.text.len()); if !keep { self.from = self.at; } }
    pub fn arrow(&mut self, right: bool, word: bool, keep: bool) {
        let (a, b) = self.range();
        // without Shift an arrow first drops the selection
        if a != b && !keep && !word { return self.go(if right { b } else { a }, false); }
        self.go(self.beside(self.at, right, word), keep);
    }
    pub fn all(&mut self) { (self.from, self.at) = (0, self.text.len()); }
    pub fn word(&mut self, i: usize) {
        let (mut a, mut b) = (i.min(self.text.len()), i.min(self.text.len()));
        while a > 0 && letter(self.text[a - 1]) { a -= 1; }
        while b < self.text.len() && letter(self.text[b]) { b += 1; }
        (self.from, self.at) = (a, b);
    }
    pub fn clear(&mut self) { *self = Field::default(); }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn with(s: &str) -> Field { let mut f = Field::default(); f.insert(&s.encode_utf16().collect::<Vec<_>>()); f }

    #[test]
    fn typing_and_deleting() {
        let mut f = with("Hello wörld");
        f.delete(true, true);
        assert_eq!(f.string(), "Hello ");
        f.undo();
        assert_eq!((f.string().as_str(), f.at), ("Hello wörld", 11));
        f.go(0, false); f.arrow(true, true, true);
        assert_eq!(f.selected(), "Hello ");
        f.insert(&[b'x' as u16]);
        assert_eq!(f.string(), "xwörld");
        f.delete(false, false);
        assert_eq!(f.string(), "xörld");
        f.all(); f.delete(true, false);
        assert!(f.text.is_empty());
        f.delete(true, false); f.delete(false, true); f.arrow(false, true, false); f.arrow(true, false, false);
        assert_eq!((f.at, f.from), (0, 0));
    }

    #[test]
    fn an_emoji_is_one_sign() {
        let mut f = with("a👩‍💻é");
        f.arrow(false, false, false); f.delete(true, false);
        assert_eq!(f.string(), "aé");
        let mut f = with("👩‍💻b");
        f.go(0, false); f.delete(false, false);
        assert_eq!(f.string(), "b");
    }

    #[test]
    fn pasted_text_is_cleaned_and_limited() {
        assert_eq!(with("a\r\nb\tc\u{7}").string(), "a\nb c");
        assert_eq!(with(&"x".repeat(MOST + 5)).text.len(), MOST);
    }

    #[test]
    fn a_double_click_takes_the_word() { let mut f = with("open my file"); f.word(6); assert_eq!(f.selected(), "my"); }
}
