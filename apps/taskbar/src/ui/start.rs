//! The Cosmos Start menu (One UI 9 look, the Control Center's glass and radii): the search pill
//! on top (typing goes straight to the bar's search), the pinned grid (6 columns, drag to
//! reorder, right-click for Unpin / Pin to taskbar / Open file location / Uninstall), "All apps"
//! A–Z with a letter jump, "Recommended" (recent apps and files), and the account + power row.

use egui::{Align2, Color32, FontId, Id, Rect, RichText, Sense, Stroke, TextureId, pos2, vec2};

use super::peek::MARGIN;
use super::pal;

/// The card's greatest height (All apps); the pinned page is only as high as what's on it.
pub const MAX_H: f32 = 700.0;
/// From the card's top to the page, and the account row.
const TOP: f32 = 82.0;
const FOOT: f32 = 68.0;

/// The window for a card of this height.
pub fn size(h: f32) -> egui::Vec2 { vec2(640.0 + 2.0 * MARGIN, h + 2.0 * MARGIN) }

const COLS: usize = 6;
const CELL_H: f32 = 92.0;

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Page { #[default] Pinned, All }

#[derive(Default)]
pub struct State {
    pub page: Page,
    /// The height the card should have.
    pub want_h: f32,
    /// The letter grid of "All apps" is open.
    pub letters: bool,
    /// Scroll "All apps" to this letter on the next frame.
    pub jump: Option<char>,
    /// Pinned item being dragged.
    drag: Option<usize>,
}

pub struct Item<'a> { pub name: &'a str, pub id: &'a str, pub icon: Option<TextureId> }

pub struct Recommended { pub title: String, pub sub: String, pub target: String, pub icon: Option<TextureId>, pub glyph: &'static str, pub app: bool }

pub struct View<'a> {
    pub pins: Vec<Item<'a>>,
    /// All apps, sorted by name.
    pub apps: Vec<Item<'a>>,
    pub loading: bool,
    /// The card's height now (it stands on the window's lower edge).
    pub h: f32,
    pub recommended: Option<&'a [Recommended]>,
    pub account: &'a str,
    pub account_pic: Option<TextureId>,
}

pub enum Act {
    /// Typed text (or a click on the pill): continue in the bar's search.
    Search(String),
    Launch(String, String),
    /// Right-click on a pinned app (index) / an app in All apps (id, name).
    PinMenu(usize),
    AppMenu(String, String),
    Move(usize, usize),
    Open(String),
    RecentMenu(String),
    Account,
    Power,
    Close,
}

/// First letter for the A–Z index ("#" for digits and symbols).
pub fn letter(name: &str) -> char {
    let c = crate::launcher::fold(name).chars().next().unwrap_or('#').to_ascii_uppercase();
    if c.is_ascii_alphabetic() { c } else { '#' }
}

fn icon(ui: &egui::Ui, r: Rect, tex: Option<TextureId>, name: &str) {
    let p = pal();
    match tex {
        Some(t) => { ui.painter().image(t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE); }
        None => {
            ui.painter().rect_filled(r, r.width() * 0.28, p.hover);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, name.chars().next().unwrap_or('?').to_uppercase().to_string(), FontId::proportional(r.width() * 0.5), p.text);
        }
    }
}

fn header(ui: &mut egui::Ui, title: &str, button: Option<&str>) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.set_min_height(32.0);
        ui.add_space(8.0);
        ui.label(super::bold(title, 15.0));
        if let Some(b) = button {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(4.0);
                let btn = egui::Button::new(RichText::new(b).size(13.0)).fill(Color32::from_white_alpha(14)).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 30.0));
                if ui.add(btn).clicked() { clicked = true; }
            });
        }
    });
    clicked
}

