//! Vector drawing on the GPU with Direct2D (shapes, mask paths) and DirectWrite (text).
//! Everything is drawn straight into composition-space render targets with the layer's full
//! transform, so vectors stay crisp at any scale (AE's "continuous rasterisation").

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::core::{HSTRING, Interface, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::model::*;

pub struct D2d {
    factory: ID2D1Factory1,
    dc: ID2D1DeviceContext,
    dw: IDWriteFactory,
    brush: ID2D1SolidColorBrush,
}

fn v2(p: [f32; 2]) -> Vector2 { Vector2 { x: p[0], y: p[1] } }
fn mat(m: &Affine) -> Matrix3x2 { Matrix3x2 { m11: m.a, m12: m.b, m21: m.c, m22: m.d, m31: m.tx, m32: m.ty } }
fn col(c: V4) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] } }

/// Text laid out in layer space: the alignment point is at the origin, on the first baseline.
pub struct TextLayout { pub layout: IDWriteTextLayout, pub origin: [f32; 2], pub bounds: [f32; 4] }

impl D2d {
    pub fn new(device: &ID3D11Device) -> windows::core::Result<Self> {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi: IDXGIDevice = device.cast()?;
            let dev = factory.CreateDevice(&dxgi)?;
            let dc = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // grayscale AA: ClearType needs an opaque target, ours has alpha
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let brush = dc.CreateSolidColorBrush(&col([1.0; 4]), None)?;
            Ok(D2d { factory, dc, dw, brush })
        }
    }

    /// A D2D bitmap wrapping a render-target texture (cached by the caller).
    pub fn target(&self, tex: &ID3D11Texture2D) -> Option<ID2D1Bitmap1> {
        unsafe {
            let surf: IDXGISurface = tex.cast().ok()?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0, dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            self.dc.CreateBitmapFromDxgiSurface(&surf, Some(&props)).ok()
        }
    }

    pub fn begin(&self, bmp: &ID2D1Bitmap1) {
        unsafe {
            self.dc.SetTarget(bmp);
            self.dc.BeginDraw();
            self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
        }
    }

    pub fn end(&self) {
        unsafe {
            let _ = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None::<&ID2D1Image>);
        }
    }

    fn set(&self, m: &Affine, c: V4) {
        unsafe {
            self.dc.SetTransform(&mat(m));
            self.brush.SetColor(&col([c[0], c[1], c[2], 1.0]));
            self.brush.SetOpacity(c[3].clamp(0.0, 1.0));
        }
    }

    fn path(&self, pts: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1Geometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry().ok()?;
            let sink = g.Open().ok()?;
            pts(&sink);
            sink.Close().ok()?;
            g.cast().ok()
        }
    }

    fn shape_geometry(&self, s: &ShapeData, lt: f64) -> Option<ID2D1Geometry> {
        let sz = s.size.at2(lt);
        let (rx, ry) = (sz[0].abs() * 0.5, sz[1].abs() * 0.5);
        unsafe {
            match s.kind {
                ShapeKind::Rect => {
                    let r = s.round.at1(lt).clamp(0.0, rx.min(ry));
                    let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: -rx, top: -ry, right: rx, bottom: ry }, radiusX: r, radiusY: r };
                    self.factory.CreateRoundedRectangleGeometry(&rr).ok()?.cast().ok()
                }
                ShapeKind::Ellipse => {
                    let e = D2D1_ELLIPSE { point: v2([0.0, 0.0]), radiusX: rx, radiusY: ry };
                    self.factory.CreateEllipseGeometry(&e).ok()?.cast().ok()
                }
                ShapeKind::Polygon | ShapeKind::Star => {
                    let n = s.points.at1(lt).round().clamp(3.0, 100.0) as usize;
                    let star = s.kind == ShapeKind::Star;
                    let inner = (s.inner.at1(lt) / 100.0).clamp(0.0, 1.0);
                    let count = if star { n * 2 } else { n };
                    let pts: Vec<[f32; 2]> = (0..count).map(|i| {
                        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / count as f32;
                        let k = if star && i % 2 == 1 { inner } else { 1.0 };
                        [a.cos() * rx * k, a.sin() * ry * k]
                    }).collect();
                    self.path(|sink| {
                        sink.BeginFigure(v2(pts[0]), D2D1_FIGURE_BEGIN_FILLED);
                        for p in &pts[1..] { sink.AddLine(v2(*p)); }
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    })
                }
            }
        }
    }

    /// Draw a shape layer's contents (layer origin = shape centre) with transform `m`.
    pub fn draw_shape(&self, s: &ShapeData, lt: f64, m: &Affine) {
        let Some(g) = self.shape_geometry(s, lt) else { return };
        unsafe {
            if s.fill_on {
                self.set(m, s.fill.at(lt));
                self.dc.FillGeometry(&g, &self.brush, None);
            }
            let sw = s.stroke_w.at1(lt);
            if s.stroke_on && sw > 0.0 {
                self.set(m, s.stroke.at(lt));
                let (t0, t1) = (s.trim_start.at1(lt).clamp(0.0, 100.0), s.trim_end.at1(lt).clamp(0.0, 100.0));
                let (t0, t1) = (t0.min(t1), t0.max(t1));
                let mut props = D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 4.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                };
                let style = if t0 > 0.0 || t1 < 100.0 {
                    if t1 - t0 <= 0.01 { return; }
                    // trim paths: one dash as long as the visible part, then a gap longer than the outline
                    let len = g.ComputeLength(None, 0.25).unwrap_or(0.0);
                    if len <= 0.0 { return; }
                    props.dashStyle = D2D1_DASH_STYLE_CUSTOM;
                    props.dashOffset = -(t0 / 100.0 * len) / sw;
                    let dashes = [((t1 - t0) / 100.0 * len) / sw, len / sw + 2.0];
                    self.factory.CreateStrokeStyle(&props, Some(&dashes)).ok()
                } else {
                    self.factory.CreateStrokeStyle(&props, None).ok()
                }.map(ID2D1StrokeStyle::from);
                self.dc.DrawGeometry(&g, &self.brush, sw, style.as_ref());
            }
        }
    }

    fn format(&self, t: &TextData, size: f32) -> Option<IDWriteTextFormat> {
        unsafe {
            let weight = if t.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let style = if t.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
            let family = if t.font.trim().is_empty() { "Segoe UI" } else { t.font.as_str() };
            let f = self.dw.CreateTextFormat(&HSTRING::from(family), None, weight, style, DWRITE_FONT_STRETCH_NORMAL, size.max(1.0), w!("en-us")).ok()?;
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            Some(f)
        }
    }

    /// Lay out a text layer at layer time `lt`.
    pub fn layout(&self, t: &TextData, lt: f64) -> Option<TextLayout> {
        let size = t.size.at1(lt).max(1.0);
        let fmt = self.format(t, size)?;
        let text: Vec<u16> = if t.text.is_empty() { " ".encode_utf16().collect() } else { t.text.encode_utf16().collect() };
        const BOX: f32 = 100_000.0;
        unsafe {
            let spacing = size * t.leading.at1(lt).max(10.0) / 100.0;
            let _ = fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, spacing, spacing * 0.8);
            let _ = fmt.SetTextAlignment(match t.align { Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING, Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER, Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING });
            let layout = self.dw.CreateTextLayout(&text, &fmt, BOX, BOX).ok()?;
            let tracking = t.tracking.at1(lt) * size / 1000.0;
            if tracking != 0.0 {
                if let Ok(l1) = layout.cast::<IDWriteTextLayout1>() {
                    let _ = l1.SetCharacterSpacing(0.0, tracking, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: text.len() as u32 });
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m).ok()?;
            // the alignment point (left / centre / right of the block) sits on the first baseline
            let ax = match t.align { Align::Left => m.left, Align::Center => m.left + m.width * 0.5, Align::Right => m.left + m.width };
            let baseline = spacing * 0.8;
            let origin = [-ax, -baseline];
            let bounds = [m.left - ax, m.top - baseline, m.left - ax + m.width, m.top - baseline + m.height];
            Some(TextLayout { layout, origin, bounds })
        }
    }

    /// Draw a text layer. Returns its bounds in layer space.
    pub fn draw_text(&self, t: &TextData, lt: f64, m: &Affine) -> Option<[f32; 4]> {
        let tl = self.layout(t, lt)?;
        let color = t.color.at(lt);
        unsafe {
            match &t.animator {
                None => {
                    self.set(m, color);
                    self.dc.DrawTextLayout(v2(tl.origin), &tl.layout, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                Some(a) => self.draw_chars(t, a, &tl, lt, m, color),
            }
        }
        Some(tl.bounds)
    }

    /// Per-character animator: every character is drawn on its own with the range selector's
    /// share of the animated offsets (position, scale, rotation, opacity).
    fn draw_chars(&self, t: &TextData, a: &TextAnimator, tl: &TextLayout, lt: f64, m: &Affine, color: V4) {
        let units: Vec<u16> = t.text.encode_utf16().collect();
        let n = units.len().max(1) as f32;
        let off = a.offset.at1(lt);
        let (mut s, mut e) = ((a.start.at1(lt) + off) / 100.0 * n, (a.end.at1(lt) + off) / 100.0 * n);
        if s > e { std::mem::swap(&mut s, &mut e); }
        let (dp, sc, rot, op) = (a.pos.at2(lt), a.scale.at1(lt) / 100.0, a.rot.at1(lt), a.opacity.at1(lt) / 100.0);
        let size = t.size.at1(lt).max(1.0);
        let Some(fmt) = self.format(t, size) else { return };
        unsafe {
            let spacing = size * t.leading.at1(lt).max(10.0) / 100.0;
            let _ = fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, spacing, spacing * 0.8);
            let mut i = 0;
            while i < units.len() {
                // keep surrogate pairs together
                let len = if (0xD800..0xDC00).contains(&units[i]) && i + 1 < units.len() { 2 } else { 1 };
                let ch = &units[i..i + len];
                if ch[0] == b'\n' as u16 || ch[0] == b'\r' as u16 || ch[0] == b' ' as u16 { i += len; continue; }
                let (mut x, mut y) = (0.0f32, 0.0f32);
                let mut hm = DWRITE_HIT_TEST_METRICS::default();
                if tl.layout.HitTestTextPosition(i as u32, false, &mut x, &mut y, &mut hm).is_err() { i += len; continue; }
                let k = ((i as f32 + 1.0).min(e) - (i as f32).max(s)).clamp(0.0, 1.0);
                let Ok(cl) = self.dw.CreateTextLayout(ch, &fmt, 10_000.0, 10_000.0) else { i += len; continue };
                let (px, py) = (tl.origin[0] + x, tl.origin[1] + hm.top);
                let (cx, cy) = (px + hm.width * 0.5, py + hm.height * 0.5);
                let local = Affine::translate(cx + dp[0] * k, cy + dp[1] * k)
                    .mul(&Affine::rotate_deg(rot * k))
                    .mul(&Affine::scale(1.0 + (sc - 1.0) * k, 1.0 + (sc - 1.0) * k))
                    .mul(&Affine::translate(-cx, -cy));
                let mut c = color;
                c[3] *= 1.0 + (op - 1.0) * k;
                if c[3] > 0.001 {
                    self.set(&m.mul(&local), c);
                    self.dc.DrawTextLayout(v2([px, py]), &cl, &self.brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                i += len;
            }
        }
    }

    /// Fill a closed mask path (layer space) in white, grown or shrunk by `expansion` pixels.
    pub fn fill_mask(&self, mk: &Mask, expansion: f32, m: &Affine) {
        if mk.verts.len() < 2 || !mk.closed { return; }
        let v = &mk.verts;
        let Some(g) = self.path(|sink| unsafe {
            sink.BeginFigure(v2(v[0].p), D2D1_FIGURE_BEGIN_FILLED);
            for i in 0..v.len() {
                let (a, b) = (&v[i], &v[(i + 1) % v.len()]);
                let seg = D2D1_BEZIER_SEGMENT {
                    point1: v2([a.p[0] + a.o[0], a.p[1] + a.o[1]]),
                    point2: v2([b.p[0] + b.i[0], b.p[1] + b.i[1]]),
                    point3: v2(b.p),
                };
                sink.AddBezier(&seg);
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }) else { return };
        unsafe {
            self.set(m, [1.0; 4]);
            self.dc.FillGeometry(&g, &self.brush, None);
            if expansion.abs() > 0.01 {
                let props = D2D1_STROKE_STYLE_PROPERTIES1 {
                    startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 4.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0,
                    transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL,
                };
                let style = self.factory.CreateStrokeStyle(&props, None).ok().map(ID2D1StrokeStyle::from);
                if expansion < 0.0 {
                    // shrink: erase a band along the outline
                    self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                    self.brush.SetOpacity(0.0);
                }
                self.dc.DrawGeometry(&g, &self.brush, expansion.abs() * 2.0, style.as_ref());
                self.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            }
        }
    }

    /// Installed font families (sorted) for the text font picker.
    pub fn font_families(&self) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut fc = None;
            if self.dw.GetSystemFontCollection(&mut fc, false).is_err() { return out; }
            let Some(fc) = fc else { return out };
            for i in 0..fc.GetFontFamilyCount() {
                let Ok(fam) = fc.GetFontFamily(i) else { continue };
                let Ok(names) = fam.GetFamilyNames() else { continue };
                let (mut idx, mut exists) = (0u32, windows::core::BOOL(0));
                let _ = names.FindLocaleName(w!("en-us"), &mut idx, &mut exists);
                if !exists.as_bool() { idx = 0; }
                let Ok(n) = names.GetStringLength(idx) else { continue };
                let mut buf = vec![0u16; n as usize + 1];
                if names.GetString(idx, &mut buf).is_ok() { out.push(String::from_utf16_lossy(&buf[..n as usize])); }
            }
        }
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup();
        out
    }
}
