//! Album art for the Now Bar, prepared off the UI thread (pure Rust, no Windows calls, so it is
//! unit-tested on any machine: `rustc --test src/art.rs`):
//! - the pill colour: the dominant *vibrant* colour of the cover, kept dark enough that white
//!   text on it has a contrast of at least 4.5:1 (WCAG AA),
//! - the card background: a tiny, heavily blurred and darkened copy of the cover that the GPU
//!   stretches (bilinear) behind the expanded card.

use std::sync::Arc;

/// A decoded cover, ready to upload.
pub struct Art {
    /// Identifies the picture (hash of its pixels): textures are cached by it.
    pub key: u64,
    /// Premultiplied RGBA cover thumbnail (drawn by the expanded card).
    pub thumb: (u32, u32, Vec<u8>),
    /// Premultiplied RGBA, BG×BG, blurred and darkened.
    pub bg: (u32, u32, Vec<u8>),
    /// Pill colour (sRGB).
    pub color: [u8; 3],
    /// The waves on the progress line: the line's own colour and a second one from the cover.
    pub waves: [[u8; 3]; 2],
}

impl PartialEq for Art { fn eq(&self, o: &Self) -> bool { self.key == o.key } }
impl std::fmt::Debug for Art { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "Art({:x})", self.key) } }

pub const BG: u32 = 28;
/// Neutral pill colour when the cover has no colour (or there is none): One UI's raised grey.
pub const NEUTRAL: [u8; 3] = [0x3a, 0x3a, 0x3e];

fn lin(c: f32) -> f32 { if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }

/// WCAG relative luminance of an sRGB colour.
pub fn luminance(c: [u8; 3]) -> f32 {
    0.2126 * lin(c[0] as f32 / 255.0) + 0.7152 * lin(c[1] as f32 / 255.0) + 0.0722 * lin(c[2] as f32 / 255.0)
}

/// Contrast ratio of white text on `c`.
pub fn contrast_white(c: [u8; 3]) -> f32 { 1.05 / (luminance(c) + 0.05) }

fn hsv(c: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 { 0.0 } else if max == r { ((g - b) / d).rem_euclid(6.0) } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 } * 60.0;
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

fn rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 % 6 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    [((r + m) * 255.0).round() as u8, ((g + m) * 255.0).round() as u8, ((b + m) * 255.0).round() as u8]
}

const HUES: usize = 24;

/// The cover's vivid colours: weight and average colour per hue, strongest first. Weighted by
/// saturation and brightness, so a small vivid area beats a large dull one. Empty for a picture
/// with too little colour (black and white covers).
fn vivid(rgba: &[u8]) -> Vec<(f32, [u8; 3])> {
    let mut w = [0f32; HUES];
    let mut sum = [[0f32; 3]; HUES];
    for p in rgba.chunks_exact(4) {
        let a = p[3] as f32 / 255.0;
        if a < 0.5 { continue; }
        // un-premultiply
        let c = [(p[0] as f32 / a).min(255.0) as u8, (p[1] as f32 / a).min(255.0) as u8, (p[2] as f32 / a).min(255.0) as u8];
        let (h, s, v) = hsv(c);
        if s < 0.2 || v < 0.15 { continue; }
        let k = s * s * v; // vivid and not too dark
        let b = ((h / 360.0 * HUES as f32) as usize).min(HUES - 1);
        w[b] += k;
        for i in 0..3 { sum[b][i] += c[i] as f32 * k; }
    }
    let pixels = (rgba.len() / 4).max(1) as f32;
    if w.iter().sum::<f32>() / pixels < 0.02 { return Vec::new(); }
    let mut v: Vec<_> = (0..HUES).filter(|&b| w[b] > 0.0).map(|b| (w[b], sum[b].map(|x| (x / w[b]) as u8))).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v
}

/// A clear, light version of a colour for the waves; at least as bright as One UI's red.
fn bright(h: f32, s: f32) -> [u8; 3] {
    let mut c = rgb(h, s.clamp(0.5, 0.73), 0.92);
    while luminance(c) < 0.21 { c = c.map(|x| x + ((255 - x) as f32 * 0.08).ceil() as u8); }
    c
}

