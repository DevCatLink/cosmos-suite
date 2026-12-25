//! Pen lines: from the points of the pen to the area that gets inked, erasing, selecting, and how ink
//! is stored.

use crate::model::*;

/// Half the width of the line at a point.
pub fn radius(pen: Pen, width: f32, pressure: f32) -> f32 {
    let p = pressure.clamp(0.0, 1.0);
    0.5 * width * match pen {
        Pen::Fountain => 0.35 + 1.1 * p,
        Pen::Ball => 0.9 + 0.2 * p,
        Pen::Pencil => 0.6 + 0.7 * p,
        Pen::Brush => 0.12 + 2.2 * p * p,
        Pen::Marker => 1.0,
    }
}

/// How much of the paper the ink covers.
pub fn opacity(pen: Pen) -> f32 { match pen { Pen::Marker => 0.38, Pen::Pencil => 0.78, _ => 1.0 } }

type P2 = [f32; 2];
fn sub(a: P2, b: P2) -> P2 { [a[0] - b[0], a[1] - b[1]] }
fn len(a: P2) -> f32 { a[0].hypot(a[1]) }
fn xy(p: &[f32; 3]) -> P2 { [p[0], p[1]] }

/// Steadies the points of a pen while it draws, and leaves out those that change nothing.
#[derive(Clone, Debug, Default)]
pub struct Smoother { last: Option<[f32; 3]>, raw: Option<[f32; 3]> }

impl Smoother {
    /// `step`: the smallest distance worth a point (about half a pixel).
    pub fn add(&mut self, p: [f32; 3], step: f32, out: &mut Vec<[f32; 3]>) {
        self.raw = Some(p);
        let Some(l) = self.last else { self.last = Some(p); out.push(p); return };
        // follows quickly when the pen is fast, steadies it when it's slow
        let d = len(sub(xy(&p), xy(&l)));
        let k = (0.45 + d / (step * 24.0)).min(0.9);
        let q = [l[0] + (p[0] - l[0]) * k, l[1] + (p[1] - l[1]) * k, l[2] + (p[2] - l[2]) * 0.35];
        if len(sub(xy(&q), xy(&l))) < step { return; }
        self.last = Some(q);
        out.push(q);
    }
    /// The pen was lifted: the line ends where the pen was.
    pub fn end(&mut self, out: &mut Vec<[f32; 3]>) {
        if let (Some(r), Some(l)) = (self.raw, self.last) { if len(sub(xy(&r), xy(&l))) > 0.05 { out.push([r[0], r[1], l[2]]); } }
        *self = Smoother::default();
    }
}

/// The inked area as closed outlines, all turning the same way: fill them together with the non-zero rule.
pub fn outline(s: &Stroke) -> Vec<Vec<P2>> {
    let mut pts: Vec<[f32; 3]> = Vec::with_capacity(s.pts.len());
    for p in &s.pts { if pts.last().is_none_or(|l| len(sub(xy(p), xy(l))) > 0.02) { pts.push(*p); } }
    if s.closed && pts.len() > 2 { let p = pts[0]; pts.push(p); }
    let r = |p: &[f32; 3]| radius(s.pen, s.width, p[2]).max(0.1);
    if pts.len() < 2 { return pts.first().map(|p| vec![circle(xy(p), r(p))]).unwrap_or_default(); }
    let mut out = Vec::new();
    let mut from = 0;
    for i in 1..pts.len() {
        // a smooth piece ends at a sharp corner; the round ends of both pieces make the corner round
        let corner = i + 1 < pts.len() && {
            let (a, b) = (sub(xy(&pts[i]), xy(&pts[i - 1])), sub(xy(&pts[i + 1]), xy(&pts[i])));
            a[0] * b[0] + a[1] * b[1] < 0.75 * len(a) * len(b)
        };
        if corner || i + 1 == pts.len() { out.push(ribbon(&pts[from..=i], &r)); from = i; }
    }
    out
}

