//! The search panel (bar search box / Search button), after Windows 11's search flyout in the
//! suite style: one floating rounded card centred over the search box, exactly as tall as its
//! content (between MIN_H and MAX_H).
//! - Nothing typed: "Recent" (what was opened from the search lately), "Top apps" (pinned and
//!   most used apps, 6 per row) and "Quick actions" chips, so it never looks empty.
//! - Typing: one merged list of apps, actions, Cosmos Index photos (thumbnail icon), documents
//!   (snippet) and files. ↑/↓ + Enter; Esc clears the text first, then closes.
//!
//! Opened from the bar's search box ("pill"), the text is typed *in the pill*: the panel keeps a
//! focused but invisible text field (so editing, umlauts, Ctrl+A, Ctrl+Backspace and paste work
//! as usual) and the bar draws its text and caret. Opened from the magnifier button (the box is
//! off or doesn't fit), the field sits at the top of the card, like Windows' search.

use egui::{Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, TextureId, pos2, vec2};

use super::peek::MARGIN;
use super::pal;

#[derive(Clone)]
pub enum Icon { Tex(TextureId, Rect), Glyph(&'static str), Letter(char) }

#[derive(Clone, Debug, PartialEq)]
pub enum Target { App(String), Action(&'static str), Open(String) }

#[derive(Clone)]
pub struct Row {
    pub icon: Icon, pub title: String, pub subtitle: String, pub action: bool, pub target: Target,
    /// From the search history (right-click: Remove from recent).
    pub recent: bool,
    /// The heading it stands under; drawn above the first row of each.
    pub group: &'static str,
}

/// An app in the "Top apps" grid.
#[derive(Clone)]
pub struct Tile { pub icon: Icon, pub name: String, pub id: String }

pub struct View<'a> {
    pub rows: &'a [Row],
    pub busy: bool,
    /// Said below the rows.
    pub note: Option<&'static str>,
    /// Typed in the bar's search box: no field of our own.
    pub pill: bool,
    /// Nothing typed: `rows` are the recents, followed by the top apps and quick actions.
    pub home: bool,
    pub top: &'a [Tile],
    /// Quick actions: (id, title, glyph).
    pub quick: &'a [(&'static str, &'static str, &'static str)],
}

pub enum Act { Run(Target), Context(String, String), RecentMenu(usize), FileMenu(usize), ClearRecent, Close }

/// What the panel did this frame.
pub struct Out {
    pub changed: bool,
    /// (caret, other end of the selection) in characters, for the bar to draw.
    pub cursor: (usize, usize),
    /// Card height (points, without the shadow margin) that fits everything drawn.
    pub want_h: f32,
}

pub const W: f32 = 500.0 + 2.0 * MARGIN;
/// Card height limits (points): never a sliver, never taller than the old fixed panel.
pub const MIN_H: f32 = 240.0;
pub const MAX_H: f32 = 560.0;
const ROW: f32 = 60.0;
const FIELD: f32 = 52.0;
const COLS: usize = 6;
const TILE_H: f32 = 86.0;

/// Window size for a card height.
pub fn size(card_h: f32) -> egui::Vec2 { vec2(W, card_h.clamp(MIN_H, MAX_H) + 2.0 * MARGIN) }

fn header(ui: &mut egui::Ui, text: &str) {
    ui.add_space(6.0);
    ui.horizontal(|ui| { ui.add_space(12.0); ui.label(super::bold(text, 13.0).color(pal().muted)); });
    ui.add_space(2.0);
}

fn draw_icon(ui: &egui::Ui, icon: &Icon, r: Rect, glyph_size: f32) {
    let p = pal();
    match icon {
        Icon::Tex(t, uv) => { ui.painter().image(*t, r, *uv, Color32::WHITE); }
        Icon::Glyph(g) => { ui.painter().text(r.center(), Align2::CENTER_CENTER, *g, FontId::proportional(glyph_size), p.text); }
        Icon::Letter(c) => {
            ui.painter().rect_filled(r, r.width() * 0.28, p.hover);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, c.to_string(), FontId::proportional(r.width() * 0.55), p.text);
        }
    }
}

