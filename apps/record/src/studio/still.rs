//! Sources that don't move: picture files (Windows Imaging Component) and text (drawn once by GDI,
//! then only a texture). Both come out as premultiplied BGRA.

use std::path::Path;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{HSTRING, Interface};

use crate::imaging::Bgra;

/// Phones store a photo as the sensor saw it and note how it was held (EXIF, 1 to 8, 1 = upright).
unsafe fn held(frame: &IWICBitmapFrameDecode) -> WICBitmapTransformOptions {
    let mut o = 1;
    if let Ok(q) = unsafe { frame.GetMetadataQueryReader() } {
        for name in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let mut v = PROPVARIANT::default();
            if unsafe { q.GetMetadataByName(&HSTRING::from(name), &mut v) }.is_ok() { o = u16::try_from(&v).unwrap_or(1); break; }
        }
    }
    let flip = |r: WICBitmapTransformOptions| WICBitmapTransformOptions(r.0 | WICBitmapTransformFlipHorizontal.0);
    match o {
        2 => flip(WICBitmapTransformRotate0), 3 => WICBitmapTransformRotate180, 4 => flip(WICBitmapTransformRotate180), 5 => flip(WICBitmapTransformRotate90),
        6 => WICBitmapTransformRotate90, 7 => flip(WICBitmapTransformRotate270), 8 => WICBitmapTransformRotate270, _ => WICBitmapTransformRotate0,
    }
}

/// `side`: bigger pictures are scaled down while loading.
pub fn picture(path: &Path, side: u32) -> Result<Bgra, String> {
    let run = || -> windows::core::Result<Bgra> {
        unsafe {
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dec = f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = dec.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let mut src: IWICBitmapSource = frame.cast()?;
            let k = side as f64 / w.max(h).max(1) as f64;
            if k < 1.0 {
                (w, h) = (((w as f64 * k) as u32).max(1), ((h as f64 * k) as u32).max(1));
                let s = f.CreateBitmapScaler()?;
                s.Initialize(&src, w, h, WICBitmapInterpolationModeFant)?;
                src = s.cast()?;
            }
            let conv = f.CreateFormatConverter()?;
            conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut src: IWICBitmapSource = conv.cast()?;
            let turn = held(&frame);
            if turn != WICBitmapTransformRotate0 {
                // from a copy in memory: turning needs the rows in any order
                let all = f.CreateBitmapFromSource(&src, WICBitmapCacheOnLoad)?;
                src = all.cast()?;
                let r = f.CreateBitmapFlipRotator()?;
                // lying on its side is better than nothing
                if r.Initialize(&all, turn).is_ok() { r.GetSize(&mut w, &mut h)?; src = r.cast()?; }
            }
            let mut px = vec![0u8; (w * h * 4) as usize];
            src.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
            Ok(Bgra { w, h, px })
        }
    };
    if !path.is_file() { return Err("The picture file is gone.".into()); }
    run().map_err(|_| "This picture could not be opened.".into())
}

/// Text at `line` pixels line height. `plate`: on a rounded dark plate.
pub fn text(s: &str, line: u32, color: [u8; 3], bold: bool, plate: bool) -> Option<Bgra> {
    let line = line.clamp(8, 1000) as i32;
    let shown = if s.trim().is_empty() { " " } else { s };
    let mut wide: Vec<u16> = shown.replace('\n', "\r\n").encode_utf16().collect();
    unsafe {
        let dc = CreateCompatibleDC(None);
        let font = CreateFontW(line, 0, 0, 0, if bold { 700 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY, 0, &HSTRING::from("Segoe UI"));
        let old_font = SelectObject(dc, font.into());
        let mut r = RECT { left: 0, top: 0, right: 4000, bottom: 0 };
        let fmt = DT_NOPREFIX | DT_LEFT;
        DrawTextW(dc, &mut wide, &mut r, fmt | DT_CALCRECT);
        let pad = if plate { line / 3 } else { 2 };
        let (w, h) = ((r.right + 2 * pad).clamp(4, 4096), (r.bottom + if plate { pad } else { 2 * pad }).clamp(4, 4096));
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(dc, bmp.into());
            // white on black: the brightness is how much of the pixel the letter covers
            SetTextColor(dc, COLORREF(0xff_ffff));
            SetBkMode(dc, TRANSPARENT);
            let mut at = RECT { left: pad, top: if plate { pad / 2 } else { pad }, right: w, bottom: h };
            DrawTextW(dc, &mut wide, &mut at, fmt);
            let _ = GdiFlush();
            let src = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
            let radius = (line as f32 * 0.3).min(h as f32 / 2.0);
            let mut px = vec![0u8; src.len()];
            for (i, (o, p)) in px.chunks_exact_mut(4).zip(src.chunks_exact(4)).enumerate() {
                let a = p[1] as f32 / 255.0;
                let back = if plate { 0.62 * corner((i as i32 % w) as f32 + 0.5, (i as i32 / w) as f32 + 0.5, w as f32, h as f32, radius) } else { 0.0 };
                for (c, v) in [(0, color[2]), (1, color[1]), (2, color[0])] { o[c] = (v as f32 * a) as u8; }
                o[3] = ((a + back * (1.0 - a)) * 255.0) as u8;
            }
            out = Some(Bgra { w: w as u32, h: h as u32, px });
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
        }
        SelectObject(dc, old_font);
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        out
    }
}

/// How much of the pixel at (x, y) a rounded rectangle covers.
fn corner(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (dx, dy) = ((x - w / 2.0).abs() - w / 2.0 + r, (y - h / 2.0).abs() - h / 2.0 + r);
    let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}
