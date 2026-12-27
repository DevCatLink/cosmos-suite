//! Pure decisions of window snapping (Win+arrow keys, dragging to a screen edge), kept free of
//! Windows calls so they can be unit-tested on any machine.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rc { pub l: i32, pub t: i32, pub r: i32, pub b: i32 }

impl Rc {
    pub fn w(&self) -> i32 { self.r - self.l }
    pub fn h(&self) -> i32 { self.b - self.t }
    pub fn contains(&self, x: i32, y: i32) -> bool { x >= self.l && x < self.r && y >= self.t && y < self.b }
    /// The same place within `d` pixels on every side.
    pub fn near(&self, o: &Rc, d: i32) -> bool { [self.l - o.l, self.t - o.t, self.r - o.r, self.b - o.b].iter().all(|v| v.abs() <= d) }
    /// How many pixels both cover.
    pub fn shared(&self, o: &Rc) -> i64 { (self.r.min(o.r) - self.l.max(o.l)).max(0) as i64 * (self.b.min(o.b) - self.t.max(o.t)).max(0) as i64 }
    pub fn moved(&self, dx: i32, dy: i32) -> Rc { Rc { l: self.l + dx, t: self.t + dy, r: self.r + dx, b: self.b + dy } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone { Left, Right, TopLeft, TopRight, BottomLeft, BottomRight, Max }

/// Where a zone lies in a monitor's work area.
pub fn zone_rect(z: Zone, w: Rc) -> Rc {
    let (cx, cy) = (w.l + w.w() / 2, w.t + w.h() / 2);
    match z {
        Zone::Max => w,
        Zone::Left => Rc { r: cx, ..w },
        Zone::Right => Rc { l: cx, ..w },
        Zone::TopLeft => Rc { r: cx, b: cy, ..w },
        Zone::TopRight => Rc { l: cx, b: cy, ..w },
        Zone::BottomLeft => Rc { r: cx, t: cy, ..w },
        Zone::BottomRight => Rc { l: cx, t: cy, ..w },
    }
}

/// The half beside a window that fills the other one.
pub fn beside(z: Zone) -> Option<Zone> { match z { Zone::Left => Some(Zone::Right), Zone::Right => Some(Zone::Left), _ => None } }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key { Left, Right, Up, Down }

/// What a key does with the window. `monitor`: how many screens further right (or left: negative).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go { To { zone: Zone, monitor: i32 }, Restore, Minimize, Nothing }

/// Win+arrow, as Windows does it: Left goes left half, then the right half of the screen before,
/// then back to the old size; Up and Down go through quarters, full size and minimized.
pub fn key(now: Option<Zone>, k: Key) -> Go {
    use Zone::*;
    let to = |zone| Go::To { zone, monitor: 0 };
    match (k, now) {
        (Key::Left, None | Some(Max)) => to(Left),
        (Key::Left, Some(Left)) => Go::To { zone: Right, monitor: -1 },
        (Key::Left, Some(TopLeft)) => Go::To { zone: TopRight, monitor: -1 },
        (Key::Left, Some(BottomLeft)) => Go::To { zone: BottomRight, monitor: -1 },
        (Key::Left, Some(TopRight)) => to(TopLeft),
        (Key::Left, Some(BottomRight)) => to(BottomLeft),
        (Key::Right, None | Some(Max)) => to(Right),
        (Key::Right, Some(Right)) => Go::To { zone: Left, monitor: 1 },
        (Key::Right, Some(TopRight)) => Go::To { zone: TopLeft, monitor: 1 },
        (Key::Right, Some(BottomRight)) => Go::To { zone: BottomLeft, monitor: 1 },
        (Key::Right, Some(TopLeft)) => to(TopRight),
        (Key::Right, Some(BottomLeft)) => to(BottomRight),
        (Key::Left, Some(Right)) | (Key::Right, Some(Left)) => Go::Restore,
        (Key::Up, Some(Max)) => Go::Nothing,
        (Key::Up, Some(Left)) => to(TopLeft),
        (Key::Up, Some(Right)) => to(TopRight),
        (Key::Up, Some(BottomLeft)) => to(Left),
        (Key::Up, Some(BottomRight)) => to(Right),
        (Key::Up, None | Some(TopLeft | TopRight)) => to(Max),
        (Key::Down, Some(Max)) => Go::Restore,
        (Key::Down, Some(Left)) => to(BottomLeft),
        (Key::Down, Some(Right)) => to(BottomRight),
        (Key::Down, Some(TopLeft)) => to(Left),
        (Key::Down, Some(TopRight)) => to(Right),
        (Key::Down, None | Some(BottomLeft | BottomRight)) => Go::Minimize,
    }
}

/// The screen `step` further right (they are sorted from left to right), around the ends.
pub fn neighbour(count: usize, at: usize, step: i32) -> usize {
    if count == 0 { return 0; }
    (at as i32 + step).rem_euclid(count as i32) as usize
}

/// The zone for a window dropped with the pointer at `x`, `y` on a screen: its sides are halves,
/// with a quarter at each end; the top is full size. `band`: how close to the edge counts.
pub fn edge(x: i32, y: i32, screen: Rc, band: i32) -> Option<Zone> {
    if !screen.contains(x, y) { return None; }
    let (left, right, top) = (x < screen.l + band, x >= screen.r - band, y < screen.t + band);
    // the part of a side that means a quarter
    let corner = screen.h() / 6;
    let (upper, lower) = (y < screen.t + corner, y >= screen.b - corner);
    // the top edge right beside a corner still means that corner
    let near = screen.w() / 40;
    match (left || top && x < screen.l + near, right || top && x >= screen.r - near) {
        (true, _) => Some(if upper { Zone::TopLeft } else if lower { Zone::BottomLeft } else { Zone::Left }),
        (_, true) => Some(if upper { Zone::TopRight } else if lower { Zone::BottomRight } else { Zone::Right }),
        _ => top.then_some(Zone::Max),
    }
}

/// `size` under the pointer again, after a drag out of a zone: the pointer keeps its relative place
/// across the title bar and its distance from the window's top.
pub fn back_under_pointer(x: i32, now: Rc, w: i32, h: i32) -> Rc {
    let part = ((x - now.l) as f32 / now.w().max(1) as f32).clamp(0.0, 1.0);
    let l = x - (part * w as f32).round() as i32;
    Rc { l, t: now.t, r: l + w, b: now.t + h }
}

/// The preview on its way: `t` 0..1, already eased.
pub fn between(a: Rc, b: Rc, t: f32) -> Rc {
    let f = |a: i32, b: i32| a + ((b - a) as f32 * t).round() as i32;
    Rc { l: f(a.l, b.l), t: f(a.t, b.t), r: f(a.r, b.r), b: f(a.b, b.b) }
}

/// An arrow key with Win: (keep it from Windows, act on it, the new "we kept its press").
/// `other`: a further modifier that makes it another shortcut (Win+Ctrl+Left: virtual desktops).
pub fn arrow_event(down: bool, win: bool, other: bool, injected: bool, remote: bool, taken: bool) -> (bool, bool, bool) {
    if injected { return (false, false, taken); }
    if !down { return (taken, false, false); }
    if taken && win { return (true, false, true); } // auto-repeat
    if !win || other || remote { return (false, false, false); }
    (true, true, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORK: Rc = Rc { l: 0, t: 0, r: 2880, b: 1700 };

    #[test]
    fn halves_and_quarters_fill_the_work_area() {
        let (l, r) = (zone_rect(Zone::Left, WORK), zone_rect(Zone::Right, WORK));
        assert_eq!((l.l, l.r, r.l, r.r), (0, 1440, 1440, 2880));
        assert_eq!(zone_rect(Zone::BottomRight, Rc { l: -1001, t: 5, r: 0, b: 806 }), Rc { l: -501, t: 405, r: 0, b: 806 });
        // odd sizes leave no gap
        let odd = Rc { l: 0, t: 0, r: 1367, b: 767 };
        assert_eq!(zone_rect(Zone::Left, odd).r, zone_rect(Zone::Right, odd).l);
        assert_eq!(zone_rect(Zone::TopLeft, odd).b, zone_rect(Zone::BottomLeft, odd).t);
    }

    #[test]
    fn three_times_left_comes_back() {
        assert_eq!(key(None, Key::Left), Go::To { zone: Zone::Left, monitor: 0 });
        assert_eq!(key(Some(Zone::Left), Key::Left), Go::To { zone: Zone::Right, monitor: -1 });
        assert_eq!(key(Some(Zone::Right), Key::Left), Go::Restore);
    }

    #[test]
    fn up_and_down() {
        assert_eq!(key(Some(Zone::Left), Key::Up), Go::To { zone: Zone::TopLeft, monitor: 0 });
        assert_eq!(key(Some(Zone::TopLeft), Key::Up), Go::To { zone: Zone::Max, monitor: 0 });
        assert_eq!(key(Some(Zone::Max), Key::Down), Go::Restore);
        assert_eq!(key(None, Key::Down), Go::Minimize);
        assert_eq!(key(Some(Zone::BottomLeft), Key::Down), Go::Minimize);
    }

    #[test]
    fn screens_go_round() {
        assert_eq!((neighbour(1, 0, -1), neighbour(2, 0, -1), neighbour(3, 2, 1), neighbour(0, 0, 1)), (0, 1, 0, 0));
    }

    #[test]
    fn edges() {
        let s = Rc { l: 0, t: 0, r: 2880, b: 1800 };
        assert_eq!(edge(0, 900, s, 8), Some(Zone::Left));
        assert_eq!(edge(2879, 900, s, 8), Some(Zone::Right));
        assert_eq!(edge(0, 20, s, 8), Some(Zone::TopLeft));
        assert_eq!(edge(2879, 1790, s, 8), Some(Zone::BottomRight));
        assert_eq!(edge(1000, 0, s, 8), Some(Zone::Max));
        assert_eq!(edge(30, 0, s, 8), Some(Zone::TopLeft));
        assert_eq!(edge(1000, 1799, s, 8), None);
        assert_eq!(edge(1000, 900, s, 8), None);
        assert_eq!(edge(-5, 900, s, 8), None);
    }

    #[test]
    fn the_title_bar_stays_under_the_pointer() {
        let snapped = Rc { l: 100, t: 40, r: 1540, b: 1740 };
        let r = back_under_pointer(820, snapped, 800, 600);
        assert_eq!(r, Rc { l: 420, t: 40, r: 1220, b: 640 });
        assert!(back_under_pointer(5000, snapped, 800, 600).contains(4999, 50));
    }

    #[test]
    fn arrows() {
        assert_eq!(arrow_event(true, true, false, false, false, false), (true, true, true));
        assert_eq!(arrow_event(true, true, false, false, false, true), (true, false, true)); // repeat
        assert_eq!(arrow_event(false, false, false, false, false, true), (true, false, false)); // Win went up first
        assert_eq!(arrow_event(true, false, false, false, false, false), (false, false, false)); // a plain arrow
        assert_eq!(arrow_event(true, false, false, false, false, true), (false, false, false)); // … after a missed release
        assert_eq!(arrow_event(true, true, true, false, false, false), (false, false, false)); // Win+Ctrl+Left
        assert_eq!(arrow_event(true, true, false, true, false, false), (false, false, false)); // injected
        assert_eq!(arrow_event(true, true, false, false, true, false), (false, false, false)); // another PC's desktop
        assert_eq!(arrow_event(false, false, false, false, false, false), (false, false, false));
    }

    #[test]
    fn the_preview_ends_where_it_should() {
        let (a, b) = (Rc { l: 10, t: 20, r: 30, b: 40 }, WORK);
        assert_eq!((between(a, b, 0.0), between(a, b, 1.0)), (a, b));
    }

    #[test]
    fn only_a_half_has_another_one_beside_it() {
        let work = Rc { l: 0, t: 0, r: 1601, b: 900 };
        for z in [Zone::Left, Zone::Right] {
            let o = beside(z).unwrap();
            assert_eq!(beside(o), Some(z));
            assert_eq!(zone_rect(z, work).shared(&zone_rect(o, work)), 0);
            assert_eq!(zone_rect(z, work).shared(&work) + zone_rect(o, work).shared(&work), 1601 * 900);
        }
        assert!([Zone::Max, Zone::TopLeft, Zone::BottomRight].iter().all(|z| beside(*z).is_none()));
    }
}
