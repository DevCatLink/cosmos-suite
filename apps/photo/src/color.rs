//! Colour and geometry maths done on the CPU: 2D affine maps, camera matrices, white balance
//! in Kelvin, tone-curve LUTs and the Samsung NX lens profiles.

/// 2D affine map: x' = a·x + b·y + c, y' = d·x + e·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aff { pub a: f64, pub b: f64, pub c: f64, pub d: f64, pub e: f64, pub f: f64 }

impl Aff {
    pub const ID: Aff = Aff { a: 1.0, b: 0.0, c: 0.0, d: 0.0, e: 1.0, f: 0.0 };
    pub fn new(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Self { Aff { a, b, c, d, e, f } }
    pub fn translate(x: f64, y: f64) -> Self { Aff::new(1.0, 0.0, x, 0.0, 1.0, y) }
    pub fn scale(sx: f64, sy: f64) -> Self { Aff::new(sx, 0.0, 0.0, 0.0, sy, 0.0) }
    pub fn rotate(rad: f64) -> Self { let (s, c) = rad.sin_cos(); Aff::new(c, -s, 0.0, s, c, 0.0) }
    /// self ∘ o (apply `o` first).
    pub fn then_after(&self, o: &Aff) -> Aff {
        Aff::new(
            self.a * o.a + self.b * o.d, self.a * o.b + self.b * o.e, self.a * o.c + self.b * o.f + self.c,
            self.d * o.a + self.e * o.d, self.d * o.b + self.e * o.e, self.d * o.c + self.e * o.f + self.f,
        )
    }
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) { (self.a * x + self.b * y + self.c, self.d * x + self.e * y + self.f) }
    pub fn det(&self) -> f64 { self.a * self.e - self.b * self.d }
    pub fn mirrored(&self) -> bool { self.det() < 0.0 }
    /// Uniform scale factor (these maps are similarities: rotation, flips, uniform zoom).
    pub fn scale_factor(&self) -> f64 { self.det().abs().sqrt() }
    pub fn inverse(&self) -> Aff {
        let det = self.det();
        let det = if det.abs() < 1e-12 { 1e-12 } else { det };
        let (a, b, d, e) = (self.e / det, -self.b / det, -self.d / det, self.a / det);
        Aff::new(a, b, -(a * self.c + b * self.f), d, e, -(d * self.c + e * self.f))
    }
    /// Rows for a shader constant buffer: [a b c w0], [d e f w1].
    pub fn rows(&self, w0: f32, w1: f32) -> [[f32; 4]; 2] {
        [[self.a as f32, self.b as f32, self.c as f32, w0], [self.d as f32, self.e as f32, self.f as f32, w1]]
    }
}

pub type M3 = [[f64; 3]; 3];

pub fn m3_mul(a: &M3, b: &M3) -> M3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 { for j in 0..3 { r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum(); } }
    r
}
pub fn m3_vec(a: &M3, v: [f64; 3]) -> [f64; 3] { [0, 1, 2].map(|i| a[i][0] * v[0] + a[i][1] * v[1] + a[i][2] * v[2]) }
pub fn m3_inv(m: &M3) -> M3 {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let det = if det.abs() < 1e-12 { 1e-12 } else { det };
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            // cofactor of (j, i)
            let (r0, r1) = ([0, 1, 2].into_iter().filter(|&x| x != j).collect::<Vec<_>>(), [0, 1, 2].into_iter().filter(|&x| x != i).collect::<Vec<_>>());
            let c = m[r0[0]][r1[0]] * m[r0[1]][r1[1]] - m[r0[0]][r1[1]] * m[r0[1]][r1[0]];
            r[i][j] = if (i + j) % 2 == 0 { c } else { -c } / det;
        }
    }
    r
}
pub fn diag(v: [f64; 3]) -> M3 { [[v[0], 0.0, 0.0], [0.0, v[1], 0.0], [0.0, 0.0, v[2]]] }

/// Linear sRGB (D65) -> XYZ.
pub const XYZ_RGB: M3 = [[0.4124564, 0.3575761, 0.1804375], [0.2126729, 0.7151522, 0.0721750], [0.0193339, 0.1191920, 0.9503041]];

