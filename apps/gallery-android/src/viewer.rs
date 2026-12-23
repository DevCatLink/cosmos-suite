//! Full-screen photo/video viewer: pinch-zoom, pan, double-tap zoom, swipe to the next/previous
//! item, swipe down to close. Videos open in the system MediaPlayer activity (PlayerActivity).

use std::time::Instant;

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Ui, Vec2};
use galaxykit::icons::{self, Icon};
use galaxykit::theme::*;

use crate::media::{Item, Library};
use crate::thumbs::Cache;

pub struct Viewer {
    /// Indices into the library, in the order being browsed (Pictures or an album).
    pub list: Vec<u32>,
    pub pos: usize,
    zoom: f32,
    pan: Vec2,
    /// Horizontal offset while swiping between items (animates back to 0).
    swipe: f32,
    down: f32,
    pub chrome: bool,
    pub details: bool,
    opened: Instant,
}

/// What the user asked for in the viewer this frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action { Close, SendLaptop, OpenLaptop, Share, Delete, Play, Menu(Pos2) }

impl Viewer {
    pub fn new(list: Vec<u32>, pos: usize) -> Viewer {
        Viewer { list, pos, zoom: 1.0, pan: Vec2::ZERO, swipe: 0.0, down: 0.0, chrome: true, details: false, opened: Instant::now() }
    }

