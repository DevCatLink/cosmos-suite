//! Safe HTML mail rendering without a browser engine: the HTML is tokenized (html5gum) and turned
//! into simple blocks (paragraphs of styled spans, list items, quotes, images, rules) that the reader
//! lays out with egui. Scripts, styles, forms, iframes and hidden elements are dropped; colours and
//! fonts are ignored so every mail reads well on true black. Remote images are only listed — the
//! reader decides whether to fetch them (privacy: off by default).

use html5gum::{Token, Tokenizer};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub mono: bool,
    /// Index into `Doc::links`.
    pub link: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind { Para, Heading(u8), Item { depth: u8, marker: String }, Pre }

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text { kind: Kind, quote: u8, spans: Vec<Span> },
    Image { src: String, alt: String, width: Option<f32>, height: Option<f32>, link: Option<usize>, quote: u8 },
    Rule,
}

impl Block {
    pub fn quote(&self) -> u8 { match self { Block::Text { quote, .. } | Block::Image { quote, .. } => *quote, Block::Rule => 0 } }
}

#[derive(Default, Debug)]
pub struct Doc {
    pub blocks: Vec<Block>,
    pub links: Vec<String>,
    /// Number of remote (http/https) images that were not loaded.
    pub remote_images: usize,
    /// First block of the trailing quoted history ("On … wrote:" + quotes), collapsed by default.
    pub quote_start: Option<usize>,
}

#[derive(Clone, Copy, Default)]
struct Style { bold: bool, italic: bool, underline: bool, strike: bool, mono: bool, link: Option<usize>, pre: bool }

struct Open { tag: String, prev: Style, skip: bool, list: bool, quote: bool, heading: bool }

/// List levels that still get their own indent.
const MAX_LIST: usize = 9;
/// Open tags we keep track of; deeper nesting (only in broken or hostile mail) is shown flat.
const MAX_OPEN: usize = 1000;

const VOID: &[&str] = &["br", "img", "hr", "meta", "link", "input", "col", "area", "base", "wbr", "source", "embed", "param", "track"];
const SKIP: &[&str] = &["head", "style", "script", "title", "noscript", "template", "svg", "object", "iframe", "form", "select", "textarea", "button", "video", "audio", "map", "math"];
const BLOCK: &[&str] = &["p", "div", "section", "article", "header", "footer", "main", "aside", "nav", "address", "center", "table", "tbody", "thead", "tfoot", "tr", "ul", "ol", "dl", "dt", "dd", "figure", "figcaption", "h1", "h2", "h3", "h4", "h5", "h6", "li", "blockquote", "pre", "hr", "body", "html", "fieldset", "details", "summary", "caption"];

struct Builder {
    doc: Doc,
    spans: Vec<Span>,
    style: Style,
    stack: Vec<Open>,
    skip: usize,
    lists: Vec<(bool, u32)>,
    quote: u8,
    heading: u8,
    pending_item: Option<String>,
    space_pending: bool,
}