/// The line's colour (the cover's strongest) and a second one: the next strong colour that is
/// clearly another one, else a neighbour of the first. Light grey for covers without colour.
pub fn wave_colors(rgba: &[u8]) -> [[u8; 3]; 2] {
    let v = vivid(rgba);
    let Some(&(w0, c0)) = v.first() else { return [[200, 202, 210], [228, 230, 236]] };
    let (h, s, _) = hsv(c0);
    let apart = |a: f32| { let d = (a - h).abs(); d.min(360.0 - d) };
    let second = v.iter().filter(|x| x.0 >= w0 * 0.12).map(|x| hsv(x.1)).find(|x| apart(x.0) >= 40.0);
    [bright(h, s), second.map_or_else(|| bright((h + 16.0) % 360.0, 0.73), |x| bright(x.0, x.1))]
}

/// The cover's dominant vibrant colour as a pill background, like One UI's Now Bar:
/// saturation lifted a little, brightness capped, and darkened until white text reads at ≥ 4.5:1.
pub fn pill_color(rgba: &[u8]) -> [u8; 3] {
    let Some((_, avg)) = vivid(rgba).first().copied() else { return NEUTRAL };
    let (h, s, v) = hsv(avg);
    let mut c = rgb(h, s.clamp(0.45, 0.9), v.clamp(0.3, 0.62));
    // darken until white text has at least 4.5:1
    let mut v2 = v.clamp(0.3, 0.62);
    while contrast_white(c) < 4.5 && v2 > 0.05 {
        v2 -= 0.02;
        c = rgb(h, s.clamp(0.45, 0.9), v2);
    }
    c
}

/// Box-average `rgba` (w×h, premultiplied) down to n×n, blur it, and darken it (×`dark`).
pub fn blurred_bg(w: u32, h: u32, rgba: &[u8], n: u32, dark: f32) -> Vec<u8> {
    let n = n as usize;
    let (w, h) = (w as usize, h as usize);
    let mut small = vec![0f32; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (x0, x1) = (x * w / n, ((x + 1) * w / n).max(x * w / n + 1).min(w));
            let (y0, y1) = (y * h / n, ((y + 1) * h / n).max(y * h / n + 1).min(h));
            let mut acc = [0f32; 4];
            let mut cnt = 0f32;
            for yy in y0..y1 { for xx in x0..x1 { let i = (yy * w + xx) * 4; for c in 0..4 { acc[c] += rgba[i + c] as f32; } cnt += 1.0; } }
            for c in 0..4 { small[(y * n + x) * 4 + c] = acc[c] / cnt.max(1.0); }
        }
    }
    // three box-blur passes (≈ Gaussian), edges clamped
    for _ in 0..3 {
        let src = small.clone();
        for y in 0..n {
            for x in 0..n {
                let mut acc = [0f32; 4];
                for dy in -2i32..=2 { for dx in -2i32..=2 {
                    let (xx, yy) = ((x as i32 + dx).clamp(0, n as i32 - 1) as usize, (y as i32 + dy).clamp(0, n as i32 - 1) as usize);
                    for c in 0..4 { acc[c] += src[(yy * n + xx) * 4 + c]; }
                } }
                for c in 0..4 { small[(y * n + x) * 4 + c] = acc[c] / 25.0; }
            }
        }
    }
    small.chunks_exact(4).flat_map(|p| [(p[0] * dark) as u8, (p[1] * dark) as u8, (p[2] * dark) as u8, 255]).collect()
}

/// FNV-1a over the pixels (sampled), for the texture cache key.
pub fn key(w: u32, h: u32, rgba: &[u8]) -> u64 {
    let mut k: u64 = 0xcbf2_9ce4_8422_2325 ^ ((w as u64) << 32 | h as u64);
    for b in rgba.iter().step_by(7) { k = (k ^ *b as u64).wrapping_mul(0x100_0000_01b3); }
    k
}

