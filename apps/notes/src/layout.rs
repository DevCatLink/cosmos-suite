//! Puts the paragraphs on pages: line by line for the body, row by row for tables, and each text box in
//! its place. Ink and pictures that belong to a paragraph move along when it moves.

use std::rc::Rc;
use std::sync::Arc;

use cosmos_notes_core::*;

use crate::shaper::{Shaped, Shaper};

pub struct Placed {
    pub shaped: Rc<Shaped>,
    pub x: f32,
    pub w: f32,
    /// Page and top of each line.
    pub lines: Vec<(u32, f32)>,
    /// Number or bullet in front of the first line.
    pub marker: Option<Rc<Shaped>>,
}

/// One row of a table on one page (a row that is taller than the page goes on on the next).
pub struct Row { pub table: Id, pub row: u16, pub page: u32, pub y: f32, pub h: f32, pub xs: Vec<f32> }

#[derive(Default)]
pub struct Layout {
    pub paras: Vec<Placed>,
    pub rows: Vec<Row>,
    pub pages: usize,
    /// First body paragraph that starts on each page.
    pub page_para: Vec<Option<usize>>,
    /// End of the body text.
    pub end: (u32, f32),
}

/// Space inside a table cell.
pub const CELL: [f32; 2] = [6.0, 3.0];

struct Flow<'a> { d: &'a Doc, page: u32, y: f32 }

impl Flow<'_> {
    fn bottom(&self, page: u32) -> f32 { let s = self.d.page_size(page as usize); s[1] - self.d.page.bottom }
    fn next(&mut self) { self.page += 1; self.y = self.d.page.top; }
    /// Lines one after the other, over as many pages as it takes.
    fn lines(&mut self, s: &Shaped, keep: f32) -> Vec<(u32, f32)> {
        let n = s.lines.len();
        let mut out = Vec::with_capacity(n);
        for (i, l) in s.lines.iter().enumerate() {
            let mut need = l.h;
            if i == 0 { need += keep; if n > 1 { need += s.lines[1].h; } }
            // not a single line alone at the top of the next page
            else if i + 2 == n && n > 3 { need += s.lines[i + 1].h; }
            if self.y + need > self.bottom(self.page) + 0.5 && self.y > self.d.page.top + 0.5 { self.next(); }
            out.push((self.page, self.y));
            self.y += l.h;
        }
        out
    }
}

pub fn marker(sh: &mut Shaper, d: &Doc, p: &Para, number: u32) -> Option<Rc<Shaped>> {
    let l = p.list?;
    let st = d.style(p.style);
    let f = p.spans.first().map_or(&p.base, |s| &s.fmt);
    let size = f.size.unwrap_or(st.size);
    match l.kind {
        ListKind::Number => sh.label(&number_label(number, l.level), &st, size, f.bold.unwrap_or(st.bold)),
        ListKind::Bullet => sh.label(BULLETS[l.level as usize % 3], &st, size, true),
        ListKind::Check => None,
    }
}

impl Layout {
    pub fn new(d: &mut Doc, sh: &mut Shaper) -> Layout {
        sh.begin();
        let numbers = d.numbers();
        let mut out = Layout { page_para: Vec::new(), ..Default::default() };
        let width = (d.page.w - d.page.left - d.page.right).max(40.0);
        let left = d.page.left;
        {
            let doc: &Doc = d;
            let body_empty = doc.paras.iter().filter(|p| p.place == Place::Body).all(|p| p.text.is_empty()) && doc.tables.is_empty();
            let mut f = Flow { d: doc, page: 0, y: doc.page.top };
            // on a PDF the pages belong to the PDF: typed text follows after it
            if doc.pdf.is_some() && !body_empty { f.page = doc.pdf_pages.len() as u32; }
            let n = doc.paras.len();
            let mut i = 0;
            // space the paragraph above asks for
            let mut above = 0.0;
            while i < n {
                let p = &doc.paras[i];
                let st = doc.style(p.style);
                match p.place {
                    Place::Body => {
                        let x = left + p.left();
                        let w = width - p.left();
                        let s = sh.shape(p, &st, w);
                        let top = f.y <= doc.page.top + 0.5;
                        // like Word: of two spaces the larger counts, and none at the top of a page that began by itself
                        let before = p.before.unwrap_or(st.before);
                        if p.break_before { if !top { f.next(); } f.y += before; }
                        else if i == 0 { f.y += before; }
                        else if !top { f.y += (before - above).max(0.0); }
                        // a heading stays with what follows
                        let lines = f.lines(&s, if p.style.outline().is_some() { 30.0 } else { 0.0 });
                        above = p.after.unwrap_or(st.after);
                        f.y += above;
                        out.starts(lines[0].0, i);
                        out.paras.push(Placed { marker: marker(sh, doc, p, numbers[i]), shaped: s, x, w, lines });
                        i += 1;
                    }
                    Place::Cell { table, .. } => {
                        let end = (i..n).find(|j| !matches!(doc.paras[*j].place, Place::Cell { table: t, .. } if t == table)).unwrap_or(n);
                        out.table(sh, doc, table, i, end, &mut f, left, width, &numbers);
                        i = end;
                        above = 0.0;
                    }
                    Place::Box(_) => break,
                }
            }
            out.end = (f.page, f.y);
            if doc.pdf.is_some() && body_empty { out.end = (0, 0.0); }
        }
        out.items(d, sh, &numbers);
        let last = d.items.iter().map(|i| i.page as usize + 1).max().unwrap_or(0);
        out.pages = (out.end.0 as usize + 1).max(d.min_pages as usize).max(last).max(d.pdf_pages.len());
        out.page_para.resize(out.pages, None);
        sh.end();
        out
    }