pub fn draw(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    let mut card = ui.max_rect().shrink(MARGIN);
    card.min.y = card.max.y - v.h;
    super::glass(ui.painter(), card, 26.0, super::Level::Panel);
    // typing anywhere goes to the search; Esc goes back (letters → All apps → Pinned → close)
    let (typed, esc) = ui.input(|i| {
        let t: String = i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.clone()) } else { None }).collect();
        (t, i.key_pressed(egui::Key::Escape))
    });
    if !typed.trim().is_empty() { out.push(Act::Search(typed)); }
    if esc {
        if st.letters { st.letters = false; } else if st.page == Page::All { st.page = Page::Pinned; } else { out.push(Act::Close); }
    }

    // search pill
    let pill = Rect::from_min_size(card.min + vec2(24.0, 22.0), vec2(card.width() - 48.0, 44.0));
    let pr = ui.interact(pill, Id::unique("start-search"), Sense::click());
    ui.painter().rect_filled(pill, 22.0, if pr.hovered() { Color32::from_white_alpha(26) } else { Color32::from_white_alpha(16) });
    ui.painter().rect_stroke(pill, 22.0, Stroke::new(1.0, Color32::from_white_alpha(22)), egui::StrokeKind::Inside);
    ui.painter().text(pos2(pill.left() + 24.0, pill.center().y), Align2::CENTER_CENTER, super::ic::SEARCH, FontId::proportional(15.0), p.muted);
    ui.painter().text(pos2(pill.left() + 46.0, pill.center().y), Align2::LEFT_CENTER, "Search for apps, settings and files", FontId::proportional(14.0), p.muted);
    if pr.clicked() { out.push(Act::Search(String::new())); }

    // bottom row: account and power
    let foot = Rect::from_min_max(pos2(card.left(), card.bottom() - FOOT), card.max);
    ui.painter().hline((card.left() + 1.0)..=(card.right() - 1.0), foot.top(), Stroke::new(1.0, Color32::from_white_alpha(18)));
    let acc = Rect::from_min_size(pos2(foot.left() + 20.0, foot.center().y - 22.0), vec2(260.0, 44.0));
    let ar = ui.interact(acc, Id::unique("start-account"), Sense::click());
    if ar.hovered() { ui.painter().rect_filled(acc, 22.0, Color32::from_white_alpha(14)); }
    let ac = pos2(acc.left() + 22.0, acc.center().y);
    match v.account_pic {
        Some(t) => { ui.painter().add(egui::epaint::RectShape::filled(Rect::from_center_size(ac, vec2(32.0, 32.0)), 16.0, Color32::WHITE).with_texture(t, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))); }
        None => {
            ui.painter().circle_filled(ac, 16.0, p.accent);
            ui.painter().text(ac, Align2::CENTER_CENTER, v.account.chars().next().unwrap_or('?').to_uppercase().to_string(), FontId::proportional(14.0), Color32::WHITE);
        }
    }
    let an = super::line_trunc(ui.ctx(), v.account, FontId::proportional(14.0), p.text, acc.width() - 60.0);
    ui.painter().galley(pos2(ac.x + 26.0, ac.y - an.size().y / 2.0), an, p.text);
    if ar.on_hover_text("Account settings").clicked() { out.push(Act::Account); }
    let pw = Rect::from_center_size(pos2(foot.right() - 44.0, foot.center().y), vec2(44.0, 44.0));
    let pwr = ui.interact(pw, Id::unique("start-power"), Sense::click());
    if pwr.hovered() { ui.painter().circle_filled(pw.center(), 22.0, Color32::from_white_alpha(18)); }
    ui.painter().text(pw.center(), Align2::CENTER_CENTER, super::ic::POWER, FontId::proportional(16.0), p.text);
    if pwr.on_hover_text("Power").clicked() { out.push(Act::Power); }

    // (laid out for the greatest height, so that the result doesn't depend on the card's)
    let body = Rect::from_min_size(pos2(card.left() + 16.0, card.top() + TOP), vec2(card.width() - 32.0, MAX_H - TOP - FOOT - 8.0));
    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(body));
    // while the card grows or shrinks nothing hangs over the account row
    b.set_clip_rect(Rect::from_min_max(card.min, pos2(card.right(), foot.top())).intersect(ui.clip_rect()));
    match st.page {
        Page::Pinned => { pinned(&mut b, st, v, out); st.want_h = (TOP + b.min_rect().height() + 12.0 + FOOT).min(MAX_H).ceil(); }
        Page::All => { all_apps(&mut b, st, v, out); st.want_h = MAX_H; }
    }
}

