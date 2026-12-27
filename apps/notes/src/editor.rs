//! One open document: its text and ink, where it is laid out, what is selected, and undo.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmos_notes_core::*;

use crate::layout::Layout;
use crate::shaper::Shaper;

/// What kind of file it is saved to.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Format { Note, Word, Plain, Markdown }

impl Format {
    pub fn of(p: &Path) -> Option<Format> {
        match p.extension()?.to_string_lossy().to_lowercase().as_str() { file::EXT => Some(Format::Note), "docx" => Some(Format::Word), "txt" => Some(Format::Plain), "md" | "markdown" => Some(Format::Markdown), _ => None }
    }
}

/// Edits of one kind right after each other are undone together.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step { Typing, Deleting, Setting(u8), Once }

#[derive(Clone)]
struct Snap { doc: Doc, sel: Sel, picked: Vec<Id> }

/// Space around the pages, in screen points.
pub const GAP: f32 = 16.0;
/// Screen points per document point at 100 %.
pub const FULL: f32 = 96.0 / 72.0;

pub struct Editor {
    pub key: u64,
    pub doc: Doc,
    pub layout: Layout,
    pub path: Option<PathBuf>,
    pub format: Format,
    /// Shown while there is no file yet, and for imported ones.
    pub title: String,
    pub sel: Sel,
    /// Ink, pictures and text boxes that are selected.
    pub picked: Vec<Id>,
    /// Format for the next typed character.
    pub typing: Option<Fmt>,
    /// Column the caret keeps while it moves up and down.
    pub column: Option<f32>,
    /// Counts every change of the document.
    pub rev: u64,
    pub saved: u64,
    /// The change that was last handed to the thread that writes files.
    pub sent: u64,
    /// The change that the copy for a crash holds.
    pub kept: u64,
    /// The file as it was when we last read or wrote it.
    pub stamp: Option<crate::saver::Stamp>,
    pub changed: Instant,
    dirty: bool,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    step: (Step, Instant),
    pub zoom: f32,
    /// The zoom follows the width of the window.
    pub fit: bool,
    pub scroll: [f32; 2],
    /// Bring the caret into view.
    pub reveal: bool,
    /// Parts of a Word file that will be lost when it is saved.
    pub lost: Vec<&'static str>,
    pub lost_ok: bool,
    /// Words and characters, with the change they were counted at.
    pub count: (u64, usize, usize),
}

impl Editor {
    pub fn new(doc: Doc, format: Format, path: Option<PathBuf>, title: String) -> Editor {
        static KEY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Editor { key: KEY.fetch_add(1, std::sync::atomic::Ordering::Relaxed), doc, layout: Layout::default(), path, format, title, sel: Sel::default(), picked: Vec::new(), typing: None, column: None,
            rev: 1, saved: 1, sent: 1, kept: 1, stamp: None, changed: Instant::now(), dirty: true, undo: Vec::new(), redo: Vec::new(), step: (Step::Once, Instant::now()), zoom: 1.0, fit: true, scroll: [0.0; 2], reveal: false,
            lost: Vec::new(), lost_ok: false, count: (0, 0, 0) }
    }