fn one_line(ui: &egui::Ui, text: &str, font: FontId, col: Color32, w: f32) -> std::sync::Arc<egui::Galley> {
    ui.ctx().fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.replace('\n', " "), font, col);
        job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(10.0));
        f.layout_job(job)
    })
}

pub fn draw(ui: &mut egui::Ui, query: &mut String, focus: &mut bool, sel: &mut usize, v: &View, out: &mut Vec<Act>) -> Out {
    let p = pal();
    let card = ui.max_rect().shrink(MARGIN);
    super::glass(ui.painter(), card, 24.0, super::Level::Panel);

    let (up, down, enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    let mut cleared = false;
    if esc {
        if query.is_empty() { out.push(Act::Close); } else { query.clear(); cleared = true; *sel = 0; }
    }
    if !v.rows.is_empty() {
        if down { *sel = (*sel + 1).min(v.rows.len() - 1); }
        if up { *sel = sel.saturating_sub(1); }
        *sel = (*sel).min(v.rows.len() - 1);
        if enter { out.push(Act::Run(v.rows[*sel].target.clone())); }
    }

    // the field: at the top of the card (magnifier button), or invisible (typed in the bar's box)
    let top_pad = if v.pill { 10.0 } else { 12.0 + FIELD + 8.0 };
    let field = Rect::from_min_size(pos2(card.left() + 12.0, card.top() + 12.0), vec2(card.width() - 24.0, FIELD));
    if !v.pill {
        ui.painter().rect_filled(field, FIELD / 2.0, p.item);
        ui.painter().rect_stroke(field, FIELD / 2.0, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        ui.painter().text(pos2(field.left() + 24.0, field.center().y), Align2::CENTER_CENTER, super::ic::SEARCH, FontId::proportional(15.0), p.muted);
    }
    let mut fc = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(field.left() + 44.0, field.top() + 14.0), pos2(field.right() - 16.0, field.bottom() - 12.0))));
    if v.pill { fc.multiply_opacity(0.0); }
    let id = Id::unique("search-field");
    let te = egui::TextEdit::singleline(query).hint_text("Search apps, files and settings").frame(egui::Frame::NONE)
        .desired_width(f32::INFINITY).font(FontId::proportional(16.0)).id(id);
    let r = fc.add(te);
    if *focus && !query.is_empty() {
        // text handed over from the Start menu: keep typing after it
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = egui::text::CCursor::new(query.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }
    if *focus || !r.has_focus() { r.request_focus(); *focus = false; }
    if r.changed() { *sel = 0; }
    let n = query.chars().count();
    let cursor = egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range())
        .map(|c| (c.primary.index.0.min(n), c.secondary.index.0.min(n))).unwrap_or((n, n));

    // the content
    let list = Rect::from_min_max(pos2(card.left() + 8.0, card.top() + top_pad), pos2(card.right() - 8.0, card.bottom() - 8.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
    let o = egui::ScrollArea::vertical().auto_shrink([false, true]).show(&mut child, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        if v.home && !v.rows.is_empty() { header(ui, "Recent"); }
        if !v.home && v.rows.is_empty() {
            ui.add_space(16.0);
            ui.horizontal(|ui| { ui.add_space(12.0); ui.label(RichText::new(if v.busy { "Searching…" } else { "No results" }).color(p.muted)); });
            ui.add_space(16.0);
        }
        for (i, row) in v.rows.iter().enumerate() {
            if !row.group.is_empty() && (i == 0 || v.rows[i - 1].group != row.group) { header(ui, row.group); }
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            if resp.hovered() { *sel = i; }
            if *sel == i { ui.painter().rect_filled(r, 12.0, p.item); }
            draw_icon(ui, &row.icon, Rect::from_center_size(pos2(r.left() + 30.0, r.center().y), vec2(28.0, 28.0)), 20.0);
            let tx = r.left() + 60.0;
            let w = r.right() - tx - 12.0;
            ui.painter().galley(pos2(tx, r.center().y - 19.0), one_line(ui, &row.title, FontId::new(15.0, egui::FontFamily::Name("bold".into())), p.text, w), p.text);
            if row.action {
                ui.painter().text(pos2(tx, r.center().y + 11.0), Align2::LEFT_CENTER, "\u{E945}", FontId::proportional(12.0), p.accent);
                ui.painter().text(pos2(tx + 18.0, r.center().y + 11.0), Align2::LEFT_CENTER, "Action", FontId::proportional(13.0), p.accent_text);
            } else {
                ui.painter().galley(pos2(tx, r.center().y + 3.0), one_line(ui, &row.subtitle, FontId::proportional(13.0), p.muted, w), p.muted);
            }
            if resp.clicked() { out.push(Act::Run(row.target.clone())); }
            if resp.secondary_clicked() {
                if row.recent { out.push(Act::RecentMenu(i)); }
                else if let Target::App(id) = &row.target { out.push(Act::Context(id.clone(), row.title.clone())); }
                else if !row.group.is_empty() { out.push(Act::FileMenu(i)); }
            }
        }
        if let Some(n) = v.note {
            ui.add_space(8.0);
            ui.horizontal(|ui| { ui.add_space(12.0); ui.label(RichText::new(n).size(13.0).color(p.muted)); });
            ui.add_space(8.0);
        }
        if v.home && !v.rows.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                let b = egui::Button::new(RichText::new("Clear recent").size(13.0).color(p.accent_text)).frame(false).min_size(vec2(0.0, 32.0));
                if ui.add(b).clicked() { out.push(Act::ClearRecent); }
            });
        }
        if v.home && !v.top.is_empty() {
            header(ui, "Top apps");
            let cw = (ui.available_width() / COLS as f32).floor();
            let rows = v.top.len().div_ceil(COLS);
            let (grid, _) = ui.allocate_exact_size(vec2(cw * COLS as f32, rows as f32 * TILE_H), Sense::hover());
            for (n, t) in v.top.iter().enumerate() {
                let cell = Rect::from_min_size(pos2(grid.left() + (n % COLS) as f32 * cw, grid.top() + (n / COLS) as f32 * TILE_H), vec2(cw, TILE_H)).shrink(2.0);
                let resp = ui.interact(cell, Id::unique(("top-app", n)), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(cell, 14.0, p.item); }
                let k = if resp.is_pointer_button_down_on() { 0.9 } else { 1.0 };
                draw_icon(ui, &t.icon, Rect::from_center_size(pos2(cell.center().x, cell.top() + 30.0), vec2(36.0, 36.0) * k), 22.0);
                let g = one_line(ui, &t.name, FontId::proportional(12.0), p.text, cell.width() - 8.0);
                ui.painter().galley(pos2(cell.center().x - g.size().x / 2.0, cell.top() + 56.0), g, p.text);
                if resp.clicked() { out.push(Act::Run(Target::App(t.id.clone()))); }
                if resp.secondary_clicked() { out.push(Act::Context(t.id.clone(), t.name.clone())); }
            }
        }
        if v.home && !v.quick.is_empty() {
            header(ui, "Quick actions");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                ui.add_space(8.0);
                for (id, title, glyph) in v.quick {
                    let b = egui::Button::new(RichText::new(format!("{glyph}  {title}")).size(13.0)).fill(p.item).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0));
                    if ui.add(b).clicked() { out.push(Act::Run(Target::Action(id))); }
                }
            });
            ui.add_space(8.0);
        }
    });
    let want_h = top_pad + o.content_size.y + 10.0;
    Out { changed: r.changed() || cleared, cursor, want_h }
}