/// A 4:3 video picture with black bars above and below: only the 16:9 picture between them.
fn without_bars(w: u32, h: u32, rgba: Vec<u8>) -> (u32, u32, Vec<u8>) {
    let bar = h / 8;
    if bar < 2 || (w as f32 / h as f32 - 4.0 / 3.0).abs() > 0.03 || rgba.len() != (w * h * 4) as usize { return (w, h, rgba); }
    let row = (w * 4) as usize;
    let n = (bar - 1) as usize * row; // (the last row can hold a bit of the picture)
    let black = |r: &[u8]| r.chunks_exact(4).filter(|p| p[..3].iter().any(|c| *c > 24)).count() * 200 < r.len() / 4;
    if !black(&rgba[..n]) || !black(&rgba[rgba.len() - n..]) { return (w, h, rgba); }
    // a dark film scene isn't cut: something must be there between the bars
    let mid = &rgba[bar as usize * row..rgba.len() - bar as usize * row];
    if black(mid) { return (w, h, rgba); }
    (w, h - 2 * bar, mid.to_vec())
}

/// Everything from a decoded, premultiplied RGBA cover.
pub fn prepare(w: u32, h: u32, rgba: Vec<u8>) -> Arc<Art> {
    let (w, h, rgba) = without_bars(w, h, rgba);
    let (color, waves) = (pill_color(&rgba), wave_colors(&rgba));
    let bg = blurred_bg(w, h, &rgba, BG, 0.5);
    Arc::new(Art { key: key(w, h, &rgba), thumb: (w, h, rgba), bg: (BG, BG, bg), color, waves })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(c: [u8; 3], n: usize) -> Vec<u8> { (0..n).flat_map(|_| [c[0], c[1], c[2], 255]).collect() }

    #[test]
    fn text_contrast_is_always_enough() {
        for c in [[255, 255, 0], [0, 255, 255], [255, 128, 200], [40, 200, 90], [10, 10, 240], [250, 250, 250]] {
            let p = pill_color(&solid(c, 400));
            assert!(contrast_white(p) >= 4.5, "{c:?} -> {p:?} contrast {}", contrast_white(p));
        }
    }

    #[test]
    fn grey_covers_get_the_neutral_colour() {
        assert_eq!(pill_color(&solid([128, 128, 128], 400)), NEUTRAL);
        assert_eq!(pill_color(&solid([0, 0, 0], 400)), NEUTRAL);
        assert_eq!(pill_color(&[]), NEUTRAL);
    }

    #[test]
    fn vivid_minority_beats_dull_majority() {
        // 70 % dull brown-grey, 30 % vivid blue: the pill is blue
        let mut px = solid([110, 100, 95], 700);
        px.extend(solid([20, 90, 250], 300));
        let [r, g, b] = pill_color(&px);
        assert!(b > r && b > g, "{r} {g} {b}");
    }

    #[test]
    fn waves_take_the_covers_colours() {
        let mut px = solid([20, 60, 220], 700);
        px.extend(solid([250, 180, 20], 300));
        let [a, b] = wave_colors(&px);
        assert!(a[2] > a[0] && a[2] > a[1], "{a:?}");
        assert!(b[0] > b[2] && b[1] > b[2], "{b:?}");
        for c in [[255, 0, 0], [0, 0, 255], [10, 120, 10], [90, 0, 120], [128, 128, 128], [0, 0, 0]] {
            for w in wave_colors(&solid(c, 400)) { assert!(luminance(w) >= 0.2, "{c:?} -> {w:?}"); }
        }
    }

    #[test]
    fn black_bars_of_videos_are_cut_off() {
        let mut px = solid([0, 0, 0], 320 * 30);
        px.extend(solid([200, 100, 50], 320 * 180));
        px.extend(solid([0, 0, 0], 320 * 30));
        assert_eq!((without_bars(320, 240, px.clone()).0, without_bars(320, 240, px).1), (320, 180));
        assert_eq!(without_bars(320, 240, solid([200, 100, 50], 320 * 240)).1, 240);
        assert_eq!(without_bars(320, 240, solid([0, 0, 0], 320 * 240)).1, 240);
        assert_eq!(without_bars(300, 300, solid([0, 0, 0], 300 * 300)).1, 300);
    }

    #[test]
    fn bg_is_small_dark_and_opaque() {
        let px = solid([200, 100, 50], 64 * 64);
        let bg = blurred_bg(64, 64, &px, BG, 0.5);
        assert_eq!(bg.len(), (BG * BG * 4) as usize);
        assert!(bg.chunks(4).all(|p| p[3] == 255 && p[0] <= 101));
    }
}
