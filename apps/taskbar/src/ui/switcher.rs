//! Alt+Tab: all open windows as live previews on one card in the middle of the screen, the one used
//! last first. DWM draws the previews into this window, so (as in the previews above the bar) their
//! rectangles stay unpainted: everything here is drawn around them.

use egui::{Align2, Color32, CornerRadius, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};

use super::peek::{MARGIN, bands, hole_width};
use super::{ic, pal};

const PAD: f32 = 10.0;
const GAP: f32 = 6.0;
const TITLE: f32 = 34.0;
const RADIUS: f32 = 26.0;

pub struct Item { pub rect: Rect, pub hole: Rect, close: Rect }

pub struct Layout { pub size: egui::Vec2, card: Rect, pub items: Vec<Item>, rows: Vec<std::ops::Range<usize>> }

/// Previews for windows of these shapes (width / height) in rows, as large as `max` (points) allows.
/// More windows than fit even when small are left out (the ones not used for longest).
pub fn layout(shapes: &[f32], max: egui::Vec2) -> Layout {
    let room = max - vec2(2.0 * (MARGIN + PAD), 2.0 * (MARGIN + PAD));
    let height = |th: f32| TITLE + th + PAD;
    let cell = |a: f32, th: f32| hole_width(a, th) + 2.0 * PAD;
    let rows = |th: f32| {
        let mut rows: Vec<std::ops::Range<usize>> = Vec::new();
        let mut x = f32::MAX;
        for (i, a) in shapes.iter().enumerate() {
            let w = cell(*a, th);
            match rows.last_mut() {
                Some(r) if x + GAP + w <= room.x => { r.end = i + 1; x += GAP + w; }
                _ => { rows.push(i..i + 1); x = w; }
            }
        }
        rows
    };
    let mut th = 168.0;
    let mut r = rows(th);
    while th > 56.0 && r.len() as f32 * (height(th) + GAP) - GAP > room.y { th -= 8.0; r = rows(th); }
    r.truncate((((room.y + GAP) / (height(th) + GAP)) as usize).max(1));
    let width = |r: &std::ops::Range<usize>| shapes[r.clone()].iter().map(|a| cell(*a, th) + GAP).sum::<f32>() - GAP;
    let inner = vec2(r.iter().map(width).fold(0.0, f32::max), r.len() as f32 * (height(th) + GAP) - GAP);
    let card = Rect::from_min_size(pos2(MARGIN, MARGIN), inner + vec2(2.0 * PAD, 2.0 * PAD));
    let mut items = Vec::new();
    for (n, row) in r.iter().enumerate() {
        let mut x = card.center().x - width(row) / 2.0;
        let y = card.top() + PAD + n as f32 * (height(th) + GAP);
        for a in &shapes[row.clone()] {
            let rect = Rect::from_min_size(pos2(x, y), vec2(cell(*a, th), height(th)));
            let hole = Rect::from_min_size(pos2(x + PAD, y + TITLE), vec2(hole_width(*a, th), th));
            items.push(Item { rect, hole, close: Rect::from_min_size(pos2(rect.right() - 34.0, y + 5.0), vec2(28.0, 24.0)) });
            x = rect.right() + GAP;
        }
    }
    Layout { size: card.size() + vec2(2.0 * MARGIN, 2.0 * MARGIN), card, items, rows: r }
}

impl Layout {
    /// The item above (-1) or below (1) `at`: the nearest one in the next row, around the end.
    pub fn row_step(&self, at: usize, step: i32) -> usize {
        let Some(row) = self.rows.iter().position(|r| r.contains(&at)) else { return 0 };
        let to = (row as i32 + step).rem_euclid(self.rows.len() as i32) as usize;
        let x = self.items[at].rect.center().x;
        let far = |i: &usize| (self.items[*i].rect.center().x - x).abs();
        self.rows[to].clone().min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(at)
    }
}

/// What a card shows besides the preview.
pub struct View { pub hwnd: isize, pub title: String, pub icon: Option<TextureId>, pub live: bool }

pub enum Act { Pick(usize), Close(usize) }