/// Camera colour description from the raw file (or identity for already-developed files).
#[derive(Clone, Debug)]
pub struct CamColor {
    /// XYZ -> camera RGB (Adobe DNG style ColorMatrix, D65).
    pub cam_xyz: M3,
    /// Camera RGB (white-balanced) -> linear sRGB. Rows sum to 1, so white stays white.
    pub rgb_cam: M3,
    /// White balance multipliers the photo was shot with (camera space, G = 1).
    pub as_shot: [f64; 3],
}

impl CamColor {
    pub fn new(cam_xyz: M3, as_shot: [f64; 3]) -> Self {
        // dcraw: cam_rgb = cam_xyz · xyz_rgb, rows normalised to 1, then inverted
        let mut cam_rgb = m3_mul(&cam_xyz, &XYZ_RGB);
        for row in &mut cam_rgb {
            let s: f64 = row.iter().sum();
            if s.abs() > 1e-9 { for v in row.iter_mut() { *v /= s; } }
        }
        CamColor { cam_xyz, rgb_cam: m3_inv(&cam_rgb), as_shot }
    }

    /// Multipliers (camera space, G = 1) that make a grey card under (temp K, tint) neutral.
    pub fn mul_for(&self, temp: f64, tint: f64) -> [f64; 3] {
        let (x, y) = xy_for(temp, tint);
        let xyz = [x / y, 1.0, (1.0 - x - y) / y];
        let cam = m3_vec(&self.cam_xyz, xyz);
        let m = [1.0 / cam[0].max(1e-6), 1.0 / cam[1].max(1e-6), 1.0 / cam[2].max(1e-6)];
        [m[0] / m[1], 1.0, m[2] / m[1]]
    }

    /// Inverse of `mul_for`: the (temp, tint) whose multipliers are closest to `mul`.
    pub fn temp_tint_for(&self, mul: [f64; 3]) -> (f64, f64) {
        let cam = [1.0 / mul[0].max(1e-6), 1.0 / mul[1].max(1e-6), 1.0 / mul[2].max(1e-6)];
        let xyz = m3_vec(&m3_inv(&self.cam_xyz), cam);
        let s = xyz[0] + xyz[1] + xyz[2];
        if s.abs() < 1e-9 { return (5500.0, 0.0); }
        let (x, y) = (xyz[0] / s, xyz[1] / s);
        temp_tint_from_xy(x, y)
    }
}

/// Planckian locus (Kang et al. 2002), 1667–25000 K.
fn locus_xy(t: f64) -> (f64, f64) {
    let t = t.clamp(1667.0, 25000.0);
    let (t2, t3) = (t * t, t * t * t);
    let x = if t <= 4000.0 {
        -0.2661239e9 / t3 - 0.2343589e6 / t2 + 0.8776956e3 / t + 0.179910
    } else {
        -3.0258469e9 / t3 + 2.1070379e6 / t2 + 0.2226347e3 / t + 0.240390
    };
    let (x2, x3) = (x * x, x * x * x);
    let y = if t <= 2222.0 {
        -1.1063814 * x3 - 1.34811020 * x2 + 2.18555832 * x - 0.20219683
    } else if t <= 4000.0 {
        -0.9549476 * x3 - 1.37418593 * x2 + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x3 - 5.87338670 * x2 + 3.75112997 * x - 0.37001483
    };
    (x, y)
}
fn uv_of(x: f64, y: f64) -> (f64, f64) { let d = -2.0 * x + 12.0 * y + 3.0; (4.0 * x / d, 6.0 * y / d) }
fn xy_of(u: f64, v: f64) -> (f64, f64) { let d = 2.0 * u - 8.0 * v + 4.0; (3.0 * u / d, 2.0 * v / d) }
/// Unit normal of the locus in uv pointing to the green side (+v).
fn locus_normal(t: f64) -> (f64, f64) {
    let (a, b) = (locus_xy(t * 0.99), locus_xy(t * 1.01));
    let (u0, v0) = uv_of(a.0, a.1);
    let (u1, v1) = uv_of(b.0, b.1);
    let (tu, tv) = (u1 - u0, v1 - v0);
    let n = (tu * tu + tv * tv).sqrt().max(1e-12);
    let (nu, nv) = (-tv / n, tu / n);
    if nv < 0.0 { (-nu, -nv) } else { (nu, nv) }
}
/// Tint units: 1 = 0.0003 Δuv (±150 ≈ Lightroom's range). Positive tint = magenta image.
const TINT_UNIT: f64 = 0.0003;

