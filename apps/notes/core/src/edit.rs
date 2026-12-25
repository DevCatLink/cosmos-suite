//! Editing: every change to the text goes through here. Positions are (paragraph, byte offset).

use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

use crate::model::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos { pub para: usize, pub off: usize }
impl Pos { pub fn new(para: usize, off: usize) -> Pos { Pos { para, off } } }

/// From where the selection was started to the caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sel { pub from: Pos, pub to: Pos }
impl Sel {
    pub fn at(p: Pos) -> Sel { Sel { from: p, to: p } }
    pub fn empty(&self) -> bool { self.from == self.to }
    pub fn range(&self) -> (Pos, Pos) { (self.from.min(self.to), self.from.max(self.to)) }
}

/// The caret moves within one of these: the body with its tables, or one text box.
fn scope(p: Place) -> Option<Id> { if let Place::Box(b) = p { Some(b) } else { None } }

impl Doc {
    pub fn clamp(&self, p: Pos) -> Pos {
        let para = p.para.min(self.paras.len().saturating_sub(1));
        let t = &self.paras[para].text;
        let mut off = p.off.min(t.len());
        while !t.is_char_boundary(off) { off -= 1; }
        Pos { para, off }
    }

    pub fn same_scope(&self, a: usize, b: usize) -> bool { scope(self.paras[a].place) == scope(self.paras[b].place) }

    /// First and last paragraph the caret can reach from `i`.
    pub fn scope_range(&self, i: usize) -> (usize, usize) {
        let (mut a, mut b) = (i, i);
        while a > 0 && self.same_scope(a - 1, i) { a -= 1; }
        while b + 1 < self.paras.len() && self.same_scope(b + 1, i) { b += 1; }
        (a, b)
    }

