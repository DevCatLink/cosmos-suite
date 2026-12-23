//! Animatable properties: a value plus optional keyframes.
//!
//! Every property stores four floats (scalars use [0], points [0..2], colours RGBA), so the
//! timeline, graph editor and effect controls can treat all properties the same way.
//! Keyframe times are in *layer time* (seconds from the layer's start), so moving a layer bar
//! moves its keyframes with it, like After Effects.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};

pub type V4 = [f32; 4];

static NEXT_KEY: AtomicU32 = AtomicU32::new(1);
/// Keyframe ids only keep selections stable while keys are dragged and re-sorted;
/// they are not saved (fresh ids are handed out on load).
pub fn new_key_id() -> u32 { NEXT_KEY.fetch_add(1, Ordering::Relaxed) }

/// How a keyframe side interpolates.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Interp { #[default] Linear, Bezier, Hold }

/// Temporal ease of one keyframe side: AE-style influence (share of the segment, 0..1) and
/// speed relative to the segment's average speed (1 = linear, 0 = eased to a stop).
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug)]
pub struct Ease { pub infl: f32, pub speed: f32 }

impl Ease {
    pub const LINEAR: Ease = Ease { infl: 1.0 / 3.0, speed: 1.0 };
    pub const EASY: Ease = Ease { infl: 0.3333, speed: 0.0 };
}
impl Default for Ease { fn default() -> Self { Ease::LINEAR } }

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Key {
    #[serde(skip, default = "new_key_id")]
    pub id: u32,
    pub t: f64,
    pub v: V4,
    #[serde(default)] pub i_in: Interp,
    #[serde(default)] pub i_out: Interp,
    #[serde(default)] pub e_in: Ease,
    #[serde(default)] pub e_out: Ease,
    /// Spatial tangents (position only), relative to the key's value. Zero = straight path.
    #[serde(default, skip_serializing_if = "is_zero2")] pub tan_in: [f32; 2],
    #[serde(default, skip_serializing_if = "is_zero2")] pub tan_out: [f32; 2],
}
fn is_zero2(v: &[f32; 2]) -> bool { v[0] == 0.0 && v[1] == 0.0 }