    fn starts(&mut self, page: u32, para: usize) {
        if self.page_para.len() <= page as usize { self.page_para.resize(page as usize + 1, None); }
        self.page_para[page as usize].get_or_insert(para);
    }

    fn table(&mut self, sh: &mut Shaper, d: &Doc, t: Id, from: usize, to: usize, f: &mut Flow, left: f32, width: f32, numbers: &[u32]) {
        let tab = &d.tables[&t];
        let mut xs = vec![left];
        for c in &tab.cols { xs.push(xs.last().unwrap() + c * width); }
        let mut i = from;
        for row in 0..tab.rows {
            // the row's paragraphs, shaped for their column
            let mut cells: Vec<(u16, Rc<Shaped>, f32, f32)> = Vec::new();
            let start = i;
            let mut heights = vec![CELL[1] * 2.0; tab.cols.len()];
            while i < to && let Place::Cell { row: r, col, .. } = d.paras[i].place && r == row {
                let p = &d.paras[i];
                let st = d.style(p.style);
                let c = col as usize;
                let w = (xs[c + 1] - xs[c] - CELL[0] * 2.0 - p.left()).max(8.0);
                let s = sh.shape(p, &st, w);
                let gap = if heights[c] > CELL[1] * 2.0 { p.before.unwrap_or(st.before) } else { 0.0 };
                let after = p.after.unwrap_or(st.after);
                heights[c] += s.height + gap + after;
                cells.push((col, s, gap, after));
                i += 1;
            }
            let h = heights.iter().fold(0.0f32, |a, b| a.max(*b));
            let room = f.bottom(f.page) - d.page.top;
            if f.y + h > f.bottom(f.page) + 0.5 && (h <= room || f.y > f.bottom(f.page) - 40.0) && f.y > d.page.top + 0.5 { f.next(); }
            let (page, y) = (f.page, f.y);
            let mut end = (page, y + h.min(room));
            let mut at = (u16::MAX, page, y);
            for (k, (col, s, gap, after)) in cells.into_iter().enumerate() {
                let c = col as usize;
                if at.0 != col { at = (col, page, y + CELL[1]); }
                let mut g = Flow { d, page: at.1, y: at.2 + gap };
                let lines = g.lines(&s, 0.0);
                at = (col, g.page, g.y + after);
                let bottom = (g.page, g.y + after + CELL[1]);
                if bottom.0 > end.0 { end = bottom; } else if bottom.0 == end.0 { end.1 = end.1.max(bottom.1); }
                let p = &d.paras[start + k];
                self.starts(lines[0].0, start + k);
                self.paras.push(Placed { marker: marker(sh, d, p, numbers[start + k]), shaped: s, x: xs[c] + CELL[0] + p.left(), w: xs[c + 1] - xs[c] - CELL[0] * 2.0 - p.left(), lines });
            }
            for pg in page..=end.0 {
                let top = if pg == page { y } else { d.page.top };
                let low = if pg == end.0 { end.1 } else { f.bottom(pg) };
                self.rows.push(Row { table: t, row, page: pg, y: top, h: low - top, xs: xs.clone() });
            }
            (f.page, f.y) = end;
        }
    }

