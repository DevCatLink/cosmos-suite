//! PDF: pages of a PDF as paper to write on, and documents as PDF, with real text in it. Also the other
//! pictures of pages: previews, ink for Word, PNG files.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use cosmos_notes_core::*;
use hayro::hayro_syntax::Pdf;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::Interface;

use crate::draw::{Bgra, Draw, Look, at, png};
use crate::editor::Editor;
use crate::layout::Layout;
use crate::shaper::{Paint, Shaped, Shaper};

struct Bytes(Arc<Media>);
impl AsRef<[u8]> for Bytes { fn as_ref(&self) -> &[u8] { &self.0.bytes } }

fn load(m: &Arc<Media>) -> Result<Pdf, String> {
    let m = m.clone();
    std::panic::catch_unwind(move || Pdf::new(Arc::new(Bytes(m)))).map_err(|_| "This PDF is damaged.".to_string())?
        .map_err(|e| if format!("{e:?}").contains("Decryption") { "This PDF is protected with a password.".into() } else { "This PDF is damaged.".into() })
}

/// A note whose pages are the PDF's.
pub fn note(bytes: Vec<u8>) -> Result<Doc, String> {
    let m = Arc::new(Media { ext: "pdf".into(), bytes });
    let p = load(&m)?;
    let sizes: Vec<[f32; 2]> = p.pages().iter().map(|p| { let (w, h) = p.render_dimensions(); [w.clamp(36.0, 8000.0), h.clamp(36.0, 8000.0)] }).collect();
    if sizes.is_empty() { return Err("This PDF has no pages.".into()); }
    let mut d = Doc::new();
    d.page.w = sizes[0][0];
    d.page.h = sizes[0][1];
    let edge = (d.page.w.min(d.page.h) * 0.1).min(64.0);
    (d.page.left, d.page.right, d.page.top, d.page.bottom) = (edge, edge, edge, edge);
    d.pdf = Some(m);
    d.pdf_pages = sizes;
    Ok(d)
}

fn render(pdf: &Pdf, page: usize, width: u32) -> Option<Bgra> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let p = pdf.pages().get(page)?;
        let (w, h) = p.render_dimensions();
        let k = (width as f32 / w).min(12000.0 / w.max(h));
        let s = hayro::PixmapSettings { x_scale: k, y_scale: k, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
        let m = hayro::render(p, &hayro::RenderCache::new(), &Default::default(), &Default::default(), &s);
        let px = m.data().iter().flat_map(|c| [c.b, c.g, c.r, c.a]).collect();
        Some(Bgra { w: m.width() as u32, h: m.height() as u32, px })
    })).ok().flatten()
}

struct Ask { pdf: Arc<Media>, page: usize, width: u32 }

/// Draws the PDF's pages on a thread, the ones on screen first.
pub struct Pages { ask: Sender<Ask>, got: Receiver<(usize, usize, u32, Option<Bgra>)>, waiting: HashSet<(usize, usize, u32)>, /** The PDF whose pages the drawing holds. */ of: usize }

impl Pages {
    pub fn new(ctx: &egui::Context) -> Pages {
        let (ask, jobs) = channel::<Ask>();
        let (out, got) = channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new().name("pdf".into()).stack_size(16 << 20).spawn(move || {
            let mut open: Option<(usize, Pdf)> = None;
            let mut list: Vec<Ask> = Vec::new();
            loop {
                if list.is_empty() { match jobs.recv() { Ok(a) => list.push(a), Err(_) => return } }
                list.extend(jobs.try_iter());
                // the newest request is what is on screen now
                let a = list.pop().unwrap();
                let key = Arc::as_ptr(&a.pdf) as usize;
                if open.as_ref().is_none_or(|o| o.0 != key) { open = load(&a.pdf).ok().map(|p| (key, p)); }
                let b = open.as_ref().and_then(|o| render(&o.1, a.page, a.width));
                if out.send((key, a.page, a.width, b)).is_err() { return; }
                ctx.request_repaint();
            }
        });
        Pages { ask, got, waiting: HashSet::new(), of: 0 }
    }