impl Key {
    pub fn new(t: f64, v: V4) -> Self {
        Key { id: new_key_id(), t, v, i_in: Interp::Linear, i_out: Interp::Linear, e_in: Ease::LINEAR, e_out: Ease::LINEAR, tan_in: [0.0; 2], tan_out: [0.0; 2] }
    }
    pub fn easy_ease(&mut self, side_in: bool, side_out: bool) {
        if side_in { self.i_in = Interp::Bezier; self.e_in = Ease::EASY; }
        if side_out { self.i_out = Interp::Bezier; self.e_out = Ease::EASY; }
    }
    pub fn set_interp(&mut self, i: Interp) {
        self.i_in = i;
        self.i_out = i;
        if i != Interp::Bezier { self.e_in = Ease::LINEAR; self.e_out = Ease::LINEAR; }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
pub struct Prop {
    pub v: V4,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
}

impl Prop {
    pub fn new(v: V4) -> Self { Prop { v, keys: Vec::new() } }
    pub fn f(x: f32) -> Self { Prop::new([x, 0.0, 0.0, 0.0]) }
    pub fn xy(x: f32, y: f32) -> Self { Prop::new([x, y, 0.0, 0.0]) }
    pub fn animated(&self) -> bool { !self.keys.is_empty() }

    /// Value at layer time `t`.
    pub fn at(&self, t: f64) -> V4 {
        let k = &self.keys;
        match k.len() {
            0 => return self.v,
            1 => return k[0].v,
            _ => {}
        }
        if t <= k[0].t { return k[0].v; }
        let last = k.len() - 1;
        if t >= k[last].t { return k[last].v; }
        let i = k.partition_point(|x| x.t <= t).saturating_sub(1).min(last - 1);
        let (a, b) = (&k[i], &k[i + 1]);
        if a.i_out == Interp::Hold { return a.v; }
        let dt = b.t - a.t;
        if dt <= 1e-9 { return b.v; }
        let u = ((t - a.t) / dt) as f32;
        let p = progress(a, b, u);
        if !is_zero2(&a.tan_out) || !is_zero2(&b.tan_in) {
            // spatial bezier: the ease drives the distance travelled along the curve
            let xy = spatial_point(a, b, p);
            let mut v = lerp4(a.v, b.v, p);
            v[0] = xy[0];
            v[1] = xy[1];
            return v;
        }
        lerp4(a.v, b.v, p)
    }

    pub fn at1(&self, t: f64) -> f32 { self.at(t)[0] }
    pub fn at2(&self, t: f64) -> [f32; 2] { let v = self.at(t); [v[0], v[1]] }

    /// Index of the key at time `t` (within `tol` seconds).
    pub fn key_at(&self, t: f64, tol: f64) -> Option<usize> {
        self.keys.iter().position(|k| (k.t - t).abs() <= tol)
    }

    /// Set the value at `t`: updates/creates a key when animated, otherwise the static value.
    pub fn set(&mut self, t: f64, v: V4, tol: f64) {
        if self.keys.is_empty() { self.v = v; return; }
        if let Some(i) = self.key_at(t, tol) { self.keys[i].v = v; return; }
        self.add_key(t, v);
    }

    pub fn add_key(&mut self, t: f64, v: V4) -> u32 {
        let mut k = Key::new(t, v);
        // a new key inside a hold segment stays hold
        if let Some(n) = self.keys.iter().rev().find(|x| x.t <= t) {
            if n.i_out == Interp::Hold { k.i_in = Interp::Hold; k.i_out = Interp::Hold; }
        }
        let id = k.id;
        let at = self.keys.partition_point(|x| x.t < t);
        self.keys.insert(at, k);
        id
    }

    /// Stopwatch: turn animation on (first key at `t`) or off (keep the current value).
    pub fn toggle_stopwatch(&mut self, t: f64) {
        if self.animated() {
            self.v = self.at(t);
            self.keys.clear();
        } else {
            self.keys.push(Key::new(t, self.v));
        }
    }

    pub fn sort(&mut self) { self.keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal)); }

    /// Remove keys that ended up on the same frame after a drag (the moved one wins).
    pub fn dedup(&mut self, frame: f64, moved: &std::collections::HashSet<u32>) {
        self.sort();
        let mut i = 1;
        while i < self.keys.len() {
            if (self.keys[i].t - self.keys[i - 1].t).abs() < frame * 0.5 {
                let drop = if moved.contains(&self.keys[i].id) { i - 1 } else { i };
                self.keys.remove(drop);
            } else { i += 1; }
        }
    }

    /// Numerical speed (units per second, magnitude over the first `dims` components) at `t`.
    pub fn speed(&self, t: f64, dims: usize) -> f32 {
        let h = 1.0 / 480.0;
        let (a, b) = (self.at(t - h), self.at(t + h));
        let mut s = 0.0;
        for i in 0..dims.min(4) { s += (b[i] - a[i]) * (b[i] - a[i]); }
        s.sqrt() / (2.0 * h as f32)
    }
}

pub fn lerp4(a: V4, b: V4, p: f32) -> V4 {
    [a[0] + (b[0] - a[0]) * p, a[1] + (b[1] - a[1]) * p, a[2] + (b[2] - a[2]) * p, a[3] + (b[3] - a[3]) * p]
}

/// The normalised easing curve of a segment as a CSS-style cubic bezier (x1, y1, x2, y2).
pub fn ease_curve(a: &Key, b: &Key) -> (f32, f32, f32, f32) {
    let o = if a.i_out == Interp::Linear { Ease::LINEAR } else { a.e_out };
    let i = if b.i_in == Interp::Linear { Ease::LINEAR } else { b.e_in };
    let (x1, x2) = (o.infl.clamp(0.01, 1.0), 1.0 - i.infl.clamp(0.01, 1.0));
    (x1, x1 * o.speed, x2, 1.0 - (1.0 - x2) * i.speed)
}

