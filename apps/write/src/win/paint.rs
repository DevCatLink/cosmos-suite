//! A small canvas for the overlay's windows: anti-aliased shapes and GDI text in a memory bitmap,
//! shown with per-pixel transparency (UpdateLayeredWindow). No graphics device, so the background
//! part stays at a few MB.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{HSTRING, w};

pub type Rgb = u32; // 0xRRGGBB

#[derive(Clone, Copy, PartialEq)]
pub enum Font { Text, Bold, Icon }

pub struct Canvas {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    px: *mut u32,
    pub w: i32,
    pub h: i32,
    /// Coverage of the whole picture (GDI text destroys the alpha channel, so it is kept apart).
    alpha: Vec<u8>,
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let f = |s: u32| { let (x, y) = ((a >> s & 255) as f32, (b >> s & 255) as f32); ((x + (y - x) * t + 0.5) as u32) << s };
    f(16) | f(8) | f(0)
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Option<Canvas> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut p = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut p, None, 0) else { let _ = DeleteDC(dc); return None };
            let old = SelectObject(dc, bmp.into());
            SetBkMode(dc, TRANSPARENT);
            Some(Canvas { dc, bmp, old, px: p as *mut u32, w, h, alpha: vec![0; (w * h) as usize] })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { let _ = GdiFlush(); std::slice::from_raw_parts_mut(self.px, (self.w * self.h) as usize) }
    }

    /// Blends `color` where `cover(x, y)` (0..1, at pixel centres) says. `solid`: also makes the picture opaque there.
    fn blend(&mut self, area: RECT, color: Rgb, cover: impl Fn(f32, f32) -> f32) {
        let (w, h) = (self.w, self.h);
        let mut alpha = std::mem::take(&mut self.alpha);
        let px = self.pixels();
        for y in area.top.max(0)..area.bottom.min(h) {
            for x in area.left.max(0)..area.right.min(w) {
                let c = cover(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                if c <= 0.0 { continue; }
                let i = (y * w + x) as usize;
                let a = alpha[i] as f32 / 255.0;
                let na = c + a * (1.0 - c);
                px[i] = mix(px[i], color, c / na);
                alpha[i] = (na * 255.0 + 0.5) as u8;
            }
        }
        self.alpha = alpha;
    }

    pub fn round_rect(&mut self, r: RECT, radius: f32, color: Rgb, opacity: f32) {
        let d = sdf(r, radius);
        self.blend(RECT { left: r.left - 1, top: r.top - 1, right: r.right + 1, bottom: r.bottom + 1 }, color, move |x, y| (0.5 - d(x, y)) * opacity.min(1.0));
    }

    pub fn outline(&mut self, r: RECT, radius: f32, width: f32, color: Rgb, opacity: f32) {
        let d = sdf(r, radius);
        self.blend(r, color, move |x, y| { let v = d(x, y); ((0.5 - v).clamp(0.0, 1.0) - (0.5 - (v + width)).clamp(0.0, 1.0)) * opacity });
    }

    /// Soft shadow around a rounded rectangle, `size` pixels wide.
    pub fn shadow(&mut self, r: RECT, radius: f32, size: f32, opacity: f32) {
        let d = sdf(r, radius);
        let all = RECT { left: 0, top: 0, right: self.w, bottom: self.h };
        self.blend(all, 0, move |x, y| { let t = 1.0 - (d(x, y - size * 0.25) / size).clamp(0.0, 1.0); t * t * opacity });
    }

    /// The wavy line under a mistake, along the middle of the canvas.
    pub fn wave(&mut self, color: Rgb, scale: f32) {
        let (mid, amp, k) = (self.h as f32 / 2.0, 1.2 * scale, std::f32::consts::TAU / (6.0 * scale));
        let half = 0.75 * scale;
        let (w, all) = (self.w as f32, RECT { left: 0, top: 0, right: self.w, bottom: self.h });
        self.blend(all, color, move |x, y| {
            let (s, c) = (x * k).sin_cos();
            let d = (y - mid - amp * s).abs() / (1.0 + (amp * k * c).powi(2)).sqrt();
            (half + 0.5 - d).clamp(0.0, 1.0) * (x.min(w - x) / scale).clamp(0.0, 1.0)
        });
    }

    fn font(&self, f: Font, px: i32) -> HFONT {
        let (name, weight) = match f { Font::Text => (w!("Segoe UI"), 400), Font::Bold => (w!("Segoe UI"), 600), Font::Icon => (w!("Segoe Fluent Icons"), 400) };
        unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, name) }
    }

    /// Draws text (or only measures it) inside `r`; returns its size.
    pub fn text(&mut self, s: &str, r: RECT, f: Font, px: i32, color: Rgb, flags: DRAW_TEXT_FORMAT) -> SIZE {
        let mut b: Vec<u16> = HSTRING::from(s).to_vec();
        if b.is_empty() { return SIZE::default(); }
        let mut r = r;
        unsafe {
            let font = self.font(f, px);
            let old = SelectObject(self.dc, font.into());
            SetTextColor(self.dc, COLORREF((color >> 16 & 255) | (color & 0xff00) | (color & 255) << 16));
            DrawTextW(self.dc, &mut b, &mut r, flags | DT_NOPREFIX);
            SelectObject(self.dc, old);
            let _ = DeleteObject(font.into());
        }
        SIZE { cx: r.right - r.left, cy: r.bottom - r.top }
    }

    /// Puts the picture on screen at `at`.
    pub fn show(&mut self, hwnd: HWND, at: POINT) {
        let alpha = std::mem::take(&mut self.alpha);
        for (p, a) in self.pixels().iter_mut().zip(&alpha) {
            let a = *a as u32;
            let m = |s: u32| (((*p >> s & 255) * a + 127) / 255) << s;
            *p = a << 24 | m(16) | m(8) | m(0);
        }
        let (size, zero) = (SIZE { cx: self.w, cy: self.h }, POINT::default());
        let f = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        unsafe { let _ = UpdateLayeredWindow(hwnd, None, Some(&at), Some(&size), Some(self.dc), Some(&zero), COLORREF(0), Some(&f), ULW_ALPHA); }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) { unsafe { SelectObject(self.dc, self.old); let _ = DeleteObject(self.bmp.into()); let _ = DeleteDC(self.dc); } }
}

/// Signed distance to a rounded rectangle (negative inside).
fn sdf(r: RECT, radius: f32) -> impl Fn(f32, f32) -> f32 + Copy {
    let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
    let (hw, hh) = ((r.right - r.left) as f32 / 2.0, (r.bottom - r.top) as f32 / 2.0);
    let rad = radius.min(hw).min(hh);
    move |x, y| {
        let (qx, qy) = ((x - cx).abs() - hw + rad, (y - cy).abs() - hh + rad);
        (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad
    }
}
