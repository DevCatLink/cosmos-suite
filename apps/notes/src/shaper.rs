//! Text of one paragraph with DirectWrite: broken into lines and turned into glyphs once. The same
//! glyphs then go to the screen, the printer and the PDF.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, HSTRING, IUnknown, Interface, Ref, Result, implement, w};

use cosmos_notes_core::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Paint {
    /// Black on light paper, white on dark.
    Auto,
    Text(Rgb),
    /// A layer of an emoji: this colour on every paper, with its opacity.
    Emoji(Rgb, f32),
}

pub struct Run {
    pub face: IDWriteFontFace,
    pub size: f32,
    pub ids: Vec<u16>,
    pub adv: Vec<f32>,
    pub off: Vec<DWRITE_GLYPH_OFFSET>,
    pub x: f32,
    pub line: usize,
    /// Below the baseline (raised and lowered text).
    pub dy: f32,
    pub paint: Paint,
    pub rtl: bool,
    /// The bytes of the paragraph it shows, and for each glyph where its characters are in there.
    pub text: Range<usize>,
    pub clusters: Vec<Range<usize>>,
}

/// A line under, through or behind the text.
pub struct Bar { pub line: usize, pub x: f32, pub w: f32, pub dy: f32, pub h: f32, pub paint: Paint }

pub struct Line { pub start: usize, pub end: usize, pub h: f32, pub base: f32, /** Moved sideways (hanging first line). */ pub dx: f32 }

pub struct Picture { pub line: usize, pub x: f32, pub obj: Obj, pub at: usize }

pub struct Shaped {
    pub lines: Vec<Line>,
    pub runs: Vec<Run>,
    pub bars: Vec<Bar>,
    pub marks: Vec<Bar>,
    pub pics: Vec<Picture>,
    /// Every character and where it stands, by line and position in the text.
    cells: Vec<Cell>,
    /// The caret on a line without characters.
    blank: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug)]
struct Cell { line: usize, a: usize, b: usize, left: f32, right: f32, rtl: bool }

/// Keeps room for a picture or the indent of the first line. Also marks where the colour changes.
#[implement(IDWriteInlineObject)]
struct Space { w: f32, h: f32 }

impl IDWriteInlineObject_Impl for Space_Impl {
    fn Draw(&self, _: *const core::ffi::c_void, _: Ref<IDWriteTextRenderer>, _: f32, _: f32, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn GetMetrics(&self) -> Result<DWRITE_INLINE_OBJECT_METRICS> { Ok(DWRITE_INLINE_OBJECT_METRICS { width: self.w, height: self.h, baseline: self.h, supportsSideways: false.into() }) }
    fn GetOverhangMetrics(&self) -> Result<DWRITE_OVERHANG_METRICS> { Ok(Default::default()) }
    fn GetBreakConditions(&self, a: *mut DWRITE_BREAK_CONDITION, b: *mut DWRITE_BREAK_CONDITION) -> Result<()> {
        unsafe { *a = DWRITE_BREAK_CONDITION_NEUTRAL; *b = DWRITE_BREAK_CONDITION_NEUTRAL; }
        Ok(())
    }
}

#[derive(Default)]
struct Got { runs: Vec<(f32, f32, Run)>, bars: Vec<(f32, f32, f32, f32, f32, bool, usize)>, pics: Vec<(f32, f32, usize)> }

/// Takes the glyphs from DirectWrite. The drawing effect of a run is the number of its span.
// The macro asks for thread-safe types. DirectWrite calls the renderer only inside Draw, on the thread that asked.
unsafe impl Send for Collect {}
unsafe impl Sync for Collect {}

#[implement(IDWriteTextRenderer)]
struct Collect { got: Rc<RefCell<Got>>, factory: Option<IDWriteFactory2>, effects: Vec<IUnknown> }

impl Collect_Impl {
    fn span(&self, e: Ref<IUnknown>) -> usize { e.as_ref().and_then(|e| self.effects.iter().position(|x| x == e)).unwrap_or(usize::MAX) }
}

impl IDWritePixelSnapping_Impl for Collect_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> { Ok(true.into()) }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, t: *mut DWRITE_MATRIX) -> Result<()> { unsafe { *t = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() }; } Ok(()) }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> { Ok(1.0) }
}

