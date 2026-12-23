//! What one monitor's desktop window shows: the icon grid (primary monitor, when enabled), the
//! widget cards on the cell grid, the pencil button, and edit mode (move and resize by whole cells
//! with a drop ghost and push-aside reflow, remove, the widget gallery).

use std::collections::HashMap;
use std::time::Duration;

use egui::{Align2, Color32, Rect, Stroke, Ui, Vec2, pos2, vec2};

use crate::config::{Config, Kind, WidgetCfg};
use crate::grid::{self, Grid};
use crate::theme::{self, ic, pal};
use crate::cells::{self, Block, CellGrid, Occ};
use crate::widgets::{self, Action, Data};

/// A monitor as we use it.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// "\\.\DISPLAY1 1920x1080" — layouts are saved per key.
    pub key: String,
    pub rect: windows::Win32::Foundation::RECT,
    pub work: windows::Win32::Foundation::RECT,
    pub primary: bool,
}

/// Edit-mode state shared by all monitors, plus the card animations.
#[derive(Default)]
pub struct Edit {
    pub on: bool,
    pub gallery: bool,
    /// Widget being moved and its offset so far (points).
    drag: Option<(u32, Vec2)>,
    /// Widget being resized and how far the handle moved (points).
    resize: Option<(u32, Vec2)>,
    /// Where each card was drawn last frame, and the cell rect it belongs in.
    shown: HashMap<u32, Rect>,
    target: HashMap<u32, Rect>,
    /// Card gliding into its cell: (from, start time).
    anims: HashMap<u32, (Rect, f64)>,
    /// Refused move: the card shakes (id, start time).
    shake: Option<(u32, f64)>,
}

const ANIM_S: f64 = 0.15;
const SHAKE_S: f64 = 0.35;

pub enum Out {
    W(u32, Action),
    G(grid::Act),
    Edit(bool),
    Gallery(bool),
    Add(Kind),
    Remove(u32),
    /// Layout changed: save.
    Save,
    Settings,
    Wallpaper,
}

/// Does widget `w` live on monitor `m`? (Unknown monitors fall back to the primary.)
pub fn on_monitor(w: &WidgetCfg, m: &Monitor, all: &[Monitor]) -> bool {
    if w.monitor == m.key { return true; }
    m.primary && !all.iter().any(|x| x.key == w.monitor)
}

fn block(w: &WidgetCfg) -> Block {
    let [c, r] = w.cell.unwrap_or_default();
    Block { id: w.id, col: c, row: r, w: w.w, h: w.h }
}

/// The blocks of every widget on this monitor, in layout order.
fn blocks(cfg: &Config, m: &Monitor, all: &[Monitor]) -> Vec<Block> {
    cfg.widgets.iter().filter(|w| on_monitor(w, m, all)).map(block).collect()
}

fn apply(cfg: &mut Config, bs: &[Block]) {
    for b in bs {
        if let Some(w) = cfg.widgets.iter_mut().find(|w| w.id == b.id) { w.cell = Some([b.col, b.row]); w.w = b.w; w.h = b.h; }
    }
}

/// A widget of another display (switched off, or showing another resolution) that is only here for now.
fn is_guest(w: &WidgetCfg, m: &Monitor) -> bool { !w.monitor.is_empty() && w.monitor != m.key }

/// Migrate old x/y layouts to cells and make the monitor's layout valid for its grid (after a
/// density, resolution or scale change). Guests come after the display's own widgets and keep their
/// own place in `home`. Returns true when something moved.
pub fn settle(cfg: &mut Config, m: &Monitor, all: &[Monitor], g: &CellGrid) -> bool {
    let mut changed = false;
    for w in cfg.widgets.iter_mut().filter(|w| on_monitor(w, m, all)) {
        // its display is back
        if !is_guest(w, m) && w.go_home() { changed = true; }
        if w.cell.is_none() {
            let (c, r) = g.nearest(pos2(w.x, w.y), w.w, w.h);
            w.cell = Some([c, r]);
            changed = true;
        }
    }
    let here = |guests: bool| cfg.widgets.iter().filter(move |w| on_monitor(w, m, all) && is_guest(w, m) == guests).map(block);
    let mut bs: Vec<Block> = here(false).chain(here(true)).collect();
    let before = bs.clone();
    cells::normalize(&mut bs, g.cols, g.rows);
    if bs != before { move_guests_on_loan(cfg, m, &bs); apply(cfg, &bs); changed = true; }
    changed
}

