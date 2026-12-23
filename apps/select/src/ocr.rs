//! On-device text recognition with Windows.Media.Ocr and QR decoding with rqrr, on worker
//! threads. Nothing here touches the network.
//!
//! Each job runs on its own short-lived thread (no idle worker, no idle memory). Work the user is
//! not waiting for yet (reading the whole screen in advance for tap-to-select) runs as EcoQoS at
//! low priority on the efficiency cores; the selection the user just made runs at normal priority.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::Instant;

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::imaging::{Bgra, PxRect};

pub struct Word {
    pub text: String,
    /// x, y, w, h in pixels of the source image.
    pub rect: [f32; 4],
    pub line: u32,
}

pub struct Ocr {
    pub text: String,
    pub words: Vec<Word>,
    pub ms: f64,
}

pub enum Msg {
    /// `full`: the whole-screen pass used for tap-to-select.
    Ocr { session: u64, generation: u64, full: bool, result: Result<Ocr, String> },
    Qr { session: u64, generation: u64, codes: Vec<String>, ms: f64 },
}

/// Where results go: a channel plus a window message that wakes the UI thread.
#[derive(Clone)]
pub struct Sink {
    pub tx: Sender<Msg>,
    pub hwnd: isize,
    pub msg: u32,
}

impl Sink {
    fn send(&self, m: Msg) {
        if self.tx.send(m).is_ok() {
            unsafe { let _ = PostMessageW(Some(HWND(self.hwnd as _)), self.msg, WPARAM(0), LPARAM(0)); }
        }
    }
}

/// Lower this thread to EcoQoS + low priority (efficiency cores, low clocks).
pub fn eco_thread() {
    unsafe {
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &state as *const _ as _, std::mem::size_of_val(&state) as u32);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

const FAILED: &str = "The text could not be read.";

pub fn spawn_ocr(sink: Sink, img: Arc<Bgra>, region: PxRect, session: u64, generation: u64, full: bool) {
    let failed = sink.clone();
    let started = std::thread::Builder::new().name("ocr".into()).stack_size(512 * 1024).spawn(move || {
        if full { eco_thread(); }
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
        // always answer: the overlay shows "Reading text…" until it hears back
        let result = catch_unwind(AssertUnwindSafe(|| recognize(&img, region, !full))).unwrap_or_else(|_| Err(FAILED.into()));
        drop(img);
        sink.send(Msg::Ocr { session, generation, full, result });
        unsafe { CoUninitialize(); }
    });
    if started.is_err() { failed.send(Msg::Ocr { session, generation, full, result: Err(FAILED.into()) }); }
}

pub fn spawn_qr(sink: Sink, img: Arc<Bgra>, region: PxRect, session: u64, generation: u64) {
    let _ = std::thread::Builder::new().name("qr".into()).stack_size(512 * 1024).spawn(move || {
        let t = Instant::now();
        let crop = img.crop(region);
        drop(img);
        let codes = decode_qr(&crop);
        sink.send(Msg::Qr { session, generation, codes, ms: t.elapsed().as_secs_f64() * 1000.0 });
    });
}

/// rqrr panics on some pictures that merely look like a QR code (its corner maths runs to infinity):
/// such a picture has no code for us, and must not end the app.
fn decode_qr(img: &Bgra) -> Vec<String> {
    catch_unwind(|| decode_qr_unguarded(img)).unwrap_or_default()
}

fn decode_qr_unguarded(img: &Bgra) -> Vec<String> {
    let grey = img.grey();
    let w = img.w as usize;
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w, img.h as usize, |x, y| grey[y * w + x]);
    let mut out: Vec<String> = Vec::new();
    for g in prepared.detect_grids() {
        if let Ok((_, s)) = g.decode()
            && !s.is_empty() && !out.contains(&s) { out.push(s); }
    }
    out
}

