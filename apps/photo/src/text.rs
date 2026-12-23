//! Text layers: Windows' own text layout gives the outlines of the letters (any installed font),
//! and an exact-area rasteriser turns them into a coverage picture that is sampled like a placed
//! image. The outline is kept, so another size only needs a new picture, not a new layout.

use crate::doc::{TextAlign, TextLayer};

/// Units per em of an outline.
const EM: f32 = 2048.0;

/// The letters of a text as closed curves, in outline units. (0, 0) is the box's top left corner.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Outline {
    segs: Vec<Seg>,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg { Line([f32; 2], [f32; 2]), Cubic([f32; 2], [f32; 2], [f32; 2], [f32; 2]) }

impl Outline {
    /// Size of the text's box for a font size (same unit as `size`).
    pub fn extent(&self, size: f32) -> (f32, f32) { (self.w / EM * size, self.h / EM * size) }

    /// Font size in pixels of a picture that is sharp for `size`. It grows in powers of two, so
    /// dragging the size doesn't need a new picture every frame.
    pub fn raster_size(&self, size: f32) -> f32 {
        let mut px = 64.0f32;
        while px < size && px < 2048.0 { px *= 2.0; }
        // a very long text gets a smaller picture
        let (w, h) = self.extent(px);
        let k = (8000.0 / w.max(h).max(1.0)).min((12e6 / (w * h).max(1.0)).sqrt());
        px * k.min(1.0)
    }

    /// 8-bit coverage at a font size of `px` pixels: (width, height, rows).
    pub fn raster(&self, px: f32) -> (u32, u32, Vec<u8>) {
        let k = px / EM;
        let (w, h) = (((self.w * k).ceil() as usize).max(1), ((self.h * k).ceil() as usize).max(1));
        let mut r = Raster { w, h, acc: vec![0.0; w * h + 2] };
        let p = |q: [f32; 2]| [q[0] * k, q[1] * k];
        for s in &self.segs {
            match *s {
                Seg::Line(a, b) => r.line(p(a), p(b)),
                Seg::Cubic(a, b, c, d) => {
                    let (a, b, c, d) = (p(a), p(b), p(c), p(d));
                    // enough straight pieces to stay well below a tenth of a pixel
                    let bend = (a[0] - 2.0 * b[0] + c[0]).abs().max((a[1] - 2.0 * b[1] + c[1]).abs()).max((b[0] - 2.0 * c[0] + d[0]).abs()).max((b[1] - 2.0 * c[1] + d[1]).abs());
                    let n = ((bend * 8.0).sqrt().ceil() as usize).clamp(1, 64);
                    let mut last = a;
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let u = 1.0 - t;
                        let at = |j: usize| u * u * u * a[j] + 3.0 * u * u * t * b[j] + 3.0 * u * t * t * c[j] + t * t * t * d[j];
                        let q = if i == n { d } else { [at(0), at(1)] };
                        r.line(last, q);
                        last = q;
                    }
                }
            }
        }
        (w as u32, h as u32, r.finish())
    }
}

/// Signed-area accumulation: every edge adds the area to its right, a running sum gives the coverage.
struct Raster { w: usize, h: usize, acc: Vec<f32> }

impl Raster {
    fn line(&mut self, a: [f32; 2], b: [f32; 2]) {
        if a[1] == b[1] { return; }
        let (dir, a, b) = if a[1] < b[1] { (1.0, a, b) } else { (-1.0, b, a) };
        let dxdy = (b[0] - a[0]) / (b[1] - a[1]);
        let mut x = a[0];
        if a[1] < 0.0 { x -= a[1] * dxdy; }
        for y in (a[1].max(0.0) as usize)..self.h.min(b[1].ceil().max(0.0) as usize) {
            let dy = ((y + 1) as f32).min(b[1]) - (y as f32).max(a[1]);
            let xn = x + dxdy * dy;
            let d = dy * dir;
            let (x0, x1) = if x < xn { (x, xn) } else { (xn, x) };
            let (x0, x1) = (x0.clamp(0.0, self.w as f32), x1.clamp(0.0, self.w as f32));
            let i0 = x0.floor();
            let i1 = x1.ceil();
            let row = y * self.w;
            // the part of a row's last pixel that belongs to the next one would start the next row
            let mut add = |i: usize, v: f32| if i < self.w { self.acc[row + i] += v; };
            if i1 <= i0 + 1.0 {
                let m = 0.5 * (x0 + x1) - i0;
                add(i0 as usize, d - d * m);
                add(i0 as usize + 1, d * m);
            } else {
                let s = 1.0 / (x1 - x0);
                let f0 = x0 - i0;
                let a0 = 0.5 * s * (1.0 - f0) * (1.0 - f0);
                let f1 = x1 - i1 + 1.0;
                let am = 0.5 * s * f1 * f1;
                let (i, e) = (i0 as usize, i1 as usize);
                add(i, d * a0);
                if e == i + 2 {
                    add(i + 1, d * (1.0 - a0 - am));
                } else {
                    let a1 = s * (1.5 - f0);
                    add(i + 1, d * (a1 - a0));
                    for j in i + 2..e - 1 { add(j, d * s); }
                    let a2 = a1 + (e - i - 3) as f32 * s;
                    add(e - 1, d * (1.0 - a2 - am));
                }
                add(e, d * am);
            }
            x = xn;
        }
    }