/// Before `bs` is applied: guests that move remember their own place.
fn move_guests_on_loan(cfg: &mut Config, m: &Monitor, bs: &[Block]) {
    for w in cfg.widgets.iter_mut().filter(|w| is_guest(w, m) && w.home.is_none()) {
        if bs.iter().any(|b| b.id == w.id && *b != block(w)) { w.home = w.cell.map(|c| (c, w.w, w.h)); }
    }
}

/// Widget `id` was placed on this monitor by hand: it belongs here now. Is it the same display with
/// another resolution, its other widgets come along: this is the layout for it from now on.
fn adopt(cfg: &mut Config, m: &Monitor, all: &[Monitor], id: u32) {
    let device = |key: &str| key.split(' ').next().unwrap_or_default().to_string();
    let same = |w: &WidgetCfg| device(&w.monitor) == device(&m.key);
    let Some(whole) = cfg.widgets.iter().find(|w| w.id == id).filter(|w| is_guest(w, m)).map(same) else { return };
    for w in cfg.widgets.iter_mut().filter(|w| on_monitor(w, m, all) && (w.id == id || whole && same(w))) {
        w.home = None;
        w.monitor = m.key.clone();
    }
}

/// Free cell for a new widget of `size`, searching from the top right like One UI.
pub fn free_cell(cfg: &Config, m: &Monitor, all: &[Monitor], g: &CellGrid, size: (u8, u8)) -> Option<(i32, i32)> {
    let mut occ = Occ::new(g.cols, g.rows);
    for b in blocks(cfg, m, all) { occ.mark(&b); }
    (0..=g.cols - size.0 as i32).rev().flat_map(|c| (0..=g.rows - size.1 as i32).map(move |r| (c, r))).find(|&(c, r)| occ.fits(c, r, size.0, size.1))
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    Rect::from_min_max(pos2(egui::lerp(a.min.x..=b.min.x, t), egui::lerp(a.min.y..=b.min.y, t)), pos2(egui::lerp(a.max.x..=b.max.x, t), egui::lerp(a.max.y..=b.max.y, t)))
}