    pub fn current<'a>(&self, lib: &'a Library) -> Option<&'a Item> { self.list.get(self.pos).and_then(|&i| lib.items.get(i as usize)) }

    /// Keep the same photo after the library reloaded (indices change).
    pub fn remap(&mut self, old_ids: &[i64], lib: &Library) {
        let pos_of: std::collections::HashMap<i64, u32> = lib.items.iter().enumerate().map(|(i, it)| (it.id, i as u32)).collect();
        let cur = old_ids.get(self.pos).copied();
        self.list = old_ids.iter().filter_map(|id| pos_of.get(id).copied()).collect();
        let same = cur.and_then(|c| self.list.iter().position(|&i| lib.items[i as usize].id == c));
        self.pos = same.unwrap_or_else(|| {
            // deleted: the one after it, unzoomed
            (self.zoom, self.pan, self.details) = (1.0, Vec2::ZERO, false);
            let before = old_ids[..self.pos.min(old_ids.len())].iter().filter(|id| pos_of.contains_key(id)).count();
            before.min(self.list.len().saturating_sub(1))
        });
    }

    pub fn ids(&self, lib: &Library) -> Vec<i64> { self.list.iter().map(|&i| lib.items[i as usize].id).collect() }

    fn go(&mut self, d: isize, w: f32) {
        let n = self.pos as isize + d;
        if n < 0 || n >= self.list.len() as isize { return; }
        self.pos = n as usize;
        self.swipe += d as f32 * (w + 24.0); // the new photo slides in from where the old one was
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.details = false;
    }

    /// Ask the loaders for what's on screen now (current full-size first, then neighbours).
    pub fn want(&self, lib: &Library, full: &mut Cache, thumbs: &mut Cache, screen_px: f32) {
        let base = (screen_px * 1.25).clamp(1440.0, 2560.0) as u32;
        let big = if self.zoom > 1.8 { 4096 } else { base };
        let mut f = Vec::new();
        let mut t = Vec::new();
        for (k, d) in [(0isize, true), (1, false), (-1, false)] {
            let Some(&i) = self.list.get((self.pos as isize + k).max(0) as usize) else { continue };
            if k < 0 && self.pos == 0 { continue; }
            let it = &lib.items[i as usize];
            t.push(it.req(if it.video { 1024 } else { 512 }));
            // neighbours only while a swipe can reach them: next to a zoomed photo there is no room
            if !it.video && (d || self.zoom <= 1.01) { f.push(it.req(if d { big } else { base })); }
        }
        full.want(f);
        thumbs.want(t);
    }

    pub fn ui(&mut self, ui: &mut Ui, lib: &Library, full: &mut Cache, thumbs: &mut Cache, insets: galaxykit::jvm::Insets, cover: bool) -> Option<Action> {
        let screen = ui.ctx().content_rect();
        let w = screen.width();
        let p = ui.painter().clone();
        p.rect_filled(screen, 0.0, Color32::BLACK);
        let mut act = None;
        let Some(item) = self.current(lib).cloned() else { return Some(Action::Close) };

        // ---- gestures
        let resp = ui.interact(screen, ui.scope_id().with("viewer"), Sense::click_and_drag());
        let mt = ui.ctx().input(|i| i.multi_touch());
        if let Some(mt) = mt {
            let c = mt.center_pos;
            let s_center = screen.center();
            let d = s_center + self.pan;
            let u = (c - d) / self.zoom;
            let nz = (self.zoom * mt.zoom_delta).clamp(1.0, 8.0);
            let c2 = c + mt.translation_delta;
            self.pan = (c2 - u * nz) - s_center;
            self.zoom = nz;
            self.swipe = 0.0;
        } else if resp.dragged() {
            let dlt = resp.drag_delta();
            if self.zoom > 1.01 {
                self.pan += dlt;
            } else if self.swipe != 0.0 || dlt.x.abs() > dlt.y.abs() {
                self.swipe += dlt.x;
            } else if dlt.y > 0.0 || self.down > 0.0 {
                self.down = (self.down + dlt.y).max(0.0);
            }
        }
        if resp.drag_stopped() {
            if self.swipe < -w * 0.18 && self.pos + 1 < self.list.len() { self.go(1, w); }
            else if self.swipe > w * 0.18 && self.pos > 0 { self.go(-1, w); }
            if self.down > 140.0 { act = Some(Action::Close); }
            self.down = 0.0;
        }
        if resp.double_clicked() {
            if self.zoom > 1.01 { self.zoom = 1.0; self.pan = Vec2::ZERO; } else if let Some(c) = resp.interact_pointer_pos() {
                let nz = 2.5;
                self.pan = (screen.center() - c) * (nz - 1.0);
                self.zoom = nz;
            }
        } else if resp.clicked() && self.opened.elapsed().as_millis() > 250 {
            self.chrome = !self.chrome;
        }
        if self.zoom <= 1.01 { self.zoom = 1.0; self.pan = Vec2::ZERO; }
        // snap-back animation of the swipe offset (only while it's visible)
        if !resp.dragged() && self.swipe.abs() > 0.5 {
            self.swipe *= 0.62;
            ui.ctx().request_repaint();
        } else if !resp.dragged() { self.swipe = 0.0; }

        // ---- the photos (current + neighbours while swiping)
        let fade = 1.0 - (self.down / 400.0).min(0.6);
        for k in [-1isize, 0, 1] {
            let idx = self.pos as isize + k;
            if idx < 0 || idx >= self.list.len() as isize { continue; }
            if k != 0 && self.swipe == 0.0 { continue; }
            let it = &lib.items[self.list[idx as usize] as usize];
            let off = vec2(k as f32 * (w + 24.0) + self.swipe, self.down);
            let zoom = if k == 0 { self.zoom } else { 1.0 };
            let pan = if k == 0 { self.pan } else { Vec2::ZERO };
            draw_item(&p, screen, it, full, thumbs, zoom, pan + off, fade);
        }
        if self.zoom > 1.0 { self.clamp_pan(screen, &item); }

        if item.video && self.swipe == 0.0 {
            let c = Rect::from_center_size(screen.center() + vec2(0.0, self.down), vec2(76.0, 76.0));
            p.circle_filled(c.center(), 38.0, Color32::from_black_alpha(150));
            icons::paint(&p, c.shrink(22.0), Icon::Play, Color32::WHITE);
            if resp.clicked() && resp.interact_pointer_pos().is_some_and(|q| c.contains(q)) { act = Some(Action::Play); self.chrome = true; }
            p.text(c.center_bottom() + vec2(0.0, 18.0), Align2::CENTER_TOP, crate::media::duration(item.dur_ms), FontId::proportional(15.0), TEXT);
        }

        // ---- chrome: top bar + toolbar
        if self.chrome && self.down == 0.0 {
            let top = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + insets.top + 60.0));
            p.rect_filled(top, 0.0, Color32::from_black_alpha(140));
            let row = Rect::from_min_max(pos2(screen.left() + insets.left + 4.0, top.bottom() - 56.0), pos2(screen.right() - insets.right - 4.0, top.bottom() - 4.0));
            let back = Rect::from_min_size(row.min, vec2(52.0, 52.0));
            if button(ui, back, "v_back", Icon::Back) { act = Some(Action::Close); }
            let more = Rect::from_min_size(pos2(row.right() - 52.0, row.top()), vec2(52.0, 52.0));
            if button(ui, more, "v_more", Icon::More) { act = Some(Action::Menu(more.left_bottom())); }
            galaxykit::widgets::text1(&p, pos2(back.right() + 4.0, row.center().y - 11.0), &crate::media::date_time(&item), 16.5, TEXT, more.left() - back.right() - 12.0);

            let tb_h = 76.0 + insets.bottom;
            let bar = Rect::from_min_max(pos2(screen.left(), screen.bottom() - tb_h), screen.max);
            p.rect_filled(bar, 0.0, Color32::from_black_alpha(140));
            let actions: &[(Icon, &str, Action)] = if cover {
                &[(Icon::Laptop, "Send", Action::SendLaptop), (Icon::Trash, "Delete", Action::Delete)]
            } else {
                &[(Icon::Laptop, "Send to Galaxy Book", Action::SendLaptop), (Icon::Open, "Open on laptop", Action::OpenLaptop),
                  (Icon::Share, "Share", Action::Share), (Icon::Trash, "Delete", Action::Delete)]
            };
            let inner_w = (bar.width() - insets.left - insets.right).min(560.0);
            let bw = inner_w / actions.len() as f32;
            let x0 = bar.center().x - inner_w / 2.0;
            for (i, (ic, label, a)) in actions.iter().enumerate() {
                let r = Rect::from_min_size(pos2(x0 + i as f32 * bw, bar.top() + 6.0), vec2(bw, 64.0));
                let rs = ui.interact(r, ui.scope_id().with(("vt", i)), Sense::click());
                if rs.is_pointer_button_down_on() { p.rect_filled(r.shrink(4.0), CornerRadius::same(R_ITEM), Color32::from_white_alpha(20)); }
                icons::paint(&p, Rect::from_center_size(pos2(r.center().x, r.top() + 22.0), vec2(24.0, 24.0)), *ic, TEXT);
                let col = if *a == Action::Delete { DANGER } else { MUTED };
                let g = p.layout(label.to_string(), FontId::proportional(12.5), col, bw - 6.0);
                p.galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 40.0), g, col);
                if rs.clicked() { act = Some(*a); }
            }
            if self.details { details(ui, &p, lib, &item, bar.top() - 8.0, screen); }
        }
        act
    }

    fn clamp_pan(&mut self, screen: Rect, it: &Item) {
        let fit = fit_size(screen, it.w as f32, it.h as f32) * self.zoom;
        let mx = ((fit.x - screen.width()) / 2.0).max(0.0);
        let my = ((fit.y - screen.height()) / 2.0).max(0.0);
        self.pan.x = self.pan.x.clamp(-mx, mx);
        self.pan.y = self.pan.y.clamp(-my, my);
    }
}