/// `sel` None: the one under the pointer is marked.
pub fn draw(ui: &mut egui::Ui, l: &Layout, views: &[View], sel: Option<usize>, out: &mut Vec<Act>) {
    let p = pal();
    let sel = sel.or_else(|| l.items.iter().position(|i| ui.rect_contains_pointer(i.rect))).unwrap_or(usize::MAX);
    // (a window without a preview shows its icon there, so its place is painted)
    let holes: Vec<Rect> = l.items.iter().zip(views).filter(|(_, v)| v.live).map(|(i, _)| i.hole).collect();
    let around = bands(ui.max_rect(), &holes);
    for b in &around { super::glass(&ui.painter().with_clip_rect(*b), l.card, RADIUS, super::Level::Menu); }
    // the selection glides from window to window
    if let Some(it) = l.items.get(sel) {
        let glide = if crate::surface::motion::full() { 0.12 } else { 0.0 };
        let a = |n: &str, v: f32| ui.ctx().animate_value_with_time(Id::unique(("switch-sel", n)), v, glide);
        let r = Rect::from_min_max(pos2(a("l", it.rect.left()), a("t", it.rect.top())), pos2(a("r", it.rect.right()), a("b", it.rect.bottom())));
        for b in &around {
            let q = ui.painter().with_clip_rect(*b);
            q.rect_filled(r, 16.0, Color32::from_white_alpha(22));
            q.rect_stroke(r, 16.0, Stroke::new(2.0, p.accent), egui::StrokeKind::Inside);
        }
    }
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    for (i, (it, v)) in l.items.iter().zip(views).enumerate() {
        let r = ui.interact(it.rect, Id::unique(("switch", v.hwnd)), Sense::click());
        let hov = ui.rect_contains_pointer(it.rect);
        let painter = ui.painter();
        if !v.live {
            painter.rect_filled(it.hole, CornerRadius::same(10), Color32::from_white_alpha(10));
            if let Some(t) = v.icon { painter.image(t, Rect::from_center_size(it.hole.center(), vec2(40.0, 40.0)), full, Color32::WHITE); }
        }
        let y = it.rect.top() + TITLE / 2.0;
        let mut x = it.hole.left();
        if let Some(t) = v.icon {
            painter.image(t, Rect::from_center_size(pos2(x + 8.0, y), vec2(16.0, 16.0)), full, Color32::WHITE);
            x += 24.0;
        }
        let end = if hov { it.close.left() - 4.0 } else { it.hole.right() };
        let mut job = egui::text::LayoutJob::simple_singleline(v.title.clone(), FontId::proportional(13.0), if i == sel { p.text } else { p.muted });
        job.wrap = egui::text::TextWrapping::truncate_at_width((end - x).max(10.0));
        let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
        painter.galley(pos2(x, y - g.size().y / 2.0), g, p.text);
        if hov {
            let c = ui.interact(it.close, Id::unique(("switch-close", v.hwnd)), Sense::click());
            let painter = ui.painter();
            if c.hovered() { painter.rect_filled(it.close, 8.0, super::tok::DESTRUCTIVE); }
            painter.text(it.close.center(), Align2::CENTER_CENTER, ic::CLOSE, FontId::proportional(11.0), p.text);
            if c.clicked() { out.push(Act::Close(i)); continue; }
        }
        if r.clicked() { out.push(Act::Pick(i)); }
        if r.middle_clicked() { out.push(Act::Close(i)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: egui::Vec2 = vec2(1296.0, 720.0);

    #[test]
    fn everything_lies_on_the_card_and_nothing_overlaps() {
        for n in [1, 2, 5, 9, 17, 40, 200] {
            let shapes: Vec<f32> = (0..n).map(|i| [1.6, 0.5, 1.0, 3.5][i % 4]).collect();
            let l = layout(&shapes, SCREEN);
            assert!(l.size.x <= SCREEN.x + 0.5 && l.size.y <= SCREEN.y + 0.5, "{n}: {:?}", l.size);
            assert!(!l.items.is_empty() && l.items.len() <= n && (n > 40 || l.items.len() == n), "{n}: {}", l.items.len());
            for (i, a) in l.items.iter().enumerate() {
                assert!(l.card.contains_rect(a.rect) && a.rect.contains_rect(a.hole));
                for b in &l.items[i + 1..] { assert!(!a.rect.shrink(0.1).intersects(b.rect)); }
            }
        }
    }

    #[test]
    fn up_and_down_reach_the_row_above_and_below() {
        let l = layout(&[1.6; 9], SCREEN);
        assert!(l.rows.len() > 1);
        let down = l.row_step(0, 1);
        assert!(l.rows[1].contains(&down));
        assert_eq!(l.rows[0].contains(&l.row_step(down, -1)), true);
        assert!(l.rows[l.rows.len() - 1].contains(&l.row_step(0, -1)));
    }
}