pub fn xy_for(temp: f64, tint: f64) -> (f64, f64) {
    let (x, y) = locus_xy(temp);
    let (u, v) = uv_of(x, y);
    let (nu, nv) = locus_normal(temp);
    // a greener illuminant needs magenta compensation: +tint moves the illuminant to green
    xy_of(u + nu * tint * TINT_UNIT, v + nv * tint * TINT_UNIT)
}

pub fn temp_tint_from_xy(x: f64, y: f64) -> (f64, f64) {
    let (u, v) = uv_of(x, y);
    let dist = |t: f64| { let (lx, ly) = locus_xy(t); let (lu, lv) = uv_of(lx, ly); (u - lu).powi(2) + (v - lv).powi(2) };
    // coarse search in mired, then golden-section refine
    let mut best = 5000.0;
    let mut bd = f64::MAX;
    let mut m = 40.0;
    while m <= 600.0 {
        let t = 1e6 / m;
        let d = dist(t);
        if d < bd { bd = d; best = t; }
        m += 5.0;
    }
    let (mut lo, mut hi) = (1e6 / (1e6 / best + 5.0), 1e6 / (1e6 / best - 5.0).max(1.0));
    for _ in 0..40 {
        let a = lo + (hi - lo) * 0.382;
        let b = lo + (hi - lo) * 0.618;
        if dist(a) < dist(b) { hi = b } else { lo = a }
    }
    let t = ((lo + hi) * 0.5).clamp(2000.0, 25000.0);
    let (lx, ly) = locus_xy(t);
    let (lu, lv) = uv_of(lx, ly);
    let (nu, nv) = locus_normal(t);
    let tint = ((u - lu) * nu + (v - lv) * nv) / TINT_UNIT;
    (t, tint)
}

/// White balance for already-developed files (JPEG/PNG/…): relative temperature/tint in -100..100
/// as gains in linear sRGB. Luminance is kept roughly constant.
pub fn relative_wb(temp: f64, tint: f64) -> [f64; 3] {
    let (t, k) = (temp / 100.0, tint / 100.0);
    let g = [2f64.powf(0.7 * t), 2f64.powf(-0.35 * k), 2f64.powf(-0.7 * t)];
    let l = 0.2126 * g[0] + 0.7152 * g[1] + 0.0722 * g[2];
    [g[0] / l, g[1] / l, g[2] / l]
}

/// Inverse of `relative_wb`: which (temp, tint) makes linear colour `c` neutral.
pub fn relative_wb_for_neutral(c: [f64; 3]) -> (f64, f64) {
    let g = [1.0 / c[0].max(1e-5), 1.0 / c[1].max(1e-5), 1.0 / c[2].max(1e-5)];
    let t = (g[0] / g[2]).log2() / 1.4 * 100.0;
    let k = -(g[1] / (g[0] * g[2]).sqrt()).log2() / 0.35 * 100.0;
    (t.clamp(-100.0, 100.0), k.clamp(-100.0, 100.0))
}

// ---------------------------------------------------------------------------------------------- curves