unsafe fn slice<'a, T>(p: *const T, n: u32) -> &'a [T] { if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } } }

/// `text` and `clusters` are in UTF-16 units at first.
unsafe fn take(g: &DWRITE_GLYPH_RUN, d: Option<&DWRITE_GLYPH_RUN_DESCRIPTION>, x: f32, paint: Paint) -> Option<Run> {
    unsafe {
        let face = (*g.fontFace).clone()?;
        let ids = slice(g.glyphIndices, g.glyphCount).to_vec();
        let adv = if g.glyphAdvances.is_null() { vec![0.0; ids.len()] } else { slice(g.glyphAdvances, g.glyphCount).to_vec() };
        let off = if g.glyphOffsets.is_null() { Vec::new() } else { slice(g.glyphOffsets, g.glyphCount).to_vec() };
        let (mut text, mut clusters) = (0..0, vec![0..0; ids.len()]);
        if let Some(d) = d {
            let (at, n) = (d.textPosition as usize, d.stringLength as usize);
            text = at..at + n;
            let map = slice(d.clusterMap, d.stringLength);
            for (i, c) in clusters.iter_mut().enumerate() {
                // the characters whose cluster begins at this glyph (or the last one before it)
                let first = map.iter().copied().filter(|m| *m as usize <= i).max().unwrap_or(0);
                let a = map.iter().position(|m| *m == first).unwrap_or(0);
                let b = map.iter().rposition(|m| *m == first).map_or(n, |b| b + 1);
                *c = at + a..at + b;
            }
        }
        Some(Run { face, size: g.fontEmSize, ids, adv, off, x, line: 0, dy: 0.0, paint, rtl: g.bidiLevel & 1 == 1, text, clusters })
    }
}

impl IDWriteTextRenderer_Impl for Collect_Impl {
    fn DrawGlyphRun(&self, _: *const core::ffi::c_void, x: f32, y: f32, mode: DWRITE_MEASURING_MODE, g: *const DWRITE_GLYPH_RUN, d: *const DWRITE_GLYPH_RUN_DESCRIPTION, e: Ref<IUnknown>) -> Result<()> {
        unsafe {
            let (gr, de) = (&*g, d.as_ref());
            let span = self.span(e) as f32;
            // emoji come in coloured layers
            if let Some(f) = &self.factory && let Ok(layers) = f.TranslateColorGlyphRun(x, y, g, (!d.is_null()).then_some(d), mode, None, 0) {
                let mut first = true;
                while layers.MoveNext().is_ok_and(|b| b.as_bool()) {
                    let Ok(l) = layers.GetCurrentRun() else { break };
                    let l = &*l;
                    let c = l.runColor;
                    let paint = if l.paletteIndex == 0xffff { Paint::Auto } else { Paint::Emoji([(c.r * 255.0) as u8, (c.g * 255.0) as u8, (c.b * 255.0) as u8], c.a) };
                    if let Some(mut r) = take(&l.glyphRun, if first { de } else { None }, l.baselineOriginX, paint) { r.dy = span; self.got.borrow_mut().runs.push((y, 0.0, r)); first = false; }
                }
                return Ok(());
            }
            if let Some(mut r) = take(gr, de, x, Paint::Auto) { r.dy = span; self.got.borrow_mut().runs.push((y, 0.0, r)); }
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, x: f32, y: f32, u: *const DWRITE_UNDERLINE, e: Ref<IUnknown>) -> Result<()> {
        let u = unsafe { &*u };
        self.got.borrow_mut().bars.push((x, y, u.width, u.offset, u.thickness, true, self.span(e)));
        Ok(())
    }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, x: f32, y: f32, u: *const DWRITE_STRIKETHROUGH, e: Ref<IUnknown>) -> Result<()> {
        let u = unsafe { &*u };
        self.got.borrow_mut().bars.push((x, y, u.width, u.offset, u.thickness, false, self.span(e)));
        Ok(())
    }
    fn DrawInlineObject(&self, _: *const core::ffi::c_void, x: f32, y: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, e: Ref<IUnknown>) -> Result<()> {
        self.got.borrow_mut().pics.push((x, y, self.span(e)));
        Ok(())
    }
}

