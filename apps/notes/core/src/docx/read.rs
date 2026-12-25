use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use roxmltree::{Document, Node};

use crate::file::Unzip;
use crate::model::*;

type N<'a> = Node<'a, 'a>;

fn kid<'a>(n: N<'a>, name: &str) -> Option<N<'a>> { n.children().find(|c| c.tag_name().name() == name) }
fn kids<'a>(n: N<'a>, name: &'static str) -> impl Iterator<Item = N<'a>> { n.children().filter(move |c| c.tag_name().name() == name) }
fn deep<'a>(n: N<'a>, name: &'static str) -> Option<N<'a>> { n.descendants().find(|c| c.tag_name().name() == name) }
/// An attribute whatever its namespace prefix.
fn att<'a>(n: N<'a>, name: &str) -> Option<&'a str> { n.attributes().find(|a| a.name() == name).map(|a| a.value()) }
fn val<'a>(n: N<'a>, name: &str) -> Option<&'a str> { kid(n, name).and_then(|c| att(c, "val")) }
fn num(n: N, name: &str) -> Option<f32> { att(n, name)?.parse().ok() }
/// <w:b/> is on, <w:b w:val="0"/> is off.
fn flag(n: N, name: &str) -> Option<bool> { kid(n, name).map(|c| !matches!(att(c, "val"), Some("0" | "false" | "off" | "none"))) }
fn rgb(s: &str) -> Option<Rgb> { let v = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6)?; Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]) }

/// Character settings as they add up: defaults, styles, the run itself.
#[derive(Clone, Default, Debug)]
struct Run { font: Option<String>, size: Option<f32>, bold: Option<bool>, italic: Option<bool>, underline: Option<bool>, strike: Option<bool>, color: Option<Option<Rgb>>, mark: Option<Option<Rgb>>, script: Option<i8>, hidden: Option<bool> }

/// Paragraph settings, the same way.
#[derive(Clone, Default, Debug)]
struct Par { align: Option<Align>, before: Option<f32>, after: Option<f32>, line: Option<(f32, bool)>, left: Option<f32>, first: Option<f32>, list: Option<(u32, u8)>, brk: Option<bool>, tight: Option<bool> }

macro_rules! over { ($a:ident, $b:ident, $($f:ident),*) => { $(if $b.$f.is_some() { $a.$f = $b.$f.clone(); })* } }
impl Run { fn add(&mut self, o: &Run) { over!(self, o, font, size, bold, italic, underline, strike, color, mark, script, hidden); } }
impl Par { fn add(&mut self, o: &Par) { over!(self, o, align, before, after, line, left, first, brk, tight); if let Some((n, l)) = o.list { self.list = Some((if n == u32::MAX { self.list.map_or(0, |x| x.0) } else { n }, l)); } } }

struct StyleRec { name: String, based: Option<String>, run: Run, par: Par, /** Lines around paragraphs, or the colours of a table. */ deco: bool }

#[derive(Default)]
struct Level { kind: Option<ListKind>, start: u32 }

struct Reader<'a> {
    zip: Unzip<'a>,
    rels: HashMap<String, (String, bool)>,
    theme: [String; 2],
    styles: HashMap<String, StyleRec>,
    default_style: String,
    base: (Run, Par),
    nums: HashMap<u32, (u32, HashMap<u8, u32>)>,
    levels: HashMap<u32, Vec<Level>>,
    /// Next number for each list (by its definition) and level.
    count: HashMap<u32, [u32; 9]>,
    /// Lists that have started anew already.
    begun: BTreeSet<(u32, u8)>,
    d: Doc,
    out: Vec<Para>,
    boxes: Vec<Para>,
    /// The number that Word shows, by index in `out`.
    want: BTreeMap<usize, u32>,
    pics: HashMap<String, Id>,
    lost: BTreeSet<&'static str>,
    break_next: bool,
    /// Inside a field: Some(true) while its code runs (not shown).
    field: Vec<bool>,
}

