//! 2-D affine transforms (layer space → composition space) in After Effects order.

/// x' = a·x + c·y + tx,  y' = b·x + d·y + ty   (y points down, positive rotation is clockwise)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine { pub a: f32, pub b: f32, pub c: f32, pub d: f32, pub tx: f32, pub ty: f32 }

impl Affine {
    pub const ID: Affine = Affine { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 };
    pub fn translate(x: f32, y: f32) -> Self { Affine { tx: x, ty: y, ..Self::ID } }
    pub fn scale(x: f32, y: f32) -> Self { Affine { a: x, d: y, ..Self::ID } }
    pub fn rotate_deg(deg: f32) -> Self {
        let (s, c) = deg.to_radians().sin_cos();
        Affine { a: c, b: s, c: -s, d: c, tx: 0.0, ty: 0.0 }
    }
    /// `self ∘ o`: apply `o` first, then `self`.
    pub fn mul(&self, o: &Affine) -> Affine {
        Affine {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            tx: self.a * o.tx + self.c * o.ty + self.tx,
            ty: self.b * o.tx + self.d * o.ty + self.ty,
        }
    }
    pub fn apply(&self, p: [f32; 2]) -> [f32; 2] { [self.a * p[0] + self.c * p[1] + self.tx, self.b * p[0] + self.d * p[1] + self.ty] }
    /// Apply to a direction (no translation).
    pub fn apply_v(&self, v: [f32; 2]) -> [f32; 2] { [self.a * v[0] + self.c * v[1], self.b * v[0] + self.d * v[1]] }
    pub fn det(&self) -> f32 { self.a * self.d - self.b * self.c }
    pub fn inverse(&self) -> Affine {
        let det = self.det();
        if det.abs() < 1e-12 { return Affine::ID; }
        let i = 1.0 / det;
        let (a, b, c, d) = (self.d * i, -self.b * i, -self.c * i, self.a * i);
        Affine { a, b, c, d, tx: -(a * self.tx + c * self.ty), ty: -(b * self.tx + d * self.ty) }
    }
    /// Average linear scale factor (for pixel-sized parameters like mask feather).
    pub fn mean_scale(&self) -> f32 { self.det().abs().sqrt() }
    /// Decompose into (translation, rotation degrees, scale x, scale y) assuming no skew.
    pub fn decompose(&self) -> ([f32; 2], f32, f32, f32) {
        let sx = (self.a * self.a + self.b * self.b).sqrt();
        let rot = self.b.atan2(self.a).to_degrees();
        let sy = if sx > 1e-9 { self.det() / sx } else { 0.0 };
        ([self.tx, self.ty], rot, sx, sy)
    }
}
