//! Reads the words in a picture with Windows' own text recognition (Windows.Media.Ocr), on this PC only.
//! COM must be started on the calling thread. The call takes a few hundred milliseconds for a whole screen.
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

pub struct Word {
    pub text: String,
    /// x, y, width, height in pixels of the picture.
    pub rect: [f32; 4],
    pub line: u32,
}

/// Largest width or height the engine takes.
pub fn max_side() -> u32 { OcrEngine::MaxImageDimension().unwrap_or(2600) }

/// `bgra`: four bytes per pixel, top row first.
pub fn words(bgra: &[u8], w: u32, h: u32) -> Result<Vec<Word>, String> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| "No text-recognition language is installed.".to_string())?;
    let text = |e: windows::core::Error| e.message();
    let buf = CryptographicBuffer::CreateFromByteArray(bgra).map_err(text)?;
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w as i32, h as i32).map_err(text)?;
    let found = engine.RecognizeAsync(&bmp).map_err(text)?.join().map_err(text)?;
    let mut out = Vec::new();
    for (n, line) in found.Lines().map_err(text)?.into_iter().enumerate() {
        let Ok(ws) = line.Words() else { continue };
        for wd in ws {
            let (Ok(r), Ok(s)) = (wd.BoundingRect(), wd.Text()) else { continue };
            out.push(Word { text: s.to_string_lossy(), rect: [r.X, r.Y, r.Width, r.Height], line: n as u32 });
        }
    }
    Ok(out)
}