/// Draw one monitor. `work` is its work area in points relative to the window. Returns the
/// rects that must receive input when the icon grid is off (window region).
#[allow(clippy::too_many_arguments)]
pub fn ui(ui: &mut Ui, cfg: &mut Config, data: &mut Data, grid: Option<&mut Grid>, edit: &mut Edit, m: &Monitor, all: &[Monitor], work: Rect, out: &mut Vec<Out>) -> Vec<Rect> {
    let p = pal();
    let mut hit = Vec::new();
    let g = CellGrid::new(work, cfg.density);
    if settle(cfg, m, all, &g) { out.push(Out::Save); }
    let now = ui.input(|i| i.time);

    // icons share the grid and flow around the (visible) widgets
    if let Some(gr) = grid {
        let mut occ = Occ::new(g.cols, g.rows);
        let mut guests = false;
        for w in cfg.widgets.iter().filter(|w| on_monitor(w, m, all) && widgets::available(w.kind, data)) { occ.mark(&block(w)); guests |= is_guest(w, m); }
        gr.make_way = guests;
        let mut acts = Vec::new();
        gr.ui(ui, cfg, &m.key, &g, &occ, edit.on, &mut acts);
        out.extend(acts.into_iter().map(Out::G));
    }
    // edit mode dims the desktop a little; a tap on empty space closes the gallery / edit mode
    if edit.on {
        ui.painter().rect_filled(ui.max_rect(), 0.0, Color32::from_black_alpha(90));
        let bg = ui.interact(ui.max_rect(), ui.scope_id().with("edit-bg"), egui::Sense::click());
        if bg.clicked() { out.push(if edit.gallery { Out::Gallery(false) } else { Out::Edit(false) }); }
        if cfg.show_grid {
            let a = if edit.drag.is_some() || edit.resize.is_some() { 46 } else { 24 };
            for r in 0..g.rows { for c in 0..g.cols {
                ui.painter().rect_stroke(g.rect(c, r, 1, 1), 18.0, Stroke::new(1.0, Color32::from_white_alpha(a)), egui::StrokeKind::Inside);
            } }
        }
    }

    // where a dragged or resized widget would land (blue ghost; red when there is no room)
    let mut pending: Option<(Block, bool)> = None;
    let candidate = |id: u32, cfg: &Config, edit: &Edit| -> Option<Block> {
        let w = cfg.widgets.iter().find(|w| w.id == id)?;
        let b = block(w);
        let cur = g.rect(b.col, b.row, b.w, b.h);
        if let Some((d, off)) = edit.drag && d == id {
            let (c, r) = g.nearest(cur.min + off, b.w, b.h);
            return Some(Block { col: c, row: r, ..b });
        }
        if let Some((d, add)) = edit.resize && d == id {
            let ((minw, minh), (maxw, maxh)) = w.kind.size_range();
            let n = |px: f32| ((px + cells::GAP) / g.pitch()).round() as i32;
            // (at the edge there may be less room than its smallest size)
            let fit = |v: i32, min: u8, max: u8, room: i32| { let max = (max as i32).min(room).max(1); v.clamp((min as i32).min(max), max) as u8 };
            let nw = fit(n(cur.width() + add.x), minw, maxw, g.cols - b.col);
            let nh = fit(n(cur.height() + add.y), minh, maxh, g.rows - b.row);
            return Some(Block { w: nw, h: nh, ..b });
        }
        None
    };
    if let Some(id) = edit.drag.map(|d| d.0).or(edit.resize.map(|r| r.0)) && let Some(b) = candidate(id, cfg, edit) {
        let ok = cells::place(&mut blocks(cfg, m, all), b, g.cols, g.rows);
        let ghost = g.rect(b.col, b.row, b.w, b.h);
        let col = if ok { p.accent } else { theme::DANGER };
        ui.painter().rect(ghost, theme::CARD_RADIUS, col.gamma_multiply(0.22), Stroke::new(2.0, col), egui::StrokeKind::Inside);
        pending = Some((b, ok));
    }

    let ids: Vec<u32> = cfg.widgets.iter().filter(|w| on_monitor(w, m, all) && widgets::available(w.kind, data)).map(|w| w.id).collect();
    let mut anim_running = false;
    for id in ids {
        let Some(wi) = cfg.widgets.iter().position(|w| w.id == id) else { continue };
        let (b, w_kind) = (block(&cfg.widgets[wi]), cfg.widgets[wi].kind);
        let target = g.rect(b.col, b.row, b.w, b.h);
        // the cell changed (drop, push, resize, new grid): glide there from where it was drawn
        if edit.target.get(&id) != Some(&target) {
            if let Some(from) = edit.shown.get(&id).copied() { edit.anims.insert(id, (from, now)); }
            edit.target.insert(id, target);
        }
        let mut rect = target;
        if let Some(&(from, t0)) = edit.anims.get(&id) {
            let k = ((now - t0) / ANIM_S).clamp(0.0, 1.0) as f32;
            if k >= 1.0 { edit.anims.remove(&id); } else { rect = lerp_rect(from, target, 1.0 - (1.0 - k).powi(3)); anim_running = true; }
        }
        if let Some((d, off)) = edit.drag && d == id { rect = target.translate(off); }
        if let Some((d, add)) = edit.resize && d == id { rect.max = rect.min + vec2((target.width() + add.x).max(g.cell), (target.height() + add.y).max(g.cell)); }
        if let Some((sid, t0)) = edit.shake && sid == id {
            let k = ((now - t0) / SHAKE_S) as f32;
            if k >= 1.0 { edit.shake = None; } else { rect = rect.translate(vec2((k * std::f32::consts::PI * 6.0).sin() * 9.0 * (1.0 - k), 0.0)); anim_running = true; }
        }
        let busy = edit.drag.is_some_and(|d| d.0 == id) || edit.resize.is_some_and(|d| d.0 == id);
        if edit.on && !busy {
            // One UI "jiggle"
            let a = (now as f32 * 18.0 + id as f32 * 1.7).sin();
            rect = rect.translate(vec2(a * 0.8, (now as f32 * 15.0 + id as f32).cos() * 0.6));
        }
        edit.shown.insert(id, rect);
        hit.push(rect.expand(16.0)); // includes most of the card shadow
        // a widget without a card gets one in edit mode, to show its size
        if w_kind.has_card() || edit.on { widgets::card(ui, rect); }
        // right-click / long-press (touch) on the card; added first so the content's buttons win
        if !edit.on {
            let r = ui.interact(rect, ui.scope_id().with(("card", id)), egui::Sense::click());
            if r.secondary_clicked() { out.push(Out::W(id, Action::Menu(id))); }
        }
        let mut acts = Vec::new();
        {
            let w = &mut cfg.widgets[wi];
            if edit.on {
                // content is a preview only: no clicks reach it while editing
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).id_salt(("preview", id)));
                child.disable();
                widgets::draw(&mut child, rect, w, data, &mut acts);
                acts.clear();
            } else {
                widgets::draw(ui, rect, w, data, &mut acts);
            }
        }
        out.extend(acts.into_iter().map(|a| Out::W(id, a)));
        if edit.on {
            let h = edit_handles(ui, rect, id);
            if h.remove { out.push(Out::Remove(id)); }
            if h.options { out.push(Out::W(id, Action::Settings(Some(id)))); }
            if h.body.dragged() { let off = edit.drag.filter(|x| x.0 == id).map(|x| x.1).unwrap_or_default() + h.body.drag_delta(); edit.drag = Some((id, off)); }
            if h.handle.dragged() { let add = edit.resize.filter(|x| x.0 == id).map(|x| x.1).unwrap_or_default() + h.handle.drag_delta(); edit.resize = Some((id, add)); }
            let released = (h.body.drag_stopped() && edit.drag.is_some_and(|d| d.0 == id)) || (h.handle.drag_stopped() && edit.resize.is_some_and(|d| d.0 == id));
            if released {
                // take the drop result computed for this frame (recomputed if the ghost was skipped)
                let res = pending.filter(|(b, _)| b.id == id).or_else(|| candidate(id, cfg, edit).map(|b| { let ok = cells::place(&mut blocks(cfg, m, all), b, g.cols, g.rows); (b, ok) }));
                edit.drag = None;
                edit.resize = None;
                match res {
                    Some((b, true)) => {
                        let mut bs = blocks(cfg, m, all);
                        cells::place(&mut bs, b, g.cols, g.rows);
                        adopt(cfg, m, all, id);
                        move_guests_on_loan(cfg, m, &bs);
                        apply(cfg, &bs);
                        out.push(Out::Save);
                    }
                    _ => { edit.shake = Some((id, now)); }
                }
                // glide from where it was let go (into the new cell, or back to the old one)
                edit.anims.insert(id, (rect, now));
            }
        }
    }
    if edit.on || anim_running { ui.ctx().request_repaint_after(Duration::from_millis(if edit.on { 33 } else { 16 })); }

    // pencil button (bottom-right of the work area)
    if !edit.on && cfg.edit_button && m.primary {
        let c = pos2(work.right() - 30.0, work.bottom() - 30.0);
        let r = Rect::from_center_size(c, vec2(40.0, 40.0));
        let resp = ui.interact(r, ui.scope_id().with("pencil"), egui::Sense::click());
        let fill = if resp.hovered() { p.accent } else { Color32::from_black_alpha(120) };
        ui.painter().circle(c, 20.0, fill, Stroke::new(1.0, Color32::from_white_alpha(30)));
        ui.painter().text(c, Align2::CENTER_CENTER, ic::EDIT, theme::font(15.0), Color32::WHITE);
        if resp.clicked() { out.push(Out::Edit(true)); }
        resp.on_hover_text("Edit widgets");
        hit.push(r);
    }

    if edit.on && m.primary {
        top_bar(ui, work, edit, out);
        if edit.gallery { gallery(ui, cfg, data, work, &g, out); }
    }
    hit
}