/// The document, and what of it can't be shown or kept.
pub fn read(bytes: &[u8]) -> Result<(Doc, Vec<&'static str>), String> {
    let mut zip = Unzip::new(bytes)?;
    let main = zip.get("word/document.xml").map_err(|_| "This isn't a Word document (.docx). Old .doc files have to be saved as .docx in Word first.".to_string())?;
    let mut get = |n: &str| zip.get(n).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
    let (rels, styles, numbering, theme) = (get("word/_rels/document.xml.rels"), get("word/styles.xml"), get("word/numbering.xml"), get("word/theme/theme1.xml"));
    let mut r = Reader { zip, rels: HashMap::new(), theme: ["Calibri".into(), "Calibri".into()], styles: HashMap::new(), default_style: String::new(), base: Default::default(), nums: HashMap::new(), levels: HashMap::new(), count: HashMap::new(), begun: BTreeSet::new(),
        d: Doc { min_pages: 1, next: 1, ..Default::default() }, out: Vec::new(), boxes: Vec::new(), want: BTreeMap::new(), pics: HashMap::new(), lost: BTreeSet::new(), break_next: false, field: Vec::new() };
    if let Ok(x) = Document::parse(&rels) { r.rels = rel_map(&x); }
    if let Ok(x) = Document::parse(&theme) { for (i, n) in ["majorFont", "minorFont"].into_iter().enumerate() { if let Some(f) = deep(x.root(), n).and_then(|f| kid(f, "latin")).and_then(|l| att(l, "typeface")).filter(|f| !f.is_empty()) { r.theme[i] = f.into(); } } }
    if let Ok(x) = Document::parse(&styles) { r.read_styles(x.root_element()); }
    if let Ok(x) = Document::parse(&numbering) { r.read_numbering(x.root_element()); }
    let main = String::from_utf8(main).map_err(|_| "This Word document is damaged.")?;
    let x = Document::parse(&main).map_err(|e| format!("This Word document is damaged: {e}"))?;
    let body = deep(x.root(), "body").ok_or("This Word document is damaged.")?;
    r.blocks(body, Place::Body, 0);
    if let Some(s) = body.children().filter(|c| c.is_element()).last().filter(|c| c.tag_name().name() == "sectPr") { r.section(s); }
    if body.descendants().filter(|n| n.tag_name().name() == "sectPr").count() > 1 { r.lost.insert("sections with their own page layout"); }
    Ok(r.finish())
}

fn rel_map(x: &Document) -> HashMap<String, (String, bool)> {
    x.root_element().children().filter_map(|c| Some((att(c, "Id")?.to_string(), (att(c, "Target")?.to_string(), att(c, "TargetMode") == Some("External"))))).collect()
}

