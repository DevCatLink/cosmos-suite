//! Cosmos context menu: the suite's own right-click menu (One UI 9 frosted glass + system blue),
//! drawn with egui in a borderless topmost popup window. Replaces Win32 popup menus for everything
//! the app owns. Self-contained: depends only on egui and the suite palette (`theme::pal`), so other
//! Cosmos apps can copy this file together with their own popup window.
//!
//! - Look (SUITE.md One UI 9 tokens): 16 px corners, frosted surface = DWM blur behind the panel
//!   (host sets `frosted` and puts the blur under `drawn` rects, see glass.rs) with a #0B0B0F 60 %
//!   tint and a 1 px white 8 % inner border; solid #1F1F1F when there is no blur. Hover/selected
//!   pill: accent at 18 % (#1E2D41) with accent text; destructive items #FF5A52.
//! - Items are 40 px tall (touch), with a Segoe Fluent icon, label, right-aligned shortcut,
//!   check marks, separators, red destructive items and one level of submenus that slide out.
//! - Opens with a 120 ms fade + scale from the click point.
//! - Keyboard: ↑/↓ move, → or Enter opens a submenu, ← closes it, Enter picks, Esc closes.
//! - The host closes it on a click outside (`Event::Close`) or when its window loses focus.

use egui::{Align2, Color32, Pos2, Rect, Stroke, Ui, pos2, vec2};

use crate::theme::{self, pal};

pub const ITEM_H: f32 = 40.0;
pub const SEP_H: f32 = 9.0;
pub const WIDTH: f32 = 268.0;
pub const SUB_WIDTH: f32 = 248.0;
pub const PAD: f32 = 6.0;
const RADIUS: f32 = 16.0;
const ANIM_S: f64 = 0.12;
const DANGER: Color32 = theme::DANGER;

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: u32,
    pub icon: &'static str,
    pub label: String,
    pub shortcut: String,
    pub danger: bool,
    pub checked: Option<bool>,
    pub enabled: bool,
    pub sub: Vec<Item>,
    pub separator: bool,
}

impl Item {
    pub fn new(id: u32, icon: &'static str, label: impl Into<String>) -> Self {
        Item { id, icon, label: label.into(), enabled: true, ..Default::default() }
    }
    pub fn sep() -> Self { Item { separator: true, ..Default::default() } }
    pub fn shortcut(mut self, s: &str) -> Self { self.shortcut = s.into(); self }
    pub fn danger(mut self) -> Self { self.danger = true; self }
    pub fn checked(mut self, on: bool) -> Self { self.checked = Some(on); self }
    pub fn enabled(mut self, on: bool) -> Self { self.enabled = on; self }
    pub fn sub(mut self, items: Vec<Item>) -> Self { self.sub = items; self }
    fn height(&self) -> f32 { if self.separator { SEP_H } else { ITEM_H } }
    fn selectable(&self) -> bool { !self.separator && self.enabled }
}

pub enum Event { Pick(u32), Close }

/// Height of a list of items, with the panel padding.
pub fn list_height(items: &[Item]) -> f32 { items.iter().map(Item::height).sum::<f32>() + PAD * 2.0 }

pub struct Menu {
    pub items: Vec<Item>,
    /// Top-left of the main panel inside the window (points).
    pub origin: Pos2,
    /// Submenus open to the left (no room on the right).
    pub sub_left: bool,
    /// Where the click was (the open animation grows from here).
    pub anchor: Pos2,
    hover: Option<usize>,
    sub_open: Option<usize>,
    sub_hover: Option<usize>,
    /// Keyboard focus is in the submenu.
    in_sub: bool,
    opened: Option<f64>,
    sub_opened: f64,
    /// The host put a blurred backdrop behind the panels: draw the translucent tint.
    pub frosted: bool,
    /// Where the main panel and the submenu were drawn last frame (points) and their opacity, so
    /// the host can move the blur under them.
    pub drawn: [Option<(Rect, f32)>; 2],
}

impl Menu {
    pub fn new(items: Vec<Item>) -> Self {
        Menu { items, origin: Pos2::ZERO, sub_left: false, anchor: Pos2::ZERO, hover: None, sub_open: None, sub_hover: None, in_sub: false, opened: None, sub_opened: 0.0,
            frosted: false, drawn: [None, None] }
    }