struct Handles { body: egui::Response, handle: egui::Response, remove: bool, options: bool }

/// Edit-mode decorations of a card: outline, move area, resize handle, remove and options badges.
fn edit_handles(ui: &mut Ui, rect: Rect, id: u32) -> Handles {
    let p = pal();
    ui.painter().rect_stroke(rect, theme::CARD_RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Outside);
    let body = ui.interact(rect, ui.scope_id().with(("move", id)), egui::Sense::drag());
    let hc = rect.right_bottom() - vec2(6.0, 6.0);
    let handle = ui.interact(Rect::from_center_size(hc, vec2(30.0, 30.0)), ui.scope_id().with(("resize", id)), egui::Sense::drag());
    ui.painter().circle(hc, 13.0, p.accent, Stroke::new(2.0, Color32::WHITE));
    ui.painter().text(hc, Align2::CENTER_CENTER, ic::RESIZE, theme::font(11.0), p.on_accent);
    let rc = rect.left_top() + vec2(6.0, 6.0);
    let rm = ui.interact(Rect::from_center_size(rc, vec2(30.0, 30.0)), ui.scope_id().with(("rm", id)), egui::Sense::click());
    ui.painter().circle(rc, 13.0, theme::DANGER, Stroke::new(2.0, Color32::WHITE));
    ui.painter().text(rc, Align2::CENTER_CENTER, ic::REMOVE, theme::font(11.0), Color32::WHITE);
    let sc = rect.right_top() + vec2(-6.0, 6.0);
    let st = ui.interact(Rect::from_center_size(sc, vec2(30.0, 30.0)), ui.scope_id().with(("opt", id)), egui::Sense::click());
    ui.painter().circle(sc, 13.0, p.card, Stroke::new(2.0, Color32::WHITE));
    ui.painter().text(sc, Align2::CENTER_CENTER, ic::SETTINGS, theme::font(11.0), p.text);
    Handles { body, handle, remove: rm.clicked(), options: st.clicked() }
}