    fn items(&mut self, d: &mut Doc, sh: &mut Shaper, numbers: &[u32]) {
        // paragraphs of anchored items, looked up once
        let tops: std::collections::HashMap<Id, (u32, f32)> = if d.items.iter().any(|i| i.anchor.is_some()) { d.paras.iter().zip(&self.paras).map(|(p, l)| (p.id, l.lines[0])).collect() } else { Default::default() };
        for i in &mut d.items {
            let Some((a, y)) = i.anchor else { continue };
            let Some(&(page, top)) = tops.get(&a) else { let i = Arc::make_mut(i); i.anchor = None; if i.page == u32::MAX { i.page = 0; } continue };
            if i.page == page && (y - top).abs() < 0.01 { continue; }
            let i = Arc::make_mut(i);
            // y < 0: the place on the page is right already (Word files)
            if y >= 0.0 { ink::transform(i, 1.0, [0.0, top - y]); }
            i.page = page;
            i.anchor = Some((a, top));
        }
        // text boxes
        let mut k = self.paras.len();
        while k < d.paras.len() {
            let Place::Box(b) = d.paras[k].place else { break };
            let Some((page, rect)) = d.item(b).and_then(|i| if let Kind::Text { rect, .. } = i.kind { Some((i.page, rect)) } else { None }) else { break };
            let mut y = rect[1] + BOX_PAD;
            while k < d.paras.len() && d.paras[k].place == Place::Box(b) {
                let p = &d.paras[k];
                let st = d.style(p.style);
                let w = (rect[2] - BOX_PAD * 2.0 - p.left()).max(8.0);
                let s = sh.shape(p, &st, w);
                let lines = s.lines.iter().map(|l| { let r = (page, y); y += l.h; r }).collect();
                y += p.after.unwrap_or(st.after);
                self.paras.push(Placed { marker: marker(sh, d, p, numbers[k]), shaped: s, x: rect[0] + BOX_PAD + p.left(), w, lines });
                k += 1;
            }
            let last = d.style(d.paras[k - 1].style).after;
            let h = y - d.paras[k - 1].after.unwrap_or(last) + BOX_PAD - rect[1];
            if (h - rect[3]).abs() > 0.01 && let Some(Item { kind: Kind::Text { rect, .. }, .. }) = d.item_mut(b) { rect[3] = h; }
        }
    }

    // ------------------------------------------------------------------------------------------------ places

    /// Page, x, top and height of the caret.
    pub fn caret(&self, p: Pos) -> (u32, f32, f32, f32) {
        let Some(l) = self.paras.get(p.para) else { return (0, 0.0, 0.0, 12.0) };
        let (line, x) = l.shaped.caret(p.off);
        let (page, y) = l.lines[line];
        (page, l.x + x, y, l.shaped.lines[line].h)
    }

    /// The text position nearest to a point on a page: in the text box there, the table cell, or the body.
    pub fn hit(&self, d: &Doc, page: u32, x: f32, y: f32) -> Pos {
        let place = d.items.iter().rev().find_map(|i| match i.kind { Kind::Text { rect: r, .. } if i.page == page && x >= r[0] && x <= r[0] + r[2] && y >= r[1] && y <= r[1] + r[3] => Some(Place::Box(i.id)), _ => None })
            .or_else(|| self.rows.iter().find(|r| r.page == page && y >= r.y && y < r.y + r.h).map(|r| { let c = r.xs.windows(2).position(|w| x < w[1]).unwrap_or(r.xs.len() - 2); Place::Cell { table: r.table, row: r.row, col: c as u16 } }));
        self.nearest(d, page, x, y, |p| match place { Some(q) => p == q, None => p == Place::Body }).or_else(|| self.nearest(d, page, x, y, |p| !matches!(p, Place::Box(_)))).unwrap_or(Pos::new(0, 0))
    }

    /// Like `hit`, but only in one text box, or outside of them (while selecting with the mouse).
    pub fn hit_scope(&self, d: &Doc, page: u32, x: f32, y: f32, like: usize) -> Pos {
        let want = d.paras.get(like).map(|p| p.place).unwrap_or_default();
        if let Place::Box(_) = want { return self.nearest(d, page, x, y, |p| p == want).unwrap_or(Pos::new(like, 0)); }
        let p = self.hit(d, page, x, y);
        if matches!(d.paras[p.para].place, Place::Box(_)) { self.nearest(d, page, x, y, |p| !matches!(p, Place::Box(_))).unwrap_or(Pos::new(like, 0)) } else { p }
    }