impl Reader<'_> {
    fn run_props(&self, n: N) -> Run {
        let font = kid(n, "rFonts").and_then(|f| match att(f, "asciiTheme").or(att(f, "hAnsiTheme")) {
            Some(t) => Some(self.theme[!t.starts_with("major") as usize].clone()),
            None => att(f, "ascii").or(att(f, "hAnsi")).map(str::to_string),
        });
        Run {
            font,
            size: val(n, "sz").and_then(|v| v.parse::<f32>().ok()).map(|v| (v / 2.0).clamp(1.0, 400.0)),
            bold: flag(n, "b"), italic: flag(n, "i"), underline: flag(n, "u"),
            strike: flag(n, "strike").or(flag(n, "dstrike")),
            color: val(n, "color").map(rgb),
            mark: val(n, "highlight").map(highlight).or_else(|| kid(n, "shd").map(|s| att(s, "fill").and_then(rgb))),
            script: val(n, "vertAlign").map(|v| match v { "superscript" => 1, "subscript" => -1, _ => 0 }),
            hidden: flag(n, "vanish"),
        }
    }

    fn par_props(&self, n: N) -> Par {
        let mut p = Par { align: val(n, "jc").map(|v| match v { "center" => Align::Center, "right" | "end" => Align::Right, "both" | "distribute" => Align::Justify, _ => Align::Left }), brk: flag(n, "pageBreakBefore"), tight: flag(n, "contextualSpacing"), ..Default::default() };
        if let Some(s) = kid(n, "spacing") {
            p.before = num(s, "before").map(|v| v / 20.0);
            p.after = num(s, "after").map(|v| v / 20.0);
            p.line = num(s, "line").map(|v| match att(s, "lineRule") { Some("exact" | "atLeast") => (v / 20.0, true), _ => (v / 240.0, false) });
        }
        if let Some(i) = kid(n, "ind") {
            p.left = num(i, "left").or(num(i, "start")).map(|v| v / 20.0);
            p.first = num(i, "firstLine").map(|v| v / 20.0).or(num(i, "hanging").map(|v| -v / 20.0));
        }
        if let Some(l) = kid(n, "numPr") { p.list = Some((val(l, "numId").and_then(|v| v.parse().ok()).unwrap_or(u32::MAX), val(l, "ilvl").and_then(|v| v.parse().ok()).unwrap_or(0).min(8))); }
        p
    }

    fn read_styles(&mut self, root: N) {
        if let Some(d) = kid(root, "docDefaults") {
            if let Some(r) = deep(d, "rPr") { self.base.0 = self.run_props(r); }
            if let Some(p) = deep(d, "pPr") { self.base.1 = self.par_props(p); }
        }
        for s in kids(root, "style") {
            let Some(id) = att(s, "styleId") else { continue };
            if att(s, "type") == Some("paragraph") && att(s, "default") == Some("1") { self.default_style = id.into(); }
            let rec = StyleRec { name: val(s, "name").unwrap_or(id).to_lowercase(), based: val(s, "basedOn").map(str::to_string), run: kid(s, "rPr").map(|r| self.run_props(r)).unwrap_or_default(), par: kid(s, "pPr").map(|p| self.par_props(p)).unwrap_or_default(),
                deco: kid(s, "tblStylePr").is_some() || kid(s, "pPr").is_some_and(|p| kid(p, "pBdr").is_some()) };
            self.styles.insert(id.into(), rec);
        }
        for (st, _, name) in super::NAMES {
            if let Some(id) = self.styles.iter().find(|(_, s)| s.name == name.to_lowercase()).map(|(k, _)| k.clone()) { let def = self.def(&id); self.d.styles.insert(st, def); }
        }
        if !self.d.styles.contains_key(&Style::Normal) { let def = self.def(""); self.d.styles.insert(Style::Normal, def); }
    }

    /// The style and those it builds on, the most basic one first.
    fn chain(&self, id: &str) -> Vec<&StyleRec> {
        let mut v = Vec::new();
        let mut at = self.styles.get(id);
        while let Some(s) = at { if v.len() > 20 { break; } v.push(s); at = s.based.as_deref().and_then(|b| self.styles.get(b)); }
        v.reverse();
        v
    }

    fn resolved(&self, id: &str) -> (Run, Par) {
        let (mut r, mut p) = self.base.clone();
        for s in self.chain(id) { r.add(&s.run); p.add(&s.par); }
        (r, p)
    }

    fn def(&self, id: &str) -> StyleDef {
        let (r, p) = self.resolved(id);
        let size = r.size.unwrap_or(10.0);
        StyleDef { font: r.font.unwrap_or_else(|| "Times New Roman".into()).into(), size, bold: r.bold.unwrap_or(false), italic: r.italic.unwrap_or(false), color: r.color.flatten(),
            before: p.before.unwrap_or(0.0), after: p.after.unwrap_or(0.0), line: line(p.line, size) }
    }

    fn read_numbering(&mut self, root: N) {
        for a in kids(root, "abstractNum") {
            let Some(id) = att(a, "abstractNumId").and_then(|v| v.parse().ok()) else { continue };
            let mut v: Vec<Level> = (0..9).map(|_| Level { kind: Some(ListKind::Bullet), start: 1 }).collect();
            for l in kids(a, "lvl") {
                let Some(i) = att(l, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9) else { continue };
                v[i] = Level { kind: match val(l, "numFmt") { Some("bullet") => Some(ListKind::Bullet), Some("none") => None, _ => Some(ListKind::Number) }, start: val(l, "start").and_then(|v| v.parse().ok()).unwrap_or(1) };
            }
            self.levels.insert(id, v);
        }
        for n in kids(root, "num") {
            let (Some(id), Some(a)) = (att(n, "numId").and_then(|v| v.parse().ok()), val(n, "abstractNumId").and_then(|v| v.parse().ok())) else { continue };
            let over = kids(n, "lvlOverride").filter_map(|o| Some((att(o, "ilvl")?.parse().ok()?, val(o, "startOverride")?.parse().ok()?))).collect();
            self.nums.insert(id, (a, over));
        }
    }

    // -------------------------------------------------------------------------------------------- content

    fn blocks(&mut self, n: N, place: Place, depth: u32) {
        // files made to break readers nest without end
        if depth > 60 { return; }
        for c in n.children() {
            match c.tag_name().name() {
                "p" => self.paragraph(c, place, depth),
                "tbl" => if place == Place::Body { self.table(c, depth) } else {
                    self.lost.insert("tables inside tables (their text is kept)");
                    for cell in c.descendants().filter(|x| x.tag_name().name() == "tc" && x.ancestors().find(|a| a.tag_name().name() == "tbl") == Some(c)) { self.blocks(cell, place, depth + 1); }
                },
                "sdt" => if let Some(x) = kid(c, "sdtContent") { self.blocks(x, place, depth + 1) },
                "ins" | "customXml" | "smartTag" => { if c.tag_name().name() == "ins" { self.lost.insert("the list of tracked changes"); } self.blocks(c, place, depth + 1) }
                "AlternateContent" => if let Some(x) = kid(c, "Choice") { self.blocks(x, place, depth + 1) },
                _ => {}
            }
        }
    }

    fn sink(&mut self, place: Place) -> &mut Vec<Para> { if matches!(place, Place::Box(_)) { &mut self.boxes } else { &mut self.out } }

    fn paragraph(&mut self, n: N, place: Place, depth: u32) {
        let direct = kid(n, "pPr");
        let id = direct.and_then(|p| val(p, "pStyle")).filter(|s| self.styles.contains_key(*s)).unwrap_or(&self.default_style).to_string();
        let (run, mut par) = self.resolved(&id);
        if let Some(p) = direct { let own = self.par_props(p); par.add(&own); }
        if direct.is_some_and(|p| kid(p, "pBdr").is_some()) || self.chain(&id).iter().any(|s| s.deco && s.name != "quote") { self.lost.insert("lines around paragraphs"); }
        // the nearest style we have ourselves; what the document's own styles add becomes direct formatting
        let style = self.chain(&id).iter().rev().find_map(|s| super::NAMES.iter().find(|x| s.name == x.2.to_lowercase()).map(|x| x.0)).unwrap_or_default();
        let def = self.d.style(style).into_owned();
        let differs = |v: Option<f32>, d: f32| v.filter(|v| (v - d).abs() > 0.05).or(if v.is_none() && d.abs() > 0.05 { Some(0.0) } else { None });
        let size = run.size.unwrap_or(def.size);
        let mut p = Para { id: self.d.id(), style, align: par.align.unwrap_or_default(), before: differs(par.before, def.before), after: differs(par.after, def.after), line: Some(line(par.line, size)).filter(|l| (l - def.line).abs() > 0.02),
            indent: par.left.unwrap_or(0.0).clamp(0.0, 400.0), first: par.first.unwrap_or(0.0).clamp(-200.0, 200.0), break_before: par.brk.unwrap_or(false) || (place == Place::Body && std::mem::take(&mut self.break_next)), place, ..Default::default() };
        if style == Style::Quote { p.indent = (p.indent - 18.0).max(0.0); }
        let mut shown = None;
        if let Some((num, lv)) = par.list.filter(|l| l.0 != 0) && let Some((abs, over)) = self.nums.get(&num) && let Some(l) = self.levels.get(abs) && let Some(kind) = l[lv as usize].kind {
            p.list = Some(List { kind, level: lv, ..Default::default() });
            (p.indent, p.first) = (0.0, 0.0);
            if par.tight == Some(true) { p.before = Some(0.0).filter(|_| def.before != 0.0); p.after = Some(0.0).filter(|_| def.after != 0.0); }
            // lists with the same definition count on, unless one starts anew: at its first paragraph
            let c = self.count.entry(*abs).or_default();
            for x in &mut c[lv as usize + 1..] { *x = 0; }
            let anew = over.get(&lv).copied().filter(|_| self.begun.insert((num, lv)));
            c[lv as usize] = match anew { Some(n) => n.max(1), None if c[lv as usize] == 0 => l[lv as usize].start.max(1), None => c[lv as usize] + 1 };
            if kind == ListKind::Number { shown = Some(c[lv as usize]); }
        }
        p.base = self.fmt(&direct.and_then(|d| kid(d, "rPr")).map(|r| { let mut x = run.clone(); x.add(&self.run_props(r)); x }).unwrap_or(run.clone()), &def);
        self.sink(place).push(p);
        if let (Some(n), Place::Body | Place::Cell { .. }) = (shown, place) { self.want.insert(self.out.len() - 1, n); }
        self.field.clear();
        self.inline(n, place, &run, &def, None, depth);
        if direct.and_then(|p| kid(p, "sectPr")).is_some() { self.break_next = true; }
        // check boxes are characters in Word
        let last = self.sink(place).last_mut().unwrap();
        let mark = last.text.chars().next().filter(|c| matches!(c, '☐' | '☑' | '☒'));
        if let Some(c) = mark && last.list.is_none() {
            let cut = c.len_utf8() + last.text[c.len_utf8()..].starts_with([' ', '\t', '\u{a0}']) as usize * last.text[c.len_utf8()..].chars().next().map_or(0, char::len_utf8);
            last.spans = crate::edit::cut_spans(&last.spans, cut, last.text.len());
            last.text.replace_range(..cut, "");
            last.list = Some(List { kind: ListKind::Check, checked: c != '☐', level: ((last.indent / 18.0).round() as u8).saturating_sub(1).min(8), start: None });
            (last.indent, last.first) = (0.0, 0.0);
        }
    }

    fn fmt(&self, r: &Run, def: &StyleDef) -> Fmt {
        let (b, i) = (r.bold.unwrap_or(false), r.italic.unwrap_or(false));
        Fmt {
            font: r.font.as_deref().filter(|f| **f != *def.font).map(Into::into),
            size: r.size.filter(|s| (s - def.size).abs() > 0.01),
            bold: (b != def.bold).then_some(b), italic: (i != def.italic).then_some(i),
            underline: r.underline.unwrap_or(false), strike: r.strike.unwrap_or(false),
            color: if r.color.flatten() == def.color { None } else { Some(r.color.flatten().unwrap_or([0; 3])) },
            mark: r.mark.flatten(), script: r.script.unwrap_or(0), link: None, obj: None,
        }
    }

    fn inline(&mut self, n: N, place: Place, base: &Run, def: &StyleDef, link: Option<&str>, depth: u32) {
        if depth > 60 { return; }
        for c in n.children() {
            match c.tag_name().name() {
                "r" => self.run(c, place, base, def, link, depth),
                "hyperlink" => {
                    let url = att(c, "id").and_then(|i| self.rels.get(i)).filter(|r| r.1).map(|r| r.0.clone());
                    self.inline(c, place, base, def, url.as_deref().or(link), depth + 1);
                }
                "ins" | "smartTag" | "customXml" | "fldSimple" | "dir" | "bdo" => { if c.tag_name().name() == "ins" { self.lost.insert("the list of tracked changes"); } self.inline(c, place, base, def, link, depth + 1) }
                "del" | "moveFrom" => { self.lost.insert("the list of tracked changes"); }
                "moveTo" => self.inline(c, place, base, def, link, depth + 1),
                "sdt" => if let Some(x) = kid(c, "sdtContent") { self.inline(x, place, base, def, link, depth + 1) },
                "oMath" | "oMathPara" => {
                    self.lost.insert("the layout of formulas (their text is kept)");
                    let t: String = c.descendants().filter(|x| x.tag_name().name() == "t").filter_map(|x| x.text()).collect();
                    let f = Fmt { font: Some("Cambria Math".into()), ..Default::default() };
                    self.sink(place).last_mut().unwrap().push(&t, f);
                }
                "commentRangeStart" => { self.lost.insert("comments"); }
                _ => {}
            }
        }
    }

    fn run(&mut self, n: N, place: Place, base: &Run, def: &StyleDef, link: Option<&str>, depth: u32) {
        let mut r = base.clone();
        if let Some(p) = kid(n, "rPr") {
            if let Some(s) = val(p, "rStyle") { for x in self.chain(s).into_iter().map(|s| s.run.clone()).collect::<Vec<_>>() { r.add(&x); } }
            let own = self.run_props(p);
            r.add(&own);
        }
        if r.hidden == Some(true) { return; }
        let mut f = self.fmt(&r, def);
        f.link = link.map(Into::into);
        for c in n.children() {
            let name = c.tag_name().name();
            if name == "fldChar" { match att(c, "fldCharType") { Some("begin") => self.field.push(true), Some("separate") => if let Some(x) = self.field.last_mut() { *x = false }, _ => { self.field.pop(); } } continue; }
            if self.field.iter().any(|x| *x) { continue; }
            let text = match name {
                "t" => c.text().unwrap_or("").chars().filter(|c| !c.is_control()).collect(),
                "tab" => "\t".to_string(),
                "noBreakHyphen" => "\u{2011}".into(),
                "softHyphen" => "\u{ad}".into(),
                "cr" => "\u{2028}".into(),
                "br" => match att(c, "type") {
                    Some("page") if place == Place::Body => {
                        // the rest of the paragraph starts the next page
                        let last = self.out.last().unwrap();
                        if last.text.is_empty() && last.list.is_none() { self.out.last_mut().unwrap().break_before = true; }
                        else { let mut q = last.like(0); q.id = self.d.id(); q.break_before = true; q.list = None; q.base = last.base.clone(); self.out.push(q); }
                        continue;
                    }
                    Some("page" | "column") => continue,
                    _ => "\u{2028}".into(),
                },
                "sym" => att(c, "char").and_then(|v| u32::from_str_radix(v, 16).ok()).and_then(char::from_u32).map(|c| match c as u32 { 0xF0FE | 0xF052 => '☑', 0xF0A8 | 0xF06F | 0xF0A3 => '☐', 0xF0B7 => '•', 0xF0E0 => '→', _ => c }.to_string()).unwrap_or_default(),
                "footnoteReference" | "endnoteReference" => { self.lost.insert("footnotes"); continue; }
                "commentReference" => { self.lost.insert("comments"); continue; }
                "object" => { self.lost.insert("embedded objects"); self.picture(c, place, depth); continue; }
                "drawing" | "pict" => { self.picture(c, place, depth); continue; }
                "AlternateContent" => { if let Some(x) = kid(c, "Choice").or(kid(c, "Fallback")) { for y in x.children().filter(|y| matches!(y.tag_name().name(), "drawing" | "pict")) { self.picture(y, place, depth); } } continue; }
                _ => continue,
            };
            self.sink(place).last_mut().unwrap().push(&text, f.clone());
        }
    }

    fn picture(&mut self, n: N, place: Place, depth: u32) {
        const EMU: f32 = 12700.0;
        let size = deep(n, "extent").and_then(|e| Some([num(e, "cx")? / EMU, num(e, "cy")? / EMU])).or_else(|| vml_size(n));
        let anchor = kid(n, "anchor");
        // where it floats: from the page or margin, or from its paragraph
        let mut at = [0.0f32; 2];
        let mut by_para = false;
        if let Some(a) = anchor {
            for (k, name) in ["positionH", "positionV"].into_iter().enumerate() {
                let Some(p) = kid(a, name) else { continue };
                let off = kid(p, "posOffset").and_then(|o| o.text()).and_then(|t| t.trim().parse::<f32>().ok()).unwrap_or(0.0) / EMU;
                at[k] = off;
                match att(p, "relativeFrom") { Some("page") => {} Some("paragraph" | "line") => by_para = true, _ => at[k] += if k == 0 { MARGIN_X } else { MARGIN_Y } }
            }
        }
        let float = |r: &mut Self, kind: Kind| { let id = r.d.id(); let para = r.out.last().map_or(0, |p| p.id); r.d.items.push(Arc::new(Item { id, page: u32::MAX, anchor: Some((para, if by_para { 0.0 } else { -1.0 })), kind })); id };
        if let Some(t) = deep(n, "txbxContent") {
            if place != Place::Body { return self.blocks(t, place, depth + 1); }
            let [w, h] = size.unwrap_or([200.0, 60.0]);
            let fill = deep(n, "spPr").and_then(|s| kid(s, "solidFill")).and_then(|f| deep(f, "srgbClr")).and_then(|c| att(c, "val")).and_then(rgb);
            let id = float(self, Kind::Text { rect: [at[0], at[1], w, h], fill });
            let from = self.field.clone();
            self.blocks(t, Place::Box(id), depth + 1);
            self.field = from;
            return;
        }
        let Some(rel) = deep(n, "blip").and_then(|b| att(b, "embed")).or_else(|| deep(n, "imagedata").and_then(|b| att(b, "id"))) else { self.lost.insert("drawings and charts"); return };
        let Some(media) = self.media(rel) else { self.lost.insert("some pictures"); return };
        let [w, h] = size.unwrap_or([200.0, 150.0]).map(|v| v.clamp(1.0, 3000.0));
        if anchor.is_some() && place == Place::Body { float(self, Kind::Image { media, rect: [at[0], at[1], w, h] }); return; }
        self.sink(place).last_mut().unwrap().push(&OBJ.to_string(), Fmt { obj: Some(Obj { media, w, h }), ..Default::default() });
    }

    fn media(&mut self, rel: &str) -> Option<Id> {
        let (target, outside) = self.rels.get(rel)?;
        if *outside { return None; }
        let path = match target.strip_prefix('/') { Some(p) => p.to_string(), None => format!("word/{target}") };
        if let Some(id) = self.pics.get(&path) { return Some(*id); }
        let ext = path.rsplit('.').next()?.to_lowercase();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp") { return None; }
        let bytes = self.zip.get(&path).ok()?;
        let id = self.d.id();
        self.d.media.insert(id, Arc::new(Media { ext, bytes }));
        self.pics.insert(path, id);
        Some(id)
    }

    fn table(&mut self, n: N, depth: u32) {
        let mut cols: Vec<f32> = kid(n, "tblGrid").map(|g| kids(g, "gridCol").map(|c| num(c, "w").unwrap_or(1.0).max(1.0)).collect()).unwrap_or_default();
        let rows: Vec<N> = n.children().flat_map(|c| match c.tag_name().name() { "tr" => vec![c], "sdt" | "ins" => c.descendants().filter(|x| x.tag_name().name() == "tr").collect(), _ => vec![] }).collect();
        if rows.is_empty() { return; }
        let span = |c: N| kid(c, "tcPr").and_then(|p| val(p, "gridSpan")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, 63);
        let wide = rows.iter().map(|r| kids(*r, "tc").map(span).sum::<usize>()).max().unwrap_or(1).clamp(1, 63);
        cols.resize(wide, cols.iter().sum::<f32>().max(1.0) / cols.len().max(1) as f32);
        let sum: f32 = cols.iter().sum();
        let props = kid(n, "tblPr");
        let lines = |b: N| b.children().any(|c| c.is_element() && !matches!(att(c, "val"), Some("none" | "nil")));
        let border = match props.and_then(|p| kid(p, "tblBorders")) { Some(b) => lines(b), None if deep(rows[0], "tcBorders").is_some_and(lines) => true, None => props.and_then(|p| val(p, "tblStyle")).is_some_and(|s| s != "TableNormal") };
        let header = kid(rows[0], "trPr").is_some_and(|p| kid(p, "tblHeader").is_some());
        // tables that touch need a line between them
        if matches!(self.out.last(), Some(p) if p.place != Place::Body) { let id = self.d.id(); self.out.push(Para { id, ..Default::default() }); }
        let table = self.d.id();
        self.d.tables.insert(table, Arc::new(Table { cols: cols.iter().map(|c| (c / sum * 1e4).round() / 1e4).collect(), rows: rows.len().min(60000) as u16, header, border }));
        // the table's style has a say in the spacing of its paragraphs
        let base = self.base.clone();
        if let Some(t) = props.and_then(|p| val(p, "tblStyle")) {
            let v: Vec<(Par, bool)> = self.chain(t).iter().map(|s| (s.par.clone(), s.deco)).collect();
            for (p, deco) in v { self.base.1.add(&p); if deco { self.lost.insert("the colours of tables"); } }
        }
        for (r, row) in rows.iter().take(60000).enumerate() {
            let mut col = 0;
            for c in kids(*row, "tc") {
                if span(c) > 1 || kid(c, "tcPr").is_some_and(|p| kid(p, "vMerge").is_some()) { self.lost.insert("joined table cells (their text is kept)"); }
                if kid(c, "tcPr").and_then(|p| kid(p, "shd")).and_then(|s| att(s, "fill")).is_some_and(|f| !matches!(f, "auto" | "FFFFFF" | "EEF1F6")) { self.lost.insert("the colours of tables"); }
                let before = self.out.len();
                self.blocks(c, Place::Cell { table, row: r as u16, col: col as u16 }, depth + 1);
                if self.out.len() == before { let id = self.d.id(); self.out.push(Para { id, place: Place::Cell { table, row: r as u16, col: col as u16 }, ..Default::default() }); }
                col += span(c);
            }
        }
        self.base = base;
    }

    fn section(&mut self, s: N) {
        let pt = |n: N, a: &str| num(n, a).map(|v| v / 20.0);
        let p = &mut self.d.page;
        if let Some(z) = kid(s, "pgSz") { p.w = pt(z, "w").unwrap_or(p.w); p.h = pt(z, "h").unwrap_or(p.h); }
        if let Some(m) = kid(s, "pgMar") { p.left = pt(m, "left").unwrap_or(p.left); p.right = pt(m, "right").unwrap_or(p.right); p.top = pt(m, "top").unwrap_or(p.top).abs(); p.bottom = pt(m, "bottom").unwrap_or(p.bottom).abs(); }
        if kid(s, "cols").and_then(|c| num(c, "num")).is_some_and(|n| n > 1.0) { self.lost.insert("text in columns"); }
        for (name, top) in [("headerReference", true), ("footerReference", false)] {
            let Some(r) = kids(s, name).find(|r| matches!(att(*r, "type"), Some("default") | None)) else { continue };
            let Some(t) = att(r, "id").and_then(|i| self.rels.get(i)).map(|r| format!("word/{}", r.0.trim_start_matches("/word/"))) else { continue };
            let Some(x) = self.zip.get(&t).ok().and_then(|b| String::from_utf8(b).ok()) else { continue };
            let Ok(x) = Document::parse(&x) else { continue };
            let page = x.descendants().any(|n| matches!(n.tag_name().name(), "instrText") && n.text().is_some_and(|t| t.trim().starts_with("PAGE")) || n.tag_name().name() == "fldSimple" && att(n, "instr").is_some_and(|i| i.trim().starts_with("PAGE")));
            if x.descendants().any(|n| matches!(n.tag_name().name(), "drawing" | "pict" | "tbl")) { self.lost.insert("pictures and tables in the header or footer"); }
            if x.descendants().any(|n| n.tag_name().name() == "p" && n.descendants().any(|t| t.tag_name().name() == "t") && !matches!(kid(n, "pPr").and_then(|p| val(p, "jc")), Some("center"))) { self.lost.insert("the place of the header or footer (it moves to the middle)"); }
            // the text without what fields show
            let mut out = String::new();
            let mut skip = 0;
            for n in x.descendants() {
                match n.tag_name().name() {
                    "fldChar" => match att(n, "fldCharType") { Some("begin") => skip += 1, Some("end") => skip -= 1, _ => {} },
                    "t" if skip == 0 && !n.ancestors().any(|a| a.tag_name().name() == "fldSimple") => out += n.text().unwrap_or(""),
                    "tab" if n.parent().is_some_and(|p| p.tag_name().name() == "r") => out.push(' '),
                    "p" if !out.is_empty() => out.push(' '),
                    _ => {}
                }
            }
            let out = out.trim().to_string();
            if page { self.d.page.numbers = true; }
            if top { self.d.page.header = out } else { self.d.page.footer = out }
        }
    }

    fn finish(mut self) -> (Doc, Vec<&'static str>) {
        // Word's numbers, where ours would come out different
        let mut n = [0u32; 9];
        let mut place = Place::Body;
        for (i, p) in self.out.iter_mut().enumerate() {
            if p.place != place { n = [0; 9]; place = p.place; }
            let Some(l) = &mut p.list else { n = [0; 9]; continue };
            let lv = l.level as usize;
            for x in &mut n[lv + 1..] { *x = 0; }
            if l.kind != ListKind::Number { n[lv] = 0; continue; }
            n[lv] += 1;
            if let Some(w) = self.want.get(&i) && *w != n[lv] { l.start = Some(*w); n[lv] = *w; }
        }
        self.out.append(&mut self.boxes);
        let mut d = self.d;
        d.paras = self.out.into_iter().map(Arc::new).collect();
        let (x, y) = (d.page.left, d.page.top);
        for i in &mut d.items { if let Kind::Image { rect, .. } | Kind::Text { rect, .. } = &mut Arc::make_mut(i).kind { for (k, m, v) in [(0, MARGIN_X, x), (1, MARGIN_Y, y)] { if rect[k] > m / 2.0 { rect[k] += v - m; } } } }
        crate::file::mend(&mut d);
        (d, self.lost.into_iter().collect())
    }
}