    pub fn prev(&self, p: Pos) -> Pos {
        if p.off > 0 { let t = &self.paras[p.para].text[..p.off]; return Pos::new(p.para, t.grapheme_indices(true).next_back().map_or(0, |g| g.0)); }
        if p.para > 0 && self.same_scope(p.para - 1, p.para) { return Pos::new(p.para - 1, self.paras[p.para - 1].text.len()); }
        p
    }
    pub fn next(&self, p: Pos) -> Pos {
        let t = &self.paras[p.para].text;
        if p.off < t.len() { return Pos::new(p.para, p.off + t[p.off..].graphemes(true).next().map_or(0, str::len)); }
        if p.para + 1 < self.paras.len() && self.same_scope(p.para + 1, p.para) { return Pos::new(p.para + 1, 0); }
        p
    }
    /// Start of the word before / of the next word.
    pub fn prev_word(&self, p: Pos) -> Pos {
        if p.off == 0 { return self.prev(p); }
        let t = &self.paras[p.para].text[..p.off];
        Pos::new(p.para, t.split_word_bound_indices().rev().find(|(_, w)| !w.trim().is_empty()).map_or(0, |w| w.0))
    }
    pub fn next_word(&self, p: Pos) -> Pos {
        let t = &self.paras[p.para].text;
        if p.off == t.len() { return self.next(p); }
        let mut end = p.off;
        let mut word = false;
        for w in t[p.off..].split_word_bounds() { let blank = w.trim().is_empty(); if word && !blank { break; } word = true; end += w.len(); if blank { break; } }
        Pos::new(p.para, end)
    }
    pub fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let t = &self.paras[p.para].text;
        // at the end of a word it's still that word
        for (i, w) in t.split_word_bound_indices() { if p.off < i + w.len() || i + w.len() == t.len() || (p.off == i + w.len() && w.ends_with(char::is_alphanumeric)) { return (Pos::new(p.para, i), Pos::new(p.para, i + w.len())); } }
        (p, p)
    }

    // ------------------------------------------------------------------------------------------------ text

    /// The format new text gets at `p`.
    pub fn typing_fmt(&self, p: Pos) -> Fmt {
        let para = &self.paras[p.para];
        let mut f = para.fmt_at(p.off).clone();
        f.obj = None;
        // typing after a link isn't part of it
        if f.link.is_some() && para.runs().any(|(r, _)| r.end == p.off) { f.link = None; f.underline = false; f.color = None; }
        f
    }

    /// Insert text (with line breaks: several paragraphs). Returns the end of it.
    pub fn insert(&mut self, at: Pos, text: &str, fmt: &Fmt) -> Pos {
        let mut p = at;
        for (i, line) in text.replace("\r\n", "\n").replace('\r', "\n").split('\n').enumerate() {
            if i > 0 { p = self.split(p); }
            let line: String = line.chars().filter(|c| !c.is_control() || *c == '\t').collect();
            if line.is_empty() { continue; }
            let para = self.para(p.para);
            insert_spans(&mut para.spans, p.off, vec![Span { len: line.len(), fmt: fmt.clone() }]);
            para.text.insert_str(p.off, &line);
            p.off += line.len();
        }
        p
    }

    /// Enter: a new paragraph.
    pub fn split(&mut self, at: Pos) -> Pos {
        let id = self.id();
        let p = &self.paras[at.para];
        let (text, spans) = (p.text.clone(), p.spans.clone());
        let fmt = p.fmt_at(at.off).clone();
        let base = Fmt { obj: None, link: None, ..fmt };
        if at.off == 0 && !text.is_empty() {
            // an empty line in front: the text keeps its identity (and the ink that belongs to it)
            let mut q = p.like(id);
            q.base = base;
            q.break_before = p.break_before;
            q.list = p.list;
            self.para(at.para).break_before = false;
            if let Some(l) = &mut self.para(at.para).list { l.start = None; }
            self.paras.insert(at.para, Arc::new(q));
            return Pos::new(at.para + 1, 0);
        }
        let mut q = p.like(id);
        q.text = text[at.off..].to_string();
        q.spans = cut_spans(&spans, at.off, text.len());
        q.base = base.clone();
        // after a heading comes normal text
        if at.off == text.len() && matches!(q.style, Style::Title | Style::Subtitle | Style::H1 | Style::H2 | Style::H3 | Style::H4) { q.style = Style::Normal; q.base = Fmt::default(); }
        let p = self.para(at.para);
        p.text.truncate(at.off);
        p.spans = cut_spans(&spans, 0, at.off);
        p.base = base;
        self.paras.insert(at.para + 1, Arc::new(q));
        Pos::new(at.para + 1, 0)
    }

    /// Remove what is between two positions. Table cells are emptied, unless the whole table is inside.
    pub fn delete(&mut self, a: Pos, b: Pos) -> Pos {
        let (a, b) = (a.min(b), a.max(b));
        if a == b { return a; }
        if a.para == b.para { self.cut(a.para, a.off, b.off); return a; }
        let (pa, pb) = (self.paras[a.para].place, self.paras[b.para].place);
        self.cut(b.para, 0, b.off);
        let end = self.paras[a.para].text.len();
        self.cut(a.para, a.off, end);
        let whole = |d: &Doc, t: Id| d.paras.iter().enumerate().all(|(i, p)| !matches!(p.place, Place::Cell { table, .. } if table == t) || (i > a.para && i < b.para));
        let mut i = a.para + 1;
        let mut last = b.para;
        let mut seen: Option<Place> = Some(pa);
        while i < last {
            let place = self.paras[i].place;
            let keep = match place { Place::Cell { table, .. } => !whole(self, table) && seen != Some(place) && place != pb, _ => false };
            if keep { let n = self.paras[i].text.len(); self.cut(i, 0, n); seen = Some(place); i += 1; }
            else { self.paras.remove(i); last -= 1; }
        }
        if pa == pb { self.join(a.para); }
        self.normalize();
        a
    }

    /// Append the next paragraph to this one.
    pub fn join(&mut self, i: usize) {
        if i + 1 >= self.paras.len() { return; }
        let q = self.paras.remove(i + 1);
        let p = self.para(i);
        if p.text.is_empty() && !q.text.is_empty() {
            // the empty line goes, the text keeps its looks
            let brk = p.break_before;
            let place = p.place;
            *p = Para { break_before: brk || q.break_before, place, ..(*q).clone() };
            return;
        }
        p.text.push_str(&q.text);
        p.spans.extend(q.spans.iter().cloned());
        merge_spans(&mut p.spans);
    }

    fn cut(&mut self, i: usize, a: usize, b: usize) {
        if a >= b { return; }
        let p = self.para(i);
        let n = p.text.len();
        if a == 0 && b == n { p.base = Fmt { obj: None, link: None, ..p.fmt_at(0).clone() }; }
        let mut s = cut_spans(&p.spans, 0, a);
        s.extend(cut_spans(&p.spans, b, n));
        merge_spans(&mut s);
        p.spans = s;
        p.text.replace_range(a..b, "");
    }

    /// Backspace without a selection.
    pub fn backspace(&mut self, p: Pos, word: bool) -> Pos {
        if p.off > 0 { let q = if word { self.prev_word(p) } else { self.prev(p) }; return self.delete(q, p); }
        let para = self.para(p.para);
        if para.list.is_some() { para.list = None; return p; }
        if para.break_before { para.break_before = false; return p; }
        if para.indent > 0.0 || para.first != 0.0 { para.indent = 0.0; para.first = 0.0; return p; }
        if p.para == 0 { return p; }
        let (here, before) = (self.paras[p.para].place, self.paras[p.para - 1].place);
        if here == before { let q = Pos::new(p.para - 1, self.paras[p.para - 1].text.len()); self.join(p.para - 1); return if self.paras[q.para].text.len() < q.off { p } else { q }; }
        // behind a table: an empty line goes, otherwise only the caret moves
        if here == Place::Body && matches!(before, Place::Cell { .. }) {
            if self.paras[p.para].text.is_empty() && self.paras.get(p.para + 1).is_some_and(|q| q.place == Place::Body) { self.paras.remove(p.para); }
            return Pos::new(p.para - 1, self.paras[p.para - 1].text.len());
        }
        p
    }

    pub fn delete_forward(&mut self, p: Pos, word: bool) -> Pos {
        if p.off < self.paras[p.para].text.len() { let q = if word { self.next_word(p) } else { self.next(p) }; return self.delete(p, q); }
        if p.para + 1 < self.paras.len() && self.paras[p.para].place == self.paras[p.para + 1].place { self.join(p.para); }
        p
    }

    // ------------------------------------------------------------------------------------------------ formatting

    /// Change the character format between two positions.
    pub fn format(&mut self, a: Pos, b: Pos, f: impl Fn(&mut Fmt)) {
        for i in a.para..=b.para {
            let n = self.paras[i].text.len();
            let (s, e) = (if i == a.para { a.off } else { 0 }, if i == b.para { b.off } else { n });
            let p = self.para(i);
            if n == 0 || (s == 0 && e == n) { f(&mut p.base); }
            if s >= e { continue; }
            let mut v = cut_spans(&p.spans, 0, s);
            v.extend(cut_spans(&p.spans, s, e).into_iter().map(|mut x| { f(&mut x.fmt); x }));
            v.extend(cut_spans(&p.spans, e, n));
            merge_spans(&mut v);
            p.spans = v;
        }
    }

    pub fn format_paras(&mut self, a: usize, b: usize, f: impl Fn(&mut Para)) { for i in a..=b { f(self.para(i)); } }

    /// Does every selected character have it?
    pub fn all(&self, a: Pos, b: Pos, f: impl Fn(&Fmt, &StyleDef) -> bool) -> bool {
        (a.para..=b.para).all(|i| {
            let p = &self.paras[i];
            let st = self.style(p.style);
            let (s, e) = (if i == a.para { a.off } else { 0 }, if i == b.para { b.off } else { p.text.len() });
            p.runs().filter(|(r, _)| r.start < e && r.end > s).all(|(_, x)| f(x, &st))
        })
    }

    /// Typing "- ", "1. ", "[] ", "# " or "> " at the start of a line makes a list or heading.
    pub fn autoformat(&mut self, p: Pos) -> Pos {
        let para = &self.paras[p.para];
        if para.list.is_some() || para.style != Style::Normal { return p; }
        let list = |kind| Some(List { kind, ..Default::default() });
        let head = &para.text[..p.off];
        let (l, style) = match head {
            "- " | "* " => (list(ListKind::Bullet), Style::Normal),
            "[] " | "[ ] " => (list(ListKind::Check), Style::Normal),
            "# " => (None, Style::H1), "## " => (None, Style::H2), "### " => (None, Style::H3),
            "> " => (None, Style::Quote),
            _ => match head.strip_suffix(". ").or(head.strip_suffix(") ")).and_then(|n| n.parse::<u32>().ok()) {
                Some(n) if n < 1000 => (Some(List { kind: ListKind::Number, start: (n != 1).then_some(n), ..Default::default() }), Style::Normal),
                _ => return p,
            },
        };
        self.cut(p.para, 0, p.off);
        let q = self.para(p.para);
        q.list = l;
        q.style = style;
        // "4." after item 3 simply continues
        if let Some(List { start: Some(n), .. }) = l { self.para(p.para).list.as_mut().unwrap().start = None; if self.numbers()[p.para] != n { self.para(p.para).list.as_mut().unwrap().start = Some(n); } }
        Pos::new(p.para, 0)
    }

    // ------------------------------------------------------------------------------------------------ copy and paste

    /// The selected text with its looks.
    pub fn copy(&self, a: Pos, b: Pos) -> Vec<Para> {
        (a.para..=b.para).map(|i| {
            let p = &self.paras[i];
            let (s, e) = (if i == a.para { a.off } else { 0 }, if i == b.para { b.off } else { p.text.len() });
            let mut q = p.like(0);
            q.list = p.list;
            q.place = Place::Body;
            q.text = p.text[s..e].to_string();
            q.spans = cut_spans(&p.spans, s, e);
            q
        }).collect()
    }

    pub fn paste(&mut self, at: Pos, v: &[Para]) -> Pos {
        let Some((first, rest)) = v.split_first() else { return at };
        let mut p = at;
        let place = self.paras[at.para].place;
        if self.paras[p.para].text.is_empty() && !rest.is_empty() {
            let id = self.paras[p.para].id;
            *self.para(p.para) = Para { id, place, ..first.clone() };
            p.off = first.text.len();
        } else { p = self.insert_spanned(p, first); }
        for q in rest {
            p = self.split(p);
            let tail = self.paras[p.para].clone();
            let id = tail.id;
            *self.para(p.para) = Para { id, place, ..q.clone() };
            p.off = q.text.len();
            let n = self.para(p.para);
            n.text.push_str(&tail.text);
            n.spans.extend(tail.spans.iter().cloned());
            merge_spans(&mut n.spans);
        }
        p
    }

    fn insert_spanned(&mut self, p: Pos, q: &Para) -> Pos {
        let para = self.para(p.para);
        insert_spans(&mut para.spans, p.off, q.spans.clone());
        para.text.insert_str(p.off, &q.text);
        Pos::new(p.para, p.off + q.text.len())
    }

    pub fn insert_picture(&mut self, p: Pos, media: Id, w: f32, h: f32) -> Pos {
        let s = OBJ.to_string();
        let para = self.para(p.para);
        insert_spans(&mut para.spans, p.off, vec![Span { len: s.len(), fmt: Fmt { obj: Some(Obj { media, w, h }), ..Default::default() } }]);
        para.text.insert_str(p.off, &s);
        Pos::new(p.para, p.off + s.len())
    }

    // ------------------------------------------------------------------------------------------------ tables

    /// An empty table below the paragraph at `p` (not inside another table or a text box). Returns its first cell.
    pub fn insert_table(&mut self, p: Pos, rows: u16, cols: u16) -> Option<Pos> {
        if self.paras[p.para].place != Place::Body || rows == 0 || cols == 0 { return None; }
        let at = if self.paras[p.para].text.is_empty() { p.para } else if p.off == 0 { p.para } else if p.off == self.paras[p.para].text.len() { p.para + 1 } else { self.split(p).para };
        let t = self.id();
        self.tables.insert(t, Arc::new(Table { cols: vec![1.0 / cols as f32; cols as usize], rows, header: true, border: true }));
        let id = self.id();
        self.paras.insert(at, Arc::new(Para { id, after: Some(0.0), place: Place::Cell { table: t, row: 0, col: 0 }, ..Default::default() }));
        // two tables need a line between them
        if at > 0 && matches!(self.paras[at - 1].place, Place::Cell { .. }) { let id = self.id(); self.paras.insert(at, Arc::new(Para { id, ..Default::default() })); self.normalize(); return Some(Pos::new(at + 1, 0)); }
        self.normalize();
        Some(Pos::new(at, 0))
    }

    pub fn cell_start(&self, t: Id, r: u16, c: u16) -> Option<usize> { self.paras.iter().position(|p| p.place == Place::Cell { table: t, row: r, col: c }) }

    /// Tab in a table: the next cell (a new row after the last one), or the one before.
    pub fn next_cell(&mut self, p: Pos, back: bool) -> Option<Pos> {
        let Place::Cell { table, row, col } = self.paras[p.para].place else { return None };
        let (rows, cols) = { let t = self.tables.get(&table)?; (t.rows, t.cols.len() as u16) };
        let (r, c) = if back { if col > 0 { (row, col - 1) } else if row > 0 { (row - 1, cols - 1) } else { return Some(p) } } else if col + 1 < cols { (row, col + 1) } else { (row + 1, 0) };
        if r == rows { self.table_rows(table, r, true); }
        self.cell_start(table, r, c).map(|i| Pos::new(i, 0))
    }

    /// Insert a row at `r` or remove row `r`. Removing the last one removes the table.
    pub fn table_rows(&mut self, t: Id, r: u16, add: bool) {
        let Some(tab) = self.tables.get_mut(&t).map(Arc::make_mut) else { return };
        if add { tab.rows += 1; } else if tab.rows > 1 { tab.rows -= 1; } else { return self.remove_table(t); }
        self.shift(t, add, |row, _| if row == r && !add { None } else { Some(if row >= r { if add { (1, 0) } else { (-1, 0) } } else { (0, 0) }) });
    }

    pub fn table_cols(&mut self, t: Id, c: u16, add: bool) {
        let Some(tab) = self.tables.get_mut(&t).map(Arc::make_mut) else { return };
        if add { let w = 1.0 / (tab.cols.len() as f32 + 1.0); for x in &mut tab.cols { *x *= 1.0 - w; } tab.cols.insert(c as usize, w); }
        else if tab.cols.len() > 1 { let w = tab.cols.remove(c as usize); for x in &mut tab.cols { *x /= (1.0 - w).max(0.01); } }
        else { return self.remove_table(t); }
        self.shift(t, add, |_, col| if col == c && !add { None } else { Some(if col >= c { if add { (0, 1) } else { (0, -1) } } else { (0, 0) }) });
    }

    fn shift(&mut self, t: Id, _add: bool, f: impl Fn(u16, u16) -> Option<(i32, i32)>) {
        let at = self.paras.iter().position(|p| matches!(p.place, Place::Cell { table, .. } if table == t)).unwrap_or(0);
        self.paras.retain_mut(|p| {
            let Place::Cell { table, row, col } = p.place else { return true };
            if table != t { return true; }
            let Some((dr, dc)) = f(row, col) else { return false };
            if (dr, dc) != (0, 0) { Arc::make_mut(p).place = Place::Cell { table, row: (row as i32 + dr) as u16, col: (col as i32 + dc) as u16 }; }
            true
        });
        // a table of which nothing is left in the list (its only filled row went) still stands here
        if !self.paras.iter().any(|p| matches!(p.place, Place::Cell { table, .. } if table == t)) { let id = self.id(); self.paras.insert(at, Arc::new(Para { id, after: Some(0.0), place: Place::Cell { table: t, row: 0, col: 0 }, ..Default::default() })); }
        self.normalize();
    }

    pub fn remove_table(&mut self, t: Id) { self.tables.remove(&t); self.normalize(); }

    // ------------------------------------------------------------------------------------------------ find

    /// All places where `what` stands.
    pub fn find(&self, what: &str, case: bool) -> Vec<(Pos, Pos)> {
        if what.is_empty() { return Vec::new(); }
        let same = |a: char, b: char| a == b || (!case && a.to_lowercase().eq(b.to_lowercase()));
        let want: Vec<char> = what.chars().collect();
        let mut out = Vec::new();
        for (i, p) in self.paras.iter().enumerate() {
            let c: Vec<(usize, char)> = p.text.char_indices().collect();
            let mut k = 0;
            while k + want.len() <= c.len() {
                if want.iter().zip(&c[k..]).all(|(a, b)| same(*a, b.1)) {
                    out.push((Pos::new(i, c[k].0), Pos::new(i, c.get(k + want.len()).map_or(p.text.len(), |x| x.0))));
                    k += want.len();
                } else { k += 1; }
            }
        }
        out
    }

    pub fn replace(&mut self, a: Pos, b: Pos, with: &str) -> Pos { let f = Fmt { obj: None, ..self.paras[a.para].fmt_at(a.off + 1).clone() }; let p = self.delete(a, b); self.insert(p, with, &f) }

    pub fn replace_all(&mut self, what: &str, case: bool, with: &str) -> usize {
        let hits = self.find(what, case);
        for (a, b) in hits.iter().rev() { self.replace(*a, *b, with); }
        hits.len()
    }

    /// Words and characters (without the marks of pictures).
    pub fn count(&self) -> (usize, usize) {
        self.paras.iter().fold((0, 0), |(w, c), p| (w + p.text.unicode_words().count(), c + p.text.chars().filter(|x| *x != OBJ).count()))
    }
}