type Key = (usize, u32);

pub struct Shaper {
    pub dw: IDWriteFactory,
    color: Option<IDWriteFactory2>,
    /// Shaped paragraphs: by the paragraph's address and width. The paragraph is kept, so the address stays its own.
    cache: HashMap<Key, (Arc<Para>, Rc<Shaped>, u64)>,
    round: u64,
    labels: HashMap<(String, u32, bool), Rc<Shaped>>,
}

/// Script letters are this much smaller.
const SMALL: f32 = 0.62;

impl Shaper {
    pub fn new() -> Result<Shaper> {
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Shaper { color: dw.cast().ok(), dw, cache: HashMap::new(), round: 0, labels: HashMap::new() })
    }

    /// Names of the installed fonts, sorted.
    pub fn families(&self) -> Vec<String> {
        let mut v = Vec::new();
        unsafe {
            let mut c = None;
            if self.dw.GetSystemFontCollection(&mut c, false).is_err() { return v; }
            let Some(c) = c else { return v };
            for i in 0..c.GetFontFamilyCount() {
                let Ok(names) = c.GetFontFamily(i).and_then(|f| f.GetFamilyNames()) else { continue };
                let (mut k, mut ok) = (0u32, BOOL(0));
                let _ = names.FindLocaleName(w!("en-us"), &mut k, &mut ok);
                if !ok.as_bool() { k = 0; }
                let Ok(n) = names.GetStringLength(k) else { continue };
                let mut b = vec![0u16; n as usize + 1];
                if names.GetString(k, &mut b).is_ok() { v.push(String::from_utf16_lossy(&b[..n as usize])); }
            }
        }
        v.sort_by_key(|s| s.to_lowercase());
        v.dedup();
        v
    }

    /// Call around laying out a document: paragraphs that weren't used are forgotten.
    pub fn begin(&mut self) { self.round += 1; }
    pub fn end(&mut self) { let r = self.round; self.cache.retain(|_, v| v.2 == r); }

    pub fn shape(&mut self, p: &Arc<Para>, st: &StyleDef, width: f32) -> Rc<Shaped> {
        let key = (Arc::as_ptr(p) as usize, width.to_bits());
        if let Some(e) = self.cache.get_mut(&key) { e.2 = self.round; return e.1.clone(); }
        let s = Rc::new(self.make(p, st, width).unwrap_or_else(|_| self.make(&Para { text: "?".into(), spans: vec![Span { len: 1, fmt: Fmt::default() }], ..Default::default() }, &StyleDef::builtin(Style::Normal), width.max(20.0)).expect("DirectWrite")));
        self.cache.insert(key, (p.clone(), s.clone(), self.round));
        s
    }

    /// One line of plain text (list numbers, header and footer).
    pub fn label(&mut self, text: &str, st: &StyleDef, size: f32, bold: bool) -> Option<Rc<Shaped>> {
        let key = (format!("{}\0{text}", st.font), size.to_bits(), bold);
        if let Some(s) = self.labels.get(&key) { return Some(s.clone()); }
        let mut p = Para::default();
        p.push(text, Fmt { size: Some(size), bold: Some(bold), italic: Some(false), ..Default::default() });
        let s = Rc::new(self.make(&p, &StyleDef { line: 1.0, color: None, ..st.clone() }, 4000.0).ok()?);
        if self.labels.len() > 2000 { self.labels.clear(); }
        self.labels.insert(key, s.clone());
        Some(s)
    }

    fn make(&self, p: &Para, st: &StyleDef, width: f32) -> Result<Shaped> {
        let width = width.max(8.0);
        let lead = p.first > 0.0 && p.list.is_none();
        let mut text: Vec<u16> = Vec::with_capacity(p.text.len() + 1);
        if lead { text.push(0xFFFC); }
        let wide = if p.text.is_ascii() { text.extend(p.text.bytes().map(u16::from)); None } else {
            let mut at = 0;
            let mut m = Vec::with_capacity(p.text.len() + 1);
            for c in p.text.chars() { for _ in 0..c.len_utf8() { m.push(at); } let mut b = [0; 2]; let u = c.encode_utf16(&mut b); at += u.len() as u32; text.extend_from_slice(u); }
            m.push(at);
            Some(m)
        };
        let lead_n = lead as u32;
        let to = |b: usize| lead_n + wide.as_ref().map_or(b as u32, |m| m[b.min(m.len() - 1)]);
        let weight = |b: bool| if b { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let slant = |b: bool| if b { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
        let b = &p.base;
        let empty = p.text.is_empty();
        let (bold, italic) = if empty { (b.bold.unwrap_or(st.bold), b.italic.unwrap_or(st.italic)) } else { (st.bold, st.italic) };
        let size = if empty { b.size.unwrap_or(st.size) } else { st.size };
        let font = if empty { b.font.as_deref().unwrap_or(&st.font) } else { &st.font };
        unsafe {
            let f = self.dw.CreateTextFormat(&HSTRING::from(font), None, weight(bold), slant(italic), DWRITE_FONT_STRETCH_NORMAL, size, w!(""))?;
            f.SetTextAlignment(match p.align { Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING, Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER, Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING, Align::Justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED })?;
            f.SetIncrementalTabStop(36.0)?;
            let l = self.dw.CreateTextLayout(&text, &f, width, 1e7)?;
            let effects: Vec<IUnknown> = p.spans.iter().map(|_| IDWriteInlineObject::from(Space { w: 0.0, h: 0.0 }).into()).collect();
            if lead { l.SetInlineObject(&IDWriteInlineObject::from(Space { w: p.first, h: 1.0 }), DWRITE_TEXT_RANGE { startPosition: 0, length: 1 })?; }
            for (i, (r, f)) in p.runs().enumerate() {
                let range = DWRITE_TEXT_RANGE { startPosition: to(r.start), length: to(r.end) - to(r.start) };
                l.SetDrawingEffect(&effects[i], range)?;
                if let Some(o) = f.obj {
                    // never wider than the text
                    let k = (width / o.w).min(1.0);
                    l.SetInlineObject(&IDWriteInlineObject::from(Space { w: o.w * k, h: o.h * k }), range)?;
                    continue;
                }
                if let Some(n) = &f.font { l.SetFontFamilyName(&HSTRING::from(&**n), range)?; }
                let s = f.size.unwrap_or(st.size);
                if f.size.is_some() || f.script != 0 { l.SetFontSize((if f.script != 0 { s * SMALL } else { s }).max(1.0), range)?; }
                if let Some(b) = f.bold { l.SetFontWeight(weight(b), range)?; }
                if let Some(b) = f.italic { l.SetFontStyle(slant(b), range)?; }
                if f.underline { l.SetUnderline(true, range)?; }
                if f.strike { l.SetStrikethrough(true, range)?; }
            }
            let mut n = 0;
            let _ = l.GetLineMetrics(None, &mut n);
            let mut m = vec![DWRITE_LINE_METRICS::default(); n as usize];
            l.GetLineMetrics(Some(&mut m), &mut n)?;
            let mult = p.line.unwrap_or(st.line).clamp(0.5, 5.0);
            let back = Back { wide: wide.as_deref(), lead: lead_n, n: p.text.len() };
            let (mut at, mut top) = (0u32, 0.0);
            // tops in DirectWrite's own layout
            let mut tops: Vec<f32> = Vec::with_capacity(m.len());
            let mut lines: Vec<Line> = Vec::with_capacity(m.len());
            for x in &m {
                let h = x.height * mult;
                let dx = if lines.is_empty() && p.first < 0.0 && p.list.is_none() { p.first } else { 0.0 };
                lines.push(Line { start: back.byte(at), end: back.byte(at + x.length), h, base: x.baseline + (h - x.height) * 0.8, dx });
                tops.push(top);
                at += x.length;
                top += x.height;
            }
            if lines.is_empty() { return Err(E_NOTIMPL.into()); }
            let got = Rc::new(RefCell::new(Got::default()));
            let r: IDWriteTextRenderer = Collect { got: got.clone(), factory: self.color.clone(), effects }.into();
            l.Draw(None, &r, 0.0, 0.0)?;
            drop(r);
            let got = got.take();
            let line_of = |y: f32| tops.iter().rposition(|t| *t <= y).unwrap_or(0);
            let fmt = |i: usize| p.spans.get(i).map(|s| &s.fmt);
            let paint = |i: usize| fmt(i).and_then(|f| f.color).or(st.color).map_or(Paint::Auto, Paint::Text);
            let runs = got.runs.into_iter().map(|(y, _, mut r): (f32, f32, Run)| {
                let i = r.dy as usize;
                let i = if i >= p.spans.len() { usize::MAX } else { i };
                r.line = line_of(y);
                if r.paint == Paint::Auto { r.paint = paint(i); }
                let (s, up) = fmt(i).map_or((st.size, 0), |f| (f.size.unwrap_or(st.size), f.script));
                r.dy = match up { 1 => -0.36 * s, -1 => 0.14 * s, _ => 0.0 };
                r.text = back.byte(r.text.start as u32)..back.byte(r.text.end as u32);
                for c in &mut r.clusters { *c = back.byte(c.start as u32)..back.byte(c.end as u32); }
                r
            }).collect::<Vec<Run>>();
            let bars = got.bars.into_iter().map(|(x, y, w, off, h, _, i)| Bar { line: line_of(y), x, w, dy: off, h: h.max(0.4), paint: paint(i) }).collect();
            let mut starts = Vec::with_capacity(p.spans.len());
            let mut b = 0;
            for s in &p.spans { starts.push(b); b += s.len; }
            let pics = got.pics.into_iter().filter_map(|(x, y, i)| { let mut o = fmt(i)?.obj?; let k = (width / o.w).min(1.0); (o.w, o.h) = (o.w * k, o.h * k); Some(Picture { line: line_of(y + 0.01), x, obj: o, at: starts[i] }) }).collect::<Vec<Picture>>();
            let height = lines.iter().map(|l| l.h).sum();
            let blank = match p.align { Align::Center => width / 2.0, Align::Right => width, _ => p.first.max(0.0) * (p.list.is_none() as u32 as f32) };
            let mut s = Shaped { cells: cells(&p.text, &runs, &pics), lines, runs, bars, marks: Vec::new(), pics, blank, height };
            let mut marks = Vec::new();
            for (r, f) in p.runs() { if let Some(c) = f.mark { for (line, x, w) in s.rects(r.start, r.end) { marks.push(Bar { line, x, w, dy: 0.0, h: 0.0, paint: Paint::Text(c) }); } } }
            s.marks = marks;
            Ok(s)
        }
    }
}

/// UTF-16 positions back to bytes.
struct Back<'a> { wide: Option<&'a [u32]>, lead: u32, n: usize }
impl Back<'_> {
    fn byte(&self, u: u32) -> usize { let u = u.saturating_sub(self.lead); match self.wide { None => (u as usize).min(self.n), Some(m) => m.partition_point(|x| *x < u).min(self.n) } }
}

