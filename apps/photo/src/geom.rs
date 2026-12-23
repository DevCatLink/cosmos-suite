//! Photo geometry: rotate/flip, straighten and crop as affine maps between
//! S (source pixels, EXIF-oriented), U (after the user's quarter turns and flips) and
//! O (output pixels of the cropped, straightened photo).

use crate::color::Aff;
use crate::doc::Geometry;

/// U <- S and the size of U.
pub fn user_from_source(g: &Geometry, sw: f64, sh: f64) -> (Aff, (f64, f64)) {
    let mut m = Aff::ID;
    if g.flip_h { m = Aff::new(-1.0, 0.0, sw, 0.0, 1.0, 0.0).then_after(&m); }
    if g.flip_v { m = Aff::new(1.0, 0.0, 0.0, 0.0, -1.0, sh).then_after(&m); }
    let (mut w, mut h) = (sw, sh);
    for _ in 0..(g.rot90 % 4) {
        // quarter turn clockwise: (x, y) -> (h - y, x)
        m = Aff::new(0.0, -1.0, h, 1.0, 0.0, 0.0).then_after(&m);
        std::mem::swap(&mut w, &mut h);
    }
    (m, (w, h))
}

/// Size of the developed photo in pixels.
pub fn out_size(g: &Geometry, sw: f64, sh: f64) -> (u32, u32) {
    let (_, (uw, uh)) = user_from_source(g, sw, sh);
    (((g.crop[2] as f64 * uw).round() as u32).max(1), ((g.crop[3] as f64 * uh).round() as u32).max(1))
}

/// U px <- O px (crop box with straighten rotation).
pub fn user_from_out(g: &Geometry, uw: f64, uh: f64) -> Aff {
    let (ow, oh) = ((g.crop[2] as f64 * uw).round().max(1.0), (g.crop[3] as f64 * uh).round().max(1.0));
    let s = g.crop[2] as f64 * uw / ow;
    let c = (g.crop[0] as f64 * uw, g.crop[1] as f64 * uh);
    Aff::translate(c.0, c.1)
        .then_after(&Aff::rotate((g.angle as f64).to_radians()))
        .then_after(&Aff::scale(s, s))
        .then_after(&Aff::translate(-ow / 2.0, -oh / 2.0))
}

/// S px <- O px.
pub fn source_from_out(g: &Geometry, sw: f64, sh: f64) -> Aff {
    let (u_s, (uw, uh)) = user_from_source(g, sw, sh);
    u_s.inverse().then_after(&user_from_out(g, uw, uh))
}

/// The same geometry without crop and straighten (what the crop tool shows).
pub fn uncropped(g: &Geometry) -> Geometry { Geometry { angle: 0.0, crop: [0.5, 0.5, 1.0, 1.0], ..g.clone() } }

/// Corners of the crop box in U px (for the crop overlay).
pub fn crop_corners(g: &Geometry, uw: f64, uh: f64) -> [(f64, f64); 4] {
    let m = user_from_out(g, uw, uh);
    let (ow, oh) = ((g.crop[2] as f64 * uw).round().max(1.0), (g.crop[3] as f64 * uh).round().max(1.0));
    [m.apply(0.0, 0.0), m.apply(ow, 0.0), m.apply(ow, oh), m.apply(0.0, oh)]
}

/// Largest factor (≤ 1) the crop box can keep around its centre while staying inside the photo.
pub fn fit_factor(g: &Geometry, uw: f64, uh: f64) -> f64 {
    let (c, a) = ((g.crop[0] as f64 * uw, g.crop[1] as f64 * uh), (g.angle as f64).to_radians());
    let (hw, hh) = (g.crop[2] as f64 * uw * 0.5, g.crop[3] as f64 * uh * 0.5);
    let (s, co) = a.sin_cos();
    let mut k: f64 = 1.0;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let (dx, dy) = (co * sx * hw - s * sy * hh, s * sx * hw + co * sy * hh);
        for (d, lo, hi) in [(dx, c.0, uw - c.0), (dy, c.1, uh - c.1)] {
            if d > 1e-9 { k = k.min(hi / d); }
            if d < -1e-9 { k = k.min(lo / -d); }
        }
    }
    k.max(0.0)
}

