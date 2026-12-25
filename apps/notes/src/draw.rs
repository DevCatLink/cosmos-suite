//! Draws pages with Direct2D: into the window's texture, and into pictures (previews, ink for Word, printing).

use std::collections::HashMap;
use std::sync::Arc;

use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use cosmos_notes_core::*;

use crate::layout::Layout;
use crate::shaper::{Paint, Shaped, Shaper};

pub struct Bgra { pub w: u32, pub h: u32, pub px: Vec<u8> }

/// What of a page to draw, and how.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    /// Colours for the paper as it is in the app. Files and printing are always black on white.
    pub paper: Paper,
    pub sheet: bool,
    pub text: bool,
    pub items: bool,
    pub ink: bool,
    /// Items left out (they're being moved).
    pub skip: &'a [Id],
    pub selection: &'a [(u32, [f32; 4])],
    pub finds: &'a [(u32, [f32; 4])],
    /// Spelling mistakes and grammar mistakes.
    pub wrong: &'a [(u32, [f32; 4])],
    pub grammar: &'a [(u32, [f32; 4])],
    pub accent: Rgb,
}

impl Look<'_> {
    pub fn file() -> Look<'static> { Look { paper: Paper::White, sheet: true, text: true, items: true, ink: true, skip: &[], selection: &[], finds: &[], wrong: &[], grammar: &[], accent: [0; 3] } }
}

pub struct Draw {
    factory: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    round: ID2D1StrokeStyle1,
    /// Outlines of pen lines, by the item's address (which is kept, so it stays its own).
    ink: HashMap<usize, (Arc<Item>, ID2D1PathGeometry, bool)>,
    pics: HashMap<(usize, Id), Option<ID2D1Bitmap1>>,
    /// Pages of the PDF underneath, by page: width in pixels and picture.
    pub pdf: HashMap<usize, (u32, ID2D1Bitmap1)>,
}

fn v(x: f32, y: f32) -> Vector2 { Vector2 { x, y } }
fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F { D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h } }
fn col(c: Rgb, a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c[0] as f32 / 255.0, g: c[1] as f32 / 255.0, b: c[2] as f32 / 255.0, a } }
pub fn at(k: f32, x: f32, y: f32) -> Matrix3x2 { Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: x, m32: y } }

/// A colour as it shows on this paper: dark ink turns light on dark paper, and stays the same colour otherwise.
pub fn on_paper(c: Rgb, paper: Paper) -> Rgb {
    if paper != Paper::Dark { return c; }
    let f = c.map(|v| v as f32 / 255.0);
    let (hi, lo) = (f[0].max(f[1]).max(f[2]), f[0].min(f[1]).min(f[2]));
    let l = (hi + lo) / 2.0;
    if l >= 0.55 { return c; }
    // the same hue, as light as it was dark (black becomes white, blue a light blue)
    let to = if hi - lo < 0.12 { 1.0 - l * 0.9 } else { 0.72 - l * 0.15 };
    let out = f.map(|v| if hi - lo < 1e-3 { to } else { let s = (v - l) / l.min(1.0 - l).max(1e-3); to + s * (1.0 - to) });
    out.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8)
}
fn auto(paper: Paper) -> Rgb { if paper == Paper::Dark { [0xF0, 0xF0, 0xF2] } else { [0x12, 0x12, 0x14] } }