impl Builder {
    fn push_text(&mut self, t: &str) {
        if self.skip > 0 { return; }
        let t: String = t.chars().filter(|c| !matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{034f}' | '\u{00ad}' | '\u{feff}' | '\u{2007}')).collect();
        if self.style.pre {
            self.add_span(&t);
            return;
        }
        // collapse whitespace like a browser
        let mut s = String::with_capacity(t.len());
        let starts_ws = t.starts_with(|c: char| c.is_whitespace());
        let ends_ws = t.ends_with(|c: char| c.is_whitespace());
        for (i, w) in t.split_whitespace().enumerate() {
            if i > 0 { s.push(' '); }
            s.push_str(w);
        }
        if s.is_empty() { if starts_ws { self.space_pending = true; } return; }
        if (starts_ws || self.space_pending) && !self.spans.is_empty() && !self.last_ends_with_space() { s.insert(0, ' '); }
        self.space_pending = ends_ws;
        self.add_span(&s);
    }

    fn last_ends_with_space(&self) -> bool { self.spans.last().is_some_and(|s| s.text.ends_with([' ', '\n'])) }

    fn add_span(&mut self, s: &str) {
        let st = self.style;
        if let Some(last) = self.spans.last_mut() {
            if last.bold == st.bold && last.italic == st.italic && last.underline == st.underline && last.strike == st.strike && last.mono == st.mono && last.link == st.link {
                last.text.push_str(s);
                return;
            }
        }
        self.spans.push(Span { text: s.to_string(), bold: st.bold || self.heading > 0, italic: st.italic, underline: st.underline, strike: st.strike, mono: st.mono, link: st.link });
    }

    /// End the current paragraph.
    fn flush(&mut self) {
        self.space_pending = false;
        // trim trailing spaces/newlines
        while let Some(last) = self.spans.last_mut() {
            let t = last.text.trim_end().to_string();
            if t.is_empty() { self.spans.pop(); } else { last.text = t; break; }
        }
        if let Some(first) = self.spans.first_mut() { first.text = first.text.trim_start().to_string(); }
        if self.spans.iter().all(|s| s.text.trim().is_empty()) {
            self.spans.clear();
            return;
        }
        let kind = if self.style.pre { Kind::Pre } else if self.heading > 0 { Kind::Heading(self.heading) } else if let Some(m) = self.pending_item.take() {
            Kind::Item { depth: self.lists.len().clamp(1, MAX_LIST) as u8, marker: m }
        } else { Kind::Para };
        let spans = std::mem::take(&mut self.spans);
        self.doc.blocks.push(Block::Text { kind, quote: self.quote, spans });
    }

    fn start(&mut self, name: &str, attrs: &dyn Fn(&str) -> Option<String>, self_closing: bool) {
        let style_attr = attrs("style").unwrap_or_default().to_ascii_lowercase().replace(' ', "");
        let hidden = style_attr.contains("display:none") || style_attr.contains("mso-hide:all") || style_attr.contains("visibility:hidden")
            || attrs("hidden").is_some() || (style_attr.contains("max-height:0") && style_attr.contains("overflow:hidden"));
        if SKIP.contains(&name) || (hidden && !VOID.contains(&name)) {
            if !self_closing && !VOID.contains(&name) && (self.skip == 0 || self.stack.len() < MAX_OPEN) {
                self.stack.push(Open { tag: name.into(), prev: self.style, skip: true, list: false, quote: false, heading: false });
                self.skip += 1;
            }
            return;
        }
        if self.skip > 0 {
            if !VOID.contains(&name) && !self_closing && self.stack.len() < MAX_OPEN { self.stack.push(Open { tag: name.into(), prev: self.style, skip: false, list: false, quote: false, heading: false }); }
            return;
        }
        // implicit closes: a new <p> or <li> ends the previous one
        if name == "p" || name == "li" || name.starts_with('h') && name.len() == 2 {
            if let Some(pos) = self.stack.iter().rposition(|o| o.tag == name) {
                let stop = self.stack.iter().rposition(|o| o.list || o.tag == "td" || o.tag == "blockquote").unwrap_or(0);
                if pos >= stop { self.end(name); }
            }
        }
        if BLOCK.contains(&name) { self.flush(); }
        match name {
            "br" => { if self.spans.is_empty() && self.doc.blocks.last().is_some_and(|b| matches!(b, Block::Text { .. })) { self.add_span("\u{a0}"); } self.flush(); return; }
            "hr" => { self.flush(); self.doc.blocks.push(Block::Rule); return; }
            "img" => { self.image(attrs); return; }
            "td" | "th" => {
                // cells of a row stay on one line, separated by spaces (receipts, simple tables)
                if !self.spans.is_empty() && !self.last_ends_with_space() { self.add_span("  "); }
            }
            _ => {}
        }
        if VOID.contains(&name) || self_closing || self.stack.len() >= MAX_OPEN { return; }
        let prev = self.style;
        let mut open = Open { tag: name.into(), prev, skip: false, list: false, quote: false, heading: false };
        let bold_style = style_attr.contains("font-weight:bold") || style_attr.contains("font-weight:700") || style_attr.contains("font-weight:600") || style_attr.contains("font-weight:800") || style_attr.contains("font-weight:900");
        match name {
            "b" | "strong" => self.style.bold = true,
            "i" | "em" | "cite" | "var" => self.style.italic = true,
            "u" | "ins" => self.style.underline = true,
            "s" | "strike" | "del" => self.style.strike = true,
            "code" | "tt" | "kbd" | "samp" => self.style.mono = true,
            "pre" => { self.style.pre = true; self.style.mono = true; }
            "a" => {
                if let Some(h) = attrs("href").filter(|h| !h.trim().is_empty() && !h.trim_start().to_ascii_lowercase().starts_with("javascript:")) {
                    self.doc.links.push(h.trim().to_string());
                    self.style.link = Some(self.doc.links.len() - 1);
                }
            }
            "ul" | "ol" => { self.lists.push((name == "ol", attrs("start").and_then(|s| s.parse().ok()).unwrap_or(1))); open.list = true; }
            "li" => {
                let marker = match self.lists.last_mut() {
                    Some((true, n)) => { let m = format!("{n}."); *n += 1; m }
                    _ => ["•", "◦", "▪"][self.lists.len().saturating_sub(1).min(2)].to_string(),
                };
                self.pending_item = Some(marker);
            }
            "blockquote" => { self.quote = self.quote.saturating_add(1); open.quote = true; }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => { self.heading = name.as_bytes()[1] - b'0'; open.heading = true; }
            "div" if attrs("class").is_some_and(|c| c.contains("gmail_quote") || c.contains("moz-cite-prefix")) || attrs("id").is_some_and(|i| i == "divRplyFwdMsg" || i.contains("appendonsend")) => {
                // Gmail/Thunderbird/Outlook quoted history: render as a quote
                self.quote = self.quote.saturating_add(1); open.quote = true;
            }
            _ => {}
        }
        if bold_style { self.style.bold = true; }
        if style_attr.contains("font-style:italic") { self.style.italic = true; }
        if style_attr.contains("text-decoration:underline") { self.style.underline = true; }
        if style_attr.contains("text-decoration:line-through") { self.style.strike = true; }
        self.stack.push(open);
    }

    fn end(&mut self, name: &str) {
        let Some(pos) = self.stack.iter().rposition(|o| o.tag == name) else {
            if name == "p" { self.flush(); } // stray </p>
            return;
        };
        while self.stack.len() > pos {
            let o = self.stack.pop().unwrap();
            if o.skip { self.skip -= 1; continue; }
            if self.skip > 0 { continue; }
            if BLOCK.contains(&o.tag.as_str()) { self.flush(); }
            if o.list { self.lists.pop(); }
            if o.quote { self.quote = self.quote.saturating_sub(1); }
            if o.heading { self.heading = 0; }
            if o.tag == "li" { self.pending_item = None; }
            self.style = o.prev;
        }
    }

    fn image(&mut self, attrs: &dyn Fn(&str) -> Option<String>) {
        let src = attrs("src").unwrap_or_default().trim().to_string();
        if src.is_empty() { return; }
        let num = |k: &str| attrs(k).and_then(|v| v.trim_end_matches("px").trim().parse::<f32>().ok()).filter(|v| v.is_finite());
        let (w, h) = (num("width"), num("height"));
        // tracking pixels and spacers
        if w.is_some_and(|w| w <= 3.0) || h.is_some_and(|h| h <= 3.0) { return; }
        let alt = attrs("alt").unwrap_or_default().trim().to_string();
        let remote = src.starts_with("http://") || src.starts_with("https://") || src.starts_with("//");
        if remote { self.doc.remote_images += 1; }
        if !remote && !src.starts_with("cid:") && !src.starts_with("data:") { return; }
        self.flush();
        self.doc.blocks.push(Block::Image { src, alt, width: w, height: h, link: self.style.link, quote: self.quote });
    }
}

/// HTML → blocks.
pub fn parse(html: &str) -> Doc {
    let mut emitter = html5gum::DefaultEmitter::default();
    emitter.naively_switch_states(true);
    let mut b = Builder { doc: Doc::default(), spans: Vec::new(), style: Style::default(), stack: Vec::new(), skip: 0, lists: Vec::new(), quote: 0, heading: 0, pending_item: None, space_pending: false };
    for tok in Tokenizer::new_with_emitter(html, emitter).flatten() {
        match tok {
            Token::StartTag(t) => {
                let name = String::from_utf8_lossy(&t.name).to_ascii_lowercase();
                let get = |k: &str| t.attributes.iter().find(|(n, _)| n.eq_ignore_ascii_case(k.as_bytes())).map(|(_, v)| String::from_utf8_lossy(&v.value).into_owned());
                b.start(&name, &get, t.self_closing);
            }
            Token::EndTag(t) => {
                let name = String::from_utf8_lossy(&t.name).to_ascii_lowercase();
                b.end(&name);
            }
            Token::String(s) => b.push_text(&String::from_utf8_lossy(&s)),
            _ => {}
        }
    }
    b.flush();
    let mut doc = b.doc;
    // drop empty-link noise and repeated rules
    doc.blocks.dedup_by(|a, b| matches!(a, Block::Rule) && matches!(b, Block::Rule));
    doc.quote_start = trailing_quote(&doc.blocks);
    doc
}

/// Plain text → blocks: "> " lines become quotes, URLs become links.
pub fn from_text(text: &str) -> Doc {
    let mut doc = Doc::default();
    for line in text.replace("\r\n", "\n").lines() {
        let mut l = line;
        let mut q = 0u8;
        loop {
            let t = l.trim_start();
            if let Some(r) = t.strip_prefix('>') { q = q.saturating_add(1); l = r.strip_prefix(' ').unwrap_or(r); } else { break; }
        }
        let spans = linkify(l, &mut doc.links);
        if spans.is_empty() {
            // keep blank lines as paragraph gaps (but not several in a row)
            if !matches!(doc.blocks.last(), Some(Block::Text { spans, .. }) if spans.is_empty()) {
                doc.blocks.push(Block::Text { kind: Kind::Para, quote: q, spans: Vec::new() });
            }
            continue;
        }
        doc.blocks.push(Block::Text { kind: Kind::Para, quote: q, spans });
    }
    doc.quote_start = trailing_quote(&doc.blocks);
    doc
}

fn linkify(line: &str, links: &mut Vec<String>) -> Vec<Span> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i) = ["https://", "http://", "www."].iter().filter_map(|p| rest.find(p)).min() {
        if i > 0 { out.push(Span { text: rest[..i].to_string(), ..Default::default() }); }
        let end = rest[i..].find(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '"').map(|e| i + e).unwrap_or(rest.len());
        let mut url = &rest[i..end];
        url = url.trim_end_matches(['.', ',', ')', ';', ':', '!', '?']);
        let stop = i + url.len();
        links.push(if url.starts_with("www.") { format!("https://{url}") } else { url.to_string() });
        out.push(Span { text: url.to_string(), link: Some(links.len() - 1), ..Default::default() });
        rest = &rest[stop..];
    }
    if !rest.is_empty() { out.push(Span { text: rest.to_string(), ..Default::default() }); }
    out
}

