//! The document. All text is one flat list of paragraphs; a paragraph knows whether it stands in the
//! body, in a table cell or in a text box (`Place`). So the caret, selections and undo work the same
//! everywhere. Paragraphs, ink and pictures are shared (`Arc`): a copy of the document for undo is cheap.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub type Id = u64;
pub type Rgb = [u8; 3];

/// Stands in the text where an inline picture is.
pub const OBJ: char = '\u{FFFC}';

fn no<T: Default + PartialEq>(v: &T) -> bool { *v == T::default() }

/// Character formatting. None = what the paragraph's style says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fmt {
    #[serde(skip_serializing_if = "no")] pub font: Option<Arc<str>>,
    #[serde(skip_serializing_if = "no")] pub size: Option<f32>,
    #[serde(skip_serializing_if = "no")] pub bold: Option<bool>,
    #[serde(skip_serializing_if = "no")] pub italic: Option<bool>,
    #[serde(skip_serializing_if = "no")] pub underline: bool,
    #[serde(skip_serializing_if = "no")] pub strike: bool,
    #[serde(skip_serializing_if = "no")] pub color: Option<Rgb>,
    /// Text marker colour.
    #[serde(skip_serializing_if = "no")] pub mark: Option<Rgb>,
    /// 1 superscript, -1 subscript.
    #[serde(skip_serializing_if = "no")] pub script: i8,
    #[serde(skip_serializing_if = "no")] pub link: Option<Arc<str>>,
    /// The inline picture an `OBJ` character stands for.
    #[serde(skip_serializing_if = "no")] pub obj: Option<Obj>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Obj { pub media: Id, pub w: f32, pub h: f32 }

/// `len` bytes of the paragraph's text with one format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span { pub len: usize, pub fmt: Fmt }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Style { #[default] Normal, Title, Subtitle, H1, H2, H3, H4, Quote, Code }

impl Style {
    pub const ALL: [Style; 9] = [Style::Normal, Style::Title, Style::Subtitle, Style::H1, Style::H2, Style::H3, Style::H4, Style::Quote, Style::Code];
    pub fn name(self) -> &'static str {
        match self { Style::Normal => "Normal", Style::Title => "Title", Style::Subtitle => "Subtitle", Style::H1 => "Heading 1", Style::H2 => "Heading 2",
            Style::H3 => "Heading 3", Style::H4 => "Heading 4", Style::Quote => "Quote", Style::Code => "Code" }
    }
    /// 1.. for headings (for the outline).
    pub fn outline(self) -> Option<u8> { match self { Style::Title | Style::H1 => Some(1), Style::H2 => Some(2), Style::H3 => Some(3), Style::H4 => Some(4), _ => None } }
}

/// What a style looks like. Every document carries its own, so Word files keep their fonts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StyleDef {
    pub font: Arc<str>,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<Rgb>,
    pub before: f32,
    pub after: f32,
    /// Multiple of the font's own line height.
    pub line: f32,
}