/// The part of the spans between two byte offsets.
pub fn cut_spans(v: &[Span], a: usize, b: usize) -> Vec<Span> {
    let (mut at, mut out) = (0, Vec::new());
    for s in v {
        let (x, y) = (at.max(a), (at + s.len).min(b));
        if x < y { out.push(Span { len: y - x, fmt: s.fmt.clone() }); }
        at += s.len;
    }
    out
}

fn insert_spans(v: &mut Vec<Span>, at: usize, new: Vec<Span>) {
    let n = v.iter().map(|s| s.len).sum();
    let mut out = cut_spans(v, 0, at);
    out.extend(new);
    out.extend(cut_spans(v, at, n));
    merge_spans(&mut out);
    *v = out;
}

fn merge_spans(v: &mut Vec<Span>) {
    v.retain(|s| s.len > 0);
    v.dedup_by(|b, a| if a.fmt == b.fmt && a.fmt.obj.is_none() { a.len += b.len; true } else { false });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(t: &str) -> Doc { let mut d = Doc::new(); d.insert(Pos::default(), t, &Fmt::default()); d }
    fn text(d: &Doc) -> String { d.paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("|") }
    fn sane(d: &Doc) { for p in &d.paras { assert_eq!(p.spans.iter().map(|s| s.len).sum::<usize>(), p.text.len(), "{p:?}"); } }

    #[test]
    fn type_split_join() {
        let mut d = doc("Grüße\nWelt");
        assert_eq!(text(&d), "Grüße|Welt");
        let id = d.paras[1].id;
        let p = d.split(Pos::new(1, 0));
        assert_eq!((text(&d).as_str(), d.paras[2].id, p), ("Grüße||Welt", id, Pos::new(2, 0)));
        let p = d.backspace(p, false);
        assert_eq!((text(&d).as_str(), p), ("Grüße|Welt", Pos::new(1, 0)));
        let p = d.backspace(p, false);
        assert_eq!((text(&d).as_str(), p), ("GrüßeWelt", Pos::new(0, 7)));
        let p = d.backspace(p, false);
        assert_eq!((text(&d).as_str(), p), ("GrüßWelt", Pos::new(0, 6)));
        sane(&d);
    }

    #[test]
    fn bold_part_and_delete_over_paragraphs() {
        let mut d = doc("one two\nthree\nfour");
        d.format(Pos::new(0, 4), Pos::new(2, 2), |f| f.bold = Some(true));
        assert!(d.all(Pos::new(0, 4), Pos::new(2, 2), |f, _| f.bold == Some(true)));
        assert!(!d.all(Pos::new(0, 3), Pos::new(2, 2), |f, _| f.bold == Some(true)));
        assert_eq!(d.paras[0].spans.len(), 2);
        d.delete(Pos::new(0, 2), Pos::new(2, 1));
        assert_eq!(text(&d), "onour");
        assert_eq!(d.paras[0].spans.iter().map(|s| s.len).collect::<Vec<_>>(), [2, 1, 2]);
        sane(&d);
    }

    #[test]
    fn lists_by_typing() {
        let mut d = doc("- ");
        let p = d.autoformat(Pos::new(0, 2));
        assert_eq!((d.paras[0].list.unwrap().kind, p.off), (ListKind::Bullet, 0));
        let mut d = doc("a\nb\nc");
        d.format_paras(0, 1, |p| p.list = Some(List { kind: ListKind::Number, ..Default::default() }));
        d.insert(Pos::new(2, 0), "3. ", &Fmt::default());
        d.autoformat(Pos::new(2, 3));
        assert_eq!((d.numbers(), d.paras[2].list.unwrap().start), (vec![1, 2, 3], None));
        assert_eq!((number_label(28, 1), number_label(14, 2)), ("ab.".into(), "xiv.".into()));
    }

    #[test]
    fn tables() {
        let mut d = doc("above\nbelow");
        let p = d.insert_table(Pos::new(0, 5), 2, 2).unwrap();
        assert_eq!((text(&d).as_str(), p), ("above|||||below", Pos::new(1, 0)));
        for (i, s) in ["a", "b", "c", "d"].iter().enumerate() { d.insert(Pos::new(1 + i, 0), s, &Fmt::default()); }
        let t = *d.tables.keys().next().unwrap();
        let p = d.next_cell(Pos::new(4, 0), false).unwrap();
        assert_eq!((text(&d).as_str(), p), ("above|a|b|c|d|||below", Pos::new(5, 0)));
        d.table_cols(t, 1, true);
        assert_eq!(text(&d), "above|a||b|c||d||||below");
        d.table_cols(t, 1, false);
        d.table_rows(t, 0, false);
        assert_eq!(text(&d), "above|c|d|||below");
        assert!((d.tables[&t].cols.iter().sum::<f32>() - 1.0).abs() < 1e-4);
        // from the middle of a cell to below: cells stay
        let mut e = d.clone();
        e.delete(Pos::new(2, 0), Pos::new(5, 2));
        assert_eq!(text(&e), "above|c||||low");
        // everything around it: the table goes
        d.delete(Pos::new(0, 2), Pos::new(5, 2));
        assert_eq!((text(&d).as_str(), d.tables.len()), ("ablow", 0));
        sane(&d);
        sane(&e);
    }

    #[test]
    fn copy_paste_and_find() {
        let mut d = doc("Hello big World\nsecond");
        d.format(Pos::new(0, 6), Pos::new(0, 9), |f| f.italic = Some(true));
        let c = d.copy(Pos::new(0, 6), Pos::new(1, 3));
        let p = d.paste(Pos::new(1, 6), &c);
        assert_eq!((text(&d).as_str(), p), ("Hello big World|secondbig World|sec", Pos::new(2, 3)));
        assert_eq!(d.find("BIG", false).len(), 2);
        assert_eq!((d.replace_all("big", true, "großer"), text(&d).as_str()), (2, "Hello großer World|secondgroßer World|sec"));
        assert_eq!(d.paras[0].fmt_at(8).italic, Some(true));
        sane(&d);
    }

    #[test]
    fn caret_stays_in_its_box() {
        let mut d = doc("body");
        let id = d.id();
        d.items.push(Arc::new(Item { id, page: 0, anchor: None, kind: Kind::Text { rect: [0.0; 4], fill: None } }));
        d.normalize();
        d.insert(Pos::new(1, 0), "box", &Fmt::default());
        assert_eq!(d.next(Pos::new(0, 4)), Pos::new(0, 4));
        assert_eq!(d.prev(Pos::new(1, 0)), Pos::new(1, 0));
        assert_eq!(d.scope_range(1), (1, 1));
        d.items.clear();
        d.normalize();
        assert_eq!(text(&d), "body");
    }
}
