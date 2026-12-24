//! The hover popup above the bar: a One UI tooltip chip, or live window previews (DWM
//! thumbnails) on a rounded card. DWM draws the thumbnails into this window; we leave their
//! rectangles unpainted (the card is drawn in bands around them), so they show whether DWM puts
//! them above or below our own content.

use egui::{Align2, Color32, CornerRadius, FontId, Id, Rect, Sense, Stroke, TextureId, pos2, vec2};

use super::{ic, pal};

/// Transparent margin around the card for the shadow (points).
pub const MARGIN: f32 = 16.0;
const PAD: f32 = 8.0;
/// Title row (icon + title + ×) above each thumbnail, with 12 px side padding.
const TITLE: f32 = 36.0;
const RADIUS: f32 = 16.0;

pub struct Item { pub hwnd: isize, pub title: String, pub rect: Rect, pub hole: Rect, pub close: Rect }

pub struct Layout {
    /// Window size (points).
    pub size: egui::Vec2,
    pub card: Rect,
    pub items: Vec<Item>,
}

/// Thumbnail width for a source aspect ratio, clamped so odd windows don't make huge cards.
pub fn hole_width(aspect: f32, th: f32) -> f32 { (th * aspect).clamp(th * 0.75, th * 2.0) }

/// Lay out previews for windows with the given source sizes (px), fitting `max_w` points.
pub fn layout(wins: &[(isize, String, (f32, f32))], max_w: f32) -> Layout {
    let mut th = 112.0;
    let aspects: Vec<f32> = wins.iter().map(|w| (w.2.0 / w.2.1.max(1.0)).max(0.1)).collect();
    let width = |th: f32| aspects.iter().map(|a| hole_width(*a, th) + 2.0 * PAD).sum::<f32>() + PAD * (wins.len() as f32 + 1.0) + 2.0 * MARGIN;
    while width(th) > max_w && th > 48.0 { th -= 8.0; }
    let card_h = PAD + TITLE + 4.0 + th + PAD * 2.0;
    let mut x = MARGIN + PAD;
    let y = MARGIN + PAD;
    let mut items = Vec::new();
    for (w, a) in wins.iter().zip(&aspects) {
        let hw = hole_width(*a, th);
        let rect = Rect::from_min_size(pos2(x, y), vec2(hw + 2.0 * PAD, card_h - 2.0 * PAD));
        // the thumbnail sits 4 px under the title row, so its hover ring never touches the title
        let hole = Rect::from_min_size(pos2(x + PAD, y + TITLE + 4.0), vec2(hw, th));
        let close = Rect::from_min_size(pos2(rect.right() - 34.0, y + 6.0), vec2(28.0, 24.0));
        items.push(Item { hwnd: w.0, title: w.1.clone(), rect, hole, close });
        x = rect.right() + PAD;
    }
    let card = Rect::from_min_max(pos2(MARGIN, MARGIN), pos2(x, MARGIN + card_h));
    Layout { size: vec2(card.right() + MARGIN, card.bottom() + MARGIN), card, items }
}

pub fn tooltip_size(ctx: &egui::Context, text: &str) -> egui::Vec2 {
    let s = ctx.fonts_mut(|f| f.layout_no_wrap(text.to_string(), FontId::proportional(13.0), Color32::WHITE).size());
    vec2(s.x + 28.0 + 2.0 * MARGIN, s.y + 16.0 + 2.0 * MARGIN)
}

#[derive(Clone, Copy, Debug)]
pub enum PeekAction { Activate(isize), Close(isize) }