    /// Have these pages ready at about this width. True: a picture is new, draw again.
    pub fn want(&mut self, d: &Doc, pages: std::ops::Range<usize>, width: u32, draw: &mut Draw) -> bool {
        let Some(m) = &d.pdf else { return false };
        let key = Arc::as_ptr(m) as usize;
        if self.of != key { self.of = key; draw.pdf.clear(); }
        let mut new = false;
        while let Ok((k, page, w, b)) = self.got.try_recv() {
            self.waiting.remove(&(k, page, w));
            if k != key { continue; }
            // an unreadable page stays white instead of being asked for again and again
            let b = b.unwrap_or(Bgra { w: 1, h: 1, px: vec![255; 4] });
            if let Some(b) = draw.bitmap(&b) { draw.pdf.insert(page, (w, b)); new = true; }
        }
        // steps, so that zooming doesn't draw every size in between
        let width = ((width as f32 / 256.0).ceil() as u32 * 256).clamp(512, 4096);
        let end = pages.end.min(d.pdf_pages.len());
        for page in pages.start.min(end)..end {
            let have = draw.pdf.get(&page).map_or(0, |p| p.0);
            let good = have >= width && have <= width * 3;
            if !good && !self.waiting.iter().any(|w| w.0 == key && w.1 == page) { self.waiting.insert((key, page, width)); let _ = self.ask.send(Ask { pdf: m.clone(), page, width }); }
        }
        draw.pdf.retain(|p, _| *p + 6 > pages.start && *p < pages.end + 6);
        new
    }

    /// Pages at full quality, right now (printing, pictures).
    pub fn now(&self, d: &Doc, page: usize, width: u32, draw: &mut Draw) {
        if page >= d.pdf_pages.len() { return; }
        let Some(m) = &d.pdf else { return };
        if let Some(b) = load(m).ok().and_then(|p| render(&p, page, width)).and_then(|b| draw.bitmap(&b)) { draw.pdf.insert(page, (width, b)); }
    }
}

/// One page as a picture, `width` pixels wide.
pub fn page(e: &Editor, sh: &mut Shaper, draw: &mut Draw, n: usize, width: u32, look: &Look) -> Option<Bgra> {
    let [w, h] = e.doc.page_size(n);
    let k = width as f32 / w;
    draw.picture(width, (h * k).round().max(1.0) as u32, [1.0; 4], |g| g.page(&e.doc, &e.layout, sh, n, at(k, 0.0, 0.0), look))
}

/// The first page, small, for the library.
pub fn preview(e: &Editor, sh: &mut Shaper, draw: &mut Draw, width: u32) -> Option<Vec<u8>> {
    let look = Look { paper: e.doc.page.paper, accent: ACCENT, ..Look::file() };
    page(e, sh, draw, 0, width, &look).and_then(|b| png(&b))
}
/// Check boxes and quotes in files.
const ACCENT: Rgb = [0x3B, 0x6F, 0xD0];

/// The ink of each page for Word, which has no pen lines like ours.
pub fn word(e: &Editor, sh: &mut Shaper, draw: &mut Draw) -> docx::Export {
    let mut out = docx::Export { pages: e.layout.pages, page_para: e.layout.page_para.clone(), ink: Vec::new() };
    for n in 0..e.layout.pages {
        let mut b: Option<[f32; 4]> = None;
        for i in &e.doc.items { if i.page as usize == n && matches!(i.kind, Kind::Stroke(_)) { let r = ink::item_bounds(i); b = Some(b.map_or(r, |o| [o[0].min(r[0]), o[1].min(r[1]), o[2].max(r[2]), o[3].max(r[3])])); } }
        let Some(b) = b else { continue };
        let [pw, ph] = e.doc.page_size(n);
        let (x, y) = ((b[0] - 1.0).max(0.0), (b[1] - 1.0).max(0.0));
        let (w, h) = ((b[2] + 1.0).min(pw) - x, (b[3] + 1.0).min(ph) - y);
        if w <= 0.0 || h <= 0.0 { continue; }
        let k = 220.0 / 72.0;
        let look = Look { sheet: false, text: false, items: false, ..Look::file() };
        let p = draw.picture((w * k).ceil() as u32, (h * k).ceil() as u32, [0.0; 4], |g| g.page(&e.doc, &e.layout, sh, n, at(k, -x * k, -y * k), &look));
        if let Some(png) = p.and_then(|p| png(&p)) { out.ink.push(docx::Picture { page: n, rect: [x, y, w, h], png }); }
    }
    out
}