/// Monotone cubic (Fritsch–Carlson) through the points, evaluated at x. Points sorted by x.
pub fn curve_eval(pts: &[[f32; 2]], x: f32) -> f32 {
    if pts.len() < 2 { return x; }
    if x <= pts[0][0] { return pts[0][1]; }
    let n = pts.len();
    if x >= pts[n - 1][0] { return pts[n - 1][1]; }
    let dx: Vec<f32> = (0..n - 1).map(|i| (pts[i + 1][0] - pts[i][0]).max(1e-6)).collect();
    let sl: Vec<f32> = (0..n - 1).map(|i| (pts[i + 1][1] - pts[i][1]) / dx[i]).collect();
    let mut m = vec![0f32; n];
    m[0] = sl[0];
    m[n - 1] = sl[n - 2];
    for i in 1..n - 1 { m[i] = if sl[i - 1] * sl[i] <= 0.0 { 0.0 } else { (sl[i - 1] + sl[i]) * 0.5 }; }
    for i in 0..n - 1 {
        if sl[i] == 0.0 { m[i] = 0.0; m[i + 1] = 0.0; continue; }
        let (a, b) = (m[i] / sl[i], m[i + 1] / sl[i]);
        let h = a * a + b * b;
        if h > 9.0 { let t = 3.0 / h.sqrt(); m[i] = t * a * sl[i]; m[i + 1] = t * b * sl[i]; }
    }
    let i = (0..n - 1).find(|&i| x < pts[i + 1][0]).unwrap_or(n - 2);
    let t = (x - pts[i][0]) / dx[i];
    let (t2, t3) = (t * t, t * t * t);
    (2.0 * t3 - 3.0 * t2 + 1.0) * pts[i][1] + (t3 - 2.0 * t2 + t) * dx[i] * m[i] + (-2.0 * t3 + 3.0 * t2) * pts[i + 1][1] + (t3 - t2) * dx[i] * m[i + 1]
}

/// 256-entry LUT, RGBA: channel curve applied after the master curve.
pub fn curve_lut(master: &[[f32; 2]], ch: [&[[f32; 2]]; 3]) -> Vec<[f32; 4]> {
    (0..256).map(|i| {
        let x = i as f32 / 255.0;
        let m = curve_eval(master, x);
        [curve_eval(ch[0], m), curve_eval(ch[1], m), curve_eval(ch[2], m), 1.0]
    }).collect()
}

// ---------------------------------------------------------------------------------------------- lenses

/// One lens from the lensfun database (data/db/mil-samsung.xml, CC BY-SA 3.0):
/// ptlens distortion (focal, a, b, c) and lateral CA (focal, red scale, blue scale).
pub struct LensProfile {
    pub name: &'static str,
    /// Samsung makernote LensType ids (ExifTool Samsung::Type2 tag 0xa003).
    pub samsung_ids: &'static [u16],
    pub dist: &'static [(f32, f32, f32, f32)],
    pub tca: &'static [(f32, f32, f32)],
}