fn cells(text: &str, runs: &[Run], pics: &[Picture]) -> Vec<Cell> {
    let mut v: Vec<Cell> = pics.iter().map(|p| Cell { line: p.line, a: p.at, b: p.at + OBJ.len_utf8(), left: p.x, right: p.x + p.obj.w, rtl: false }).collect();
    for r in runs {
        // the further layers of an emoji
        if r.text.is_empty() { continue; }
        let mut x = r.x;
        let mut i = 0;
        while i < r.ids.len() {
            let c = r.clusters[i].clone();
            let from = x;
            while i < r.ids.len() && r.clusters[i] == c { x += if r.rtl { -r.adv[i] } else { r.adv[i] }; i += 1; }
            // letters that share a glyph (fi) share its width
            let Some(t) = text.get(c.clone()) else { continue };
            let n = t.graphemes(true).count().max(1) as f32;
            for (k, (o, g)) in t.grapheme_indices(true).enumerate() {
                let (p, q) = (from + (x - from) * k as f32 / n, from + (x - from) * (k + 1) as f32 / n);
                v.push(Cell { line: r.line, a: c.start + o, b: c.start + o + g.len(), left: p.min(q), right: p.max(q), rtl: r.rtl });
            }
        }
    }
    v.sort_by_key(|c| (c.line, c.a));
    v
}