/// What is picked, as a picture for other programs.
pub fn picked(e: &Editor, sh: &mut Shaper, draw: &mut Draw) -> Option<Vec<u8>> {
    let (n, b) = e.frame()?;
    let others: Vec<Id> = e.doc.items.iter().map(|i| i.id).filter(|i| !e.picked.contains(i)).collect();
    let (w, h) = (b[2] - b[0] + 4.0, b[3] - b[1] + 4.0);
    let k = (2.5f32).min(6000.0 / w.max(h));
    let look = Look { sheet: false, text: false, skip: &others, ..Look::file() };
    draw.picture((w * k).ceil() as u32, (h * k).ceil() as u32, [0.0; 4], |g| g.page(&e.doc, &e.layout, sh, n as usize, at(k, (2.0 - b[0]) * k, (2.0 - b[1]) * k), &look)).and_then(|p| png(&p))
}

/// Every page as a PNG file: "name.png", or "name 1.png", "name 2.png".
pub fn pictures(e: &Editor, sh: &mut Shaper, draw: &mut Draw, pages: &Pages, to: &Path) -> Result<(), String> {
    let stem = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    for n in 0..e.layout.pages {
        let width = (e.doc.page_size(n)[0] * 200.0 / 72.0) as u32;
        pages.now(&e.doc, n, width, draw);
        let look = Look { paper: e.doc.page.paper, accent: ACCENT, ..Look::file() };
        let b = page(e, sh, draw, n, width.min(8000), &look).and_then(|b| png(&b)).ok_or("The page couldn't be drawn.")?;
        let p = if e.layout.pages == 1 { to.to_path_buf() } else { to.with_file_name(format!("{stem} {}.png", n + 1)) };
        file::save(&p, &b)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- export

struct Out<'a> { d: &'a Doc, l: &'a Layout, fonts: HashMap<usize, Option<krilla::text::Font>>, files: HashMap<Vec<u8>, krilla::Data>, pics: HashMap<Id, Option<krilla::image::Image>> }

fn fill(c: Rgb, a: f32) -> Option<krilla::paint::Fill> {
    Some(krilla::paint::Fill { paint: krilla::color::rgb::Color::new(c[0], c[1], c[2]).into(), opacity: krilla::num::NormalizedF32::new(a.clamp(0.0, 1.0)).unwrap_or(krilla::num::NormalizedF32::ONE), rule: krilla::paint::FillRule::NonZero })
}
fn poly<'a>(v: impl Iterator<Item = &'a [[f32; 2]]>) -> Option<krilla::geom::Path> {
    let mut b = krilla::geom::PathBuilder::new();
    for p in v { for (i, q) in p.iter().enumerate() { if i == 0 { b.move_to(q[0], q[1]); } else { b.line_to(q[0], q[1]); } } b.close(); }
    b.finish()
}
fn boxed(s: &mut krilla::surface::Surface, r: [f32; 4], c: Rgb, a: f32) {
    let Some(rect) = krilla::geom::Rect::from_xywh(r[0], r[1], r[2].max(0.01), r[3].max(0.01)) else { return };
    let mut b = krilla::geom::PathBuilder::new();
    b.push_rect(rect);
    if let Some(p) = b.finish() { s.set_stroke(None); s.set_fill(fill(c, a)); s.draw_path(&p); }
}

/// The font file behind a face.
fn font_file(face: &IDWriteFontFace) -> Option<(Vec<u8>, Vec<u8>)> {
    unsafe {
        let mut n = 0;
        face.GetFiles(&mut n, None).ok()?;
        if n != 1 { return None; }
        let mut f = [None];
        face.GetFiles(&mut n, Some(f.as_mut_ptr())).ok()?;
        let f = f[0].take()?;
        let (mut key, mut len) = (std::ptr::null_mut(), 0);
        f.GetReferenceKey(&mut key, &mut len).ok()?;
        let id = std::slice::from_raw_parts(key as *const u8, len as usize).to_vec();
        let s = f.GetLoader().ok()?.CreateStreamFromKey(key, len).ok()?;
        let size = s.GetFileSize().ok()?;
        let (mut p, mut c) = (std::ptr::null_mut(), std::ptr::null_mut());
        s.ReadFileFragment(&mut p, 0, size, &mut c).ok()?;
        let v = std::slice::from_raw_parts(p as *const u8, size as usize).to_vec();
        s.ReleaseFileFragment(c);
        Some((id, v))
    }
}

impl Out<'_> {
    fn font(&mut self, face: &IDWriteFontFace) -> Option<krilla::text::Font> {
        let key = face.as_raw() as usize;
        if let Some(f) = self.fonts.get(&key) { return f.clone(); }
        let f = (|| {
            let (id, bytes) = font_file(face)?;
            let data = self.files.entry(id).or_insert_with(|| bytes.into()).clone();
            let mut axes = Vec::new();
            if let Ok(v) = face.cast::<IDWriteFontFace5>() && unsafe { v.HasVariations() }.as_bool() {
                let mut a = vec![DWRITE_FONT_AXIS_VALUE::default(); unsafe { v.GetFontAxisValueCount() } as usize];
                if unsafe { v.GetFontAxisValues(&mut a) }.is_ok() { axes = a.iter().map(|x| (krilla::text::Tag::new(&x.axisTag.0.to_le_bytes()), x.value)).collect(); }
            }
            krilla::text::Font::new_variable(data, unsafe { face.GetIndex() }, &axes)
        })();
        self.fonts.insert(key, f.clone());
        f
    }

    fn image(&mut self, s: &mut krilla::surface::Surface, id: Id, r: [f32; 4]) {
        let d = self.d;
        let im = self.pics.entry(id).or_insert_with(|| {
            let m = d.media.get(&id)?;
            // turned photos and everything else through Windows, so they stand upright
            if m.ext == "png" && let Ok(i) = krilla::image::Image::from_png(m.bytes.clone().into(), true) { return Some(i); }
            let b = crate::draw::decode(&m.bytes, 3000)?;
            let px = b.px.chunks_exact(4).flat_map(|c| { let a = c[3].max(1) as u32; let u = |v: u8| (v as u32 * 255 / a).min(255) as u8; [u(c[2]), u(c[1]), u(c[0]), c[3]] }).collect();
            Some(krilla::image::Image::from_rgba8(px, b.w, b.h))
        }).clone();
        let (Some(i), Some(z)) = (im, krilla::geom::Size::from_wh(r[2], r[3])) else { return };
        s.push_transform(&krilla::geom::Transform::from_translate(r[0], r[1]));
        s.draw_image(i, z);
        s.pop();
    }

    fn text(&mut self, s: &mut krilla::surface::Surface, t: &Shaped, text: &str, x: f32, tops: impl Fn(usize) -> Option<f32>, alpha: f32) {
        let color = |p: Paint| match p { Paint::Auto => ([0x12, 0x12, 0x14], alpha), Paint::Text(c) => (c, alpha), Paint::Emoji(c, a) => (c, a * alpha) };
        for b in &t.bars { if let Some(top) = tops(b.line) { let (c, a) = color(b.paint); let l = &t.lines[b.line]; boxed(s, [x + b.x + l.dx, top + l.base + b.dy, b.w, b.h], c, a); } }
        for r in &t.runs {
            let Some(top) = tops(r.line) else { continue };
            let Some(font) = self.font(&r.face) else { continue };
            let l = &t.lines[r.line];
            let mut g: Vec<krilla::text::KrillaGlyph> = r.ids.iter().enumerate().map(|(i, id)| {
                let o = r.off.get(i).copied().unwrap_or_default();
                let c = r.clusters.get(i).cloned().unwrap_or(r.text.clone());
                krilla::text::KrillaGlyph::new(krilla::text::GlyphId::new(*id as u32), r.adv[i] / r.size, if r.rtl { -o.advanceOffset } else { o.advanceOffset } / r.size, o.ascenderOffset / r.size, 0.0, c, None)
            }).collect();
            let mut left = x + r.x + l.dx;
            // DirectWrite places right-to-left glyphs from their right end
            if r.rtl { left -= r.adv.iter().sum::<f32>(); g.reverse(); }
            let (c, a) = color(r.paint);
            let (y, sim) = (top + l.base + r.dy, unsafe { r.face.GetSimulations() });
            s.set_fill(fill(c, a));
            // bold and slanted looks the font doesn't have itself
            s.set_stroke((sim.0 & DWRITE_FONT_SIMULATIONS_BOLD.0 != 0).then(|| krilla::paint::Stroke { paint: krilla::color::rgb::Color::new(c[0], c[1], c[2]).into(), width: r.size / 32.0, ..Default::default() }));
            let slant = sim.0 & DWRITE_FONT_SIMULATIONS_OBLIQUE.0 != 0;
            s.push_transform(&krilla::geom::Transform::from_row(1.0, 0.0, if slant { -0.34 } else { 0.0 }, 1.0, left, y));
            s.draw_glyphs(krilla::geom::Point::from_xy(0.0, 0.0), &g, font, text, r.size, false);
            s.pop();
        }
        s.set_stroke(None);
    }

    fn page(&mut self, s: &mut krilla::surface::Surface, sh: &mut Shaper, n: usize, pdf: Option<&krilla::pdf::PdfDocument>) {
        let (d, l, pg) = (self.d, self.l, n as u32);
        let [w, h] = d.page_size(n);
        if n < d.pdf_pages.len() { if let (Some(p), Some(z)) = (pdf, krilla::geom::Size::from_wh(w, h)) { s.draw_pdf_page(p, z, n); } }
        else { self.sheet(s, w, h); }
        let on = |i: &&Arc<Item>| i.page == pg;
        for i in d.items.iter().filter(on) { if let Kind::Image { media, rect } = i.kind { self.image(s, media, rect); } }
        for i in d.items.iter().filter(on) { if let Kind::Stroke(k) = &i.kind && k.pen == Pen::Marker { self.ink(s, k); } }
        self.words(s, sh, pg, false);
        for i in d.items.iter().filter(on) { if let Kind::Text { rect, fill: Some(c) } = i.kind { boxed(s, rect, c, 1.0); } }
        self.words(s, sh, pg, true);
        for i in d.items.iter().filter(on) { if let Kind::Stroke(k) = &i.kind && k.pen != Pen::Marker { self.ink(s, k); } }
        if n >= d.pdf_pages.len() {
            let foot = match (d.page.numbers, d.page.footer.is_empty()) { (true, true) => (n + 1).to_string(), (true, false) => format!("{}   {}", d.page.footer, n + 1), _ => d.page.footer.clone() };
            let st = d.style(Style::Normal).into_owned();
            for (t, y) in [(d.page.header.clone(), 25.0), (foot, h - 38.0)] {
                if t.is_empty() { continue; }
                if let Some(x) = sh.label(&t, &st, 9.0, false) { let wide = x.rects(0, t.len()).iter().map(|r| r.1 + r.2).fold(0.0, f32::max); self.text(s, &x, &t, (w - wide) / 2.0, |_| Some(y), 0.65); }
            }
        }
        for r in l.rows.iter().filter(|r| r.page == pg) {
            if !d.tables.get(&r.table).is_some_and(|t| t.border) { continue; }
            const C: Rgb = [0xB8, 0xB8, 0xBE];
            for x in &r.xs { boxed(s, [x - 0.3, r.y, 0.6, r.h], C, 1.0); }
            for y in [r.y, r.y + r.h] { boxed(s, [r.xs[0], y - 0.3, r.xs[r.xs.len() - 1] - r.xs[0], 0.6], C, 1.0); }
        }
    }

    /// The paper's lines. Dark and cream paper stay on the screen: files are for printing too.
    fn sheet(&self, s: &mut krilla::surface::Surface, w: f32, h: f32) {
        const STEP: f32 = 22.0;
        const C: Rgb = [0x3A, 0x55, 0x88];
        let (nx, ny) = ((w / STEP) as i32, (h / STEP) as i32);
        match self.d.page.template {
            Template::Blank => {}
            Template::Lines => for y in 3..=ny { let y = y as f32 * STEP; if y < h - 24.0 { boxed(s, [28.0, y - 0.3, w - 56.0, 0.6], C, 0.2); } },
            Template::Grid => { for y in 1..=ny { boxed(s, [0.0, y as f32 * STEP - 0.25, w, 0.5], C, 0.16); } for x in 1..=nx { boxed(s, [x as f32 * STEP - 0.25, 0.0, 0.5, h], C, 0.16); } }
            Template::Dots => for y in 1..=ny { for x in 1..=nx { boxed(s, [x as f32 * STEP - 0.7, y as f32 * STEP - 0.7, 1.4, 1.4], C, 0.4); } },
        }
    }

    fn ink(&self, s: &mut krilla::surface::Surface, k: &Stroke) {
        let o = ink::outline(k);
        if let Some(p) = poly(o.iter().filter(|p| p.len() > 2).map(|p| &p[..])) { s.set_stroke(None); s.set_fill(fill(k.color, ink::opacity(k.pen))); s.draw_path(&p); }
    }

    fn words(&mut self, s: &mut krilla::surface::Surface, sh: &mut Shaper, pg: u32, boxes: bool) {
        let (d, l) = (self.d, self.l);
        if !boxes { for r in l.rows.iter().filter(|r| r.page == pg && r.row == 0) { if d.tables.get(&r.table).is_some_and(|t| t.header) { boxed(s, [r.xs[0], r.y, r.xs[r.xs.len() - 1] - r.xs[0], r.h], [0xEE, 0xF1, 0xF6], 1.0); } } }
        let numbers = d.numbers();
        for (i, q) in l.paras.iter().enumerate() {
            let (Some(p), Some(first), Some(last)) = (d.paras.get(i), q.lines.first(), q.lines.last()) else { continue };
            if matches!(p.place, Place::Box(_)) != boxes || first.0 > pg || last.0 < pg { continue; }
            let tops = |k: usize| q.lines.get(k).filter(|t| t.0 == pg).map(|t| t.1);
            for m in &q.shaped.marks { if let Some(top) = tops(m.line) && let Paint::Text(c) = m.paint { boxed(s, [q.x + m.x, top, m.w, q.shaped.lines[m.line].h], c, 1.0); } }
            for (k, t) in q.lines.iter().enumerate() {
                if t.0 != pg { continue; }
                if p.style == Style::Code { boxed(s, [q.x - 6.0, t.1, q.w + 12.0, q.shaped.lines[k].h + 0.3], [0xF3, 0xF4, 0xF6], 1.0); }
                if p.style == Style::Quote { boxed(s, [q.x - 12.0, t.1, 2.5, q.shaped.lines[k].h + 0.3], [0x9A, 0xA0, 0xAA], 1.0); }
            }
            let done = matches!(p.list, Some(List { kind: ListKind::Check, checked: true, .. }));
            self.text(s, &q.shaped, &p.text, q.x, tops, if done { 0.5 } else { 1.0 });
            for x in &q.shaped.pics { if let Some(top) = tops(x.line) { let li = &q.shaped.lines[x.line]; self.image(s, x.obj.media, [q.x + x.x + li.dx, top + li.base - x.obj.h, x.obj.w, x.obj.h]); } }
            if first.0 != pg { continue; }
            if let (Some(_), Some(li)) = (&q.marker, p.list) {
                let t = if li.kind == ListKind::Number { number_label(numbers[i], li.level) } else { BULLETS[li.level as usize % 3].to_string() };
                if let Some(m) = crate::layout::marker(sh, d, p, numbers[i]) {
                    let up = q.shaped.lines[0].base - m.lines[0].base;
                    self.text(s, &m, &t, q.x - 18.0 + if li.kind == ListKind::Bullet { 3.0 } else { 0.0 }, |_| Some(first.1 + up), 1.0);
                }
            }
            if let Some((_, r)) = l.check_box(d, i) {
                let line = |s: &mut krilla::surface::Surface, v: &[(f32, f32)], closed: bool, c: Rgb, width: f32| {
                    let mut b = krilla::geom::PathBuilder::new();
                    for (k, p) in v.iter().enumerate() { let (x, y) = (r[0] + r[2] * p.0, r[1] + r[3] * p.1); if k == 0 { b.move_to(x, y); } else { b.line_to(x, y); } }
                    if closed { b.close(); }
                    if let Some(p) = b.finish() { s.set_fill(None); s.set_stroke(Some(krilla::paint::Stroke { paint: krilla::color::rgb::Color::new(c[0], c[1], c[2]).into(), width, ..Default::default() })); s.draw_path(&p); s.set_stroke(None); }
                };
                line(s, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)], true, [0x70, 0x70, 0x76], 0.9);
                if done { line(s, &[(0.24, 0.52), (0.43, 0.72), (0.77, 0.3)], false, ACCENT, r[2] * 0.14); }
            }
        }
    }
}

