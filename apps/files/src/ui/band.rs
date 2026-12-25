//! The selection box: press on empty space, drag, and everything the box touches is selected,
//! as in Windows' Explorer. Ctrl switches what the box touches on or off, Shift adds to what was
//! selected before, Esc puts the old selection back. Near the top or bottom edge the list scrolls.
//!
//! "Empty" is everything but an item's picture and name: in the Details and List views the rows
//! fill the whole table, so the box has to be able to start on them.

use egui::{Pos2, Rect, Stroke, Ui, Vec2, vec2};

use super::accent;
use crate::app::Pane;
use crate::ui::view::{GAP, Layout, Row};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Replace, Toggle, Add }

pub struct Band {
    /// Where it began, in the list's own coordinates: it stays there while the list scrolls.
    start: Vec2,
    mode: Mode,
    /// The selection before.
    base: Vec<bool>,
    /// The view `base` belongs to.
    ver: u64,
    /// Scrolling still to do, less than a point: the list only moves by whole pixels.
    rest: f32,
}

/// Distance from the edge at which the list begins to scroll (points).
const EDGE: f32 = 28.0;

/// Scroll speed (points per second, down is positive) with the pointer at `y`: the further past the edge, the faster.
fn speed(y: f32, top: f32, bottom: f32) -> f32 {
    let over = if y > bottom - EDGE { y - (bottom - EDGE) } else if y < top + EDGE { y - (top + EDGE) } else { return 0.0 };
    (over * 14.0 + 60.0 * over.signum()).clamp(-2400.0, 2400.0)
}

/// Positions in the view that `band` (in the list's coordinates) touches.
fn touched(l: &Layout, band: Rect) -> Vec<usize> {
    let mut out = Vec::new();
    let first = l.tops.partition_point(|&t| t < band.top()).saturating_sub(1);
    for (row, &top) in l.rows.iter().zip(&l.tops).skip(first) {
        if top > band.bottom() { break; }
        let Row::Items(a, b) = *row else { continue };
        if top + l.cell.y < band.top() { continue; }
        for c in 0..(b - a) as usize {
            let left = c as f32 * (l.cell.x + GAP);
            if left <= band.right() && left + l.cell.x >= band.left() { out.push(a as usize + c); }
        }
    }
    out
}

/// The selection while the box touches `hit` (indices of entries).
fn select(base: &[bool], mode: Mode, hit: impl Iterator<Item = usize>) -> Vec<bool> {
    let mut sel = if mode == Mode::Replace { vec![false; base.len()] } else { base.to_vec() };
    for i in hit { if let Some(s) = sel.get_mut(i) { *s = mode != Mode::Toggle || !base[i]; } }
    sel
}

/// The mouse was pressed at `press` (screen) and moved far enough for a drag.
pub fn begin(ui: &Ui, p: &mut Pane, press: Pos2, origin: Pos2) {
    let m = ui.input(|i| i.modifiers);
    let mode = if m.ctrl { Mode::Toggle } else if m.shift { Mode::Add } else { Mode::Replace };
    p.band = Some(Band { start: press - origin, mode, base: p.sel.clone(), ver: p.view_ver, rest: 0.0 });
}

