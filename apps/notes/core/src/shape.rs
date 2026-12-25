//! Hold the pen still at the end of a line and it becomes a clean shape: straight line, arrow, circle,
//! ellipse, triangle, rectangle or another four-sided shape.

use crate::model::*;

type P2 = [f32; 2];
fn dist(a: P2, b: P2) -> f32 { (a[0] - b[0]).hypot(a[1] - b[1]) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found { Line, Arrow, Ellipse, Triangle, Rect, Quad }

/// The clean version of a drawn line, if it looks like a shape.
pub fn recognise(s: &Stroke) -> Option<(Found, Stroke)> {
    let p: Vec<P2> = s.pts.iter().map(|p| [p[0], p[1]]).collect();
    let n = p.len();
    if n < 3 { return None; }
    let total: f32 = p.windows(2).map(|w| dist(w[0], w[1])).sum();
    if total < 14.0 { return None; }
    let (a, b) = (p[0], p[n - 1]);
    let chord = dist(a, b);
    let off = p.iter().map(|q| line_dist(*q, a, b)).fold(0.0, f32::max);
    if chord > 0.92 * total && off < 0.06 * total { let (a, b) = level(a, b); return Some((Found::Line, make(s, &[a, b], false))); }
    if chord < 0.22 * total { return closed(s, &p, total); }
    arrow(s, &p, total)
}

fn closed(s: &Stroke, p: &[P2], total: f32) -> Option<(Found, Stroke)> {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for q in p { for k in 0..2 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); } }
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let mut r = [((hi[0] - lo[0]) / 2.0).max(1.0), ((hi[1] - lo[1]) / 2.0).max(1.0)];
    // how far from the ellipse, as a share of its radius
    let round = p.iter().map(|q| (((q[0] - c[0]) / r[0]).hypot((q[1] - c[1]) / r[1]) - 1.0).abs()).sum::<f32>() / p.len() as f32;
    let corners = corners(p, total * 0.045);
    if round < 0.075 || (round < 0.13 && !(3..=4).contains(&corners.len())) {
        if (r[0] / r[1] - 1.0).abs() < 0.14 { let m = (r[0] + r[1]) / 2.0; r = [m, m]; }
        let n = ((total / 3.0) as usize).clamp(36, 160);
        let v: Vec<P2> = (0..n).map(|i| { let a = i as f32 / n as f32 * std::f32::consts::TAU; [c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin()] }).collect();
        return Some((Found::Ellipse, make(s, &v, true)));
    }
    match corners.len() {
        3 => Some((Found::Triangle, make(s, &corners, true))),
        4 => {
            // nearly level sides: an upright rectangle
            let up = (0..4).all(|i| { let (a, b) = (corners[i], corners[(i + 1) % 4]); let (x, y) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs()); x.min(y) < 0.2 * x.max(y) });
            if !up { return Some((Found::Quad, make(s, &corners, true))); }
            let mut x: Vec<f32> = corners.iter().map(|c| c[0]).collect();
            let mut y: Vec<f32> = corners.iter().map(|c| c[1]).collect();
            x.sort_by(f32::total_cmp);
            y.sort_by(f32::total_cmp);
            let (l, r, t, b) = ((x[0] + x[1]) / 2.0, (x[2] + x[3]) / 2.0, (y[0] + y[1]) / 2.0, (y[2] + y[3]) / 2.0);
            Some((Found::Rect, make(s, &[[l, t], [r, t], [r, b], [l, b]], true)))
        }
        _ => None,
    }
}

/// A shaft and a head drawn in one go: the tip is where the line first turns back.
fn arrow(s: &Stroke, p: &[P2], total: f32) -> Option<(Found, Stroke)> {
    let far = p.iter().map(|q| dist(*q, p[0])).fold(0.0, f32::max);
    let tip = p.iter().position(|q| dist(*q, p[0]) > 0.97 * far)?;
    let (a, t) = (p[0], p[tip]);
    let shaft = dist(a, t);
    let rest: f32 = p[tip..].windows(2).map(|w| dist(w[0], w[1])).sum();
    let straight = p[..=tip].iter().all(|q| line_dist(*q, a, t) < 0.07 * shaft);
    if !straight || shaft < 0.45 * total || rest < 0.2 * shaft { return None; }
    // the head has to lie on both sides of the shaft
    let side = |q: P2| ((t[0] - a[0]) * (q[1] - a[1]) - (t[1] - a[1]) * (q[0] - a[0])) / shaft;
    let (lo, hi) = p[tip..].iter().map(|q| side(*q)).fold((0.0f32, 0.0f32), |m, v| (m.0.min(v), m.1.max(v)));
    if lo > -0.05 * shaft || hi < 0.05 * shaft { return None; }
    let (a, t) = level(a, t);
    let d = [(t[0] - a[0]) / shaft, (t[1] - a[1]) / shaft];
    let h = (0.22 * shaft).clamp(6.0, 26.0);
    let wing = |k: f32| [t[0] - h * (d[0] * 0.87 - k * d[1] * 0.5), t[1] - h * (d[1] * 0.87 + k * d[0] * 0.5)];
    Some((Found::Arrow, make(s, &[a, t, wing(1.0), t, wing(-1.0)], false)))
}