impl Draw {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Draw> {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi: IDXGIDevice = device.cast()?;
            let dc = factory.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc.CreateSolidColorBrush(&col([0; 3], 1.0), None)?;
            let round = factory.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 4.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0, transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL }, None)?;
            Ok(Draw { factory, dc, brush, device: device.clone(), ctx: ctx.clone(), round, ink: HashMap::new(), pics: HashMap::new(), pdf: HashMap::new() })
        }
    }

    /// A texture to draw into, for Direct2D and (as `ID3D11ShaderResourceView`) for the window.
    pub fn target(&self, w: u32, h: u32) -> Result<(ID3D11Texture2D, ID2D1Bitmap1)> {
        unsafe {
            let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, ..Default::default() };
            let mut t = None;
            self.device.CreateTexture2D(&d, None, Some(&mut t))?;
            let t = t.ok_or(E_FAIL)?;
            let s: IDXGISurface = t.cast()?;
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) };
            Ok((t, self.dc.CreateBitmapFromDxgiSurface(&s, Some(&p))?))
        }
    }

    pub fn view(&self, t: &ID3D11Texture2D) -> Option<ID3D11ShaderResourceView> { let mut v = None; unsafe { self.device.CreateShaderResourceView(t, None, Some(&mut v)).ok()?; } v }

    pub fn begin(&self, b: &ID2D1Bitmap1, clear: Option<[f32; 4]>) {
        unsafe {
            self.dc.SetTarget(b);
            self.dc.BeginDraw();
            self.dc.SetTransform(&at(1.0, 0.0, 0.0));
            if let Some([r, g, b, a]) = clear { self.dc.Clear(Some(&D2D1_COLOR_F { r, g, b, a })); }
        }
    }
    pub fn end(&self) -> bool { unsafe { let r = self.dc.EndDraw(None, None); self.dc.SetTarget(None::<&ID2D1Image>); r.is_ok() } }

    /// Draw into memory instead of the window. None when the graphics chip can't (too big).
    pub fn picture(&mut self, w: u32, h: u32, clear: [f32; 4], f: impl FnOnce(&mut Draw)) -> Option<Bgra> {
        let (tex, bmp) = self.target(w, h).ok()?;
        self.begin(&bmp, Some(clear));
        f(self);
        if !self.end() { return None; }
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            d.Usage = D3D11_USAGE_STAGING;
            d.BindFlags = 0;
            d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut s = None;
            self.device.CreateTexture2D(&d, None, Some(&mut s)).ok()?;
            let s: ID3D11Texture2D = s?;
            self.ctx.CopyResource(&s, &tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize { px.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w as usize * 4)); }
            self.ctx.Unmap(&s, 0);
            Some(Bgra { w, h, px })
        }
    }

    pub fn bitmap(&self, b: &Bgra) -> Option<ID2D1Bitmap1> {
        let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: b.w, height: b.h }, Some(b.px.as_ptr() as _), b.w * 4, &p).ok() }
    }

    fn set(&self, c: Rgb, a: f32) -> &ID2D1SolidColorBrush { unsafe { self.brush.SetColor(&col(c, 1.0)); self.brush.SetOpacity(a); } &self.brush }
    pub fn fill(&self, r: [f32; 4], c: Rgb, a: f32) { unsafe { self.dc.FillRectangle(&rect(r[0], r[1], r[2], r[3]), self.set(c, a)); } }
    fn line(&self, a: Vector2, b: Vector2, c: Rgb, al: f32, w: f32) { unsafe { self.dc.DrawLine(a, b, self.set(c, al), w, None); } }

    fn media(&mut self, d: &Doc, id: Id) -> Option<ID2D1Bitmap1> {
        let m = d.media.get(&id)?;
        let key = (Arc::as_ptr(m) as usize, id);
        if let Some(b) = self.pics.get(&key) { return b.clone(); }
        let b = decode(&m.bytes, 2600).and_then(|b| self.bitmap(&b));
        if self.pics.len() > 60 { self.pics.clear(); }
        self.pics.insert(key, b.clone());
        b
    }

    pub fn image(&mut self, d: &Doc, id: Id, r: [f32; 4]) {
        match self.media(d, id) {
            Some(b) => unsafe { self.dc.DrawBitmap(&b, Some(&rect(r[0], r[1], r[2], r[3])), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None); },
            None => self.fill(r, [0x90, 0x90, 0x98], 0.3),
        }
    }

    fn geometry(&self, s: &Stroke) -> Option<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry().ok()?.cast::<ID2D1PathGeometry>().ok()?;
            let k = g.Open().ok()?;
            k.SetFillMode(D2D1_FILL_MODE_WINDING);
            for p in ink::outline(s) {
                let Some(f) = p.first() else { continue };
                k.BeginFigure(v(f[0], f[1]), D2D1_FIGURE_BEGIN_FILLED);
                for q in &p[1..] { k.AddLine(v(q[0], q[1])); }
                k.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            k.Close().ok()?;
            Some(g)
        }
    }

    /// A line that is being drawn: not kept.
    pub fn stroke(&self, s: &Stroke, paper: Paper) { if let Some(g) = self.geometry(s) { unsafe { self.dc.FillGeometry(&g, self.set(on_paper(s.color, paper), ink::opacity(s.pen)), None); } } }

    pub fn item_ink(&mut self, i: &Arc<Item>, paper: Paper) {
        let Kind::Stroke(s) = &i.kind else { return };
        let key = Arc::as_ptr(i) as usize;
        if !self.ink.contains_key(&key) { let Some(g) = self.geometry(s) else { return }; self.ink.insert(key, (i.clone(), g, true)); }
        let e = self.ink.get_mut(&key).unwrap();
        e.2 = true;
        let g = e.1.clone();
        unsafe { self.dc.FillGeometry(&g, self.set(on_paper(s.color, paper), ink::opacity(s.pen)), None); }
    }

    /// Outlines that weren't drawn since the last call are dropped once there are many.
    pub fn tidy(&mut self) { if self.ink.len() > 6000 { self.ink.retain(|_, e| std::mem::take(&mut e.2)); } }

    pub fn text(&self, s: &Shaped, x: f32, tops: impl Fn(usize) -> Option<f32>, paper: Paper, alpha: f32) {
        let color = |p: Paint| match p { Paint::Auto => (auto(paper), alpha), Paint::Text(c) => (on_paper(c, paper), alpha), Paint::Emoji(c, a) => (c, a * alpha) };
        for r in &s.runs {
            let l = &s.lines[r.line];
            let Some(top) = tops(r.line) else { continue };
            let (c, a) = color(r.paint);
            let g = DWRITE_GLYPH_RUN { fontFace: std::mem::ManuallyDrop::new(Some(r.face.clone())), fontEmSize: r.size, glyphCount: r.ids.len() as u32, glyphIndices: r.ids.as_ptr(), glyphAdvances: r.adv.as_ptr(),
                glyphOffsets: if r.off.is_empty() { std::ptr::null() } else { r.off.as_ptr() }, isSideways: false.into(), bidiLevel: r.rtl as u32 };
            unsafe {
                self.dc.DrawGlyphRun(v(x + r.x + l.dx, top + l.base + r.dy), &g, None, self.set(c, a), DWRITE_MEASURING_MODE_NATURAL);
                drop(std::mem::ManuallyDrop::into_inner(g.fontFace));
            }
        }
        for b in &s.bars { let Some(top) = tops(b.line) else { continue }; let (c, a) = color(b.paint); let l = &s.lines[b.line]; self.fill([x + b.x + l.dx, top + l.base + b.dy, b.w, b.h], c, a); }
    }

    /// The paper with its lines, and the page of the PDF.
    fn sheet(&self, d: &Doc, page: usize, paper: Paper) {
        let [w, h] = d.page_size(page);
        self.fill([0.0, 0.0, w, h], paper.color(), 1.0);
        if page < d.pdf_pages.len() {
            self.fill([0.0, 0.0, w, h], [255; 3], 1.0);
            if let Some((_, b)) = self.pdf.get(&page) { unsafe { self.dc.DrawBitmap(b, Some(&rect(0.0, 0.0, w, h)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None); } }
            return;
        }
        let (c, a) = if paper == Paper::Dark { ([255; 3], 0.13) } else { ([0x3A, 0x55, 0x88], 0.2) };
        const STEP: f32 = 22.0;
        let (nx, ny) = ((w / STEP) as i32, (h / STEP) as i32);
        match d.page.template {
            Template::Blank => {}
            Template::Lines => for y in 3..=ny { let y = y as f32 * STEP; if y < h - 24.0 { self.line(v(28.0, y), v(w - 28.0, y), c, a, 0.6); } },
            Template::Grid => { for y in 1..=ny { self.line(v(0.0, y as f32 * STEP), v(w, y as f32 * STEP), c, a * 0.8, 0.5); } for x in 1..=nx { self.line(v(x as f32 * STEP, 0.0), v(x as f32 * STEP, h), c, a * 0.8, 0.5); } }
            Template::Dots => for y in 1..=ny { for x in 1..=nx { unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: v(x as f32 * STEP, y as f32 * STEP), radiusX: 0.8, radiusY: 0.8 }, self.set(c, a * 2.0)); } } },
        }
    }

    /// Everything on one page; the transform puts the page's top left corner in place.
    pub fn page(&mut self, d: &Doc, l: &Layout, sh: &mut Shaper, page: usize, t: Matrix3x2, look: &Look) {
        let paper = if page < d.pdf_pages.len() { Paper::White } else { look.paper };
        let pg = page as u32;
        unsafe { self.dc.SetTransform(&t); }
        let [w, h] = d.page_size(page);
        unsafe { self.dc.PushAxisAlignedClip(&rect(0.0, 0.0, w, h), D2D1_ANTIALIAS_MODE_ALIASED); }
        if look.sheet { self.sheet(d, page, paper); }
        let items: Vec<Arc<Item>> = d.items.iter().filter(|i| i.page == pg && !look.skip.contains(&i.id)).cloned().collect();
        if look.items { for i in &items { if let Kind::Image { media, rect } = i.kind { self.image(d, media, rect); } } }
        // the highlighter lies under the text
        if look.ink { for i in &items { if matches!(&i.kind, Kind::Stroke(s) if s.pen == Pen::Marker) { self.item_ink(i, paper); } } }
        if look.text { self.words(d, l, sh, pg, paper, look, false); }
        if look.items {
            for i in &items { if let Kind::Text { rect, fill: Some(c) } = i.kind { unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: self::rect(rect[0], rect[1], rect[2], rect[3]), radiusX: 5.0, radiusY: 5.0 }, self.set(if paper == Paper::Dark { c.map(|v| (v as f32 * 0.32) as u8) } else { c }, 1.0)); } } }
            self.words(d, l, sh, pg, paper, look, true);
        }
        if look.ink { for i in &items { if matches!(&i.kind, Kind::Stroke(s) if s.pen != Pen::Marker) { self.item_ink(i, paper); } } }
        unsafe { self.dc.PopAxisAlignedClip(); }
    }

    fn words(&mut self, d: &Doc, l: &Layout, sh: &mut Shaper, pg: u32, paper: Paper, look: &Look, boxes: bool) {
        if !boxes {
            for r in l.rows.iter().filter(|r| r.page == pg) {
                let Some(t) = d.tables.get(&r.table) else { continue };
                let (x0, x1) = (r.xs[0], r.xs[r.xs.len() - 1]);
                if t.header && r.row == 0 { self.fill([x0, r.y, x1 - x0, r.h], if paper == Paper::Dark { [0x2C, 0x2E, 0x34] } else { [0xEE, 0xF1, 0xF6] }, 1.0); }
            }
        }
        for (list, c, a) in [(look.finds, [0xFF, 0xC4, 0x2E], 0.45), (look.selection, look.accent, 0.28)] { for (p, r) in list { if *p == pg { self.fill(*r, c, if boxes { 0.0 } else { a }); } } }
        for (i, q) in l.paras.iter().enumerate() {
            let (Some(first), Some(last)) = (q.lines.first(), q.lines.last()) else { continue };
            let Some(p) = d.paras.get(i) else { break };
            if matches!(p.place, Place::Box(b) if look.skip.contains(&b)) || matches!(p.place, Place::Box(_)) != boxes { continue; }
            if first.0 > pg { if p.place == Place::Body { break; } continue; }
            if last.0 < pg { continue; }
            let tops = |k: usize| q.lines.get(k).filter(|t| t.0 == pg).map(|t| t.1);
            for m in &q.shaped.marks { if let Some(top) = tops(m.line) && let Paint::Text(c) = m.paint { self.fill([q.x + m.x, top, m.w, q.shaped.lines[m.line].h], c, if paper == Paper::Dark { 0.4 } else { 1.0 }); } }
            if p.style == Style::Code { for (k, t) in q.lines.iter().enumerate() { if t.0 == pg { self.fill([q.x - 6.0, t.1, q.w + 12.0, q.shaped.lines[k].h + 0.3], if paper == Paper::Dark { [0x2A, 0x2A, 0x2E] } else { [0xF3, 0xF4, 0xF6] }, 1.0); } } }
            if p.style == Style::Quote { for (k, t) in q.lines.iter().enumerate() { if t.0 == pg { self.fill([q.x - 12.0, t.1, 2.5, q.shaped.lines[k].h + 0.3], look_accent(look), 0.8); } } }
            let done = matches!(p.list, Some(List { kind: ListKind::Check, checked: true, .. }));
            self.text(&q.shaped, q.x, tops, paper, if done { 0.5 } else { 1.0 });
            for x in &q.shaped.pics { if let Some(top) = tops(x.line) { let li = &q.shaped.lines[x.line]; self.image(d, x.obj.media, [q.x + x.x + li.dx, top + li.base - x.obj.h, x.obj.w, x.obj.h]); } }
            if first.0 == pg {
                if let Some(m) = &q.marker {
                    // numbers and bullets stand on the line of the text
                    let up = q.shaped.lines[0].base - m.lines[0].base;
                    self.text(m, q.x - 18.0 + if p.list.is_some_and(|l| l.kind == ListKind::Bullet) { 3.0 } else { 0.0 }, |_| Some(first.1 + up), paper, 1.0);
                }
                if let Some((_, r)) = l.check_box(d, i) { self.check(r, done, paper, look_accent(look)); }
            }
        }
        for (list, c) in [(look.wrong, [0xE8, 0x3A, 0x3A]), (look.grammar, [0x2F, 0x7B, 0xF0])] { for (p, r) in list { if *p == pg && !boxes { self.wave(r, c); } } }
        if !boxes {
            let [w, h] = d.page_size(pg as usize);
            // header, footer and page number; a PDF keeps its own
            if pg as usize >= d.pdf_pages.len() {
                let st = d.style(Style::Normal).into_owned();
                let foot = match (d.page.numbers, d.page.footer.is_empty()) { (true, true) => (pg + 1).to_string(), (true, false) => format!("{}   {}", d.page.footer, pg + 1), _ => d.page.footer.clone() };
                for (t, y) in [(d.page.header.clone(), 25.0), (foot, h - 38.0)] {
                    if t.is_empty() { continue; }
                    if let Some(s) = sh.label(&t, &st, 9.0, false) { let wide = s.rects(0, t.len()).iter().map(|r| r.1 + r.2).fold(0.0, f32::max); self.text(&s, (w - wide) / 2.0, |_| Some(y), paper, 0.65); }
                }
            }
            // borders last, over marked text
            let c = if paper == Paper::Dark { [0x5A, 0x5A, 0x60] } else { [0xB8, 0xB8, 0xBE] };
            for r in l.rows.iter().filter(|r| r.page == pg) {
                if !d.tables.get(&r.table).is_some_and(|t| t.border) { continue; }
                let (x0, x1) = (r.xs[0], r.xs[r.xs.len() - 1]);
                for x in &r.xs { self.line(v(*x, r.y), v(*x, r.y + r.h), c, 1.0, 0.6); }
                for y in [r.y, r.y + r.h] { self.line(v(x0, y), v(x1, y), c, 1.0, 0.6); }
            }
        }
    }

    fn check(&self, r: [f32; 4], on: bool, paper: Paper, accent: Rgb) {
        let rr = D2D1_ROUNDED_RECT { rect: rect(r[0], r[1], r[2], r[3]), radiusX: r[2] * 0.28, radiusY: r[2] * 0.28 };
        unsafe {
            if !on { self.dc.DrawRoundedRectangle(&rr, self.set(auto(paper), 0.6), 1.0, None); return; }
            self.dc.FillRoundedRectangle(&rr, self.set(accent, 1.0));
            let p = |x: f32, y: f32| v(r[0] + r[2] * x, r[1] + r[3] * y);
            self.set([255; 3], 1.0);
            self.dc.DrawLine(p(0.24, 0.52), p(0.43, 0.72), &self.brush, r[2] * 0.12, &self.round);
            self.dc.DrawLine(p(0.43, 0.72), p(0.77, 0.3), &self.brush, r[2] * 0.12, &self.round);
        }
    }

    /// Waves under mistakes.
    fn wave(&self, r: &[f32; 4], c: Rgb) {
        let y = r[1] + r[3] - 1.6;
        let (mut x, mut up) = (r[0], false);
        while x < r[0] + r[2] { let n = (x + 1.8).min(r[0] + r[2]); self.line(v(x, y + if up { -0.7 } else { 0.7 }), v(n, y + if up { 0.7 } else { -0.7 }), c, 0.9, 0.7); x = n; up = !up; }
    }
}

