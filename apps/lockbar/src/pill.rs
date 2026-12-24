//! Draws the Now Bar's pill as one picture with see-through corners: Windows' cards know no such
//! shape. The colours and the waves come from the taskbar's background picture.

use serde_json::Value;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STREAM_SEEK_SET};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{Error, HSTRING, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

/// Size in points, and pixels per point. A small widget leaves 268 points between its margins.
const W: f32 = 268.0;
const H: f32 = 68.0;
const PX: f32 = 2.5;

fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F { D2D_RECT_F { left: l, top: t, right: r, bottom: b } }
fn white(a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a } }

/// The sign in the circle when there is no cover (Segoe Fluent Icons).
fn glyph(title: &str) -> &'static str {
    match title { "Phone call" => "\u{e717}", "Recording" | "Live stream" => "\u{e7c8}", t if t.starts_with("Cosmos ") => "\u{e895}", _ => "\u{e8d6}" }
}

/// `now` (what the taskbar wrote) as a PNG file. Needs COM on the calling thread.
pub fn png(now: &Value) -> Result<Vec<u8>> {
    let get = |k: &str| now[k].as_str().unwrap_or("");
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let (pw, ph) = ((W * PX) as u32, (H * PX) as u32);
        let page = wic.CreateBitmap(pw, ph, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let rt = d2d.CreateWicBitmapRenderTarget(&page, &D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * PX, dpiY: 96.0 * PX, ..Default::default()
        })?;
        // a picture of the taskbar's as a brush, `width` points wide, from `x` on and standing on `bottom`
        let brush = |uri: &str, width: f32, x: f32, bottom: f32| -> Result<ID2D1BitmapBrush> {
            let bytes = unbase64(uri.strip_prefix("data:image/png;base64,").unwrap_or(""));
            let stream = SHCreateMemStream(Some(&bytes)).ok_or_else(Error::from_thread)?;
            let frame = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let conv = wic.CreateFormatConverter()?;
            conv.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let bmp = rt.CreateBitmapFromWicBitmap(&conv, None)?;
            let size = bmp.GetSize();
            let k = width / size.width.max(1.0);
            let br = rt.CreateBitmapBrush(&bmp, None, None)?;
            br.SetExtendModeX(D2D1_EXTEND_MODE_CLAMP);
            br.SetExtendModeY(D2D1_EXTEND_MODE_CLAMP);
            br.SetTransform(&Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: x, m32: bottom - size.height * k });
            Ok(br)
        };
        let solid = |a: f32| rt.CreateSolidColorBrush(&white(a), None);
        rt.BeginDraw();
        rt.Clear(None);
        let all = D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, W, H), radiusX: H / 2.0, radiusY: H / 2.0 };
        // a little lower than it was made, so that the waves stay below the words
        match brush(get("back"), W, 0.0, H + 12.0) {
            Ok(b) => rt.FillRoundedRectangle(&all, &b),
            Err(_) => rt.FillRoundedRectangle(&all, &rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.23, g: 0.23, b: 0.24, a: 1.0 }, None)?),
        }
        // the cover in its circle with the thin ring around it, as on the bar
        let c = Vector2 { x: H / 2.0, y: H / 2.0 };
        let circle = |r: f32| D2D1_ELLIPSE { point: c, radiusX: r, radiusY: r };
        let r = H / 2.0 - 9.5;
        match brush(get("cover"), 2.0 * r, c.x - r, c.y + r) {
            Ok(b) if !get("cover").is_empty() => rt.FillEllipse(&circle(r), &b),
            _ => {
                rt.FillEllipse(&circle(r), &solid(0.18)?);
                let g = layout(&dw, glyph(get("title")), w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 21.0, 2.0 * r)?;
                g.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                let m = size(&g)?;
                rt.DrawTextLayout(Vector2 { x: c.x - r, y: c.y - m / 2.0 }, &g, &solid(1.0)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
        rt.DrawEllipse(&circle(r + 3.75), &solid(0.75)?, 1.6, None);
        // title, and below it a dimmer line; with a progress line all of it moves up a little
        let x = H + 2.0;
        let wide = W - H / 2.0 + 8.0 - x;
        let title = layout(&dw, get("title"), w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, 16.0, wide)?;
        let text = layout(&dw, get("text"), w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, 13.0, wide)?;
        let has_bar = !get("bar").is_empty();
        let (h1, h2) = (size(&title)?, if get("text").is_empty() { 0.0 } else { size(&text)? });
        let y = (H - h1 - h2) / 2.0 - if has_bar { 4.0 } else { 0.0 };
        rt.DrawTextLayout(Vector2 { x: x, y: y }, &title, &solid(1.0)?, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        if h2 > 0.0 { rt.DrawTextLayout(Vector2 { x: x, y: y + h1 }, &text, &solid(0.78)?, D2D1_DRAW_TEXT_OPTIONS_CLIP); }
        if has_bar && let Ok(b) = brush(get("bar"), wide - 6.0, x, H - 9.0) { rt.FillRectangle(&rect(x, H - 9.0 - (wide - 6.0) * 6.0 / 264.0, x + wide - 6.0, H - 9.0), &b); }
        rt.EndDraw(None, None)?;
        encode(&wic, &page, pw, ph)
    }
}

unsafe fn layout(dw: &IDWriteFactory, s: &str, font: windows::core::PCWSTR, weight: DWRITE_FONT_WEIGHT, pt: f32, wide: f32) -> Result<IDWriteTextLayout> {
    unsafe {
        let f = dw.CreateTextFormat(font, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, pt, w!(""))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dw.CreateEllipsisTrimmingSign(&f)?)?;
        dw.CreateTextLayout(&HSTRING::from(s), &f, wide, 200.0)
    }
}

unsafe fn size(l: &IDWriteTextLayout) -> Result<f32> {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { l.GetMetrics(&mut m)?; }
    Ok(m.height)
}

unsafe fn encode(wic: &IWICImagingFactory, page: &IWICBitmap, w: u32, h: u32) -> Result<Vec<u8>> {
    unsafe {
        // PNG wants straight alpha
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(page, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let stream = SHCreateMemStream(None).ok_or_else(Error::from_thread)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(Error::from_thread)?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WriteSource(&conv, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()?;
        let mut end = 0u64;
        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_END, Some(&mut end))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; end as usize];
        let mut n = 0;
        stream.Read(out.as_mut_ptr() as _, end as u32, Some(&mut n)).ok()?;
        out.truncate(n as usize);
        Ok(out)
    }
}

const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(b: &[u8]) -> String {
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { o.push(if i <= c.len() { A[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    o
}

fn unbase64(s: &str) -> Vec<u8> {
    let (mut o, mut v, mut bits) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for d in s.bytes().filter_map(|c| A.iter().position(|a| *a == c)) {
        v = v << 6 | d as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; o.push((v >> bits) as u8); }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_there_and_back() {
        for s in ["", "M", "Ma", "Man", "Many"] { assert_eq!(unbase64(&base64(s.as_bytes())), s.as_bytes()); }
        assert_eq!(base64(b"Ma"), "TWE=");
    }

    #[test]
    fn draws_without_any_picture() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let b = png(&serde_json::json!({ "title": "Recording", "text": "Since 19:42" })).unwrap();
        assert!(b.starts_with(b"\x89PNG") && b.len() < 100_000);
    }
}