/// Index where the trailing quoted history starts: the "On … wrote:" / "Am … schrieb" line before
/// the final run of quoted blocks, or the run itself.
fn trailing_quote(blocks: &[Block]) -> Option<usize> {
    let mut i = blocks.len();
    while i > 0 && (blocks[i - 1].quote() > 0 || is_blank(&blocks[i - 1])) { i -= 1; }
    if i == blocks.len() { return None; }
    if i > 0 {
        if let Block::Text { spans, .. } = &blocks[i - 1] {
            let t: String = spans.iter().map(|s| s.text.as_str()).collect::<String>().to_lowercase();
            if (t.ends_with(':') && (t.contains("wrote") || t.contains("schrieb") || t.starts_with("on ") || t.starts_with("am ")))
                || t.contains("original message") || t.contains("ursprüngliche nachricht") {
                i -= 1;
            }
        }
    }
    // don't hide everything (a forward that is only quoted text)
    if i == 0 { return None; }
    Some(i)
}

fn is_blank(b: &Block) -> bool { matches!(b, Block::Text { spans, .. } if spans.iter().all(|s| s.text.trim().is_empty())) }

/// Plain text of an HTML body (search index, snippets, quoting).
pub fn to_text(html: &str) -> String { doc_text(&parse(html)) }