fn top_bar(ui: &mut Ui, work: Rect, edit: &mut Edit, out: &mut Vec<Out>) {
    let p = pal();
    let bar = Rect::from_center_size(pos2(work.center().x, work.top() + 40.0), vec2(470.0, 48.0));
    ui.painter().rect(bar, 24.0, p.card, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 7.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 6.0;
    if theme::pill(&mut child, format!("{}  Widgets", ic::ADD)).clicked() { out.push(Out::Gallery(!edit.gallery)); }
    if theme::pill(&mut child, format!("{}  Wallpaper", ic::PHOTO)).clicked() { out.push(Out::Wallpaper); }
    if theme::pill(&mut child, format!("{}  Settings", ic::SETTINGS)).clicked() { out.push(Out::Settings); }
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if theme::accent_button(ui, "  Done  ").clicked() { out.push(Out::Edit(false)); }
    });
}

/// The widget gallery: real, live previews of every widget that can be added, in a carousel.
fn gallery(ui: &mut Ui, cfg: &Config, data: &mut Data, work: Rect, g: &CellGrid, out: &mut Vec<Out>) {
    let p = pal();
    let h = g.span(2) + 76.0;
    let sheet = Rect::from_min_max(pos2(work.left() + 24.0, work.bottom() - h - 16.0), pos2(work.right() - 24.0, work.bottom() - 16.0));
    theme::shadow(ui.painter(), sheet, 28.0);
    ui.painter().rect(sheet, 28.0, p.bg, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    // clicks on the sheet must not close edit mode
    let _ = ui.interact(sheet, ui.scope_id().with("sheet"), egui::Sense::click());
    ui.painter().text(sheet.left_top() + vec2(24.0, 16.0), Align2::LEFT_TOP, "Add widgets", theme::font_bold(17.0), p.text);
    ui.painter().text(sheet.right_top() + vec2(-24.0, 18.0), Align2::RIGHT_TOP, "Tap a widget to add it · drag cards between cells · ↘ to resize", theme::font(12.0), p.muted);
    let inner = Rect::from_min_max(sheet.left_top() + vec2(16.0, 50.0), sheet.right_bottom() - vec2(16.0, 10.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).id_salt("gallery"));
    egui::ScrollArea::horizontal().id_salt("gallery-scroll").show(&mut child, |ui| {
        ui.horizontal(|ui| {
            for (i, k) in Kind::ALL.iter().enumerate() {
                if !widgets::available(*k, data) { continue; }
                let (cw, ch) = k.default_size();
                let size = vec2(g.span(cw), g.span(ch));
                let (rect, resp) = ui.allocate_exact_size(size + vec2(0.0, 18.0), egui::Sense::click());
                let card = Rect::from_min_size(rect.min, size);
                widgets::card(ui, card);
                let mut sample = WidgetCfg { id: 900_000 + i as u32, kind: *k, cell: Some([0, 0]), x: 0.0, y: 0.0, w: cw, h: ch, monitor: String::new(), opts: Default::default(), home: None };
                if *k == Kind::Notes { sample.opts.text = "Shopping: milk, coffee…".into(); sample.opts.tint = 1; }
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card).id_salt(("sample", i)));
                child.disable();
                let mut ignore = Vec::new();
                widgets::draw(&mut child, card, &mut sample, data, &mut ignore);
                let count = cfg.widgets.iter().filter(|w| w.kind == *k).count();
                let label = if count > 0 { format!("{}  ·  on desktop", k.name()) } else { k.name().to_string() };
                ui.painter().text(pos2(card.left() + 8.0, card.bottom() + 3.0), Align2::LEFT_TOP, label, theme::font(12.0), if resp.hovered() { p.accent_text } else { p.muted });
                if resp.hovered() { ui.painter().rect_stroke(card, theme::CARD_RADIUS, Stroke::new(2.0, p.accent), egui::StrokeKind::Outside); }
                if resp.clicked() { out.push(Out::Add(*k)); }
                ui.add_space(8.0);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    fn mon(key: &str, primary: bool) -> Monitor { Monitor { key: key.into(), rect: RECT::default(), work: RECT::default(), primary } }
    fn grid(w: f32, h: f32) -> CellGrid { CellGrid::new(Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h)), Default::default()) }
    fn widget(id: u32, monitor: &str, cell: [i32; 2], w: u8, h: u8) -> WidgetCfg {
        WidgetCfg { id, kind: Kind::Notes, cell: Some(cell), x: 0.0, y: 0.0, w, h, monitor: monitor.into(), opts: Default::default(), home: None }
    }
    fn places(c: &Config) -> Vec<([i32; 2], u8, u8)> { c.widgets.iter().map(|w| (w.cell.unwrap(), w.w, w.h)).collect() }

    #[test]
    fn widgets_return_when_the_second_display_does() {
        let (a, b) = (mon(r"\\.\DISPLAY1 2560x1440", true), mon(r"\\.\DISPLAY2 2560x1440", false));
        let g = grid(2560.0, 1392.0);
        // the other display's widgets come first in the list, on the very cells of the primary's own
        let mut c = Config::default();
        c.widgets = vec![widget(1, &b.key, [0, 0], 4, 3), widget(2, &b.key, [17, 9], 4, 2), widget(3, &a.key, [0, 0], 4, 2), widget(4, &a.key, [4, 0], 4, 2)];
        let start = places(&c);
        let both = [a.clone(), b.clone()];
        assert!(!settle(&mut c, &a, &both, &g) && !settle(&mut c, &b, &both, &g));
        // display 2 off, and the primary in a game's small resolution
        for (g, key) in [(g, a.key.as_str()), (grid(800.0, 560.0), r"\\.\DISPLAY1 800x600")] {
            let now = mon(key, true);
            settle(&mut c, &now, std::slice::from_ref(&now), &g);
            assert!(!settle(&mut c, &now, std::slice::from_ref(&now), &g), "settled at once, no endless saving");
            if key == a.key { assert_eq!(places(&c)[2..], start[2..], "the primary's own widgets don't move for guests"); }
        }
        settle(&mut c, &a, &both, &g);
        settle(&mut c, &b, &both, &g);
        assert_eq!(places(&c), start);
        assert!(c.widgets.iter().all(|w| w.home.is_none()));
    }

    #[test]
    fn arranged_by_hand_stays_in_the_new_resolution() {
        let old = r"\\.\DISPLAY1 1920x1080";
        let m = mon(r"\\.\DISPLAY1 1280x720", true);
        let all = [m.clone()];
        let g = grid(1280.0, 672.0);
        let mut c = Config::default();
        c.widgets = vec![widget(1, old, [12, 6], 4, 2), widget(2, old, [12, 4], 4, 2), widget(3, "other 1x1", [14, 0], 4, 2)];
        settle(&mut c, &m, &all, &g);
        let shown = places(&c);
        adopt(&mut c, &m, &all, 1);
        assert!(!settle(&mut c, &m, &all, &g));
        assert_eq!(places(&c), shown);
        assert_eq!((c.widgets[0].monitor.as_str(), c.widgets[1].monitor.as_str(), c.widgets[2].monitor.as_str()), (m.key.as_str(), m.key.as_str(), "other 1x1"));
        assert!(c.widgets[1].home.is_none() && c.widgets[2].home == Some(([14, 0], 4, 2)));
    }
}
