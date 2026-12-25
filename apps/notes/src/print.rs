//! Printing through Windows' print window. Each page goes to the printer as one picture.

use windows::Win32::Foundation::GlobalFree;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::core::{HSTRING, PCWSTR};

use crate::draw::{Draw, Look};
use crate::editor::Editor;
use crate::shaper::Shaper;

/// False: the user cancelled.
pub fn print(e: &Editor, sh: &mut Shaper, draw: &mut Draw, pages: &crate::pdf::Pages) -> Result<bool, String> {
    let n = e.layout.pages.min(9999) as u16;
    let mut d = PRINTDLGW { lStructSize: size_of::<PRINTDLGW>() as u32, hwndOwner: crate::system::window().unwrap_or_default(), Flags: PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | PD_NOSELECTION | PD_ALLPAGES, nFromPage: 1, nToPage: n, nMinPage: 1, nMaxPage: n, nCopies: 1, ..Default::default() };
    if !unsafe { PrintDlgW(&mut d) }.as_bool() {
        let x = unsafe { CommDlgExtendedError() };
        return if x.0 == 0 { Ok(false) } else { Err("Windows found no printer.".into()) };
    }
    let r = send(e, sh, draw, pages, d.hDC, if d.Flags.0 & PD_PAGENUMS.0 != 0 { (d.nFromPage.max(1) - 1) as usize..(d.nToPage.min(n)) as usize } else { 0..n as usize });
    unsafe {
        let _ = DeleteDC(d.hDC);
        for h in [d.hDevMode, d.hDevNames] { if !h.is_invalid() { let _ = GlobalFree(Some(h)); } }
    }
    r.map(|_| true)
}

fn send(e: &Editor, sh: &mut Shaper, draw: &mut Draw, pages: &crate::pdf::Pages, dc: HDC, range: std::ops::Range<usize>) -> Result<(), String> {
    unsafe {
        let name = HSTRING::from(e.name());
        let info = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(name.as_ptr()), ..Default::default() };
        if StartDocW(dc, &info) <= 0 { return Err("The printer didn't take the document.".into()); }
        let cap = |i| GetDeviceCaps(Some(dc), i);
        let (dpi, pw, ph, ox, oy) = (cap(LOGPIXELSX) as f32, cap(PHYSICALWIDTH) as f32, cap(PHYSICALHEIGHT) as f32, cap(PHYSICALOFFSETX) as f32, cap(PHYSICALOFFSETY) as f32);
        for n in range {
            let [w, h] = e.doc.page_size(n);
            // real size, smaller only when the paper is
            let k = (dpi / 72.0).min(pw / w).min(ph / h);
            let width = (w * (300.0f32).min(dpi) / 72.0).round() as u32;
            pages.now(&e.doc, n, width, draw);
            let Some(b) = crate::pdf::page(e, sh, draw, n, width.clamp(100, 8000), &Look::file()) else { AbortDoc(dc); return Err("The page couldn't be drawn.".into()) };
            if StartPage(dc) <= 0 { AbortDoc(dc); return Err("The printer stopped.".into()); }
            SetStretchBltMode(dc, HALFTONE);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: b.w as i32, biHeight: -(b.h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            let (x, y) = ((pw - w * k) / 2.0 - ox, (ph - h * k) / 2.0 - oy);
            StretchDIBits(dc, x as i32, y as i32, (w * k) as i32, (h * k) as i32, 0, 0, b.w as i32, b.h as i32, Some(b.px.as_ptr() as _), &bi, DIB_RGB_COLORS, SRCCOPY);
            if EndPage(dc) <= 0 { AbortDoc(dc); return Err("The printer stopped.".into()); }
        }
        if EndDoc(dc) <= 0 { return Err("The printer stopped.".into()); }
        Ok(())
    }
}