    fn finish(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.w * self.h];
        for (o, a) in out.chunks_exact_mut(self.w).zip(self.acc.chunks(self.w)) {
            let mut sum = 0.0f32;
            for (o, a) in o.iter_mut().zip(a) {
                sum += a;
                *o = (sum.abs().min(1.0) * 255.0 + 0.5) as u8;
            }
        }
        out
    }
}

/// Windows path points -> closed curves, moved by `off`.
fn segments(pts: &[[f32; 2]], types: &[u8], off: [f32; 2]) -> Vec<Seg> {
    const CLOSE: u8 = 1;
    const LINE: u8 = 2;
    const BEZIER: u8 = 4;
    const MOVE: u8 = 6;
    let at = |i: usize| [pts[i][0] + off[0], pts[i][1] + off[1]];
    let mut v = Vec::with_capacity(pts.len());
    let (mut start, mut cur) = ([0.0f32; 2], [0.0f32; 2]);
    let mut i = 0;
    while i < pts.len() {
        let mut last = i;
        match types[i] & !CLOSE {
            MOVE => {
                if cur != start { v.push(Seg::Line(cur, start)); }
                start = at(i);
                cur = start;
            }
            LINE => { v.push(Seg::Line(cur, at(i))); cur = at(i); }
            BEZIER if i + 2 < pts.len() => {
                last = i + 2;
                v.push(Seg::Cubic(cur, at(i), at(i + 1), at(i + 2)));
                cur = at(i + 2);
            }
            _ => {}
        }
        if types[last] & CLOSE != 0 && cur != start { v.push(Seg::Line(cur, start)); cur = start; }
        i = last + 1;
    }
    if cur != start { v.push(Seg::Line(cur, start)); }
    v
}

#[cfg(windows)]
mod gdi {
    use super::*;
    use windows::Win32::Foundation::{LPARAM, POINT, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::core::PCWSTR;

    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

    /// Lay the text out and read back its outline. None when Windows can't do it.
    pub fn outline(t: &TextLayer) -> Option<Outline> {
        let face = wide(&t.font.chars().take(31).collect::<String>());
        let mut text: Vec<u16> = t.text.replace("\r\n", "\n").encode_utf16().collect();
        if text.is_empty() { return Some(Outline::default()); }
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() { return None; }
            let font = CreateFontW(-(EM as i32), 0, 0, 0, if t.bold { 700 } else { 400 }, t.italic as u32, 0, 0, DEFAULT_CHARSET,
                OUT_TT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, PCWSTR(face.as_ptr()));
            let old = SelectObject(dc, font.into());
            SetBkMode(dc, TRANSPARENT);
            SetTextCharacterExtra(dc, (t.spacing * EM) as i32);
            let flags = DT_NOPREFIX | DT_NOCLIP | DT_EXPANDTABS | match t.align { TextAlign::Left => DT_LEFT, TextAlign::Center => DT_CENTER, TextAlign::Right => DT_RIGHT };
            let mut r = RECT::default();
            DrawTextW(dc, &mut text, &mut r, flags | DT_CALCRECT);
            let (w, h) = (r.right.max(1), r.bottom.max(1));
            let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
            let mut out = None;
            if BeginPath(dc).as_bool() {
                DrawTextW(dc, &mut text, &mut r, flags);
                if EndPath(dc).as_bool() {
                    let n = GetPath(dc, None, None, 0).max(0) as usize;
                    let mut pts = vec![POINT::default(); n];
                    let mut types = vec![0u8; n];
                    if n == 0 || GetPath(dc, Some(pts.as_mut_ptr()), Some(types.as_mut_ptr()), n as i32) == n as i32 {
                        let pts: Vec<[f32; 2]> = pts.iter().map(|p| [p.x as f32, p.y as f32]).collect();
                        // slanted and swash letters reach beyond the layout box
                        let over = pts.iter().fold([0.0f32; 2], |m, p| [m[0].max(-p[0]).max(p[0] - w as f32), m[1].max(-p[1]).max(p[1] - h as f32)]);
                        let pad = [over[0] + 32.0, over[1] + 32.0];
                        out = Some(Outline { segs: segments(&pts, &types, pad), w: w as f32 + 2.0 * pad[0], h: h as f32 + 2.0 * pad[1] });
                    }
                }
            }
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            let _ = DeleteDC(dc);
            out
        }
    }

