use std::collections::BTreeMap;
use std::fmt::Write;

use crate::file::Zip;
use crate::model::*;

/// Ink as a picture with a see-through background, at its place on a page.
pub struct Picture { pub page: usize, pub rect: [f32; 4], pub png: Vec<u8> }

/// What only the layout knows.
#[derive(Default)]
pub struct Export {
    pub pages: usize,
    /// The first body paragraph that starts on each page.
    pub page_para: Vec<Option<usize>>,
    pub ink: Vec<Picture>,
}

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape""#;
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() { match c { '&' => o.push_str("&amp;"), '<' => o.push_str("&lt;"), '>' => o.push_str("&gt;"), '"' => o.push_str("&quot;"), c if (c as u32) < 32 && c != '\t' => {} '\u{FFFE}' | '\u{FFFF}' => {} c => o.push(c) } }
    o
}
fn hex(c: Rgb) -> String { format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]) }
fn tw(v: f32) -> i32 { (v * 20.0).round() as i32 }
fn emu(v: f32) -> i64 { (v * 12700.0).round() as i64 }

struct Writer<'a> {
    d: &'a Doc,
    x: String,
    rels: Vec<(String, String, bool)>,
    /// Lists with numbers: (level, first number) of each new start.
    nums: Vec<(u8, u32)>,
    media: BTreeMap<Id, String>,
    files: Vec<(String, Vec<u8>)>,
    shapes: u32,
}

pub fn write(d: &Doc, e: &Export) -> Result<Vec<u8>, String> {
    let empty = Para { break_before: true, ..Default::default() };
    let mut w = Writer { d, x: String::new(), rels: Vec::new(), nums: Vec::new(), media: BTreeMap::new(), files: Vec::new(), shapes: 0 };
    for (t, f) in [("styles", "styles.xml"), ("numbering", "numbering.xml"), ("settings", "settings.xml")] { w.rels.push((format!("{REL}/{t}"), f.into(), false)); }
    // what floats on a page hangs on a paragraph of that page
    let mut floats: BTreeMap<usize, Vec<(usize, Result<&Item, &Picture>)>> = BTreeMap::new();
    let mut extra: BTreeMap<usize, Vec<Result<&Item, &Picture>>> = BTreeMap::new();
    let all = d.items.iter().filter(|i| !matches!(i.kind, Kind::Stroke(_))).map(|i| (i.page as usize, Ok(&**i))).chain(e.ink.iter().map(|p| (p.page, Err(p))));
    let text_pages = e.page_para.iter().rposition(Option::is_some).map_or(1, |p| p + 1);
    for (page, f) in all {
        if page >= text_pages { extra.entry(page).or_default().push(f); continue; }
        let para = e.page_para[..=page.min(e.page_para.len().saturating_sub(1))].iter().rev().flatten().next().copied().unwrap_or(0);
        floats.entry(para).or_default().push((page, f));
    }
    let numbers = d.numbers();
    let n = d.paras.iter().take_while(|p| !matches!(p.place, Place::Box(_))).count();
    let mut i = 0;
    let mut num = [0u32; 9];
    let mut auto = [0u32; 9];
    while i < n {
        let p = &d.paras[i];
        if let Place::Cell { table, .. } = p.place {
            let end = (i..n).find(|j| !matches!(d.paras[*j].place, Place::Cell { table: t, .. } if t == table)).unwrap_or(n);
            // a paragraph in a table can carry floating pictures too, but Word moves them with the cell: use the next one
            let over: Vec<_> = (i..end).filter_map(|j| floats.remove(&j)).flatten().collect();
            if !over.is_empty() { floats.entry(end).or_default().extend(over); }
            w.table(table, i, end, &numbers);
            i = end;
            continue;
        }
        w.list_number(p, numbers[i], &mut num, &mut auto);
        let f = floats.remove(&i).unwrap_or_default();
        w.para(p, num, &f.iter().map(|f| f.1).collect::<Vec<_>>());
        i += 1;
    }
    for page in text_pages..e.pages.max(text_pages) {
        w.para(&empty, num, &extra.remove(&page).unwrap_or_default());
    }
    w.finish()
}