/// Almost level or upright lines become exactly that.
fn level(a: P2, b: P2) -> (P2, P2) {
    let (dx, dy) = ((b[0] - a[0]).abs(), (b[1] - a[1]).abs());
    if dy < 0.07 * dx { (a, [b[0], a[1]]) } else if dx < 0.07 * dy { (a, [a[0], b[1]]) } else { (a, b) }
}

fn line_dist(p: P2, a: P2, b: P2) -> f32 {
    let l = dist(a, b);
    if l < 1e-3 { return dist(p, a); }
    ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])).abs() / l
}

/// The corners of a closed line: the points that a coarse polygon needs.
fn corners(p: &[P2], eps: f32) -> Vec<P2> {
    // start at the point farthest from the first one, which is a corner for sure
    let far = (0..p.len()).max_by(|a, b| dist(p[*a], p[0]).total_cmp(&dist(p[*b], p[0]))).unwrap_or(0);
    let ring: Vec<P2> = p[far..].iter().chain(&p[..=far]).copied().collect();
    let mut keep = vec![0, ring.len() - 1];
    let mut todo = vec![(0, ring.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let Some((i, d)) = (a + 1..b).map(|i| (i, if dist(ring[a], ring[b]) < eps { dist(ring[i], ring[a]) } else { line_dist(ring[i], ring[a], ring[b]) })).max_by(|x, y| x.1.total_cmp(&y.1)) else { continue };
        if d > eps { keep.push(i); todo.extend([(a, i), (i, b)]); }
    }
    keep.sort_unstable();
    keep.pop();
    let mut v: Vec<P2> = keep.into_iter().map(|i| ring[i]).collect();
    // where the drawing started and ended there may be two points for one corner, or one that is none
    let mut i = 0;
    while v.len() > 3 && i < v.len() {
        let n = v.len();
        let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
        if dist(b, c) < eps * 2.2 { v[i] = [(b[0] + c[0]) / 2.0, (b[1] + c[1]) / 2.0]; v.remove((i + 1) % n); i = 0; }
        else if line_dist(b, a, c) < eps { v.remove(i); i = 0; }
        else { i += 1; }
    }
    v
}

fn make(s: &Stroke, v: &[P2], closed: bool) -> Stroke {
    // an even width: the average pressure of the drawing
    let pr = s.pts.iter().map(|p| p[2]).sum::<f32>() / s.pts.len().max(1) as f32;
    Stroke { pts: v.iter().map(|p| [p[0], p[1], pr]).collect(), closed, ..s.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws along the corners with a shaky hand.
    fn draw(v: &[P2]) -> Stroke {
        let mut pts = Vec::new();
        for w in v.windows(2) { for i in 0..20 { let t = i as f32 / 20.0; let k = pts.len() as f32; pts.push([w[0][0] + (w[1][0] - w[0][0]) * t + (k * 1.7).sin() * 0.8, w[0][1] + (w[1][1] - w[0][1]) * t + (k * 2.3).cos() * 0.8, 0.5]); } }
        Stroke { pen: Pen::Ball, width: 1.5, pts, ..Default::default() }
    }
    fn found(v: &[P2]) -> Option<Found> { recognise(&draw(v)).map(|f| f.0) }

    #[test]
    fn shapes() {
        assert_eq!(found(&[[0.0, 0.0], [120.0, 4.0]]), Some(Found::Line));
        assert_eq!(recognise(&draw(&[[0.0, 0.0], [120.0, 4.0]])).unwrap().1.pts.len(), 2);
        assert_eq!(found(&[[0.0, 0.0], [100.0, 3.0], [98.0, 62.0], [2.0, 60.0], [1.0, 3.0]]), Some(Found::Rect));
        assert_eq!(found(&[[50.0, 0.0], [100.0, 80.0], [0.0, 82.0], [48.0, 3.0]]), Some(Found::Triangle));
        assert_eq!(found(&[[50.0, 0.0], [100.0, 40.0], [52.0, 81.0], [1.0, 42.0], [48.0, 2.0]]), Some(Found::Quad));
        assert_eq!(found(&[[0.0, 0.0], [100.0, 50.0], [80.0, 55.0], [100.0, 50.0], [94.0, 30.0]]), Some(Found::Arrow));
        let c: Vec<P2> = (0..=16).map(|i| { let a = i as f32 / 16.0 * 6.2; [60.0 * a.cos(), 57.0 * a.sin()] }).collect();
        assert_eq!(found(&c), Some(Found::Ellipse));
        // handwriting stays handwriting
        assert_eq!(found(&[[0.0, 0.0], [10.0, 40.0], [20.0, 5.0], [30.0, 42.0], [42.0, 0.0], [60.0, 38.0]]), None);
    }
}