fn pinned(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    if header(ui, "Pinned", Some("All apps  \u{E76C}")) { st.page = Page::All; }
    ui.add_space(4.0);
    // the grid: at most 3 rows visible, more scroll
    let rows = v.pins.len().div_ceil(COLS).max(1);
    let has_rec = v.recommended.is_some_and(|r| !r.is_empty());
    let grid_h = (rows.min(if has_rec { 3 } else { 5 }) as f32) * CELL_H;
    egui::ScrollArea::vertical().id_salt("start-pins").max_height(grid_h).auto_shrink([false, true]).show(ui, |ui| {
        let cw = (ui.available_width() / COLS as f32).floor();
        let (grid, _) = ui.allocate_exact_size(vec2(cw * COLS as f32, rows as f32 * CELL_H), Sense::hover());
        let cell = |i: usize| Rect::from_min_size(pos2(grid.left() + (i % COLS) as f32 * cw, grid.top() + (i / COLS) as f32 * CELL_H), vec2(cw, CELL_H)).shrink(3.0);
        if v.pins.is_empty() {
            ui.painter().text(grid.center(), Align2::CENTER_CENTER, if v.loading { "Loading apps…" } else { "Right-click an app in All apps to pin it here" }, FontId::proportional(13.0), p.muted);
        }
        if st.drag.is_some() && !ui.input(|i| i.pointer.any_down() || i.pointer.any_released()) { st.drag = None; }
        for (i, it) in v.pins.iter().enumerate() {
            let r = cell(i);
            let resp = ui.interact(r, Id::unique(("start-pin", i)), Sense::click_and_drag());
            if resp.drag_started() { st.drag = Some(i); }
            let dragging = st.drag == Some(i);
            if dragging && let Some(q) = ui.ctx().pointer_interact_pos() {
                // live reorder: the pointer entered another cell
                if let Some(j) = (0..v.pins.len()).find(|&j| j != i && cell(j).contains(q)) { out.push(Act::Move(i, j)); st.drag = Some(j); }
            }
            if resp.drag_stopped() { st.drag = None; }
            if resp.hovered() || dragging { ui.painter().rect_filled(r, 16.0, Color32::from_white_alpha(if dragging { 26 } else { 14 })); }
            let k = if resp.is_pointer_button_down_on() && !dragging { 0.9 } else if dragging { 1.08 } else { 1.0 };
            icon(ui, Rect::from_center_size(pos2(r.center().x, r.top() + 30.0), vec2(40.0, 40.0) * k), it.icon, it.name);
            let g = super::line_trunc(ui.ctx(), it.name, FontId::proportional(12.0), p.text, r.width() - 8.0);
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, r.top() + 60.0), g, p.text);
            if resp.clicked() { out.push(Act::Launch(it.id.to_string(), it.name.to_string())); }
            if resp.secondary_clicked() { out.push(Act::PinMenu(i)); }
        }
    });
    if let Some(rec) = v.recommended.filter(|r| !r.is_empty()) {
        ui.add_space(10.0);
        header(ui, "Recommended", None);
        let cw = (ui.available_width() / 2.0).floor();
        let (area, _) = ui.allocate_exact_size(vec2(cw * 2.0, rec.len().div_ceil(2) as f32 * 58.0), Sense::hover());
        for (i, r) in rec.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(area.left() + (i % 2) as f32 * cw, area.top() + (i / 2) as f32 * 58.0), vec2(cw, 58.0)).shrink(3.0);
            let resp = ui.interact(cell, Id::unique(("start-rec", i)), Sense::click());
            if resp.hovered() { ui.painter().rect_filled(cell, 14.0, Color32::from_white_alpha(14)); }
            let ir = Rect::from_center_size(pos2(cell.left() + 26.0, cell.center().y), vec2(30.0, 30.0));
            match r.icon { Some(_) => icon(ui, ir, r.icon, &r.title), None => { ui.painter().text(ir.center(), Align2::CENTER_CENTER, r.glyph, FontId::proportional(20.0), p.text); } }
            let w = cell.right() - (cell.left() + 50.0) - 8.0;
            let t = super::line_trunc(ui.ctx(), &r.title, FontId::proportional(13.5), p.text, w);
            ui.painter().galley(pos2(cell.left() + 50.0, cell.center().y - 18.0), t, p.text);
            let s = super::line_trunc(ui.ctx(), &r.sub, FontId::proportional(12.0), p.muted, w);
            ui.painter().galley(pos2(cell.left() + 50.0, cell.center().y + 2.0), s, p.muted);
            if resp.clicked() { out.push(if r.app { Act::Launch(r.target.clone(), r.title.clone()) } else { Act::Open(r.target.clone()) }); }
            if resp.secondary_clicked() && !r.app { out.push(Act::RecentMenu(r.target.clone())); }
        }
    }
}