/// `full` without the thumbnail holes, as rectangles. The holes come in rows from left to right,
/// those of one row equally high.
pub fn bands(full: Rect, holes: &[Rect]) -> Vec<Rect> {
    let mut bands = Vec::new();
    let mut y = full.top();
    for row in holes.chunk_by(|a, b| a.top() == b.top()) {
        let (y0, y1) = (row[0].top(), row[0].bottom());
        bands.push(Rect::from_min_max(pos2(full.left(), y), pos2(full.right(), y0)));
        let mut x = full.left();
        for h in row {
            bands.push(Rect::from_min_max(pos2(x, y0), pos2(h.left(), y1)));
            x = h.right();
        }
        bands.push(Rect::from_min_max(pos2(x, y0), pos2(full.right(), y1)));
        y = y1;
    }
    bands.push(Rect::from_min_max(pos2(full.left(), y), full.max));
    bands
}

/// Card background + shadow, painted around the thumbnail holes.
fn card(painter: &egui::Painter, full: Rect, card: Rect, holes: &[Rect]) {
    for b in bands(full, holes) {
        let bp = painter.with_clip_rect(b);
        super::glass(&bp, card, RADIUS, super::Level::Menu);
    }
}

pub fn draw_tooltip(ui: &mut egui::Ui, text: &str) {
    let p = pal();
    let full = ui.max_rect();
    let chip = full.shrink(MARGIN);
    super::glass(ui.painter(), chip, chip.height() / 2.0, super::Level::Chip);
    ui.painter().text(chip.center(), Align2::CENTER_CENTER, text, FontId::proportional(13.0), p.text);
}

pub fn draw_previews(ui: &mut egui::Ui, l: &Layout, icon: Option<TextureId>, active: isize, out: &mut Vec<PeekAction>) {
    let p = pal();
    let full = ui.max_rect();
    let holes: Vec<Rect> = l.items.iter().map(|i| i.hole).collect();
    card(ui.painter(), full, l.card, &holes);
    for it in &l.items {
        let r = ui.interact(it.rect, Id::unique(("peek", it.hwnd)), Sense::click());
        // the close button sits on top of the item, so "hovered" is judged by position
        let hov = ui.rect_contains_pointer(it.rect);
        let painter = ui.painter();
        // one card: no box of its own for the title row; the blue ring only while the pointer is
        // on the thumbnail; the window that's active gets a short accent line under its title
        if ui.rect_contains_pointer(it.hole) {
            painter.rect_stroke(it.hole.expand(2.0), 4.0, Stroke::new(2.0, p.accent), egui::StrokeKind::Outside);
        }
        if it.hwnd == active {
            painter.rect_filled(Rect::from_min_size(pos2(it.rect.left() + 12.0, it.rect.top() + TITLE - 4.0), vec2(16.0, 3.0)), CornerRadius::same(2), p.accent);
        }
        let ty = it.rect.top() + TITLE / 2.0;
        let mut tx = it.rect.left() + 12.0;
        if let Some(t) = icon {
            painter.image(t, Rect::from_center_size(pos2(tx + 8.0, ty), vec2(16.0, 16.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            tx += 24.0;
        }
        let max_w = it.close.left() - tx - 4.0;
        let galley = ui.ctx().fonts_mut(|f| {
            let mut job = egui::text::LayoutJob::simple_singleline(it.title.clone(), FontId::proportional(13.0), if hov { p.text } else { p.muted });
            job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(10.0));
            f.layout_job(job)
        });
        painter.galley(pos2(tx, ty - galley.size().y / 2.0), galley, p.text);
        if hov {
            let cr = ui.interact(it.close, Id::unique(("peek-close", it.hwnd)), Sense::click());
            let painter = ui.painter();
            if cr.hovered() { painter.rect_filled(it.close, 8.0, super::tok::DESTRUCTIVE); }
            painter.text(it.close.center(), Align2::CENTER_CENTER, ic::CLOSE, FontId::proportional(11.0), p.text);
            if cr.clicked() { out.push(PeekAction::Close(it.hwnd)); continue; }
        }
        if r.clicked() { out.push(PeekAction::Activate(it.hwnd)); }
        if r.middle_clicked() { out.push(PeekAction::Close(it.hwnd)); }
    }
}
