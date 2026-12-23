//! Clipboard: Unicode text, and images as both CF_DIB (every app) and "PNG" (browsers, Office,
//! Google Lens paste it losslessly).

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::core::w;

use crate::imaging::{self, Bgra};

/// Standard clipboard formats (winuser.h), without the large Ole module of the windows crate.
const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;

/// Copy bytes into a movable global block for SetClipboardData.
fn global(bytes: &[u8]) -> Option<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let p = GlobalLock(h) as *mut u8;
        if p.is_null() { let _ = GlobalFree(Some(h)); return None; }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(h);
        Some(h)
    }
}

fn put(format: u32, bytes: &[u8]) -> bool {
    let Some(h) = global(bytes) else { return false };
    unsafe {
        if SetClipboardData(format, Some(HANDLE(h.0))).is_ok() { true } else { let _ = GlobalFree(Some(h)); false }
    }
}

/// Another program may be looking at the clipboard just now (Windows' clipboard history does after
/// every copy): try again for a moment.
fn open(hwnd: HWND) -> bool {
    for i in 0..10 {
        if i > 0 { std::thread::sleep(std::time::Duration::from_millis(10)); }
        if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() { return true; }
    }
    false
}

pub fn get_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if !open(hwnd) { return None; }
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                // the closing zero may be missing: never read past the block
                let all = std::slice::from_raw_parts(p, GlobalSize(g) / 2);
                out = Some(String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or_default()));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

pub fn set_text(hwnd: HWND, t: &str) {
    let b: Vec<u8> = t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    unsafe {
        if !open(hwnd) { return; }
        let _ = EmptyClipboard();
        put(CF_UNICODETEXT, &b);
        let _ = CloseClipboard();
    }
}

/// Put an image on the clipboard (no text alongside: a page given both would paste the text).
pub fn set_image(hwnd: HWND, img: &Bgra) -> bool {
    // CF_DIB: a bottom-up 32-bit BI_RGB bitmap
    let header = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: img.w as i32,
        biHeight: img.h as i32,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: img.w * img.h * 4,
        ..Default::default()
    };
    let mut dib = Vec::with_capacity(header.biSize as usize + img.px.len());
    dib.extend_from_slice(unsafe { std::slice::from_raw_parts(&header as *const _ as *const u8, header.biSize as usize) });
    for y in (0..img.h as usize).rev() {
        dib.extend_from_slice(&img.px[y * img.w as usize * 4..(y + 1) * img.w as usize * 4]);
    }
    let png = imaging::png_bytes(img);
    unsafe {
        if !open(hwnd) { return false; }
        let _ = EmptyClipboard();
        let ok = put(CF_DIB, &dib);
        if let Some(png) = png {
            let fmt = RegisterClipboardFormatW(w!("PNG"));
            if fmt != 0 { put(fmt, &png); }
        }
        let _ = CloseClipboard();
        ok
    }
}