pub fn doc_text(doc: &Doc) -> String {
    let mut out = String::new();
    for b in &doc.blocks {
        match b {
            Block::Text { kind, quote, spans } => {
                for _ in 0..*quote { out.push_str("> "); }
                if let Kind::Item { depth, marker } = kind { out.push_str(&"  ".repeat((*depth as usize).saturating_sub(1))); out.push_str(marker); out.push(' '); }
                for s in spans {
                    out.push_str(&s.text);
                    if let Some(l) = s.link { let u = &doc.links[l]; if !s.text.contains(u.as_str()) && u.starts_with("http") { out.push_str(&format!(" <{u}>")); } }
                }
                out.push('\n');
            }
            Block::Image { alt, .. } => { if !alt.is_empty() { out.push_str(&format!("[{alt}]\n")); } }
            Block::Rule => out.push_str("----\n"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(d: &Doc) -> Vec<String> {
        d.blocks.iter().filter_map(|b| match b { Block::Text { spans, .. } => Some(spans.iter().map(|s| s.text.as_str()).collect()), _ => None }).collect()
    }

    #[test]
    fn basic() {
        let d = parse("<html><head><style>p{color:red}</style><title>x</title></head><body><p>Hello <b>World</b>!</p><div style=\"display:none\">hidden preheader</div><p>Line<br>two</p><script>alert(1)</script><ul><li>one<li>two</ul><a href=\"https://x.y/z\">link</a><img src=\"https://t.co/p.gif\" width=1 height=1><img src=\"https://cdn.x/y.png\" alt=Logo></body></html>");
        let t = texts(&d);
        assert_eq!(t[0], "Hello World!");
        assert!(!t.iter().any(|s| s.contains("hidden") || s.contains("alert") || s.contains("color")));
        assert_eq!(t[1], "Line");
        assert_eq!(t[2], "two");
        assert!(d.blocks.iter().any(|b| matches!(b, Block::Text { kind: Kind::Item { marker, .. }, .. } if marker == "•")));
        assert_eq!(d.links, vec!["https://x.y/z"]);
        assert_eq!(d.remote_images, 1);
        match &d.blocks[0] { Block::Text { spans, .. } => assert!(spans[1].bold), _ => panic!() }
    }

    #[test]
    fn hostile_nesting() {
        let d = parse(&format!("{}<li>x", "<ul>".repeat(256)));
        assert!(doc_text(&d).trim_start().starts_with('▪'));
        let t = std::time::Instant::now();
        assert!(doc_text(&parse(&format!("{}hi{}", "<b>".repeat(200_000), "</i>".repeat(200_000)))).contains("hi"));
        assert!(t.elapsed().as_secs() < 20);
        assert!(doc_text(&from_text(&format!("{} deep", ">".repeat(700)))).contains("deep"));
    }

    #[test]
    fn quotes() {
        let d = from_text("Thanks!\n\nOn Mon, Anna wrote:\n> hi\n> there\n");
        assert_eq!(d.quote_start, Some(2));
        let d = parse("<p>Sure</p><div class=\"gmail_quote\"><div>Am Mo. schrieb Anna:</div><blockquote>old</blockquote></div>");
        assert!(d.quote_start.is_some());
        assert_eq!(linkify("see www.example.com.", &mut Vec::new())[1].text, "www.example.com");
    }

    #[test]
    fn entities_and_tables() {
        let d = parse("<table><tr><td>Item</td><td>5,00&nbsp;&euro;</td></tr><tr><td>Total</td><td>5,00 &amp; more</td></tr></table>");
        let t = texts(&d);
        assert_eq!(t[0], "Item  5,00 €");
        assert_eq!(t[1], "Total  5,00 & more");
    }
}
