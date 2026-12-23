//! Titles: Direct2D/DirectWrite draw text into a GPU texture that is cached until the title changes.

use std::collections::HashMap;

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::core::{Interface, w};

use crate::gfx::RenderTarget;
use crate::model::{Title, TitleStyle};

pub struct TitleCache {
    d2d: Option<ID2D1Factory>,
    dw: Option<IDWriteFactory>,
    entries: HashMap<u32, (String, RenderTarget)>,
}

fn color(c: [f32; 4]) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] } }

impl TitleCache {
    pub fn new() -> Self {
        unsafe {
            let d2d = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok();
            let dw = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED).ok();
            TitleCache { d2d, dw, entries: HashMap::new() }
        }
    }

    pub fn retain(&mut self, keep: impl Fn(u32) -> bool) { self.entries.retain(|id, _| keep(*id)); }

    #[allow(clippy::too_many_arguments)]
    pub fn get(&mut self, device: &ID3D11Device, id: u32, t: &Title, pos: [f32; 2], w: u32, h: u32, scale: f32, off: (f32, f32), reveal: f32) -> Option<ID3D11ShaderResourceView> {
        // typewriter: only the first n characters are drawn (key changes once per character)
        let total = t.text.chars().count();
        let shown = if reveal >= 1.0 { total } else { ((total as f32 * reveal).ceil() as usize).min(total) };
        let key = format!("{w}x{h}|{:?}|{:?}|{:?}|{}|{:?}|{:?}|{shown}|{}", t.size, t.color, t.bg, t.bold, t.style, pos, t.text);
        let entry = self.entries.entry(id).or_insert_with(|| (String::new(), RenderTarget::default()));
        if entry.0 == key && entry.1.srv.is_some() { return entry.1.srv.clone(); }
        entry.1.ensure(device, w, h);
        let tex = entry.1.tex.clone()?;
        let (d2d, dw) = (self.d2d.as_ref()?, self.dw.as_ref()?);
        unsafe {
            let surf: IDXGISurface = tex.cast().ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0, dpiY: 96.0, ..Default::default()
            };
            let rt = d2d.CreateDxgiSurfaceRenderTarget(&surf, &props).ok()?;
            let mult = match t.style { TitleStyle::BigTitle => 1.6, TitleStyle::LowerThird => 0.6, TitleStyle::Centered => 1.0 };
            let fs = (t.size * scale * mult).max(4.0);
            let weight = if t.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let fmt = dw.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, fs, w!("en-us")).ok()?;
            let frame_w = w as f32 - 2.0 * off.0;
            let frame_h = h as f32 - 2.0 * off.1;
            let lower = t.style == TitleStyle::LowerThird;
            let _ = fmt.SetTextAlignment(if lower { DWRITE_TEXT_ALIGNMENT_LEADING } else { DWRITE_TEXT_ALIGNMENT_CENTER });
            let text: Vec<u16> = if t.text.is_empty() { " " } else { t.text.as_str() }.encode_utf16().collect();
            let full = dw.CreateTextLayout(&text, &fmt, frame_w * 0.9, frame_h).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = full.GetMetrics(&mut m);
            // partial text for the typewriter: left-aligned at the full text's left edge so nothing shifts
            let lay = if shown < total {
                let part: Vec<u16> = t.text.chars().take(shown).collect::<String>().encode_utf16().collect();
                let part = if part.is_empty() { vec![b' ' as u16] } else { part };
                let pf = dw.CreateTextFormat(w!("Segoe UI"), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, fs, w!("en-us")).ok()?;
                let _ = pf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
                let l = dw.CreateTextLayout(&part, &pf, frame_w * 0.9, frame_h).ok()?;
                let _ = l.SetMaxWidth(frame_w * 0.9);
                (l, m.left)
            } else { (full.clone(), 0.0) };
            let (lay, shift) = lay;
            let fg = rt.CreateSolidColorBrush(&color(t.color), None).ok()?;
            let shadow = rt.CreateSolidColorBrush(&color([0.0, 0.0, 0.0, 0.55 * t.color[3]]), None).ok()?;
            let bg = rt.CreateSolidColorBrush(&color(t.bg), None).ok()?;
            let accent = rt.CreateSolidColorBrush(&color([0.94, 0.48, 0.24, if t.bg[3] > 0.0 { 1.0 } else { 0.0 }]), None).ok()?;
            rt.BeginDraw();
            rt.Clear(Some(&color([0.0; 4])));
            if lower {
                let x = off.0 + frame_w * 0.07 + pos[0] * scale;
                let y = off.1 + frame_h * 0.80 - m.height - pos[1] * scale;
                let pad = fs * 0.35;
                let r = D2D_RECT_F { left: x - pad, top: y - pad * 0.6, right: x + m.widthIncludingTrailingWhitespace + pad, bottom: y + m.height + pad * 0.6 };
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: pad * 0.3, radiusY: pad * 0.3 }, &bg);
                rt.FillRectangle(&D2D_RECT_F { left: r.left, top: r.top, right: r.left + fs * 0.12, bottom: r.bottom }, &accent);
                rt.DrawTextLayout(windows_numerics::Vector2 { x, y }, &lay, &fg, D2D1_DRAW_TEXT_OPTIONS_NONE);
            } else {
                let cx = off.0 + frame_w * 0.5 + pos[0] * scale;
                let cy = off.1 + frame_h * 0.5 - pos[1] * scale;
                let x = cx - frame_w * 0.45;
                let y = cy - m.height * 0.5;
                let so = (fs * 0.04).max(1.0);
                let x = x + shift;
                rt.DrawTextLayout(windows_numerics::Vector2 { x: x + so, y: y + so }, &lay, &shadow, D2D1_DRAW_TEXT_OPTIONS_NONE);
                rt.DrawTextLayout(windows_numerics::Vector2 { x, y }, &lay, &fg, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            let _ = rt.EndDraw(None, None);
        }
        entry.0 = key;
        entry.1.srv.clone()
    }
}