impl Shaped {
    fn on(&self, line: usize) -> &[Cell] { let (a, b) = (self.cells.partition_point(|c| c.line < line), self.cells.partition_point(|c| c.line <= line)); &self.cells[a..b] }

    pub fn line_of(&self, off: usize) -> usize { self.lines.iter().rposition(|l| l.start <= off).unwrap_or(0) }

    /// Where the caret stands: line and x.
    pub fn caret(&self, off: usize) -> (usize, f32) {
        let l = self.line_of(off);
        let v = self.on(l);
        let x = if let Some(c) = v.iter().find(|c| c.a <= off && off < c.b) { if c.rtl { c.right } else { c.left } }
            else if let Some(c) = v.iter().rev().find(|c| c.b <= off) { if c.rtl { c.left } else { c.right } }
            else { v.first().map_or(self.blank, |c| if c.rtl { c.right } else { c.left }) };
        (l, x + self.lines[l].dx)
    }

    /// The position nearest to `x` on a line.
    pub fn hit(&self, line: usize, x: f32) -> usize {
        let l = &self.lines[line];
        let x = x - l.dx;
        let far = |c: &Cell| if x < c.left { c.left - x } else { (x - c.right).max(0.0) };
        let Some(c) = self.on(line).iter().filter(|c| c.b > c.a).min_by(|a, b| far(a).total_cmp(&far(b))) else { return l.start };
        self.stay(line, if (x < (c.left + c.right) / 2.0) != c.rtl { c.a } else { c.b })
    }

