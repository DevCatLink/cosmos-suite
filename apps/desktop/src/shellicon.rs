//! Real shell icons and thumbnails (IShellItemImageFactory: the same images Explorer shows,
//! including photo thumbnails and overlays-free app icons), converted to premultiplied RGBA.
//! Runs on the STA icon worker.

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::core::HSTRING;

use crate::textures::Image;

fn flags(thumb: bool) -> SIIGBF { if thumb { SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK } else { SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK } }

/// Icon (or thumbnail) of a file system path or shell parsing name.
pub fn from_path(path: &str, px: u32, thumb: bool) -> Option<Image> {
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        image(&f, px, thumb)
    }
}

/// Icon of an item given by its absolute ID list (serialized bytes; works for virtual items such
/// as This PC or the Recycle Bin).
pub fn from_pidl(pidl: &[u8], px: u32, thumb: bool) -> Option<Image> {
    if pidl.len() < 2 { return None; }
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromIDList(pidl.as_ptr() as *const ITEMIDLIST).ok()?;
        image(&f, px, thumb)
    }
}

unsafe fn image(f: &IShellItemImageFactory, px: u32, thumb: bool) -> Option<Image> {
    unsafe {
        let px = px.clamp(16, 512) as i32;
        let bmp = f.GetImage(SIZE { cx: px, cy: px }, flags(thumb)).or_else(|_| f.GetImage(SIZE { cx: px, cy: px }, flags(false))).ok()?;
        let r = bitmap_rgba(bmp);
        let _ = DeleteObject(bmp.into());
        r
    }
}

fn premultiply(px: &mut [u8]) {
    for p in px.chunks_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] { *c = ((*c as u32 * a + 127) / 255) as u8; }
    }
}

/// HBITMAP → premultiplied RGBA. Shell images usually are premultiplied already; a colour above
/// its alpha proves straight alpha; all-zero alpha means a 24-bit (opaque) image.
fn bitmap_rgba(bmp: HBITMAP) -> Option<Image> {
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(bmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 { return None; }
        let (w, h) = (bm.bmWidth.max(1) as u32, bm.bmHeight.unsigned_abs().max(1));
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32),
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let n = GetDIBits(dc, bmp, 0, h, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if n == 0 { return None; }
        for p in px.chunks_mut(4) { p.swap(0, 2); } // BGRA → RGBA
        if px.chunks(4).all(|p| p[3] == 0) { for p in px.chunks_mut(4) { p[3] = 255; } }
        if px.chunks(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) { premultiply(&mut px); }
        Some(Image { w, h, rgba: px })
    }
}
