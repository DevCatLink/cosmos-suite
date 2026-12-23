//! Reading a message: the HTML is turned into plain blocks by the laptop app's html.rs (no browser
//! engine, no scripts, remote images never fetched) and laid out with egui. "Show original
//! formatting" opens the sandboxed WebView (HtmlActivity) instead.

use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{pos2, vec2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Ui};
use galaxykit::icons::{self, Icon};
use galaxykit::theme::*;
use galaxykit::widgets::*;
use mailengine::html::{self, Block, Doc, Kind};
use mailengine::mime;

pub struct Att { pub name: String, pub ctype: String, pub size: usize, pub data: Arc<Vec<u8>> }

pub struct Parsed {
    pub doc: Doc,
    pub html: Option<String>,
    pub text: String,
    pub atts: Vec<Att>,
    pub to: String,
    pub cc: String,
    pub reply_to: Vec<(String, String)>,
    pub to_list: Vec<(String, String)>,
    pub cc_list: Vec<(String, String)>,
    pub refs: Vec<String>,
}

impl Parsed {
    pub fn new(raw: &[u8]) -> Parsed {
        let b = mime::parse_body(raw);
        let text = mime::plain_text(&b);
        let doc = match &b.html { Some(h) => html::parse(h), None => html::from_text(b.text.as_deref().unwrap_or("")) };
        let fmt = |v: &[(String, String)]| v.iter().map(|(n, a)| if n.is_empty() { a.clone() } else { n.clone() }).collect::<Vec<_>>().join(", ");
        Parsed {
            to: fmt(&b.to), cc: fmt(&b.cc), reply_to: b.reply_to.clone(), to_list: b.to.clone(), cc_list: b.cc.clone(), refs: b.refs.clone(),
            atts: b.attachments.into_iter().filter(|a| !a.inline).map(|a| Att { name: a.name, ctype: a.ctype, size: a.size, data: Arc::new(a.data) }).collect(),
            doc, html: b.html, text,
        }
    }
}

/// Lays out the body. Returns a tapped link.
pub fn body(ui: &mut Ui, doc: &Doc, show_quote: &mut bool) -> Option<String> {
    let mut link = None;
    let end = if *show_quote { doc.blocks.len() } else { doc.quote_start.unwrap_or(doc.blocks.len()) };
    for b in &doc.blocks[..end] {
        let q = b.quote().min(8) as f32; // deeper quotes would leave no room for the text
        let indent = q * 14.0;
        match b {
            Block::Rule => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, LINE));
            }
            Block::Image { alt, src, .. } => {
                let label = if src.starts_with("http") { "Image not loaded (privacy)" } else { "Image" };
                let t = if alt.trim().is_empty() { label.to_string() } else { format!("{label}: {}", alt.trim()) };
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    ui.label(RichText::new(t).color(MUTED).size(13.5).italics());
                });
            }
            Block::Text { kind, spans, .. } => {
                let (size, extra) = match kind { Kind::Heading(l) => (if *l <= 2 { 21.0 } else { 18.5 }, 6.0), _ => (16.5, 2.0) };
                let base_col = if q > 0.0 { MUTED } else { TEXT };
                let mut job = LayoutJob::default();
                let mut ranges = Vec::new();
                if let Kind::Item { depth, marker } = kind {
                    job.append(&format!("{}{} ", "    ".repeat(*depth as usize), marker), 0.0, TextFormat::simple(FontId::proportional(size), MUTED));
                }
                for s in spans {
                    let start = job.text.chars().count();
                    let font = if s.mono || matches!(kind, Kind::Pre) { FontId::monospace(size - 1.5) } else { FontId::proportional(size) };
                    let mut f = TextFormat::simple(font, if s.link.is_some() { ACCENT_TEXT } else if s.bold || matches!(kind, Kind::Heading(_)) { Color32::WHITE } else { base_col });
                    if s.link.is_some() || s.underline { f.underline = Stroke::new(1.0, if s.link.is_some() { ACCENT_TEXT } else { base_col }); }
                    if s.strike { f.strikethrough = Stroke::new(1.0, base_col); }
                    f.italics = s.italic;
                    job.append(&s.text, 0.0, f);
                    if let Some(l) = s.link { ranges.push((start, job.text.chars().count(), l)); }
                }
                job.wrap.max_width = (ui.available_width() - indent - 4.0).max(80.0);
                let g = ui.painter().layout_job(job);
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + extra), if ranges.is_empty() { Sense::hover() } else { Sense::click() });
                let origin = pos2(r.left() + indent, r.top());
                if q > 0.0 {
                    for k in 0..(q as usize) { ui.painter().vline(r.left() + 4.0 + k as f32 * 14.0, r.y_range(), Stroke::new(2.0, LINE)); }
                }
                if resp.clicked() {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let c: usize = g.cursor_from_pos(p - origin).index.into();
                        if let Some((_, _, l)) = ranges.iter().find(|(a, b, _)| c >= *a && c <= *b) { link = doc.links.get(*l).cloned(); }
                    }
                }
                ui.painter().galley(origin, g, TEXT);
            }
        }
    }
    if doc.quote_start.is_some() && !*show_quote && flat_button(ui, "Show quoted text").clicked() { *show_quote = true; }
    link
}

/// Attachment row; returns (save, open) taps.
pub fn attachment(ui: &mut Ui, i: usize, a: &Att) -> (bool, bool) {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, CornerRadius::same(R_ITEM), if resp.is_pointer_button_down_on() { HOVER } else { INNER });
    icons::paint(p, Rect::from_min_size(pos2(r.left() + 14.0, r.center().y - 12.0), vec2(24.0, 24.0)), Icon::Attach, ACCENT_TEXT);
    text1(p, pos2(r.left() + 50.0, r.top() + 9.0), &a.name, 16.0, TEXT, w - 120.0);
    text1(p, pos2(r.left() + 50.0, r.top() + 32.0), &size(a.size as u64), 13.0, MUTED, w - 120.0);
    let save = Rect::from_min_size(pos2(r.right() - 54.0, r.top() + 5.0), vec2(48.0, 48.0));
    let sr = ui.interact(save, ui.scope_id().with(("save", i)), Sense::click());
    icons::paint(ui.painter(), save.shrink(13.0), Icon::Download, TEXT);
    (sr.clicked(), resp.clicked() && !sr.clicked())
}
