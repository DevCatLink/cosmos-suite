//! Clipboard sync with the phone (opt-in): text and images (PNG on the wire).
//! Windows tells us about changes with WM_CLIPBOARDUPDATE (no polling); see `sys::tray`.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::core::w;

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
/// Largest image we sync (a 4K screenshot as PNG is ~5-10 MB).
const MAX_IMAGE: usize = 24 << 20;

/// Clipboard sequence number right after we wrote phone data, so we don't echo it back.
static OURS: AtomicU32 = AtomicU32::new(0);

pub enum Clip { Text(String), Png(Vec<u8>) }

struct Open;
impl Open {
    fn new() -> Option<Open> {
        // another app may hold the clipboard for a moment
        for _ in 0..5 {
            if unsafe { OpenClipboard(None) }.is_ok() { return Some(Open); }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        None
    }
}
impl Drop for Open { fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } } }

fn png_format() -> u32 { unsafe { RegisterClipboardFormatW(w!("PNG")) } }

unsafe fn global_bytes(h: HANDLE) -> Option<Vec<u8>> { unsafe {
    let g = HGLOBAL(h.0);
    let n = GlobalSize(g);
    let p = GlobalLock(g) as *const u8;
    if p.is_null() { return None; }
    let v = std::slice::from_raw_parts(p, n).to_vec();
    let _ = GlobalUnlock(g);
    Some(v)
} }

/// Password managers and Windows itself mark what no other program should keep or pass on.
/// (The clipboard is open.)
fn is_secret() -> bool {
    unsafe {
        let has = |f| { let f = RegisterClipboardFormatW(f); (f != 0 && IsClipboardFormatAvailable(f).is_ok()).then_some(f) };
        if has(w!("ExcludeClipboardContentFromMonitorProcessing")).is_some() || has(w!("Clipboard Viewer Ignore")).is_some() { return true; }
        // these two hold a number, 0 = no
        [w!("CanUploadToCloudClipboard"), w!("CanIncludeInClipboardHistory")].into_iter().filter_map(has)
            .any(|f| GetClipboardData(f).ok().and_then(|h| global_bytes(h)).is_some_and(|b| b.iter().take(4).all(|x| *x == 0)))
    }
}

/// What's on the clipboard now, unless we put it there ourselves or it's a password.
pub fn read_changed() -> Option<Clip> {
    if unsafe { GetClipboardSequenceNumber() } == OURS.load(Ordering::Relaxed) { return None; }
    let _o = Open::new()?;
    if is_secret() { return None; }
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok() {
            let b = global_bytes(GetClipboardData(CF_UNICODETEXT).ok()?)?;
            let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            let s = String::from_utf16_lossy(&w);
            return (!s.is_empty() && s.len() < 1 << 20).then_some(Clip::Text(s));
        }
        let png = png_format();
        if IsClipboardFormatAvailable(png).is_ok() {
            let b = global_bytes(GetClipboardData(png).ok()?)?;
            return (b.len() <= MAX_IMAGE).then_some(Clip::Png(b));
        }
        if IsClipboardFormatAvailable(CF_DIB).is_ok() {
            let b = global_bytes(GetClipboardData(CF_DIB).ok()?)?;
            return dib_to_png(&b).filter(|p| p.len() <= MAX_IMAGE).map(Clip::Png);
        }
    }
    None
}

fn set(format: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() { return false; }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(g);
        // on success the clipboard owns the memory
        SetClipboardData(format, Some(HANDLE(g.0))).is_ok()
    }
}

pub fn write_text(s: &str) {
    let Some(_o) = Open::new() else { return };
    let mut w: Vec<u8> = s.encode_utf16().chain(Some(0)).flat_map(|c| c.to_le_bytes()).collect();
    if w.is_empty() { w.extend_from_slice(&[0, 0]); }
    unsafe { let _ = EmptyClipboard(); }
    set(CF_UNICODETEXT, &w);
    OURS.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
}

/// Put a PNG on the clipboard both as "PNG" (keeps transparency for browsers/Office) and as a DIB.
pub fn write_png(png: &[u8]) {
    let Some(dib) = png_to_dib(png) else { return };
    let Some(_o) = Open::new() else { return };
    unsafe { let _ = EmptyClipboard(); }
    set(png_format(), png);
    set(CF_DIB, &dib);
    OURS.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
}