fn circle(c: P2, r: f32) -> Vec<P2> {
    let n = arc_steps(r) * 2;
    (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; [c[0] + r * a.cos(), c[1] + r * a.sin()] }).collect()
}

/// Pieces of half a circle: finer for thick lines.
fn arc_steps(r: f32) -> usize { ((r * 6.0).sqrt() * 2.2).ceil().clamp(4.0, 40.0) as usize }

fn ribbon(p: &[[f32; 3]], r: &impl Fn(&[f32; 3]) -> f32) -> Vec<P2> {
    let n = p.len();
    let dir = |i: usize| { let (a, b) = (xy(&p[i.saturating_sub(1)]), xy(&p[(i + 1).min(n - 1)])); let d = sub(b, a); let l = len(d).max(1e-6); [d[0] / l, d[1] / l] };
    let mut left = Vec::with_capacity(2 * n + 24);
    let mut right = Vec::with_capacity(n);
    for i in 0..n {
        let (d, w) = (dir(i), r(&p[i]));
        left.push([p[i][0] + d[1] * w, p[i][1] - d[0] * w]);
        right.push([p[i][0] - d[1] * w, p[i][1] + d[0] * w]);
    }
    let cap = |out: &mut Vec<P2>, i: usize, start: f32| {
        let w = r(&p[i]);
        let k = arc_steps(w);
        for j in 1..k { let a = start + std::f32::consts::PI * j as f32 / k as f32; out.push([p[i][0] + w * a.cos(), p[i][1] + w * a.sin()]); }
    };
    let (d0, d1) = (dir(0), dir(n - 1));
    cap(&mut left, n - 1, (-d1[0]).atan2(d1[1]));
    left.extend(right.into_iter().rev());
    cap(&mut left, 0, d0[0].atan2(-d0[1]));
    left
}

/// left, top, right, bottom of the ink.
pub fn bounds(s: &Stroke) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in &s.pts { let r = radius(s.pen, s.width, p[2]); b = [b[0].min(p[0] - r), b[1].min(p[1] - r), b[2].max(p[0] + r), b[3].max(p[1] + r)]; }
    b
}

pub fn item_bounds(i: &Item) -> [f32; 4] {
    match &i.kind { Kind::Stroke(s) => bounds(s), Kind::Image { rect: r, .. } | Kind::Text { rect: r, .. } => [r[0], r[1], r[0] + r[2], r[1] + r[3]] }
}