/// Recognize text in `region`. `upscale`: small selections are enlarged 2× first, which makes
/// small UI text far more reliable.
fn recognize(img: &Bgra, region: PxRect, upscale: bool) -> Result<Ocr, String> {
    let t = Instant::now();
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "No text-recognition language is installed. Add one in Settings → Time & language → Language & region.".to_string())?;
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600);
    let crop = img.crop(region);
    // k: how much bigger the engine's picture is than the original
    let (src, k) = if upscale && crop.w * 2 <= max && crop.h * 2 <= max && (crop.w as u64 * crop.h as u64) < 1_200_000 {
        (crop.upscale(2), 2.0)
    } else if crop.w > max || crop.h > max {
        // too big for the engine (large --image pictures): shrink to fit
        let n = crop.w.max(crop.h).div_ceil(max);
        (crop.downscale(n), 1.0 / n as f32)
    } else {
        (crop, 1.0)
    };
    let (w, h) = (src.w as i32, src.h as i32);
    let buf = CryptographicBuffer::CreateFromByteArray(&src.px).map_err(|e| e.to_string())?;
    drop(src);
    let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Bgra8, w, h).map_err(|e| e.to_string())?;
    let res = engine.RecognizeAsync(&bmp).map_err(|e| e.to_string())?.join().map_err(|e| e.to_string())?;
    let mut text = String::new();
    let mut words = Vec::new();
    let lines = res.Lines().map_err(|e| e.to_string())?;
    for (li, line) in lines.into_iter().enumerate() {
        if let Ok(t) = line.Text() {
            if !text.is_empty() { text.push('\n'); }
            text.push_str(&t.to_string_lossy());
        }
        if let Ok(ws) = line.Words() {
            for wd in ws {
                let (Ok(r), Ok(s)) = (wd.BoundingRect(), wd.Text()) else { continue };
                words.push(Word {
                    text: s.to_string_lossy(),
                    rect: [region.x as f32 + r.X / k, region.y as f32 + r.Y / k, r.Width / k, r.Height / k],
                    line: li as u32,
                });
            }
        }
    }
    Ok(Ocr { text, words, ms: t.elapsed().as_secs_f64() * 1000.0 })
}

/// For Settings: (language in use, every installed OCR language).
pub fn languages() -> (Option<String>, Vec<String>) {
    let current = OcrEngine::TryCreateFromUserProfileLanguages().ok()
        .and_then(|e| e.RecognizerLanguage().ok())
        .and_then(|l| l.DisplayName().ok())
        .map(|s| s.to_string_lossy());
    let all = OcrEngine::AvailableRecognizerLanguages().ok()
        .map(|v| v.into_iter().filter_map(|l| l.DisplayName().ok().map(|s| s.to_string_lossy())).collect())
        .unwrap_or_default();
    (current, all)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white picture with QR corner squares: (x, y, module size).
    fn corners(w: usize, h: usize, at: &[(usize, usize, usize)]) -> Bgra {
        let mut px = vec![255u8; w * h * 4];
        for &(x0, y0, m) in at {
            for (x, y) in (0..7 * m).flat_map(|y| (0..7 * m).map(move |x| (x, y))) {
                let (a, b) = (x / m, y / m);
                let dark = a == 0 || a == 6 || b == 0 || b == 6 || ((2..5).contains(&a) && (2..5).contains(&b));
                if x0 + x < w && y0 + y < h {
                    let o = ((y0 + y) * w + x0 + x) * 4;
                    px[o..o + 3].fill(if dark { 0 } else { 255 });
                }
            }
        }
        Bgra { w: w as u32, h: h as u32, px }
    }

    #[test]
    fn qr_lookalike_does_not_panic() {
        let img = corners(45, 29, &[(3, 2, 1), (4, 17, 1), (7, 27, 2), (20, 17, 2), (41, 12, 3)]);
        // rqrr still panics here; if this fails, a newer rqrr fixed it and the guard can go
        assert!(catch_unwind(|| decode_qr_unguarded(&img)).is_err());
        assert!(decode_qr(&img).is_empty());
    }
}