pub fn export(e: &Editor, sh: &mut Shaper) -> Result<Vec<u8>, String> {
    let (d, l) = (&e.doc, &e.layout);
    let mut doc = krilla::Document::new();
    let pdf = match &d.pdf { Some(m) => Some(krilla::pdf::PdfDocument::new(Arc::new(krilla::pdf::Pdf::new(m.bytes.clone()).map_err(|_| "The PDF underneath is damaged.")?))), None => None };
    let mut o = Out { d, l, fonts: HashMap::new(), files: HashMap::new(), pics: HashMap::new() };
    for n in 0..l.pages {
        let [w, h] = d.page_size(n);
        let mut p = doc.start_page_with(krilla::page::PageSettings::from_wh(w, h).ok_or("The page size isn't possible in a PDF.")?);
        // links first: the surface keeps the page to itself
        for (i, q) in l.paras.iter().enumerate() {
            let Some(para) = d.paras.get(i) else { break };
            for (r, f) in para.runs() {
                let Some(u) = &f.link else { continue };
                for (k, x, w) in q.shaped.rects(r.start, r.end) {
                    if q.lines[k].0 as usize != n { continue; }
                    let Some(b) = krilla::geom::Rect::from_xywh(q.x + x, q.lines[k].1, w.max(0.1), q.shaped.lines[k].h) else { continue };
                    p.add_annotation(krilla::annotation::Annotation::new_link(krilla::annotation::LinkAnnotation::new(b, krilla::annotation::Target::Action(krilla::action::LinkAction::new(u.to_string()).into())), None));
                }
            }
        }
        let mut s = p.surface();
        o.page(&mut s, sh, n, pdf.as_ref());
        s.finish();
        p.finish();
    }
    // headings as bookmarks
    let mut heads = krilla::outline::Outline::new();
    let mut any = false;
    for (i, p) in d.paras.iter().enumerate() {
        if p.style.outline().is_none() || p.text.trim().is_empty() || p.place != Place::Body { continue; }
        let Some((pg, y)) = l.paras.get(i).map(|q| q.lines[0]) else { continue };
        heads.push_child(krilla::outline::OutlineNode::new(p.text.replace('\u{2028}', " "), krilla::destination::XyzDestination::new(pg as usize, krilla::geom::Point::from_xy(0.0, y))));
        any = true;
    }
    if any { doc.set_outline(heads); }
    doc.set_metadata(krilla::metadata::Metadata::new().title(e.name()).creator("Cosmos Notes".into()));
    doc.finish().map_err(|e| format!("{e:?}"))
}