fn look_accent(l: &Look) -> Rgb { if l.accent == [0; 3] { [0x5B, 0x5F, 0x66] } else { l.accent } }

/// Any picture Windows can read, upright, at most `max` pixels on its longer side.
pub fn decode(bytes: &[u8], max: u32) -> Option<Bgra> {
    use galaxy_picker::wic;
    unsafe {
        let f = wic::open_memory(bytes).ok()?.GetFrame(0).ok()?;
        let o = wic::orientation(&f);
        let b = wic::decode(&f, u32::MAX, max, o).ok()?;
        Some(Bgra { w: b.w, h: b.h, px: b.px })
    }
}

/// Premultiplied pixels as a PNG.
pub fn png(b: &Bgra) -> Option<Vec<u8>> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{STATFLAG_NONAME, STREAM_SEEK_SET};
    unsafe {
        let f = galaxy_picker::wic::factory().ok()?;
        let s = CreateStreamOnHGlobal(Default::default(), true).ok()?;
        let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?;
        e.Initialize(&s, WICBitmapEncoderNoCache).ok()?;
        let (mut fr, mut o) = (None, None);
        e.CreateNewFrame(&mut fr, &mut o).ok()?;
        let fr = fr?;
        fr.Initialize(o.as_ref()).ok()?;
        fr.SetSize(b.w, b.h).ok()?;
        let mut pf = GUID_WICPixelFormat32bppBGRA;
        fr.SetPixelFormat(&mut pf).ok()?;
        let src = f.CreateBitmapFromMemory(b.w, b.h, &GUID_WICPixelFormat32bppPBGRA, b.w * 4, &b.px).ok()?;
        let c = f.CreateFormatConverter().ok()?;
        c.Initialize(&src, &pf, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        fr.WriteSource(&c, std::ptr::null()).ok()?;
        fr.Commit().ok()?;
        e.Commit().ok()?;
        let mut st = Default::default();
        s.Stat(&mut st, STATFLAG_NONAME).ok()?;
        let mut v = vec![0u8; st.cbSize as usize];
        s.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut got = 0;
        s.Read(v.as_mut_ptr() as _, v.len() as u32, Some(&mut got)).ok().ok()?;
        v.truncate(got as usize);
        Some(v)
    }
}