pub static LENSES: &[LensProfile] = &[
    LensProfile { name: "Samsung NX 16-50mm f/3.5-5.6 Power Zoom ED OIS (NX300M kit)", samsung_ids: &[15],
        dist: &[(16.0, 0.01687, -0.04326, -0.03389), (19.0, 0.00841, -0.01748, -0.03254), (22.0, 0.0085, -0.02678, -0.00262), (30.0, 0.0, -0.00441, 0.0), (50.0, 0.0, 0.00145, 0.0)], tca: &[] },
    LensProfile { name: "Samsung NX 20-50mm f/3.5-5.6 ED (kit)", samsung_ids: &[4],
        dist: &[(20.0, 0.01347, -0.05952, 0.01561), (24.0, 0.00549, -0.03312, 0.00984), (28.0, 0.01064, -0.04256, 0.03338), (35.0, -0.001, -0.00843, 0.02713), (45.0, 0.00716, -0.0379, 0.06902), (50.0, -0.02119, 0.06813, -0.06118)], tca: &[] },
    LensProfile { name: "Samsung NX 18-55mm f/3.5-5.6 OIS", samsung_ids: &[2],
        dist: &[(18.0, 0.01917, -0.0495, -0.00128), (24.0, 0.01457, -0.03302, 0.01717), (29.0, 0.00579, -0.00789, 0.00912), (35.0, 0.01159, -0.02243, 0.02113), (40.0, 0.0, 0.01092, 0.0), (45.0, 0.0, 0.01095, 0.0), (55.0, 0.0, 0.01144, 0.0)],
        tca: &[(18.0, 1.0007, 0.9999), (24.0, 1.0006, 0.9996), (29.0, 1.0004, 0.9999), (35.0, 1.0006, 0.9998), (40.0, 1.0003, 0.9999), (45.0, 1.0003, 0.9997), (55.0, 1.0002, 0.9996)] },
    LensProfile { name: "Samsung NX 16-50mm f/2-2.8 S ED OIS", samsung_ids: &[13],
        dist: &[(16.0, 0.0203205, -0.0676904, 0.0111715), (18.0, 0.020792, -0.0686152, 0.0197276), (20.0, 0.0172344, -0.0543226, 0.0299837), (24.0, 0.0155267, -0.0501203, 0.0445292), (28.0, 0.0102037, -0.0307215, 0.0305597), (35.0, 0.00549602, -0.0141091, 0.0176549), (50.0, 0.00254197, -0.0039695, 0.00760788)], tca: &[] },
    LensProfile { name: "Samsung NX 30mm f/2 Pancake", samsung_ids: &[1], dist: &[(30.0, 0.0, -0.00596, 0.0)], tca: &[] },
    LensProfile { name: "Samsung NX 16mm f/2.4 Pancake", samsung_ids: &[8], dist: &[(16.0, 0.00013, -0.00589, -0.04838)], tca: &[(16.0, 1.000616, 0.9997845)] },
    LensProfile { name: "Samsung NX 20mm f/2.8 Pancake", samsung_ids: &[5], dist: &[(20.0, 0.0065, -0.03633, 0.00495)], tca: &[(20.0, 1.0006749, 0.9996819)] },
    LensProfile { name: "Samsung NX 45mm f/1.8", samsung_ids: &[10, 11], dist: &[(45.0, 0.0, -0.00974, 0.0)], tca: &[(45.0, 1.0001884, 0.9997324)] },
    LensProfile { name: "Samsung NX 50-200mm f/4-5.6 ED OIS", samsung_ids: &[3],
        dist: &[(50.0, 0.0030041, -0.0128545, 0.0014847), (64.0, -0.003298, 0.0073899, -0.0085143), (75.0, 0.0031289, -0.0154045, 0.0205798), (100.0, -0.000914, 0.004895, -0.0014004), (130.0, -4.74e-05, 0.0024253, 0.000511), (145.0, -0.0054457, 0.0265495, -0.0350007), (200.0, 0.013153, -0.0362638, 0.0340849)],
        tca: &[(50.0, 1.000376, 0.9998868), (64.0, 1.0000945, 1.0000069), (75.0, 0.9999506, 1.0000683), (100.0, 0.9996197, 1.0002286), (130.0, 0.9993261, 1.0002074), (145.0, 0.9992505, 1.0000822), (200.0, 0.9992397, 0.9997616)] },
];

