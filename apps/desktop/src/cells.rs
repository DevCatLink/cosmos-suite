//! The home-screen cell grid (One UI style). Each monitor's work area is divided into square cells
//! with equal margins; widgets occupy whole cells (position and size), desktop icons take one cell
//! each. Placement never overlaps: when a widget lands on others they are pushed to the nearest
//! free cells, and if there is no room the move is refused.

use egui::{Pos2, Rect, pos2, vec2};
use serde::{Deserialize, Serialize};

pub const GAP: f32 = 12.0;
const MARGIN: f32 = 16.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Density { #[default] Comfortable, Compact }

impl Density {
    /// Target cell size in DIP.
    fn target(self) -> f32 { match self { Density::Comfortable => 108.0, Density::Compact => 90.0 } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGrid { pub origin: Pos2, pub cell: f32, pub cols: i32, pub rows: i32 }

impl CellGrid {
    /// Square cells close to the density's size that fill `work` with equal margins.
    pub fn new(work: Rect, d: Density) -> Self {
        let t = d.target();
        let (aw, ah) = (work.width() - 2.0 * MARGIN, work.height() - 2.0 * MARGIN);
        let cols = (((aw + GAP) / (t + GAP)).round() as i32).max(1);
        let rows = (((ah + GAP) / (t + GAP)).round() as i32).max(1);
        let cw = (aw - (cols - 1) as f32 * GAP) / cols as f32;
        let ch = (ah - (rows - 1) as f32 * GAP) / rows as f32;
        let cell = cw.min(ch).max(24.0).floor();
        let used_w = cols as f32 * cell + (cols - 1) as f32 * GAP;
        let used_h = rows as f32 * cell + (rows - 1) as f32 * GAP;
        let origin = pos2((work.left() + (work.width() - used_w) / 2.0).round(), (work.top() + (work.height() - used_h) / 2.0).round());
        CellGrid { origin, cell, cols, rows }
    }

    pub fn pitch(&self) -> f32 { self.cell + GAP }

    /// Size in DIP of a span of `n` cells.
    pub fn span(&self, n: u8) -> f32 { n as f32 * self.cell + (n.max(1) - 1) as f32 * GAP }

    pub fn rect(&self, col: i32, row: i32, w: u8, h: u8) -> Rect {
        Rect::from_min_size(self.origin + vec2(col as f32 * self.pitch(), row as f32 * self.pitch()), vec2(self.span(w), self.span(h)))
    }

    /// Cell whose top-left is nearest to `p`, clamped so a `w`×`h` block fits.
    pub fn nearest(&self, p: Pos2, w: u8, h: u8) -> (i32, i32) {
        let c = ((p.x - self.origin.x) / self.pitch()).round() as i32;
        let r = ((p.y - self.origin.y) / self.pitch()).round() as i32;
        (c.clamp(0, (self.cols - w as i32).max(0)), r.clamp(0, (self.rows - h as i32).max(0)))
    }

    /// Cell under a point (for icons), clamped into the grid.
    pub fn at(&self, p: Pos2) -> (i32, i32) {
        let c = ((p.x - self.origin.x) / self.pitch()).floor() as i32;
        let r = ((p.y - self.origin.y) / self.pitch()).floor() as i32;
        (c.clamp(0, self.cols - 1), r.clamp(0, self.rows - 1))
    }
}

/// A widget's block on the grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block { pub id: u32, pub col: i32, pub row: i32, pub w: u8, pub h: u8 }

impl Block {
    fn overlaps(&self, o: &Block) -> bool {
        self.col < o.col + o.w as i32 && o.col < self.col + self.w as i32 && self.row < o.row + o.h as i32 && o.row < self.row + self.h as i32
    }
}

/// Which cells are taken.
pub struct Occ { cols: i32, rows: i32, v: Vec<bool> }

impl Occ {
    pub fn new(cols: i32, rows: i32) -> Self { Occ { cols, rows, v: vec![false; (cols.max(0) * rows.max(0)) as usize] } }
    pub fn mark(&mut self, b: &Block) {
        for r in b.row..b.row + b.h as i32 { for c in b.col..b.col + b.w as i32 { if let Some(x) = self.idx(c, r) { self.v[x] = true; } } }
    }
    fn idx(&self, c: i32, r: i32) -> Option<usize> { (c >= 0 && r >= 0 && c < self.cols && r < self.rows).then(|| (r * self.cols + c) as usize) }
    pub fn taken(&self, c: i32, r: i32) -> bool { self.idx(c, r).is_none_or(|i| self.v[i]) }
    pub fn fits(&self, c: i32, r: i32, w: u8, h: u8) -> bool {
        (r..r + h as i32).all(|y| (c..c + w as i32).all(|x| !self.taken(x, y)))
    }
    /// The free position for a `w`×`h` block nearest to (c, r).
    pub fn nearest_free(&self, c: i32, r: i32, w: u8, h: u8) -> Option<(i32, i32)> {
        let mut best: Option<(i32, (i32, i32))> = None;
        for y in 0..=(self.rows - h as i32) {
            for x in 0..=(self.cols - w as i32) {
                if !self.fits(x, y, w, h) { continue; }
                let d = (x - c).pow(2) + (y - r).pow(2);
                if best.is_none_or(|b| d < b.0) { best = Some((d, (x, y))); }
            }
        }
        best.map(|b| b.1)
    }
}

/// Put `moved` (already at its new position/size) into `blocks`; push overlapping blocks to the
/// nearest free cells. Returns false (and leaves `blocks` untouched) when there is no room.
pub fn place(blocks: &mut Vec<Block>, moved: Block, cols: i32, rows: i32) -> bool {
    if moved.col < 0 || moved.row < 0 || moved.col + moved.w as i32 > cols || moved.row + moved.h as i32 > rows { return false; }
    let mut out: Vec<Block> = vec![moved];
    let mut occ = Occ::new(cols, rows);
    occ.mark(&moved);
    let mut pushed = Vec::new();
    for b in blocks.iter().filter(|b| b.id != moved.id) {
        if b.overlaps(&moved) { pushed.push(*b); } else { occ.mark(b); out.push(*b); }
    }
    for mut b in pushed {
        let Some((c, r)) = occ.nearest_free(b.col, b.row, b.w, b.h) else { return false };
        b.col = c;
        b.row = r;
        occ.mark(&b);
        out.push(b);
    }
    let order: Vec<u32> = blocks.iter().map(|b| b.id).collect();
    out.sort_by_key(|b| order.iter().position(|i| *i == b.id).unwrap_or(usize::MAX));
    *blocks = out;
    true
}

/// Make a layout valid for this grid: sizes and positions inside it, no overlaps (later blocks
/// move to the nearest free cells; a block that fits nowhere shrinks to 1×1 as a last resort).
pub fn normalize(blocks: &mut [Block], cols: i32, rows: i32) {
    let mut occ = Occ::new(cols, rows);
    for b in blocks.iter_mut() {
        b.w = (b.w as i32).clamp(1, cols.max(1)) as u8;
        b.h = (b.h as i32).clamp(1, rows.max(1)) as u8;
        b.col = b.col.clamp(0, (cols - b.w as i32).max(0));
        b.row = b.row.clamp(0, (rows - b.h as i32).max(0));
        if !occ.fits(b.col, b.row, b.w, b.h) {
            if let Some((c, r)) = occ.nearest_free(b.col, b.row, b.w, b.h) { b.col = c; b.row = r; }
            else if let Some((c, r)) = occ.nearest_free(b.col, b.row, 1, 1) { b.col = c; b.row = r; b.w = 1; b.h = 1; }
        }
        occ.mark(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_fit_and_settle_in_one_go() {
        let mut seed = 7u32;
        let mut rnd = |n: u32| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed % n };
        for _ in 0..3000 {
            let (cols, rows) = (1 + rnd(12) as i32, 1 + rnd(8) as i32);
            let mut b: Vec<Block> = (0..1 + rnd(9)).map(|id| Block { id, col: rnd(30) as i32 - 5, row: rnd(20) as i32 - 5, w: rnd(9) as u8, h: rnd(7) as u8 }).collect();
            normalize(&mut b, cols, rows);
            for x in &b { assert!(x.w > 0 && x.h > 0 && x.col >= 0 && x.row >= 0 && x.col + x.w as i32 <= cols && x.row + x.h as i32 <= rows); }
            let once = b.clone();
            normalize(&mut b, cols, rows);
            assert_eq!(b, once);
            let mut moved = b[0];
            (moved.col, moved.row) = (rnd(12) as i32, rnd(8) as i32);
            let n = b.len();
            if !place(&mut b, moved, cols, rows) { assert_eq!(b, once); } else { assert_eq!(b.len(), n); }
        }
    }
}