    pub fn main_size(&self) -> egui::Vec2 { vec2(WIDTH, list_height(&self.items)) }
    pub fn max_sub_height(&self) -> f32 { self.items.iter().filter(|i| !i.sub.is_empty()).map(|i| list_height(&i.sub)).fold(0.0, f32::max) }

    fn item_top(items: &[Item], i: usize) -> f32 { PAD + items[..i].iter().map(Item::height).sum::<f32>() }

    fn step(items: &[Item], from: Option<usize>, down: bool) -> Option<usize> {
        let n = items.len();
        if n == 0 { return None; }
        let mut i = from.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if items[i].selectable() { return Some(i); }
        }
        None
    }

    /// Draw and handle input. Returns what happened this frame.
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Event> {
        let now = ui.input(|i| i.time);
        let t0 = *self.opened.get_or_insert(now);
        let k = ((now - t0) / ANIM_S).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - k).powi(3);
        if k < 1.0 || (now - self.sub_opened) < ANIM_S { ui.ctx().request_repaint(); }

        // keyboard
        let mut picked = None;
        let mut close = false;
        ui.input(|inp| {
            let key = |k| inp.key_pressed(k);
            if key(egui::Key::Escape) { if self.in_sub { self.in_sub = false; self.sub_hover = None; } else { close = true; } }
            if self.in_sub {
                let sub = self.sub_open.map(|i| &self.items[i].sub);
                if let Some(sub) = sub {
                    if key(egui::Key::ArrowDown) { self.sub_hover = Self::step(sub, self.sub_hover, true); }
                    if key(egui::Key::ArrowUp) { self.sub_hover = Self::step(sub, self.sub_hover, false); }
                    if key(egui::Key::Enter) && let Some(h) = self.sub_hover { picked = Some(sub[h].id); }
                }
                if key(egui::Key::ArrowLeft) { self.in_sub = false; self.sub_hover = None; }
            } else {
                if key(egui::Key::ArrowDown) { self.hover = Self::step(&self.items, self.hover, true); self.sub_open = None; }
                if key(egui::Key::ArrowUp) { self.hover = Self::step(&self.items, self.hover, false); self.sub_open = None; }
                let opens = |m: &Menu| m.hover.is_some_and(|h| !m.items[h].sub.is_empty());
                if (key(egui::Key::ArrowRight) || key(egui::Key::Enter)) && opens(self) {
                    self.sub_open = self.hover;
                    self.sub_opened = now;
                    self.in_sub = true;
                    self.sub_hover = Self::step(&self.items[self.hover.unwrap()].sub, None, true);
                } else if key(egui::Key::Enter) && let Some(h) = self.hover { picked = Some(self.items[h].id); }
            }
        });

        // main panel
        let size = self.main_size();
        let full = Rect::from_min_size(self.origin, size);
        let anchor = self.anchor;
        let scaled = Rect::from_min_max(anchor + (full.min - anchor) * (0.9 + 0.1 * e), anchor + (full.max - anchor) * (0.9 + 0.1 * e));
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let clicked = ui.input(|i| i.pointer.any_click());
        let main_hit = self.panel(ui, scaled, &self.items.clone(), e, false, pointer);
        self.drawn = [Some((scaled, e)), None];
        if let Some(i) = main_hit.hovered {
            if self.hover != Some(i) || !self.in_sub { self.in_sub = false; }
            self.hover = Some(i);
            if !self.items[i].sub.is_empty() && self.sub_open != Some(i) { self.sub_open = Some(i); self.sub_opened = now; self.sub_hover = None; }
            if self.items[i].sub.is_empty() && main_hit.moved { self.sub_open = None; }
        }
        if let Some(i) = main_hit.clicked && self.items[i].sub.is_empty() { picked = Some(self.items[i].id); }

        // submenu
        let mut over_sub = false;
        if let Some(si) = self.sub_open {
            let sub = self.items[si].sub.clone();
            let h = list_height(&sub);
            let y = scaled.top() + Self::item_top(&self.items, si) - PAD;
            let x = if self.sub_left { scaled.left() - 6.0 - SUB_WIDTH } else { scaled.right() + 6.0 };
            let ks = ((now - self.sub_opened) / ANIM_S).clamp(0.0, 1.0) as f32;
            let es = 1.0 - (1.0 - ks).powi(3);
            let slide = (1.0 - es) * if self.sub_left { 12.0 } else { -12.0 };
            let r = Rect::from_min_size(pos2(x + slide, y), vec2(SUB_WIDTH, h));
            let hit = self.panel(ui, r, &sub, es * e, true, pointer);
            self.drawn[1] = Some((r, es * e));
            over_sub = pointer.is_some_and(|p| r.contains(p));
            if let Some(i) = hit.hovered { self.sub_hover = Some(i); self.in_sub = true; }
            if let Some(i) = hit.clicked { picked = Some(sub[i].id); }
        }
        if clicked && picked.is_none() && !pointer.is_some_and(|p| scaled.contains(p)) && !over_sub { close = true; }
        if let Some(id) = picked { return Some(Event::Pick(id)); }
        close.then_some(Event::Close)
    }
}