/// Distance from `p` to the piece a-b, and where on it (0..1).
fn seg_dist(p: P2, a: P2, b: P2) -> f32 {
    let (d, e) = (sub(b, a), sub(p, a));
    let t = ((d[0] * e[0] + d[1] * e[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-9)).clamp(0.0, 1.0);
    len(sub(e, [d[0] * t, d[1] * t]))
}

/// Shortest distance between two pieces.
fn seg_seg(a: P2, b: P2, c: P2, d: P2) -> f32 {
    let cross = |o: P2, p: P2, q: P2| (p[0] - o[0]) * (q[1] - o[1]) - (p[1] - o[1]) * (q[0] - o[0]);
    if (cross(a, b, c) > 0.0) != (cross(a, b, d) > 0.0) && (cross(c, d, a) > 0.0) != (cross(c, d, b) > 0.0) { return 0.0; }
    seg_dist(a, c, d).min(seg_dist(b, c, d)).min(seg_dist(c, a, b)).min(seg_dist(d, a, b))
}

/// Does an eraser of radius `r` that moves from `a` to `b` touch the line?
pub fn touches(s: &Stroke, a: P2, b: P2, r: f32) -> bool {
    let bb = bounds(s);
    if a[0].max(b[0]) + r < bb[0] || a[0].min(b[0]) - r > bb[2] || a[1].max(b[1]) + r < bb[1] || a[1].min(b[1]) - r > bb[3] { return false; }
    let near = |p: &[f32; 3], q: &[f32; 3]| seg_seg(xy(p), xy(q), a, b) <= r + radius(s.pen, s.width, p[2].max(q[2]));
    match s.pts.len() { 0 => false, 1 => near(&s.pts[0], &s.pts[0]), _ => s.pts.windows(2).any(|w| near(&w[0], &w[1])) || (s.closed && near(&s.pts[0], &s.pts[s.pts.len() - 1])) }
}

/// What is left of a line after the eraser went over it. None = it wasn't touched.
pub fn erase(s: &Stroke, a: P2, b: P2, r: f32) -> Option<Vec<Stroke>> {
    if !touches(s, a, b, r) { return None; }
    // fine points first, so that long straight pieces are cut where the eraser was
    let mut pts: Vec<[f32; 3]> = Vec::new();
    let src: Vec<[f32; 3]> = s.pts.iter().copied().chain(s.closed.then(|| s.pts[0])).collect();
    for w in src.windows(2) {
        let n = (len(sub(xy(&w[1]), xy(&w[0]))) / (r * 0.4).max(0.4)).ceil().clamp(1.0, 400.0) as usize;
        for i in 0..n { let t = i as f32 / n as f32; pts.push(std::array::from_fn(|k| w[0][k] + (w[1][k] - w[0][k]) * t)); }
    }
    pts.extend(src.last());
    let mut out = Vec::new();
    let mut cur: Vec<[f32; 3]> = Vec::new();
    let mut flush = |cur: &mut Vec<[f32; 3]>| { if cur.len() > 1 { out.push(Stroke { pts: std::mem::take(cur), closed: false, ..s.clone() }); } cur.clear(); };
    for p in pts { if seg_dist(xy(&p), a, b) <= r + radius(s.pen, s.width, p[2]) * 0.5 { flush(&mut cur); } else { cur.push(p); } }
    flush(&mut cur);
    Some(out)
}

pub fn inside(poly: &[P2], p: P2) -> bool {
    let mut c = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] { c = !c; }
    }
    c
}

