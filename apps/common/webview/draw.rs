//! Small Direct2D and DirectWrite helpers of Cosmos AI, Messenger and Lounge
//! (tab bar, title bar, menus and AI's writing helper), taken in with `#[path]`.
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{PCWSTR, w};

pub fn col(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: ((c >> 16) & 255) as f32 / 255.0, g: ((c >> 8) & 255) as f32 / 255.0, b: (c & 255) as f32 / 255.0, a }
}
pub fn wtext(s: &str) -> Vec<u16> { s.encode_utf16().collect() }

pub fn format(dw: &IDWriteFactory, family: PCWSTR, weight: DWRITE_FONT_WEIGHT, size: f32, align: DWRITE_TEXT_ALIGNMENT) -> windows::core::Result<IDWriteTextFormat> {
    unsafe {
        let f = dw.CreateTextFormat(family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        f.SetTextAlignment(align)?;
        let sign = dw.CreateEllipsisTrimmingSign(&f)?;
        f.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign)?;
        Ok(f)
    }
}

pub fn text_width(dw: &IDWriteFactory, f: &IDWriteTextFormat, s: &str) -> f32 {
    if s.is_empty() { return 0.0; }
    unsafe {
        let Ok(l) = dw.CreateTextLayout(&wtext(s), f, 4000.0, 40.0) else { return s.chars().count() as f32 * 7.5 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if l.GetMetrics(&mut m).is_ok() { m.widthIncludingTrailingWhitespace } else { s.chars().count() as f32 * 7.5 }
    }
}