    /// Names of the installed fonts with outlines, sorted.
    pub fn families() -> Vec<String> {
        unsafe extern "system" fn each(lf: *const LOGFONTW, _: *const TEXTMETRICW, kind: u32, out: LPARAM) -> i32 {
            // SAFETY: Windows passes a valid font description and the list given to EnumFontFamiliesExW
            let (lf, out) = unsafe { (&*lf, &mut *(out.0 as *mut Vec<String>)) };
            let n = lf.lfFaceName.iter().position(|c| *c == 0).unwrap_or(lf.lfFaceName.len());
            let name = String::from_utf16_lossy(&lf.lfFaceName[..n]);
            // bitmap fonts have no outlines; names with @ are for vertical writing
            if kind & 1 == 0 && !name.starts_with('@') { out.push(name); }
            1
        }
        let mut v: Vec<String> = Vec::new();
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() { return v; }
            let lf = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
            EnumFontFamiliesExW(dc, &lf, Some(each), LPARAM(&mut v as *mut _ as isize), 0);
            let _ = DeleteDC(dc);
        }
        v.sort_by_key(|n| n.to_lowercase());
        v.dedup();
        v
    }
}
#[cfg(windows)]
pub use gdi::{families, outline};

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Seg> {
        segments(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], &[6, 2, 2, 3], [0.0; 2])
    }

    #[test]
    fn square_covers_exactly_its_area() {
        let o = Outline { segs: square(512.0, 512.0, 1536.0, 1280.0), w: 2048.0, h: 2048.0 };
        for px in [64.0, 37.0, 200.0] {
            let (w, h, a) = o.raster(px);
            assert_eq!((w, h), (px as u32, px as u32));
            let sum: f32 = a.iter().map(|v| *v as f32 / 255.0).sum();
            assert!((sum - 0.5 * 0.375 * px * px).abs() < 0.01 * px * px, "{px}: {sum}");
            assert_eq!(a[(h / 2 * w + w / 2) as usize - w as usize], 255);
            assert_eq!(a[0], 0);
        }
    }

    #[test]
    fn overlaps_and_holes() {
        // two overlapping squares stay solid, one drawn the other way round is a hole
        let mut segs = square(0.0, 0.0, 1200.0, 2048.0);
        segs.extend(square(800.0, 0.0, 2048.0, 2048.0));
        let (.., a) = Outline { segs, w: 2048.0, h: 2048.0 }.raster(32.0);
        assert!(a.iter().all(|v| *v >= 254));
        let mut segs = square(0.0, 0.0, 2048.0, 2048.0);
        segs.extend(square(1536.0, 512.0, 512.0, 1536.0));
        let (w, _, a) = Outline { segs, w: 2048.0, h: 2048.0 }.raster(32.0);
        assert_eq!(a[(16 * w + 16) as usize], 0);
        assert_eq!(a[(2 * w + 2) as usize], 255);
    }

    #[test]
    fn round_shapes_and_edges_outside() {
        // a circle from four curves, partly outside the picture: nothing leaks into other rows
        let (c, r, k) = (1024.0f32, 1200.0f32, 1200.0 * 0.5523);
        let p = [[c + r, c], [c + r, c + k], [c + k, c + r], [c, c + r], [c - k, c + r], [c - r, c + k], [c - r, c], [c - r, c - k], [c - k, c - r], [c, c - r], [c + k, c - r], [c + r, c - k], [c + r, c]];
        let o = Outline { segs: segments(&p, &[6, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 5], [0.0; 2]), w: 2048.0, h: 2048.0 };
        let (w, h, a) = o.raster(128.0);
        assert!(a[0] < 5 && a[(w - 1) as usize] < 5 && a[((h - 1) * w) as usize] < 5);
        assert_eq!(a[(h / 2 * w) as usize], 255);
        assert_eq!(a[(h / 2 * w + w - 1) as usize], 255);
        let rows_equal = (0..h as usize / 2).all(|y| (0..w as usize).all(|x| (a[y * w as usize + x] as i32 - a[(h as usize - 1 - y) * w as usize + x] as i32).abs() <= 2));
        assert!(rows_equal);
    }

    #[test]
    fn raster_sizes() {
        let o = Outline { segs: vec![], w: 4096.0, h: 2048.0 };
        assert_eq!(o.raster_size(10.0), 64.0);
        assert_eq!(o.raster_size(300.0), 512.0);
        let long = Outline { segs: vec![], w: 2048.0 * 100.0, h: 2048.0 };
        assert!(long.extent(long.raster_size(2000.0)).0 <= 8001.0);
    }
}