/// Stand for "from the margin" until the page setup is known, which comes last in the file.
const MARGIN_X: f32 = 1e6;
const MARGIN_Y: f32 = 1e6;

fn line(l: Option<(f32, bool)>, size: f32) -> f32 {
    match l { None => 1.0, Some((v, false)) => (v * 100.0).round() / 100.0, Some((pt, true)) => ((pt / (size * 1.22)).clamp(0.7, 4.0) * 100.0).round() / 100.0 }
}

fn vml_size(n: N) -> Option<[f32; 2]> {
    let style = n.descendants().find_map(|x| att(x, "style").filter(|s| s.contains("width")))?;
    let get = |k: &str| style.split(';').find_map(|p| { let (a, b) = p.split_once(':')?; (a.trim() == k).then(|| b.trim().strip_suffix("pt").and_then(|v| v.parse::<f32>().ok()))? });
    Some([get("width")?, get("height")?])
}

fn highlight(v: &str) -> Option<Rgb> {
    Some(match v { "yellow" => [255, 255, 0], "green" => [0, 255, 0], "cyan" => [0, 255, 255], "magenta" => [255, 0, 255], "blue" => [0, 0, 255], "red" => [255, 0, 0], "darkBlue" => [0, 0, 128], "darkCyan" => [0, 128, 128], "darkGreen" => [0, 128, 0],
        "darkMagenta" => [128, 0, 128], "darkRed" => [128, 0, 0], "darkYellow" => [128, 128, 0], "darkGray" => [128, 128, 128], "lightGray" => [192, 192, 192], "black" => [0, 0, 0], _ => return None })
}