impl<'a> Writer<'a> {
    /// A list that starts anew gets a number definition of its own.
    fn list_number(&mut self, p: &Para, shown: u32, num: &mut [u32; 9], auto: &mut [u32; 9]) {
        let Some(l) = p.list.filter(|l| l.kind == ListKind::Number) else { if p.list.is_none() { *num = [0; 9]; } return };
        let lv = l.level.min(8) as usize;
        for x in &mut num[lv + 1..] { *x = 0; }
        if num[lv] == 0 || shown != auto[lv] + 1 { self.nums.push((lv as u8, shown)); num[lv] = self.nums.len() as u32 + 1; }
        auto[lv] = shown;
    }

    fn rel(&mut self, kind: &str, target: &str, outside: bool) -> usize {
        let k = format!("{REL}/{kind}");
        match self.rels.iter().position(|r| r.0 == k && r.1 == target) { Some(i) => i + 1, None => { self.rels.push((k, target.into(), outside)); self.rels.len() } }
    }

    fn para(&mut self, p: &'a Para, num: [u32; 9], floats: &[Result<&'a Item, &Picture>]) {
        self.x.push_str("<w:p><w:pPr>");
        if p.style != Style::Normal { let _ = write!(self.x, "<w:pStyle w:val=\"{}\"/>", super::NAMES.iter().find(|n| n.0 == p.style).unwrap().1); }
        if p.break_before { self.x.push_str("<w:pageBreakBefore/>"); }
        let mut indent = p.indent;
        if let Some(l) = p.list {
            match l.kind {
                ListKind::Bullet | ListKind::Number => { let id = if l.kind == ListKind::Bullet { 1 } else { num[l.level.min(8) as usize].max(1) }; let _ = write!(self.x, "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{id}\"/></w:numPr>", l.level.min(8)); }
                ListKind::Check => indent += 18.0 * (l.level as f32 + 1.0),
            }
        }
        if p.before.is_some() || p.after.is_some() || p.line.is_some() {
            self.x.push_str("<w:spacing");
            if let Some(v) = p.before { let _ = write!(self.x, " w:before=\"{}\"", tw(v)); }
            if let Some(v) = p.after { let _ = write!(self.x, " w:after=\"{}\"", tw(v)); }
            if let Some(v) = p.line { let _ = write!(self.x, " w:line=\"{}\" w:lineRule=\"auto\"", (v * 240.0).round()); }
            self.x.push_str("/>");
        }
        let first = if matches!(p.list, Some(List { kind: ListKind::Check, .. })) { -18.0 } else { p.first };
        if p.style == Style::Quote && (indent != 0.0 || first != 0.0) { indent += 18.0; }
        if indent != 0.0 || first != 0.0 { let _ = write!(self.x, "<w:ind w:left=\"{}\" w:{}=\"{}\"/>", tw(indent), if first < 0.0 { "hanging" } else { "firstLine" }, tw(first.abs())); }
        if p.align != Align::Left { let _ = write!(self.x, "<w:jc w:val=\"{}\"/>", match p.align { Align::Center => "center", Align::Right => "right", _ => "both" }); }
        if p.text.is_empty() && p.base != Fmt::default() { self.run_props(&p.base); }
        self.x.push_str("</w:pPr>");
        for f in floats { self.float(*f); }
        if let Some(List { kind: ListKind::Check, checked, .. }) = p.list { let _ = write!(self.x, "<w:r><w:rPr><w:rFonts w:ascii=\"Segoe UI Symbol\" w:hAnsi=\"Segoe UI Symbol\"/></w:rPr><w:t>{}</w:t></w:r><w:r><w:tab/></w:r>", if checked { "☑" } else { "☐" }); }
        for (r, f) in p.runs() {
            if let Some(o) = f.obj {
                if let Some(name) = self.media_file(o.media) {
                    let id = self.rel("image", &name, false);
                    self.x.push_str("<w:r><w:drawing>");
                    let _ = write!(self.x, "<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{}\" cy=\"{}\"/>", emu(o.w), emu(o.h));
                    self.pic(id, o.w, o.h, "Picture");
                    self.x.push_str("</wp:inline></w:drawing></w:r>");
                }
                continue;
            }
            let link = f.link.as_deref().map(|l| self.rel("hyperlink", l, true));
            if let Some(l) = link { let _ = write!(self.x, "<w:hyperlink r:id=\"rId{l}\">"); }
            self.x.push_str("<w:r>");
            self.run_props(f);
            for (i, line) in p.text[r].split('\u{2028}').enumerate() {
                if i > 0 { self.x.push_str("<w:br/>"); }
                for (j, t) in line.split('\t').enumerate() {
                    if j > 0 { self.x.push_str("<w:tab/>"); }
                    if !t.is_empty() { let _ = write!(self.x, "<w:t xml:space=\"preserve\">{}</w:t>", esc(t)); }
                }
            }
            self.x.push_str("</w:r>");
            if link.is_some() { self.x.push_str("</w:hyperlink>"); }
        }
        self.x.push_str("</w:p>");
    }

    fn run_props(&mut self, f: &Fmt) {
        let x = &mut self.x;
        x.push_str("<w:rPr>");
        if let Some(n) = &f.font { let n = esc(n); let _ = write!(x, "<w:rFonts w:ascii=\"{n}\" w:hAnsi=\"{n}\" w:cs=\"{n}\"/>"); }
        if let Some(b) = f.bold { let _ = write!(x, "<w:b w:val=\"{}\"/>", b as u8); }
        if let Some(b) = f.italic { let _ = write!(x, "<w:i w:val=\"{}\"/>", b as u8); }
        if f.strike { x.push_str("<w:strike/>"); }
        if let Some(c) = f.color { let _ = write!(x, "<w:color w:val=\"{}\"/>", hex(c)); }
        if let Some(s) = f.size { let _ = write!(x, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", (s * 2.0).round()); }
        if f.underline { x.push_str("<w:u w:val=\"single\"/>"); }
        if let Some(c) = f.mark { let _ = write!(x, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c)); }
        if f.script != 0 { let _ = write!(x, "<w:vertAlign w:val=\"{}\"/>", if f.script > 0 { "superscript" } else { "subscript" }); }
        x.push_str("</w:rPr>");
    }

    fn table(&mut self, id: Id, from: usize, to: usize, numbers: &[u32]) {
        let t = &self.d.tables[&id];
        let width = self.d.page.w - self.d.page.left - self.d.page.right;
        let line = if t.border { "single" } else { "none" };
        let _ = write!(self.x, "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblBorders>", tw(width));
        for s in ["top", "left", "bottom", "right", "insideH", "insideV"] { let _ = write!(self.x, "<w:{s} w:val=\"{line}\" w:sz=\"4\" w:space=\"0\" w:color=\"B8B8BE\"/>"); }
        self.x.push_str("</w:tblBorders><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:top w:w=\"60\" w:type=\"dxa\"/><w:left w:w=\"120\" w:type=\"dxa\"/><w:bottom w:w=\"60\" w:type=\"dxa\"/><w:right w:w=\"120\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>");
        for c in &t.cols { let _ = write!(self.x, "<w:gridCol w:w=\"{}\"/>", tw(c * width)); }
        self.x.push_str("</w:tblGrid>");
        let d = self.d;
        for r in 0..t.rows {
            self.x.push_str("<w:tr>");
            if r == 0 && t.header { self.x.push_str("<w:trPr><w:tblHeader/></w:trPr>"); }
            for (c, share) in t.cols.iter().enumerate() {
                let _ = write!(self.x, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", tw(share * width));
                if r == 0 && t.header { self.x.push_str("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EEF1F6\"/>"); }
                self.x.push_str("</w:tcPr>");
                let (mut num, mut auto) = ([0; 9], [0; 9]);
                for i in from..to {
                    let p: &'a Para = &d.paras[i];
                    if p.place != (Place::Cell { table: id, row: r, col: c as u16 }) { continue; }
                    self.list_number(p, numbers[i], &mut num, &mut auto);
                    self.para(p, num, &[]);
                }
                self.x.push_str("</w:tc>");
            }
            self.x.push_str("</w:tr>");
        }
        self.x.push_str("</w:tbl>");
    }

    fn float(&mut self, f: Result<&'a Item, &Picture>) {
        let rect = match f { Ok(Item { kind: Kind::Image { rect, .. } | Kind::Text { rect, .. }, .. }) => *rect, Err(p) => p.rect, _ => return };
        let behind = 0;
        self.shapes += 1;
        let z = self.shapes;
        let open = |x: &mut String| { let _ = write!(x, "<w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{z}\" behindDoc=\"{behind}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{}</wp:posOffset></wp:positionV><wp:extent cx=\"{}\" cy=\"{}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/>", emu(rect[0]), emu(rect[1]), emu(rect[2]), emu(rect[3])); };
        let name = match f {
            Ok(Item { kind: Kind::Image { media, .. }, .. }) => self.media_file(*media),
            Err(p) => { let n = format!("media/ink{z}.png"); self.files.push((n.clone(), p.png.clone())); Some(n) }
            Ok(Item { kind: Kind::Text { fill, .. }, id, .. }) => {
                self.x.push_str("<w:r><mc:AlternateContent><mc:Choice Requires=\"wps\">");
                open(&mut self.x);
                let _ = write!(self.x, "<wp:docPr id=\"{0}\" name=\"Text box {0}\"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\"><wps:wsp><wps:cNvSpPr txBox=\"1\"/><wps:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{1}\" cy=\"{2}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>", 1000 + z, emu(rect[2]), emu(rect[3]));
                match fill { Some(c) => { let _ = write!(self.x, "<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", hex(*c)); } None => self.x.push_str("<a:noFill/>") }
                self.x.push_str("<a:ln><a:noFill/></a:ln></wps:spPr><wps:txbx><w:txbxContent>");
                let d = self.d;
                for p in &d.paras { if p.place == Place::Box(*id) { self.para(p, [1; 9], &[]); } }
                let _ = write!(self.x, "</w:txbxContent></wps:txbx><wps:bodyPr wrap=\"square\" lIns=\"{0}\" tIns=\"{0}\" rIns=\"{0}\" bIns=\"{0}\"><a:spAutoFit/></wps:bodyPr></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice></mc:AlternateContent></w:r>", emu(BOX_PAD));
                return;
            }
            _ => None,
        };
        let Some(name) = name else { return };
        let id = self.rel("image", &name, false);
        self.x.push_str("<w:r>");
        open(&mut self.x);
        self.pic(id, rect[2], rect[3], if f.is_err() { "Ink" } else { "Picture" });
        self.x.push_str("</wp:anchor></w:drawing></w:r>");
    }

    fn pic(&mut self, rel: usize, w: f32, h: f32, name: &str) {
        self.shapes += 1;
        let _ = write!(self.x, "<wp:docPr id=\"{0}\" name=\"{name} {0}\"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{0}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"rId{rel}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{1}\" cy=\"{2}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>", self.shapes, emu(w), emu(h));
    }

    fn media_file(&mut self, id: Id) -> Option<String> {
        if let Some(n) = self.media.get(&id) { return Some(n.clone()); }
        let m = self.d.media.get(&id)?;
        let n = format!("media/image{}.{}", self.media.len() + 1, m.ext);
        self.files.push((n.clone(), m.bytes.clone()));
        self.media.insert(id, n.clone());
        Some(n)
    }

    fn styles(&self) -> String {
        let mut x = format!("{HEAD}<w:styles {NS}>");
        let n = self.d.style(Style::Normal);
        let props = |x: &mut String, s: &StyleDef| {
            let f = esc(&s.font);
            let _ = write!(x, "<w:pPr>{}<w:spacing w:before=\"{}\" w:after=\"{}\" w:line=\"{}\" w:lineRule=\"auto\"/>", if s.bold && s.size > 12.0 { "<w:keepNext/>" } else { "" }, tw(s.before), tw(s.after), (s.line * 240.0).round());
            x.push_str("</w:pPr>");
            let _ = write!(x, "<w:rPr><w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/><w:b w:val=\"{}\"/><w:i w:val=\"{}\"/>", s.bold as u8, s.italic as u8);
            if let Some(c) = s.color { let _ = write!(x, "<w:color w:val=\"{}\"/>", hex(c)); }
            let _ = write!(x, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/></w:rPr>", (s.size * 2.0).round());
        };
        let f = esc(&n.font);
        let _ = write!(x, "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\" w:eastAsia=\"{f}\"/><w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults>", (n.size * 2.0).round());
        for (s, id, name) in super::NAMES {
            let _ = write!(x, "<w:style w:type=\"paragraph\"{} w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>{}<w:qFormat/>", if s == Style::Normal { " w:default=\"1\"" } else { "" }, if s == Style::Normal { "" } else { "<w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>" });
            let mut p = String::new();
            props(&mut p, &self.d.style(s));
            if s == Style::Quote { p = p.replacen("<w:spacing", "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"B8B8BE\"/></w:pBdr><w:spacing", 1).replacen("</w:pPr>", "<w:ind w:left=\"360\"/></w:pPr>", 1); }
            if let Some(l) = s.outline().filter(|_| s != Style::Title) { p = p.replacen("</w:pPr>", &format!("<w:outlineLvl w:val=\"{}\"/></w:pPr>", l - 1), 1); }
            x += &p;
            x.push_str("</w:style>");
        }
        x + "</w:styles>"
    }

    fn numbering(&self) -> String {
        let mut x = format!("{HEAD}<w:numbering {NS}>");
        for a in 0..2 {
            let _ = write!(x, "<w:abstractNum w:abstractNumId=\"{a}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
            for l in 0..9 {
                let (fmt, text) = if a == 0 { ("bullet", BULLETS[l % 3].to_string()) } else { (["decimal", "lowerLetter", "lowerRoman"][l % 3], format!("%{}.", l + 1)) };
                let _ = write!(x, "<w:lvl w:ilvl=\"{l}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>", 360 * (l + 1));
            }
            x.push_str("</w:abstractNum>");
        }
        x.push_str("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
        for (i, (l, n)) in self.nums.iter().enumerate() { let _ = write!(x, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"{l}\"><w:startOverride w:val=\"{n}\"/></w:lvlOverride></w:num>", i + 2); }
        x + "</w:numbering>"
    }

    fn finish(mut self) -> Result<Vec<u8>, String> {
        let p = &self.d.page;
        let mut sect = String::from("<w:sectPr>");
        let mut parts: Vec<(&str, String)> = Vec::new();
        let field = "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>";
        if !p.header.is_empty() { parts.push(("header", format!("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", esc(&p.header)))); }
        if !p.footer.is_empty() || p.numbers {
            let text = if p.footer.is_empty() { String::new() } else { format!("<w:r><w:t xml:space=\"preserve\">{}</w:t></w:r>{}", esc(&p.footer), if p.numbers { "<w:r><w:tab/></w:r>" } else { "" }) };
            parts.push(("footer", format!("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>{text}{}</w:p>", if p.numbers { field } else { "" })));
        }
        let mut types = String::new();
        let mut z = Zip::new();
        for (kind, _) in &parts {
            let id = self.rel(kind, &format!("{kind}1.xml"), false);
            let _ = write!(sect, "<w:{kind}Reference w:type=\"default\" r:id=\"rId{id}\"/>");
            let _ = write!(types, "<Override PartName=\"/word/{kind}1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml\"/>");
        }
        let p = &self.d.page;
        let _ = write!(sect, "<w:pgSz w:w=\"{}\" w:h=\"{}\"{}/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"500\" w:footer=\"500\" w:gutter=\"0\"/></w:sectPr>", tw(p.w), tw(p.h), if p.w > p.h { " w:orient=\"landscape\"" } else { "" }, tw(p.top), tw(p.right), tw(p.bottom), tw(p.left));
        let images: String = ["png", "jpg", "jpeg", "gif", "bmp", "tif", "tiff", "webp"].iter().map(|e| format!("<Default Extension=\"{e}\" ContentType=\"image/{}\"/>", match *e { "jpg" => "jpeg", "tif" => "tiff", e => e })).collect();
        let main = "application/vnd.openxmlformats-officedocument.wordprocessingml";
        z.add("[Content_Types].xml", format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>{images}<Override PartName=\"/word/document.xml\" ContentType=\"{main}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{main}.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"{main}.numbering+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"{main}.settings+xml\"/>{types}</Types>").as_bytes(), true)?;
        z.add("_rels/.rels", format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"word/document.xml\"/></Relationships>").as_bytes(), true)?;
        z.add("word/document.xml", format!("{HEAD}<w:document {NS}><w:body>{}{sect}</w:body></w:document>", self.x).as_bytes(), true)?;
        z.add("word/styles.xml", self.styles().as_bytes(), true)?;
        z.add("word/numbering.xml", self.numbering().as_bytes(), true)?;
        z.add("word/settings.xml", format!("{HEAD}<w:settings {NS}><w:defaultTabStop w:val=\"720\"/><w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>").as_bytes(), true)?;
        for (kind, x) in &parts { let tag = if *kind == "header" { "hdr" } else { "ftr" }; z.add(&format!("word/{kind}1.xml"), format!("{HEAD}<w:{tag} {NS}>{x}</w:{tag}>").as_bytes(), true)?; }
        let rels: String = self.rels.iter().enumerate().map(|(i, r)| format!("<Relationship Id=\"rId{}\" Type=\"{}\" Target=\"{}\"{}/>", i + 1, r.0, esc(&r.1), if r.2 { " TargetMode=\"External\"" } else { "" })).collect();
        z.add("word/_rels/document.xml.rels", format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{rels}</Relationships>").as_bytes(), true)?;
        for (n, b) in &self.files { z.add(&format!("word/{n}"), b, false)?; }
        z.finish()
    }
}