    pub fn name(&self) -> String {
        match &self.path { Some(p) => p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), None => self.title.clone() }
    }
    pub fn unsaved(&self) -> bool { self.rev != self.saved }

    /// What the file can't hold: parts of a Word file we don't know, or everything a text file has no words for.
    pub fn losing(&self) -> Vec<&'static str> {
        if !matches!(self.format, Format::Plain | Format::Markdown) { return self.lost.clone(); }
        let (d, plain) = (&self.doc, self.format == Format::Plain);
        let mut v = Vec::new();
        if d.items.iter().any(|i| matches!(i.kind, Kind::Stroke(_))) { v.push("drawings"); }
        if d.items.iter().any(|i| matches!(i.kind, Kind::Text { .. })) { v.push("text boxes"); }
        let fmts = || d.paras.iter().flat_map(|p| p.runs().map(|(_, f)| f));
        if d.items.iter().any(|i| matches!(i.kind, Kind::Image { .. })) || fmts().any(|f| f.obj.is_some()) { v.push("pictures"); }
        if plain && !d.tables.is_empty() { v.push("tables"); }
        if fmts().any(|f| f.color.is_some() || f.mark.is_some() || f.font.is_some() || f.size.is_some() || f.underline || f.script != 0 || (plain && (f.bold.is_some() || f.italic.is_some() || f.strike)))
            || (plain && d.paras.iter().any(|p| p.style != Style::Normal)) { v.push("formatting"); }
        v
    }

    // ------------------------------------------------------------------------------------------------ changes

    /// Remember the document as it is, before a change.
    pub fn before(&mut self, s: Step) {
        let more = s != Step::Once && self.step.0 == s && self.step.1.elapsed() < Duration::from_millis(1200) && self.redo.is_empty();
        if !more {
            self.undo.push(Snap { doc: self.doc.clone(), sel: self.sel, picked: self.picked.clone() });
            if self.undo.len() > 300 { self.undo.remove(0); }
        }
        self.redo.clear();
        self.step = (s, Instant::now());
    }
    pub fn touched(&mut self) { self.rev += 1; self.changed = Instant::now(); self.dirty = true; }
    /// Another program or PC changed the file. Undo goes back to what was here before.
    pub fn renew(&mut self, new: Editor) {
        self.before(Step::Once);
        let next = self.doc.next;
        self.doc = new.doc;
        self.doc.next = self.doc.next.max(next);
        (self.lost, self.lost_ok, self.stamp) = (new.lost, false, new.stamp);
        self.typing = None;
        self.picked.clear();
        self.sel = Sel { from: self.doc.clamp(self.sel.from), to: self.doc.clamp(self.sel.to) };
        self.touched();
        (self.saved, self.sent, self.kept) = (self.rev, self.rev, self.rev);
    }
    /// The next edit starts a new undo step.
    pub fn pause(&mut self) { self.step.0 = Step::Once; }

    pub fn edit<R>(&mut self, s: Step, f: impl FnOnce(&mut Doc, &mut Sel) -> R) -> R {
        self.before(s);
        let r = f(&mut self.doc, &mut self.sel);
        self.touched();
        self.doc.normalize();
        r
    }

    /// Lay the text out again if something changed.
    pub fn fresh(&mut self, sh: &mut Shaper) {
        if !std::mem::take(&mut self.dirty) { return; }
        self.layout = Layout::new(&mut self.doc, sh);
        self.sel = Sel { from: self.doc.clamp(self.sel.from), to: self.doc.clamp(self.sel.to) };
        let d = &self.doc;
        self.picked.retain(|i| d.items.iter().any(|x| x.id == *i));
    }

    pub fn can_undo(&self) -> bool { !self.undo.is_empty() }
    pub fn can_redo(&self) -> bool { !self.redo.is_empty() }
    pub fn undo(&mut self, forward: bool) {
        let (a, b) = if forward { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some(s) = a.pop() else { return };
        let next = self.doc.next;
        b.push(Snap { doc: std::mem::replace(&mut self.doc, s.doc), sel: std::mem::replace(&mut self.sel, s.sel), picked: std::mem::replace(&mut self.picked, s.picked) });
        // ids are never given out twice, or a picture from the redo list could show up in the wrong place
        self.doc.next = self.doc.next.max(next);
        self.typing = None;
        self.step.0 = Step::Once;
        self.touched();
        self.reveal = self.picked.is_empty();
    }

    // ------------------------------------------------------------------------------------------------ text

    pub fn typing_fmt(&self) -> Fmt { self.typing.clone().unwrap_or_else(|| self.doc.typing_fmt(self.sel.to)) }

    /// Selected text away, inside a change that has already started.
    fn cut_selection(&mut self) { if !self.sel.empty() { let (a, b) = self.sel.range(); self.sel = Sel::at(self.doc.delete(a, b)); } }

    pub fn type_text(&mut self, t: &str) {
        let f = if self.sel.empty() { self.typing_fmt() } else { let mut p = self.sel.range().0; p.off += 1; self.doc.typing_fmt(self.doc.clamp(p)) };
        self.before(if self.sel.empty() && !t.contains('\n') { Step::Typing } else { Step::Once });
        self.step.0 = Step::Typing;
        self.cut_selection();
        let p = self.doc.insert(self.sel.to, t, &f);
        self.sel = Sel::at(p);
        self.typing = None;
        self.touched();
        if t == " " {
            let q = self.doc.autoformat(p);
            // its own step: undo brings back what was typed
            if q != p { self.step.0 = Step::Once; }
            self.sel = Sel::at(q);
        }
        self.after();
    }
    fn after(&mut self) { self.column = None; self.reveal = true; self.picked.clear(); }

    pub fn enter(&mut self) {
        let f = self.typing.take();
        self.before(Step::Once);
        // what is typed next belongs to this step
        self.step.0 = Step::Typing;
        self.cut_selection();
        // an empty point ends the list, level by level; an empty line ends a quote
        let i = self.sel.to.para;
        if self.doc.paras[i].text.is_empty() && (self.doc.paras[i].list.is_some() || matches!(self.doc.paras[i].style, Style::Quote | Style::Code)) {
            let p = self.doc.para(i);
            match &mut p.list { Some(l) if l.level > 0 => l.level -= 1, Some(_) => p.list = None, None => p.style = Style::Normal }
            self.touched();
            return self.after();
        }
        let p = self.doc.split(self.sel.to);
        self.sel = Sel::at(p);
        // bold typed before Enter stays bold after it, but not after a heading
        if self.doc.paras[p.para].style.outline().is_none() { self.typing = f; }
        self.touched();
        self.after();
    }

    pub fn erase(&mut self, forward: bool, word: bool) {
        self.before(if self.sel.empty() { Step::Deleting } else { Step::Once });
        if !self.sel.empty() { self.cut_selection(); }
        else { let p = self.sel.to; self.sel = Sel::at(if forward { self.doc.delete_forward(p, word) } else { self.doc.backspace(p, word) }); }
        self.typing = None;
        self.touched();
        self.doc.normalize();
        self.after();
    }

    pub fn paste(&mut self, v: &[Para]) {
        self.before(Step::Once);
        self.cut_selection();
        self.sel = Sel::at(self.doc.paste(self.sel.to, v));
        self.typing = None;
        self.touched();
        self.doc.normalize();
        self.after();
    }

    /// Move the caret; with `extend` the selection grows.
    pub fn go(&mut self, p: Pos, extend: bool) {
        let p = self.doc.clamp(p);
        // a selection stays inside one text box, or outside of them
        let p = if extend && !self.doc.same_scope(self.sel.from.para, p.para) { self.sel.to } else { p };
        self.sel = if extend { Sel { from: self.sel.from, to: p } } else { Sel::at(p) };
        self.typing = None;
        self.reveal = true;
        self.pause();
        self.picked.clear();
    }

    pub fn select_all(&mut self) {
        let (a, b) = self.doc.scope_range(self.sel.to.para);
        self.sel = Sel { from: Pos::new(a, 0), to: Pos::new(b, self.doc.paras[b].text.len()) };
        self.typing = None;
    }

    /// Change the look of the selected text, or of what is typed next.
    pub fn format(&mut self, tag: u8, f: impl Fn(&mut Fmt)) {
        if self.sel.empty() {
            // inside a word: nothing is selected, so only what follows changes
            let mut t = self.typing_fmt();
            f(&mut t);
            let i = self.sel.to.para;
            if self.doc.paras[i].text.is_empty() { self.before(Step::Setting(tag)); self.doc.para(i).base = t.clone(); self.touched(); }
            self.typing = Some(t);
            return;
        }
        let (a, b) = self.sel.range();
        self.before(Step::Setting(tag));
        self.doc.format(a, b, f);
        self.touched();
    }
    pub fn format_paras(&mut self, tag: u8, f: impl Fn(&mut Para)) {
        let (a, b) = self.sel.range();
        self.before(Step::Setting(tag));
        self.doc.format_paras(a.para, b.para, f);
        self.touched();
        self.reveal = true;
    }
    /// Is this true for everything that is selected (or for what is typed next)?
    pub fn all(&self, f: impl Fn(&Fmt, &StyleDef) -> bool) -> bool {
        let (a, b) = self.sel.range();
        if a == b { return f(&self.typing_fmt(), &self.doc.style(self.doc.paras[a.para].style)); }
        self.doc.all(a, b, f)
    }
    pub fn para(&self) -> &Arc<Para> { &self.doc.paras[self.sel.to.para.min(self.doc.paras.len() - 1)] }
    pub fn in_table(&self) -> Option<(Id, u16, u16)> { if let Place::Cell { table, row, col } = self.para().place { Some((table, row, col)) } else { None } }

    pub fn words(&mut self) -> (usize, usize) {
        if self.count.0 != self.rev { let (w, c) = self.doc.count(); self.count = (self.rev, w, c); }
        (self.count.1, self.count.2)
    }

    // ------------------------------------------------------------------------------------------------ ink and pictures

    /// Things drawn over text move along with it.
    pub fn anchor(&self, page: u32, y: f32) -> Option<(Id, f32)> {
        if (page as usize) < self.doc.pdf_pages.len() || self.doc.paras.iter().all(|p| p.place != Place::Body || p.text.is_empty()) { return None; }
        let mut best = None;
        for (p, l) in self.doc.paras.iter().zip(&self.layout.paras) {
            if matches!(p.place, Place::Box(_)) { break; }
            let t = l.lines[0];
            if t.0 > page || (t.0 == page && t.1 > y + 4.0) { if best.is_none() { best = (t.0 == page).then_some((p.id, t.1)); } break; }
            if t.0 == page { best = Some((p.id, t.1)); }
        }
        best
    }

    pub fn add(&mut self, page: u32, kind: Kind) -> Id {
        let id = self.doc.id();
        let mut i = Item { id, page, anchor: None, kind };
        let b = ink::item_bounds(&i);
        i.anchor = self.anchor(page, b[1]);
        self.doc.items.push(Arc::new(i));
        id
    }
    pub fn add_media(&mut self, ext: &str, bytes: Vec<u8>) -> Id { let id = self.doc.id(); self.doc.media.insert(id, Arc::new(Media { ext: ext.into(), bytes })); id }

    /// The frame around what is picked: page and edges.
    pub fn frame(&self) -> Option<(u32, [f32; 4])> {
        let mut out: Option<(u32, [f32; 4])> = None;
        for i in &self.doc.items {
            if !self.picked.contains(&i.id) { continue; }
            let b = ink::item_bounds(i);
            out = Some(match out { None => (i.page, b), Some((p, o)) if p == i.page => (p, [o[0].min(b[0]), o[1].min(b[1]), o[2].max(b[2]), o[3].max(b[3])]), Some(o) => o });
        }
        out
    }

    pub fn delete_picked(&mut self) {
        if self.picked.is_empty() { return; }
        let ids = std::mem::take(&mut self.picked);
        self.before(Step::Once);
        self.doc.items.retain(|i| !ids.contains(&i.id));
        self.doc.normalize();
        self.touched();
    }

    /// Copies of items with new ids, `d` further right and down.
    pub fn place(&mut self, page: u32, items: &[(Item, Vec<Para>)], d: [f32; 2]) {
        self.before(Step::Once);
        let mut ids = Vec::new();
        for (i, text) in items {
            let mut kind = i.clone();
            ink::transform(&mut kind, 1.0, d);
            let id = self.add(page, kind.kind);
            for p in text { let mut p = p.clone(); p.id = self.doc.id(); p.place = Place::Box(id); self.doc.paras.push(Arc::new(p)); }
            ids.push(id);
        }
        self.picked = ids;
        self.doc.normalize();
        self.touched();
    }
    pub fn picked_items(&self) -> Vec<(Item, Vec<Para>)> {
        self.doc.items.iter().filter(|i| self.picked.contains(&i.id)).map(|i| {
            let text = self.doc.paras.iter().filter(|p| p.place == Place::Box(i.id)).map(|p| (**p).clone()).collect();
            let mut i = (**i).clone();
            i.anchor = None;
            (i, text)
        }).collect()
    }
    pub fn duplicate(&mut self) { let Some((page, _)) = self.frame() else { return }; let v = self.picked_items(); self.place(page, &v, [14.0, 14.0]); }

    pub fn recolor(&mut self, c: Rgb) {
        self.before(Step::Setting(90));
        let ids = self.picked.clone();
        for i in ids { if let Some(Item { kind: Kind::Stroke(s), .. }) = self.doc.item_mut(i) { s.color = c; } }
        self.touched();
    }

    /// Add an empty page at the end.
    pub fn add_page(&mut self) {
        let n = self.layout.pages as u32 + 1;
        self.edit(Step::Once, |d, _| d.min_pages = n);
    }

    // ------------------------------------------------------------------------------------------------ view

    /// Screen points per document point.
    pub fn k(&self) -> f32 { self.zoom * FULL }

    /// Top edge of each page (and the end) in screen points from the top of the document.
    pub fn tops(&self) -> Vec<f32> {
        let k = self.k();
        let mut y = GAP;
        let mut v = Vec::with_capacity(self.layout.pages + 1);
        for i in 0..self.layout.pages.max(1) { v.push(y); y += self.doc.page_size(i)[1] * k + GAP; }
        v.push(y);
        v
    }
    pub fn widest(&self) -> f32 { (0..self.layout.pages.max(1)).map(|i| self.doc.page_size(i)[0]).fold(0.0, f32::max) }
}