/// Follow the pointer: select, scroll at the edges, draw the box. `clip` is the visible part of the list.
pub fn follow(ui: &Ui, p: &mut Pane, origin: Pos2, clip: Rect) {
    let Some(mut b) = p.band.take() else { return };
    let (down, now, dt, wheel) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos(), i.stable_dt.min(0.05), i.smooth_scroll_delta().y));
    let Some(now) = now else { return };
    if b.ver != p.view_ver || b.base.len() != p.sel.len() {
        // files came or went: what is selected now is the new start
        b.base = p.sel.clone();
        b.ver = p.view_ver;
        if b.mode == Mode::Toggle { b.mode = Mode::Add; }
    }
    let band = Rect::from_two_pos(origin + b.start, now);
    let hit = touched(&p.layout, band.translate(-origin.to_vec2()));
    p.sel = select(&b.base, b.mode, hit.iter().map(|&pos| p.view[pos] as usize));
    if let (Some(&first), Some(&last)) = (hit.first(), hit.last()) {
        // Shift+click and the arrow keys go on from here
        let up = now.y < (origin + b.start).y;
        p.anchor = Some(if up { last } else { first });
        p.cursor = Some(if up { first } else { last });
    }
    if !down { return; }
    let v = speed(now.y, clip.top(), clip.bottom());
    if v != 0.0 || wheel != 0.0 {
        b.rest += wheel - v * dt;
        let whole = b.rest.trunc();
        b.rest -= whole;
        if whole != 0.0 { ui.scroll_with_delta_animation(vec2(0.0, whole), egui::style::ScrollAnimation::none()); }
        ui.ctx().request_repaint();
    }
    p.band = Some(b);
}

pub fn paint(ui: &Ui, p: &Pane, origin: Pos2) {
    let (Some(b), Some(now)) = (&p.band, ui.ctx().pointer_latest_pos()) else { return };
    ui.painter().rect(Rect::from_two_pos(origin + b.start, now), 6, accent().gamma_multiply(0.18), Stroke::new(1.0, accent()), egui::StrokeKind::Inside);
}

/// Esc: the selection is what it was before.
pub fn cancel(p: &mut Pane) -> bool {
    let Some(b) = p.band.take() else { return false };
    if b.base.len() == p.sel.len() { p.sel = b.base; }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    fn band(x0: f32, y0: f32, x1: f32, y1: f32) -> Rect { Rect::from_two_pos(pos2(x0, y0), pos2(x1, y1)) }

    #[test]
    fn the_box_finds_what_it_touches() {
        // two groups with a heading each: 5 and 2 items, three in a row, 100 x 50
        let l = Layout::for_test(vec![Row::Header("a".into(), 5), Row::Items(0, 3), Row::Items(3, 5), Row::Header("b".into(), 2), Row::Items(5, 7)],
            vec![0.0, 40.0, 98.0, 156.0, 196.0], vec2(100.0, 50.0));
        assert_eq!(touched(&l, band(0.0, 0.0, 400.0, 30.0)), [0usize; 0]); // only the heading
        assert_eq!(touched(&l, band(0.0, 30.0, 400.0, 45.0)), [0, 1, 2]);
        assert_eq!(touched(&l, band(102.0, 92.0, 106.0, 96.0)), [0usize; 0]); // the gap between tiles
        assert_eq!(touched(&l, band(150.0, 120.0, 50.0, 60.0)), [0, 1, 3, 4]); // dragged up and to the left
        assert_eq!(touched(&l, band(-50.0, 100.0, -10.0, 120.0)), [0usize; 0]); // beside the list
        assert_eq!(touched(&l, band(-50.0, -20.0, 900.0, 900.0)), [0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn ctrl_switches_and_shift_adds() {
        let base = [true, true, false, false];
        let hit = || [1usize, 2].into_iter();
        assert_eq!(select(&base, Mode::Replace, hit()), [false, true, true, false]);
        assert_eq!(select(&base, Mode::Toggle, hit()), [true, false, true, false]);
        assert_eq!(select(&base, Mode::Add, hit()), [true, true, true, false]);
        // the box became smaller again: what it left is as before
        assert_eq!(select(&base, Mode::Toggle, std::iter::empty()), base);
    }

    #[test]
    fn it_scrolls_only_near_the_edges() {
        assert_eq!(speed(300.0, 100.0, 500.0), 0.0);
        assert!(speed(490.0, 100.0, 500.0) > 0.0 && speed(110.0, 100.0, 500.0) < 0.0);
        assert!(speed(600.0, 100.0, 500.0) > speed(490.0, 100.0, 500.0));
    }
}