impl StyleDef {
    pub fn builtin(s: Style) -> StyleDef {
        let d = |size: f32, bold, color, before, after, line| StyleDef { font: "Segoe UI".into(), size, bold, italic: false, color, before, after, line };
        const BLUE: Option<Rgb> = Some([0x1F, 0x5F, 0xBF]);
        match s {
            Style::Normal => d(11.0, false, None, 0.0, 6.0, 1.08),
            Style::Title => d(26.0, true, None, 0.0, 8.0, 1.0),
            Style::Subtitle => d(14.0, false, Some([0x6A, 0x6A, 0x70]), 0.0, 10.0, 1.0),
            Style::H1 => d(18.0, true, BLUE, 16.0, 6.0, 1.0),
            Style::H2 => d(14.5, true, BLUE, 12.0, 4.0, 1.0),
            Style::H3 => d(12.5, true, BLUE, 10.0, 4.0, 1.0),
            Style::H4 => d(11.0, true, Some([0x50, 0x50, 0x56]), 8.0, 2.0, 1.0),
            Style::Quote => StyleDef { italic: true, ..d(11.0, false, Some([0x55, 0x55, 0x5C]), 6.0, 8.0, 1.08) },
            Style::Code => StyleDef { font: "Consolas".into(), ..d(10.0, false, None, 0.0, 0.0, 1.1) },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align { #[default] Left, Center, Right, Justify }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListKind { #[default] Bullet, Number, Check }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct List {
    pub kind: ListKind,
    /// 0..=8
    pub level: u8,
    #[serde(skip_serializing_if = "no")] pub checked: bool,
    /// This number instead of the next one.
    #[serde(skip_serializing_if = "no")] pub start: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Place { #[default] Body, Cell { table: Id, row: u16, col: u16 }, Box(Id) }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Para {
    pub id: Id,
    pub text: String,
    #[serde(skip_serializing_if = "no")] pub spans: Vec<Span>,
    /// Format of an empty paragraph.
    #[serde(skip_serializing_if = "no")] pub base: Fmt,
    #[serde(skip_serializing_if = "no")] pub style: Style,
    #[serde(skip_serializing_if = "no")] pub align: Align,
    #[serde(skip_serializing_if = "no")] pub list: Option<List>,
    /// None = the style's.
    #[serde(skip_serializing_if = "no")] pub line: Option<f32>,
    #[serde(skip_serializing_if = "no")] pub before: Option<f32>,
    #[serde(skip_serializing_if = "no")] pub after: Option<f32>,
    #[serde(skip_serializing_if = "no")] pub indent: f32,
    /// Extra indent of the first line (negative = hanging).
    #[serde(skip_serializing_if = "no")] pub first: f32,
    #[serde(skip_serializing_if = "no")] pub break_before: bool,
    #[serde(skip_serializing_if = "no")] pub place: Place,
}

impl Para {
    pub fn plain(id: Id, text: &str) -> Para { let mut p = Para { id, ..Default::default() }; p.push(text, Fmt::default()); p }

    pub fn push(&mut self, text: &str, fmt: Fmt) {
        if text.is_empty() { return; }
        self.text.push_str(text);
        match self.spans.last_mut() { Some(s) if s.fmt == fmt && fmt.obj.is_none() => s.len += text.len(), _ => self.spans.push(Span { len: text.len(), fmt }) }
    }

    /// (byte range, format) of every span.
    pub fn runs(&self) -> impl Iterator<Item = (std::ops::Range<usize>, &Fmt)> {
        let mut at = 0;
        self.spans.iter().map(move |s| { let r = at..at + s.len; at += s.len; (r, &s.fmt) })
    }

    /// The format of the character that ends at `off` (of the first one at the start).
    pub fn fmt_at(&self, off: usize) -> &Fmt {
        self.runs().find(|(r, _)| off <= r.end && (off > r.start || r.start == 0)).map(|(_, f)| f).unwrap_or(&self.base)
    }

    /// Left edge of the text from the margin, with the list level.
    pub fn left(&self) -> f32 { self.indent + self.list.map_or(0.0, |l| 18.0 * (l.level as f32 + 1.0)) + if self.style == Style::Quote { 18.0 } else { 0.0 } }

    /// Without the look of the characters, this paragraph's settings on another text.
    pub fn like(&self, id: Id) -> Para {
        Para { id, text: String::new(), spans: Vec::new(), break_before: false, list: self.list.map(|l| List { checked: false, start: None, ..l }), ..self.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    /// Share of the width of each column (adds up to 1).
    pub cols: Vec<f32>,
    pub rows: u16,
    /// The first row stands out.
    pub header: bool,
    pub border: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pen { #[default] Fountain, Ball, Pencil, Brush, Marker }

impl Pen {
    pub const ALL: [Pen; 5] = [Pen::Fountain, Pen::Ball, Pen::Pencil, Pen::Brush, Pen::Marker];
    pub fn name(self) -> &'static str { match self { Pen::Fountain => "Fountain pen", Pen::Ball => "Ballpoint", Pen::Pencil => "Pencil", Pen::Brush => "Brush", Pen::Marker => "Highlighter" } }
}

/// Space between a text box's edge and its text.
pub const BOX_PAD: f32 = 6.0;

/// One line drawn with a pen: x, y and pressure (0..1) in points on the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stroke { pub pen: Pen, pub color: Rgb, pub width: f32, pub pts: Vec<[f32; 3]>, pub closed: bool }

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Stroke(Stroke),
    /// x, y, width, height
    Image { media: Id, rect: [f32; 4] },
    /// Its paragraphs have `Place::Box(item id)`. The height grows with the text.
    Text { rect: [f32; 4], fill: Option<Rgb> },
}

/// Something that lies on a page: ink, a picture or a text box.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: Id,
    pub page: u32,
    /// Moves along with this paragraph: its id and where its top was when the item was last placed.
    pub anchor: Option<(Id, f32)>,
    pub kind: Kind,
}

#[derive(Debug, PartialEq)]
pub struct Media { pub ext: String, pub bytes: Vec<u8> }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Template { #[default] Blank, Lines, Grid, Dots }
impl Template {
    pub const ALL: [Template; 4] = [Template::Blank, Template::Lines, Template::Grid, Template::Dots];
    pub fn name(self) -> &'static str { match self { Template::Blank => "Blank", Template::Lines => "Lined", Template::Grid => "Grid", Template::Dots => "Dotted" } }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paper { #[default] White, Cream, Dark }
impl Paper {
    pub const ALL: [Paper; 3] = [Paper::White, Paper::Cream, Paper::Dark];
    pub fn name(self) -> &'static str { match self { Paper::White => "White", Paper::Cream => "Cream", Paper::Dark => "Dark" } }
    pub fn color(self) -> Rgb { match self { Paper::White => [255, 255, 255], Paper::Cream => [0xFB, 0xF4, 0xE4], Paper::Dark => [0x1C, 0x1C, 0x1E] } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Page {
    pub w: f32,
    pub h: f32,
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub template: Template,
    pub paper: Paper,
    pub header: String,
    pub footer: String,
    /// Page numbers at the bottom.
    pub numbers: bool,
}

/// Paper sizes in points, upright.
pub const SIZES: [(&str, f32, f32); 5] = [("A4", 595.3, 841.9), ("A5", 419.5, 595.3), ("A3", 841.9, 1190.6), ("Letter", 612.0, 792.0), ("Legal", 612.0, 1008.0)];

impl Default for Page {
    fn default() -> Self {
        Page { w: 595.3, h: 841.9, left: 64.0, top: 64.0, right: 64.0, bottom: 64.0, template: Template::Blank, paper: Paper::White, header: String::new(), footer: String::new(), numbers: false }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doc {
    pub paras: Vec<Arc<Para>>,
    pub tables: BTreeMap<Id, Arc<Table>>,
    pub items: Vec<Arc<Item>>,
    pub media: BTreeMap<Id, Arc<Media>>,
    pub styles: BTreeMap<Style, StyleDef>,
    pub page: Page,
    /// Pages stay even without text or ink on them.
    pub min_pages: u32,
    /// The PDF that is written on, and the size of each of its pages.
    pub pdf: Option<Arc<Media>>,
    pub pdf_pages: Vec<[f32; 2]>,
    pub next: Id,
}

impl Doc {
    pub fn new() -> Doc { let mut d = Doc { min_pages: 1, next: 1, ..Default::default() }; d.normalize(); d }

    pub fn id(&mut self) -> Id { self.next = self.next.max(1); self.next += 1; self.next - 1 }

    pub fn style(&self, s: Style) -> std::borrow::Cow<'_, StyleDef> {
        match self.styles.get(&s) { Some(d) => std::borrow::Cow::Borrowed(d), None => std::borrow::Cow::Owned(StyleDef::builtin(s)) }
    }

    pub fn para(&mut self, i: usize) -> &mut Para { Arc::make_mut(&mut self.paras[i]) }

    pub fn item(&self, id: Id) -> Option<&Arc<Item>> { self.items.iter().find(|i| i.id == id) }
    pub fn item_mut(&mut self, id: Id) -> Option<&mut Item> { self.items.iter_mut().find(|i| i.id == id).map(Arc::make_mut) }

    /// Page `i`'s size.
    pub fn page_size(&self, i: usize) -> [f32; 2] { self.pdf_pages.get(i).copied().unwrap_or([self.page.w, self.page.h]) }

    /// Nothing typed, drawn or placed.
    pub fn is_empty(&self) -> bool { self.items.is_empty() && self.pdf.is_none() && self.tables.is_empty() && self.paras.iter().all(|p| p.text.is_empty()) }

    /// What always holds: text boxes' paragraphs stand at the end, each cell and box has one, body text
    /// follows every table, unused tables and pictures are gone.
    pub fn normalize(&mut self) {
        let boxes: Vec<Id> = self.items.iter().filter(|i| matches!(i.kind, Kind::Text { .. })).map(|i| i.id).collect();
        self.paras.retain(|p| match p.place { Place::Box(b) => boxes.contains(&b), Place::Cell { table, .. } => self.tables.contains_key(&table), _ => true });
        let ordered = self.paras.iter().map(|p| matches!(p.place, Place::Box(_))).collect::<Vec<_>>();
        if ordered.windows(2).any(|w| w[0] && !w[1]) || boxes.len() > 1 {
            self.paras.sort_by_key(|p| match p.place { Place::Box(b) => 1 + boxes.iter().position(|x| *x == b).unwrap_or(0), _ => 0 });
        }
        for b in boxes {
            if !self.paras.iter().any(|p| p.place == Place::Box(b)) { let id = self.id(); self.paras.push(Arc::new(Para { id, place: Place::Box(b), ..Default::default() })); }
        }
        // tables: every cell has a paragraph, in order; something follows
        let ids: Vec<Id> = self.tables.keys().copied().collect();
        for t in ids {
            let Some(at) = self.paras.iter().position(|p| matches!(p.place, Place::Cell { table, .. } if table == t)) else { self.tables.remove(&t); continue };
            let (rows, cols) = { let t = &self.tables[&t]; (t.rows, t.cols.len() as u16) };
            let mut cells: BTreeMap<(u16, u16), Vec<Arc<Para>>> = BTreeMap::new();
            let mut i = 0;
            self.paras.retain(|p| {
                let mine = matches!(p.place, Place::Cell { table, .. } if table == t);
                if let (true, Place::Cell { row, col, .. }) = (mine, p.place) { if row < rows && col < cols { cells.entry((row, col)).or_default().push(p.clone()); } }
                i += 1;
                !mine
            });
            let mut all = Vec::new();
            for row in 0..rows { for col in 0..cols {
                match cells.remove(&(row, col)) {
                    Some(v) => all.extend(v),
                    None => { let id = self.id(); all.push(Arc::new(Para { id, after: Some(0.0), place: Place::Cell { table: t, row, col }, ..Default::default() })); }
                }
            } }
            let end = at + all.len();
            self.paras.splice(at..at, all);
            if self.paras.get(end).is_none_or(|p| p.place != Place::Body) { let id = self.id(); self.paras.insert(end, Arc::new(Para { id, ..Default::default() })); }
        }
        if self.paras.first().is_none_or(|p| matches!(p.place, Place::Box(_))) { let id = self.id(); self.paras.insert(0, Arc::new(Para { id, ..Default::default() })); }
    }

    /// Forget pictures nothing shows any more (when saving: undo may still need them before).
    pub fn used_media(&self) -> BTreeMap<Id, Arc<Media>> {
        let mut used: std::collections::BTreeSet<Id> = self.items.iter().filter_map(|i| if let Kind::Image { media, .. } = i.kind { Some(media) } else { None }).collect();
        for p in &self.paras { used.extend(p.spans.iter().filter_map(|s| s.fmt.obj.map(|o| o.media))); }
        self.media.iter().filter(|(k, _)| used.contains(k)).map(|(k, v)| (*k, v.clone())).collect()
    }

    /// The number of each numbered paragraph, by paragraph index.
    pub fn numbers(&self) -> Vec<u32> {
        let mut out = vec![0; self.paras.len()];
        let mut n = [0u32; 9];
        let mut place = Place::Body;
        for (i, p) in self.paras.iter().enumerate() {
            if p.place != place { n = [0; 9]; place = p.place; }
            let Some(l) = p.list else { n = [0; 9]; continue };
            let lv = l.level.min(8) as usize;
            for x in &mut n[lv + 1..] { *x = 0; }
            if l.kind == ListKind::Number { n[lv] = l.start.unwrap_or(n[lv] + 1); out[i] = n[lv]; } else { n[lv] = 0; }
        }
        out
    }
}

/// "3.", "c.", "iii." for the levels in turn, as Word does it.
pub fn number_label(n: u32, level: u8) -> String {
    match level % 3 {
        0 => format!("{n}."),
        1 => { let (mut n, mut s) = (n.max(1), String::new()); while n > 0 { n -= 1; s.insert(0, (b'a' + (n % 26) as u8) as char); n /= 26; } s + "." }
        _ => {
            let (mut n, mut s) = (n.clamp(1, 3999), String::new());
            for (v, r) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] { while n >= v { s += r; n -= v; } }
            s + "."
        }
    }
}
pub const BULLETS: [&str; 3] = ["•", "◦", "▪"];