/// Fraction of the way from key `a` to key `b` at normalised time `u`.
pub fn progress(a: &Key, b: &Key, u: f32) -> f32 {
    if a.i_out == Interp::Linear && b.i_in == Interp::Linear { return u; }
    let (x1, y1, x2, y2) = ease_curve(a, b);
    cubic_ease(u, x1, y1, x2, y2)
}

/// y(x) of the cubic bezier (0,0),(x1,y1),(x2,y2),(1,1): Newton steps with a bisection fallback.
pub fn cubic_ease(x: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let bez = |s: f32, p1: f32, p2: f32| { let m = 1.0 - s; 3.0 * m * m * s * p1 + 3.0 * m * s * s * p2 + s * s * s };
    let d = |s: f32, p1: f32, p2: f32| { let m = 1.0 - s; 3.0 * m * m * p1 + 6.0 * m * s * (p2 - p1) + 3.0 * s * s * (1.0 - p2) };
    let mut s = x;
    for _ in 0..8 {
        let e = bez(s, x1, x2) - x;
        if e.abs() < 1e-5 { return bez(s, y1, y2); }
        let dd = d(s, x1, x2);
        if dd.abs() < 1e-6 { break; }
        s = (s - e / dd).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        s = 0.5 * (lo + hi);
        if bez(s, x1, x2) < x { lo = s } else { hi = s }
    }
    bez(s, y1, y2)
}

pub fn bez2(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], s: f32) -> [f32; 2] {
    let m = 1.0 - s;
    let (a, b, c, d) = (m * m * m, 3.0 * m * m * s, 3.0 * m * s * s, s * s * s);
    [a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]]
}

/// Point on the spatial bezier between two position keys at arc-length fraction `p`.
pub fn spatial_point(a: &Key, b: &Key, p: f32) -> [f32; 2] {
    let p0 = [a.v[0], a.v[1]];
    let p3 = [b.v[0], b.v[1]];
    let p1 = [p0[0] + a.tan_out[0], p0[1] + a.tan_out[1]];
    let p2 = [p3[0] + b.tan_in[0], p3[1] + b.tan_in[1]];
    // arc-length table (16 steps is plenty for motion paths)
    const N: usize = 16;
    let mut len = [0.0f32; N + 1];
    let mut prev = p0;
    for i in 1..=N {
        let q = bez2(p0, p1, p2, p3, i as f32 / N as f32);
        len[i] = len[i - 1] + ((q[0] - prev[0]).powi(2) + (q[1] - prev[1]).powi(2)).sqrt();
        prev = q;
    }
    if len[N] < 1e-4 { return bez2(p0, p1, p2, p3, p); }
    let target = p * len[N];
    let i = len.partition_point(|&l| l < target).clamp(1, N);
    let f = (target - len[i - 1]) / (len[i] - len[i - 1]).max(1e-6);
    bez2(p0, p1, p2, p3, ((i - 1) as f32 + f) / N as f32)
}

/// Catmull-Rom style automatic tangents for a position track (AE "auto bezier").
pub fn auto_tangents(p: &mut Prop) {
    let n = p.keys.len();
    for i in 0..n {
        let prev = if i > 0 { Some([p.keys[i - 1].v[0], p.keys[i - 1].v[1]]) } else { None };
        let next = if i + 1 < n { Some([p.keys[i + 1].v[0], p.keys[i + 1].v[1]]) } else { None };
        let (Some(a), Some(b)) = (prev, next) else {
            p.keys[i].tan_in = [0.0; 2];
            p.keys[i].tan_out = [0.0; 2];
            continue;
        };
        let d = [(b[0] - a[0]) / 6.0, (b[1] - a[1]) / 6.0];
        p.keys[i].tan_in = [-d[0], -d[1]];
        p.keys[i].tan_out = d;
    }
}