/// Shrink the crop (keeping centre and aspect) and pull its centre inside so it fits the photo.
pub fn constrain(g: &mut Geometry, uw: f64, uh: f64) {
    for v in &mut g.crop[2..] { *v = v.clamp(0.01, 1.0); }
    g.crop[0] = g.crop[0].clamp(0.0, 1.0);
    g.crop[1] = g.crop[1].clamp(0.0, 1.0);
    let k = fit_factor(g, uw, uh);
    if k < 1.0 {
        g.crop[2] *= k as f32;
        g.crop[3] *= k as f32;
    }
}

/// Mirror the photo as it's seen on screen, with the crop and straighten angle following the picture.
pub fn flip(g: &mut Geometry, horizontal: bool) {
    // flips are stored before the quarter turns, so after an odd number of turns the axes swap
    if horizontal != (g.rot90 % 2 == 1) { g.flip_h = !g.flip_h; } else { g.flip_v = !g.flip_v; }
    let i = if horizontal { 0 } else { 1 };
    g.crop[i] = 1.0 - g.crop[i];
    g.angle = -g.angle;
}

/// Aspect ratio (w/h) the crop should keep, or None for free.
pub fn aspect_ratio(g: &Geometry, uw: f64, uh: f64) -> Option<f64> {
    let a = crate::doc::ASPECTS.get(g.aspect).map(|a| a.1).unwrap_or(0.0);
    if a == 0.0 { None } else if a < 0.0 { Some(uw / uh) } else { Some(a as f64) }
}

/// Apply an aspect preset: the largest box of that ratio around the current centre.
pub fn apply_aspect(g: &mut Geometry, uw: f64, uh: f64) {
    if let Some(r) = aspect_ratio(g, uw, uh) {
        let (cw, ch) = (g.crop[2] as f64 * uw, g.crop[3] as f64 * uh);
        let (mut w, mut h) = (cw, cw / r);
        if h > ch { h = ch; w = ch * r; }
        // grow back to the photo's full size if the old crop was smaller than the new ratio needs
        let full = (uw.min(uh * r), uh.min(uw / r));
        if w < full.0 * 0.999 && (cw - w).abs() < 1.0 && (ch - h).abs() < 1.0 { w = full.0; h = full.1; }
        g.crop[2] = (w / uw) as f32;
        g.crop[3] = (h / uh) as f32;
    }
    constrain(g, uw, uh);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_crop_maps_to_source() {
        let mut g = Geometry::default();
        let m = source_from_out(&g, 600.0, 400.0);
        assert_eq!(out_size(&g, 600.0, 400.0), (600, 400));
        let p = m.apply(10.0, 20.0);
        assert!((p.0 - 10.0).abs() < 1e-9 && (p.1 - 20.0).abs() < 1e-9);
        g.rot90 = 1;
        assert_eq!(out_size(&g, 600.0, 400.0), (400, 600));
        // after a clockwise quarter turn the output's top-left shows the source's bottom-left
        let m = source_from_out(&g, 600.0, 400.0);
        let p = m.apply(0.0, 0.0);
        assert!((p.0 - 0.0).abs() < 1e-9 && (p.1 - 400.0).abs() < 1e-9, "{p:?}");
    }
    /// Flipping must show exactly the same part of the photo, mirrored on screen, at any rotation.
    #[test]
    fn flip_mirrors_what_is_on_screen() {
        for rot90 in 0..4 {
            for horizontal in [true, false] {
                let mut g = Geometry { rot90, flip_v: rot90 == 2, angle: 5.0, crop: [0.4, 0.55, 0.5, 0.4], ..Default::default() };
                let before = source_from_out(&g, 600.0, 400.0);
                let (w, h) = out_size(&g, 600.0, 400.0);
                flip(&mut g, horizontal);
                assert_eq!(out_size(&g, 600.0, 400.0), (w, h));
                let after = source_from_out(&g, 600.0, 400.0);
                let (w, h) = (w as f64, h as f64);
                for (x, y) in [(0.0, 0.0), (w, 0.0), (30.0, 70.0)] {
                    let a = after.apply(x, y);
                    let b = if horizontal { before.apply(w - x, y) } else { before.apply(x, h - y) };
                    assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3, "rot {rot90} h {horizontal}: {a:?} {b:?}");
                }
            }
        }
    }
    #[test]
    fn straighten_shrinks_crop() {
        let mut g = Geometry { angle: 10.0, ..Default::default() };
        constrain(&mut g, 600.0, 400.0);
        assert!(g.crop[2] < 1.0);
        assert!(fit_factor(&g, 600.0, 400.0) >= 0.9999);
    }
}
