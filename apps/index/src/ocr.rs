//! Text recognition with Windows.Media.Ocr (on-device, uses the OCR languages installed in
//! Windows: German + English on the user's laptop) and PDF page rendering with Windows.Data.Pdf.

use std::path::Path;

use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::SoftwareBitmap;
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::InMemoryRandomAccessStream;

fn err(e: windows::core::Error) -> String { e.message().to_string() }

pub struct Ocr { engine: OcrEngine, pub max_side: u32 }

impl Ocr {
    pub fn new() -> Result<Ocr, String> {
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()
            .map_err(|_| "No text-recognition language is installed (Settings → Time & language → Language & region).".to_string())?;
        let max_side = OcrEngine::MaxImageDimension().unwrap_or(2600).min(4096);
        Ok(Ocr { engine, max_side })
    }

    pub fn language(&self) -> String {
        self.engine.RecognizerLanguage().and_then(|l| l.LanguageTag()).map(|s| s.to_string_lossy()).unwrap_or_default()
    }

    /// Recognized lines joined with '\n'.
    pub fn recognize(&self, bmp: &SoftwareBitmap) -> Result<String, String> {
        let r = self.engine.RecognizeAsync(bmp).map_err(err)?.join().map_err(err)?;
        let mut text = String::new();
        for line in r.Lines().map_err(err)? {
            if let Ok(t) = line.Text() {
                if !text.is_empty() { text.push('\n'); }
                text.push_str(&t.to_string_lossy());
            }
        }
        Ok(text)
    }

    pub fn recognize_file(&self, path: &Path) -> Result<String, String> {
        let bmp = crate::imaging::load_for_ocr(path, self.max_side)?;
        self.recognize(&bmp)
    }
}

/// A PDF opened with Windows.Data.Pdf (rendering only; text comes from the Rust extractor).
pub struct Pdf { doc: PdfDocument }

impl Pdf {
    pub fn open(path: &Path) -> Result<Pdf, String> {
        let s = crate::imaging::open_stream(path)?;
        let doc = PdfDocument::LoadFromStreamAsync(&s).map_err(err)?.join().map_err(|e| {
            if e.code().0 as u32 == 0x8007_052B { "The PDF is password-protected.".to_string() } else { err(e) }
        })?;
        Ok(Pdf { doc })
    }

    pub fn pages(&self) -> u32 { self.doc.PageCount().unwrap_or(0) }

    /// Render page `i` at `dpi` and recognize its text.
    pub fn ocr_page(&self, ocr: &Ocr, i: u32, dpi: f32) -> Result<String, String> {
        let page = self.doc.GetPage(i).map_err(err)?;
        let size = page.Size().map_err(err)?; // DIPs (1/96 inch)
        let mut w = (size.Width * dpi / 96.0).round() as u32;
        let h = (size.Height * dpi / 96.0).round() as u32;
        if w.max(h) > ocr.max_side { w = (w as f32 * ocr.max_side as f32 / w.max(h) as f32) as u32; }
        let opts = PdfPageRenderOptions::new().map_err(err)?;
        opts.SetDestinationWidth(w.max(1)).map_err(err)?;
        let stream = InMemoryRandomAccessStream::new().map_err(err)?;
        page.RenderWithOptionsToStreamAsync(&stream, &opts).map_err(err)?.join().map_err(err)?;
        stream.Seek(0).map_err(err)?; // the decoder reads from the current position, which is the end now
        let d = crate::imaging::decoder(&stream.cast().map_err(err)?)?;
        let bmp = crate::imaging::bitmap_for_ocr(&d, ocr.max_side)?;
        ocr.recognize(&bmp)
    }
}

use windows::core::Interface;

/// A 900×260 receipt-like image rendered with GDI (for the OCR benchmark and self-test).
pub fn sample_text_bitmap() -> Result<SoftwareBitmap, String> {
    use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat};
    use windows::Win32::Graphics::Gdi::*;
    use windows::core::w;
    let (w, h) = (900i32, 260i32);
    unsafe {
        let dc = CreateCompatibleDC(None);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(err)?;
        let old = SelectObject(dc, bmp.into());
        let px = std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize);
        px.fill(255);
        let font = CreateFontW(48, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let oldf = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, windows::Win32::Foundation::COLORREF(0));
        for (i, line) in ["EDEKA Markt Düsseldorf", "Summe EUR 12,34", "Vielen Dank für Ihren Einkauf"].iter().enumerate() {
            let t: Vec<u16> = line.encode_utf16().collect();
            let _ = TextOutW(dc, 30, 20 + i as i32 * 78, &t);
        }
        SelectObject(dc, oldf);
        let _ = DeleteObject(font.into());
        let data = px.to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        let buf = windows::Security::Cryptography::CryptographicBuffer::CreateFromByteArray(&data).map_err(err)?;
        SoftwareBitmap::CreateCopyWithAlphaFromBuffer(&buf, BitmapPixelFormat::Bgra8, w, h, BitmapAlphaMode::Ignore).map_err(err)
    }
}