struct PanelHit { hovered: Option<usize>, clicked: Option<usize>, moved: bool }

impl Menu {
    fn panel(&self, ui: &mut Ui, r: Rect, items: &[Item], alpha: f32, is_sub: bool, pointer: Option<Pos2>) -> PanelHit {
        let p = pal();
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(alpha);
        // a lighter shadow over glass: it would otherwise darken the blur under the tint
        let sh = egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(if self.frosted { 70 } else { 140 }) };
        painter.add(sh.as_shape(r, egui::CornerRadius::same(RADIUS as u8)));
        let t = theme::FROST_TINT;
        let fill = if self.frosted { Color32::from_rgba_unmultiplied(t.r(), t.g(), t.b(), 153) } else { Color32::from_rgba_unmultiplied(p.item.r(), p.item.g(), p.item.b(), 250) };
        painter.rect(r, RADIUS, fill, Stroke::new(1.0, theme::edge()), egui::StrokeKind::Inside);
        let mut hit = PanelHit { hovered: None, clicked: None, moved: ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) };
        let focus = if is_sub { self.sub_hover } else { self.hover };
        let mut y = r.top() + PAD;
        for (i, it) in items.iter().enumerate() {
            let row = Rect::from_min_size(pos2(r.left() + PAD, y), vec2(r.width() - PAD * 2.0, it.height()));
            y += it.height();
            if it.separator {
                painter.line_segment([pos2(row.left() + 12.0, row.center().y), pos2(row.right() - 12.0, row.center().y)], Stroke::new(1.0, theme::edge()));
                continue;
            }
            let resp = ui.interact(row, ui.scope_id().with(("menu-item", is_sub, i)), if it.enabled { egui::Sense::click() } else { egui::Sense::hover() });
            let over = pointer.is_some_and(|q| row.contains(q));
            if over && it.enabled { hit.hovered = Some(i); }
            if resp.clicked() && it.enabled { hit.clicked = Some(i); }
            let active = it.enabled && (focus == Some(i) || over || (!is_sub && self.sub_open == Some(i)));
            let pressed = resp.is_pointer_button_down_on();
            if active {
                let fill = if it.danger { DANGER.gamma_multiply(if pressed { 0.35 } else { 0.22 }) } else if pressed { p.accent.gamma_multiply(0.45) } else { p.accent_bg };
                painter.rect_filled(row, 12.0, fill);
            }
            let col = if !it.enabled { theme::DISABLED } else if it.danger { DANGER } else if active { p.accent_text } else { p.text };
            let icon = match it.checked { Some(true) => "\u{E73E}", Some(false) => "", None => it.icon };
            if !icon.is_empty() { painter.text(pos2(row.left() + 20.0, row.center().y), Align2::CENTER_CENTER, icon, theme::font(16.0), col); }
            painter.text(pos2(row.left() + 42.0, row.center().y), Align2::LEFT_CENTER, &it.label, theme::font(14.0), col);
            if !it.sub.is_empty() {
                painter.text(pos2(row.right() - 12.0, row.center().y), Align2::RIGHT_CENTER, "\u{E76C}", theme::font(11.0), p.muted);
            } else if !it.shortcut.is_empty() {
                painter.text(pos2(row.right() - 12.0, row.center().y), Align2::RIGHT_CENTER, &it.shortcut, theme::font(12.0), p.muted);
            }
        }
        hit
    }
}