fn all_apps(ui: &mut egui::Ui, st: &mut State, v: &View, out: &mut Vec<Act>) {
    let p = pal();
    if header(ui, "All apps", Some("\u{E76B}  Back")) { st.page = Page::Pinned; st.letters = false; }
    ui.add_space(4.0);
    if st.letters {
        // the letter grid: letters that have apps are bright, the rest dim
        let present: Vec<char> = { let mut l: Vec<char> = v.apps.iter().map(|a| letter(a.name)).collect(); l.dedup(); l };
        let all: Vec<char> = std::iter::once('#').chain('A'..='Z').collect();
        let cols = 7;
        let cw = (ui.available_width() / cols as f32).floor();
        let (area, _) = ui.allocate_exact_size(vec2(cw * cols as f32, all.len().div_ceil(cols) as f32 * 64.0), Sense::hover());
        for (i, c) in all.iter().enumerate() {
            let r = Rect::from_min_size(pos2(area.left() + (i % cols) as f32 * cw, area.top() + (i / cols) as f32 * 64.0), vec2(cw, 64.0)).shrink(4.0);
            let on = present.contains(c);
            let resp = ui.interact(r, Id::unique(("start-letter", *c)), if on { Sense::click() } else { Sense::hover() });
            if resp.hovered() && on { ui.painter().rect_filled(r, 16.0, Color32::from_white_alpha(18)); }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, c.to_string(), FontId::new(20.0, egui::FontFamily::Name("bold".into())), if on { p.text } else { super::tok::DISABLED });
            if resp.clicked() { st.jump = Some(*c); st.letters = false; }
        }
        return;
    }
    egui::ScrollArea::vertical().id_salt("start-all").auto_shrink([false, false]).show(ui, |ui| {
        if v.apps.is_empty() { ui.label(RichText::new(if v.loading { "Loading apps…" } else { "No apps found" }).color(p.muted)); }
        let mut last = None;
        for a in &v.apps {
            let l = letter(a.name);
            if last != Some(l) {
                last = Some(l);
                // the letter header opens the letter grid
                let (r, resp) = ui.allocate_exact_size(vec2(44.0, 36.0), Sense::click());
                if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(18)); }
                ui.painter().text(r.center(), Align2::CENTER_CENTER, l.to_string(), FontId::new(15.0, egui::FontFamily::Name("bold".into())), p.accent_text);
                if resp.on_hover_text("Jump to a letter").clicked() { st.letters = true; }
                if st.jump == Some(l) { ui.scroll_to_rect(r, Some(egui::Align::TOP)); st.jump = None; }
            }
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
            if resp.hovered() { ui.painter().rect_filled(r, 12.0, Color32::from_white_alpha(14)); }
            icon(ui, Rect::from_center_size(pos2(r.left() + 26.0, r.center().y), vec2(28.0, 28.0)), a.icon, a.name);
            let g = super::line_trunc(ui.ctx(), a.name, FontId::proportional(14.0), p.text, r.width() - 70.0);
            ui.painter().galley(pos2(r.left() + 54.0, r.center().y - g.size().y / 2.0), g, p.text);
            if resp.clicked() { out.push(Act::Launch(a.id.to_string(), a.name.to_string())); }
            if resp.secondary_clicked() { out.push(Act::AppMenu(a.id.to_string(), a.name.to_string())); }
        }
    });
}