/// Distortion (a, b, c) and CA (red, blue) of a lens at a focal length (linear interpolation).
pub fn lens_at(p: &LensProfile, focal: f32) -> ([f32; 3], [f32; 2]) {
    fn interp<const N: usize>(rows: &[(f32, [f32; N])], f: f32, def: [f32; N]) -> [f32; N] {
        if rows.is_empty() { return def; }
        if f <= rows[0].0 { return rows[0].1; }
        for w in rows.windows(2) {
            if f <= w[1].0 {
                let t = (f - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
                let mut r = [0.0; N];
                for i in 0..N { r[i] = w[0].1[i] + (w[1].1[i] - w[0].1[i]) * t; }
                return r;
            }
        }
        rows[rows.len() - 1].1
    }
    let d: Vec<(f32, [f32; 3])> = p.dist.iter().map(|&(f, a, b, c)| (f, [a, b, c])).collect();
    let t: Vec<(f32, [f32; 2])> = p.tca.iter().map(|&(f, r, b)| (f, [r, b])).collect();
    (interp(&d, focal, [0.0; 3]), interp(&t, focal, [1.0, 1.0]))
}

/// ptlens radial factor at normalised radius r (1 = half the short side).
pub fn ptlens(abc: [f32; 3], manual: f32, r: f32) -> f32 {
    let [a, b, c] = abc;
    (a * r * r * r + b * r * r + c * r + 1.0 - a - b - c) * (1.0 + manual * r * r)
}

/// Zoom factor (≤ 1) so the corrected image has no empty corners or edges.
pub fn lens_autoscale(abc: [f32; 3], manual: f32, w: f32, h: f32) -> f32 {
    let norm = w.min(h) * 0.5;
    let mut worst = 1.0f32;
    // sample the frame border: where the source would be read from outside the image, zoom in
    for i in 0..=32 {
        let t = i as f32 / 32.0;
        for (x, y) in [(t * w * 0.5, h * 0.5), (w * 0.5, t * h * 0.5)] {
            let r = (x * x + y * y).sqrt() / norm;
            let f = ptlens(abc, manual, r);
            let k = (f * x / (w * 0.5)).max(f * y / (h * 0.5));
            worst = worst.max(k);
        }
    }
    1.0 / worst
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kelvin_roundtrip() {
        for &(t, tint) in &[(3200.0, 0.0), (5500.0, 10.0), (7500.0, -20.0), (2600.0, 30.0)] {
            let (x, y) = xy_for(t, tint);
            let (t2, k2) = temp_tint_from_xy(x, y);
            assert!((t2 - t).abs() / t < 0.01, "{t} -> {t2}");
            assert!((k2 - tint).abs() < 1.0, "{tint} -> {k2}");
        }
    }
    #[test]
    fn camera_wb_roundtrip() {
        // Samsung NX300M ColorMatrix (rawloader / Adobe), /10000
        let m = [7557.0, -2522.0, -739.0, -4679.0, 12949.0, 1894.0, -840.0, 1777.0, 5311.0];
        let cam_xyz = [[m[0] / 1e4, m[1] / 1e4, m[2] / 1e4], [m[3] / 1e4, m[4] / 1e4, m[5] / 1e4], [m[6] / 1e4, m[7] / 1e4, m[8] / 1e4]];
        let cc = CamColor::new(cam_xyz, [2.0, 1.0, 1.5]);
        let mul = cc.mul_for(5000.0, 5.0);
        let (t, k) = cc.temp_tint_for(mul);
        assert!((t - 5000.0).abs() < 50.0 && (k - 5.0).abs() < 1.0, "{t} {k}");
        // daylight multipliers of the NX300M look like a real camera's (R ~2, B ~1.5)
        let d = cc.mul_for(5500.0, 0.0);
        assert!(d[0] > 1.4 && d[0] < 2.8 && d[2] > 1.1 && d[2] < 2.2, "{d:?}");
        // white stays white through rgb_cam
        let w = m3_vec(&cc.rgb_cam, [1.0, 1.0, 1.0]);
        for v in w { assert!((v - 1.0).abs() < 1e-6); }
    }
    #[test]
    fn affine_inverse() {
        let m = Aff::rotate(0.3).then_after(&Aff::scale(2.0, 2.0)).then_after(&Aff::translate(5.0, -3.0));
        let (x, y) = m.inverse().apply(m.apply(7.0, 11.0).0, m.apply(7.0, 11.0).1);
        assert!((x - 7.0).abs() < 1e-9 && (y - 11.0).abs() < 1e-9);
    }
    #[test]
    fn curve_identity() {
        let p = [[0.0, 0.0], [1.0, 1.0]];
        for i in 0..=10 { let x = i as f32 / 10.0; assert!((curve_eval(&p, x) - x).abs() < 1e-5); }
        let s = [[0.0, 0.0], [0.25, 0.2], [0.75, 0.8], [1.0, 1.0]];
        let mut last = -1.0;
        for i in 0..=100 { let v = curve_eval(&s, i as f32 / 100.0); assert!(v >= last); last = v; }
    }
    #[test]
    fn relative_wb_inverse() {
        let g = relative_wb(30.0, -20.0);
        let c = [1.0 / g[0], 1.0 / g[1], 1.0 / g[2]];
        let (t, k) = relative_wb_for_neutral(c);
        assert!((t - 30.0).abs() < 0.01 && (k + 20.0).abs() < 0.01, "{t} {k}");
    }
    #[test]
    fn autoscale_barrel_is_one() {
        let (abc, _) = lens_at(&LENSES[1], 20.0);
        let s = lens_autoscale(abc, 0.0, 5472.0, 3648.0);
        assert!(s <= 1.0 && s > 0.9, "{s}");
    }
}