/// Is the item (mostly) inside the lasso?
pub fn lassoed(i: &Item, poly: &[P2]) -> bool {
    match &i.kind {
        Kind::Stroke(s) => { let n = s.pts.iter().filter(|p| inside(poly, xy(p))).count(); n * 2 > s.pts.len() }
        _ => { let b = item_bounds(i); inside(poly, [(b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0]) }
    }
}

/// Move and scale: `p' = p * k + d`.
pub fn transform(i: &mut Item, k: f32, d: P2) {
    match &mut i.kind {
        Kind::Stroke(s) => { for p in &mut s.pts { p[0] = p[0] * k + d[0]; p[1] = p[1] * k + d[1]; } s.width *= k; }
        Kind::Image { rect, .. } => *rect = [rect[0] * k + d[0], rect[1] * k + d[1], rect[2] * k, rect[3] * k],
        // the text in a box keeps its size
        Kind::Text { rect, .. } => *rect = [rect[0] * k + d[0], rect[1] * k + d[1], rect[2] * k, rect[3]],
    }
}

// ---------------------------------------------------------------------------------------------------- storing

/// Points as x, y in 1/100 point (difference to the one before) and pressure in 1/255.
pub fn encode(s: &Stroke, out: &mut Vec<u8>) {
    fn var(mut v: u64, out: &mut Vec<u8>) { while v >= 128 { out.push(v as u8 | 128); v >>= 7; } out.push(v as u8); }
    let zig = |v: i64| ((v << 1) ^ (v >> 63)) as u64;
    var(s.pts.len() as u64, out);
    let (mut x, mut y) = (0i64, 0i64);
    for p in &s.pts {
        let (a, b) = ((p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64);
        var(zig(a - x), out);
        var(zig(b - y), out);
        out.push((p[2].clamp(0.0, 1.0) * 255.0).round() as u8);
        (x, y) = (a, b);
    }
}

pub fn decode(b: &mut &[u8]) -> Option<Vec<[f32; 3]>> {
    fn var(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for i in 0..10 { let (c, r) = b.split_first()?; *b = r; v |= ((c & 127) as u64) << (7 * i).min(63); if c & 128 == 0 { return Some(v); } }
        None
    }
    let zag = |v: u64| (v >> 1) as i64 ^ -((v & 1) as i64);
    let n = var(b)? as usize;
    if n > b.len() / 3 { return None; }
    let (mut x, mut y) = (0i64, 0i64);
    (0..n).map(|_| {
        x = x.wrapping_add(zag(var(b)?));
        y = y.wrapping_add(zag(var(b)?));
        let (c, r) = b.split_first()?;
        *b = r;
        Some([x as f32 / 100.0, y as f32 / 100.0, *c as f32 / 255.0])
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: usize) -> Stroke { Stroke { pen: Pen::Ball, color: [0; 3], width: 2.0, pts: (0..=n).map(|i| [i as f32 * 100.0 / n as f32, 10.0, 0.5]).collect(), closed: false } }
    fn area(v: &[P2]) -> f32 { (0..v.len()).map(|i| { let (a, b) = (v[i], v[(i + 1) % v.len()]); a[0] * b[1] - a[1] * b[0] }).sum::<f32>() / 2.0 }

    #[test]
    fn outline_area() {
        let o = outline(&line(20));
        assert_eq!(o.len(), 1);
        // 100 long, 2 wide, and two half circles at the ends
        assert!((area(&o[0]).abs() - (200.0 + std::f32::consts::PI)).abs() < 0.5, "{}", area(&o[0]));
        // a corner: two pieces that turn the same way; dots work too
        let mut s = line(1);
        s.pts.push([100.0, 80.0, 0.5]);
        let o = outline(&s);
        assert!(o.len() == 2 && area(&o[0]).signum() == area(&o[1]).signum());
        s.pts.truncate(1);
        assert!(area(&outline(&s)[0]).signum() == area(&o[0]).signum());
    }

    #[test]
    fn erasing() {
        let v = erase(&line(1), [50.0, 0.0], [50.0, 20.0], 5.0).unwrap();
        assert_eq!(v.len(), 2);
        assert!(v[0].pts.last().unwrap()[0] < 45.0 && v[1].pts[0][0] > 55.0 && v[1].pts.last().unwrap()[0] == 100.0);
        assert!(erase(&line(1), [50.0, 20.0], [60.0, 20.0], 5.0).is_none());
        assert!(erase(&line(4), [-10.0, 10.0], [110.0, 10.0], 5.0).unwrap().is_empty());
        // a quick eraser that jumps over the line
        assert!(touches(&line(1), [30.0, -50.0], [32.0, 60.0], 1.0));
    }

    #[test]
    fn stored_ink() {
        let mut s = line(7);
        s.pts.push([-3.25, 812.4, 1.0]);
        let mut b = Vec::new();
        encode(&s, &mut b);
        let mut r = &b[..];
        let p = decode(&mut r).unwrap();
        assert!(r.is_empty() && p.len() == s.pts.len() && p.iter().zip(&s.pts).all(|(a, b)| (0..3).all(|k| (a[k] - b[k]).abs() < 0.006)));
        for n in 0..b.len() { assert!(decode(&mut &b[..n]).is_none()); }
        assert!(decode(&mut &[0xff; 30][..]).is_none());
    }

    #[test]
    fn lasso() {
        let sq = [[-5.0, 0.0], [60.0, 0.0], [60.0, 20.0], [-5.0, 20.0]];
        let mut i = Item { id: 1, page: 0, anchor: None, kind: Kind::Stroke(line(10)) };
        assert!(lassoed(&i, &sq));
        transform(&mut i, 1.0, [40.0, 0.0]);
        assert!(!lassoed(&i, &sq));
    }
}