    /// The end of a broken line is before its last space: behind it the caret would stand on the next line.
    fn stay(&self, line: usize, at: usize) -> usize {
        let l = &self.lines[line];
        if at >= l.end && line + 1 < self.lines.len() && l.end > l.start { return self.on(line).last().map_or(l.start, |c| if c.b >= l.end { c.a } else { c.b }).max(l.start); }
        at.clamp(l.start, l.end)
    }
    pub fn line_end(&self, line: usize) -> usize { self.stay(line, self.lines[line].end) }

    /// (line, x, width) of the text between two positions.
    pub fn rects(&self, a: usize, b: usize) -> Vec<(usize, f32, f32)> {
        let mut out: Vec<(usize, f32, f32)> = Vec::new();
        for c in &self.cells {
            if c.a >= b || c.b <= a || c.right <= c.left { continue; }
            let (x, w) = (c.left + self.lines[c.line].dx, c.right - c.left);
            match out.last_mut() {
                Some(o) if o.0 == c.line && (o.1 + o.2 - x).abs() < 0.05 => o.2 += w,
                Some(o) if o.0 == c.line && (x + w - o.1).abs() < 0.05 => { o.1 = x; o.2 += w; }
                _ => out.push((c.line, x, w)),
            }
        }
        out
    }
}