fn fit_size(screen: Rect, w: f32, h: f32) -> Vec2 {
    if w <= 0.0 || h <= 0.0 { return screen.size(); }
    let k = (screen.width() / w).min(screen.height() / h);
    vec2(w * k, h * k)
}

fn draw_item(p: &egui::Painter, screen: Rect, it: &Item, full: &mut Cache, thumbs: &mut Cache, zoom: f32, off: Vec2, alpha: f32) {
    let sharp = full.get(it.id).and_then(|t| t.tex.as_ref().map(|x| (x.id(), t.w, t.h)));
    let tex = sharp.or_else(|| thumbs.get(it.id).and_then(|t| t.tex.as_ref().map(|x| (x.id(), t.w, t.h))));
    // the decoded photo knows its shape best; the media library can have it sideways
    let (w, h) = if let Some((_, w, h)) = sharp { (w as f32, h as f32) } else if it.w > 0 && it.h > 0 { (it.w as f32, it.h as f32) } else { tex.map(|t| (t.1 as f32, t.2 as f32)).unwrap_or((4.0, 3.0)) };
    let size = fit_size(screen, w, h) * zoom;
    let r = Rect::from_center_size(screen.center() + off, size);
    match tex {
        Some((id, _, _)) => { p.image(id, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(alpha)); }
        None => { p.rect_filled(r, 0.0, CARD); }
    }
}

fn button(ui: &mut Ui, r: Rect, id: &str, icon: Icon) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    if resp.is_pointer_button_down_on() { ui.painter().circle_filled(r.center(), 24.0, Color32::from_white_alpha(30)); }
    icons::paint(ui.painter(), r.shrink(14.0), icon, TEXT);
    resp.clicked()
}

fn details(_ui: &mut Ui, p: &egui::Painter, lib: &Library, it: &Item, bottom: f32, screen: Rect) {
    let w = (screen.width() - 24.0).min(520.0);
    let rows = [
        ("Name", it.name.to_string()),
        ("Taken", crate::media::date_time(it)),
        ("Size", if it.w > 0 { format!("{} × {} · {}", it.w, it.h, galaxykit::widgets::size(it.size)) } else { galaxykit::widgets::size(it.size) }),
        ("Folder", lib.path_of(it).trim_end_matches('/').to_string()),
    ];
    let h = 20.0 + rows.len() as f32 * 44.0;
    let r = Rect::from_min_size(pos2(screen.center().x - w / 2.0, bottom - h), vec2(w, h));
    p.rect_filled(r, CornerRadius::same(R_CARD), CARD);
    for (i, (k, v)) in rows.iter().enumerate() {
        let y = r.top() + 12.0 + i as f32 * 44.0;
        p.text(pos2(r.left() + 18.0, y), Align2::LEFT_TOP, *k, FontId::proportional(13.0), MUTED);
        galaxykit::widgets::text1(p, pos2(r.left() + 18.0, y + 17.0), v, 15.5, TEXT, w - 36.0);
    }
}