fn rd32(b: &[u8], o: usize) -> Option<i32> { Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?)) }

/// BITMAPINFOHEADER DIB (24/32 bpp) -> PNG.
fn dib_to_png(b: &[u8]) -> Option<Vec<u8>> {
    let hsize = rd32(b, 0)? as usize;
    let w = rd32(b, 4)?;
    let h = rd32(b, 8)?;
    let bpp = u16::from_le_bytes(b.get(14..16)?.try_into().ok()?) as usize;
    let comp = rd32(b, 16)?;
    let clr_used = rd32(b, 32)? as usize;
    if w <= 0 || h == 0 || !(bpp == 24 || bpp == 32) || w > 16384 || h.abs() > 16384 { return None; }
    let masks = if comp == 3 && hsize == 40 { 12 } else { 0 };
    let off = hsize + masks + clr_used * 4;
    let (w, ah) = (w as usize, h.unsigned_abs() as usize);
    let stride = (w * bpp / 8).div_ceil(4) * 4;
    let px = b.get(off..off + stride * ah)?;
    let mut rgba = vec![0u8; w * ah * 4];
    let mut any_alpha = false;
    for y in 0..ah {
        let src = if h > 0 { ah - 1 - y } else { y }; // positive height = bottom-up
        let row = &px[src * stride..];
        for x in 0..w {
            let s = &row[x * bpp / 8..];
            let d = &mut rgba[(y * w + x) * 4..][..4];
            d[0] = s[2]; d[1] = s[1]; d[2] = s[0];
            d[3] = if bpp == 32 { s[3] } else { 255 };
            any_alpha |= d[3] != 0;
        }
    }
    if !any_alpha { rgba.chunks_exact_mut(4).for_each(|p| p[3] = 255); } // most apps leave alpha at 0
    let mut out = vec![];
    {
        let mut enc = png::Encoder::new(&mut out, w as u32, ah as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&rgba).ok()?;
    }
    Some(out)
}

/// PNG -> 32-bit bottom-up BI_RGB DIB.
fn png_to_dib(data: &[u8]) -> Option<Vec<u8>> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0u8; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type { png::ColorType::Rgba => 4, png::ColorType::Rgb => 3, png::ColorType::GrayscaleAlpha => 2, png::ColorType::Grayscale => 1, _ => return None };
    let mut dib = Vec::with_capacity(40 + w * h * 4);
    for v in [40i32, w as i32, h as i32] { dib.extend_from_slice(&v.to_le_bytes()); }
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&[0u8; 24]); // BI_RGB, size, resolution, colours
    for y in (0..h).rev() {
        let row = &buf[y * info.line_size..];
        for x in 0..w {
            let p = &row[x * ch..];
            let (r, g, b, a) = match ch { 4 => (p[0], p[1], p[2], p[3]), 3 => (p[0], p[1], p[2], 255), 2 => (p[0], p[0], p[0], p[1]), _ => (p[0], p[0], p[0], 255) };
            dib.extend_from_slice(&[b, g, r, a]);
        }
    }
    Some(dib)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a password manager would do. (Uses the real clipboard, so it's run by hand.)
    #[test]
    #[ignore = "overwrites the clipboard"]
    fn passwords_stay_here() {
        let copy = |mark: Option<(windows::core::PCWSTR, &[u8])>| {
            let _o = Open::new().unwrap();
            unsafe { EmptyClipboard().unwrap(); }
            assert!(set(CF_UNICODETEXT, &"secret\0".encode_utf16().flat_map(|c| c.to_le_bytes()).collect::<Vec<_>>()));
            if let Some((f, v)) = mark { assert!(set(unsafe { RegisterClipboardFormatW(f) }, v)); }
        };
        let read = || matches!(read_changed(), Some(Clip::Text(s)) if s == "secret");
        copy(None);
        assert!(read());
        for f in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore"), w!("CanUploadToCloudClipboard"), w!("CanIncludeInClipboardHistory")] {
            copy(Some((f, &[0; 4])));
            assert!(!read(), "{}", unsafe { f.display() });
        }
        copy(Some((w!("CanUploadToCloudClipboard"), &[1, 0, 0, 0])));
        assert!(read());
    }
}