    fn nearest(&self, d: &Doc, page: u32, x: f32, y: f32, ok: impl Fn(Place) -> bool) -> Option<Pos> {
        let mut best: Option<(f32, f32, usize, usize)> = None;
        for (i, l) in self.paras.iter().enumerate() {
            if !d.paras.get(i).is_some_and(|p| ok(p.place)) { continue; }
            for (k, (pg, top)) in l.lines.iter().enumerate() {
                let h = l.shaped.lines[k].h;
                let dy = if y < *top { top - y } else { (y - top - h).max(0.0) } + (*pg as f32 - page as f32).abs() * 1e5;
                let dx = if x < l.x { l.x - x } else { (x - l.x - l.w).max(0.0) };
                if best.is_none_or(|b| (dy, dx) < (b.0, b.1)) { best = Some((dy, dx, i, k)); }
            }
        }
        best.map(|(_, _, i, k)| Pos::new(i, self.paras[i].shaped.hit(k, x - self.paras[i].x)))
    }

    /// One line up or down, near `x`.
    pub fn vertical(&self, d: &Doc, p: Pos, x: f32, down: bool) -> Option<Pos> {
        let l = self.paras.get(p.para)?;
        let line = l.shaped.line_of(p.off);
        let to = if down { line + 1 } else { line.wrapping_sub(1) };
        if to < l.lines.len() { return Some(Pos::new(p.para, l.shaped.hit(to, x - l.x))); }
        let (pg, y) = l.lines[line];
        let here = (pg, if down { y + l.shaped.lines[line].h } else { y });
        let (a, b) = d.scope_range(p.para);
        let mut best: Option<((u32, f32), f32, usize, usize)> = None;
        for i in a..=b {
            let q = self.paras.get(i)?;
            let k = if down { 0 } else { q.lines.len() - 1 };
            let (qp, qy) = q.lines[k];
            let edge = (qp, if down { qy } else { qy + q.shaped.lines[k].h });
            let beyond = if down { edge.0 > here.0 || (edge.0 == here.0 && edge.1 >= here.1 - 0.5) } else { edge.0 < here.0 || (edge.0 == here.0 && edge.1 <= here.1 + 0.5) };
            if !beyond || i == p.para { continue; }
            let dx = if x < q.x { q.x - x } else { (x - q.x - q.w).max(0.0) };
            let far = |e: (u32, f32)| (e.0 as f32 - here.0 as f32).abs() * 1e5 + (e.1 - here.1).abs();
            // cells side by side start at nearly the same height: then x decides
            if best.is_none_or(|b| far(edge) < far(b.0) - 4.0 || ((far(edge) - far(b.0)).abs() <= 4.0 && dx < b.1)) { best = Some((edge, dx, i, k)); }
        }
        best.map(|(_, _, i, k)| Pos::new(i, self.paras[i].shaped.hit(k, x - self.paras[i].x)))
    }

    /// (page, x, y, w, h) of selected text.
    pub fn selection(&self, d: &Doc, a: Pos, b: Pos) -> Vec<(u32, [f32; 4])> {
        let mut out = Vec::new();
        for i in a.para..=b.para.min(self.paras.len().saturating_sub(1)) {
            let l = &self.paras[i];
            let n = d.paras[i].text.len();
            let (s, e) = (if i == a.para { a.off } else { 0 }, if i == b.para { b.off } else { n });
            for (k, x, w) in l.shaped.rects(s, e) { let (pg, y) = l.lines[k]; out.push((pg, [l.x + x, y, w, l.shaped.lines[k].h])); }
            // a selected line break shows as a small piece behind the text
            if i < b.para { let k = l.lines.len() - 1; let (_, x) = l.shaped.caret(n); let (pg, y) = l.lines[k]; out.push((pg, [l.x + x, y, 4.0, l.shaped.lines[k].h])); }
        }
        out
    }

    /// The square of a check box: page and rectangle.
    pub fn check_box(&self, d: &Doc, i: usize) -> Option<(u32, [f32; 4])> {
        let p = d.paras.get(i)?;
        p.list.filter(|l| l.kind == ListKind::Check)?;
        let l = self.paras.get(i)?;
        let (pg, y) = l.lines[0];
        let line = &l.shaped.lines[0];
        let s = (line.h * 0.62).clamp(7.0, 16.0);
        Some((pg, [l.x - 18.0, y + (line.h - s) / 2.0 + line.h * 0.03, s, s]))
    }
}
