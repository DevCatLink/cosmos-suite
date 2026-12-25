//! The pages: scrolling and zooming, typing, pen, finger and mouse, and what is drawn over the page.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmos_notes_core::*;
use cosmos_notes_core::Stroke;
use egui::{Color32, CornerRadius, Id as Wid, Key, Modifiers, Pos2, Rect, Sense, Stroke as Line, Ui, Vec2, pos2, vec2};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Direct3D11::ID3D11ShaderResourceView;

use super::{GROUP_R, accent, bg};
use crate::app::{App, Tool};
use crate::draw::{Look, at, on_paper};
use crate::editor::{Editor, GAP, Step};
use crate::pen;

pub const BASE_TEX: u64 = 1;
const OVER_TEX: u64 = 2;

struct Target { w: u32, h: u32, bmp: ID2D1Bitmap1 }

/// Everything the drawing of the pages depends on.
#[derive(PartialEq, Clone)]
struct Key_ { doc: (u64, u64), size: (u32, u32, u32), place: [u32; 3], sel: Option<Sel>, find: (usize, usize, u64), spell: u64, look: (usize, Paper, bool) }

/// A pen line while it is drawn.
struct Live { page: u32, s: Stroke, smooth: ink::Smoother, start: [f32; 2], last: [f32; 2], at: Instant, speed: f32, still: (Instant, [f32; 2]), clean: bool }

#[derive(Default)]
enum Drag {
    #[default]
    None,
    /// The word or paragraph the selection started with.
    Text { like: usize, from: (Pos, Pos), by: u8 },
    Ink(Box<Live>),
    Erase { page: u32, last: [f32; 2], begun: bool },
    Lasso { page: u32, pts: Vec<[f32; 2]> },
    Move { page: u32, from: [f32; 2], items: Vec<Arc<Item>>, begun: bool },
    /// The corner that stays, and the one that is pulled.
    Size { page: u32, hold: [f32; 2], pull: [f32; 2], items: Vec<Arc<Item>>, begun: bool },
    Box { page: u32, from: [f32; 2], to: [f32; 2] },
    Pan(Pos2),
}

pub struct State {
    base: Option<Target>,
    over: Option<Target>,
    key: Option<Key_>,
    over_on: bool,
    drag: Drag,
    fingers: BTreeMap<u64, Pos2>,
    /// Where a single finger came down, and when.
    tap: Option<(Pos2, Instant)>,
    pinch: Option<(Pos2, f32)>,
    fling: (Vec2, Instant),
    clicks: (Instant, Pos2, u8),
    /// The place in the document in the middle of the window.
    pub middle: (u32, [f32; 2]),
    pub pages: std::ops::Range<usize>,
    pen_at: Option<Pos2>,
    active: Instant,
    /// The misspelled word the menu is about.
    word: Option<(Pos, Pos, String, Vec<String>)>,
    pub focus: bool,
}
impl Default for State {
    fn default() -> Self {
        let t = Instant::now();
        State { base: None, over: None, key: None, over_on: false, drag: Drag::None, fingers: BTreeMap::new(), tap: None, pinch: None, fling: (Vec2::ZERO, t), clicks: (t, Pos2::ZERO, 0), middle: (0, [200.0, 200.0]), pages: 0..1, pen_at: None, active: t, word: None, focus: true }
    }
}
impl State {
    pub fn busy(&self) -> bool { !matches!(self.drag, Drag::None | Drag::Pan(_)) }
}

/// Where the pages are in the window.
struct Geo { rect: Rect, k: f32, tops: Vec<f32>, wide: f32, scroll: [f32; 2], sizes: Vec<[f32; 2]> }
impl Geo {
    fn new(e: &Editor, rect: Rect) -> Geo {
        let k = e.k();
        Geo { rect, k, tops: e.tops(), wide: (e.widest() * k + GAP * 2.0).max(rect.width()), scroll: e.scroll, sizes: (0..e.layout.pages.max(1)).map(|i| e.doc.page_size(i)).collect() }
    }
    fn origin(&self, page: u32) -> Pos2 {
        let p = (page as usize).min(self.sizes.len() - 1);
        pos2(self.rect.left() + (self.wide - self.sizes[p][0] * self.k) / 2.0 - self.scroll[0], self.rect.top() + self.tops[p] - self.scroll[1])
    }
    fn screen(&self, page: u32, p: [f32; 2]) -> Pos2 { self.origin(page) + vec2(p[0], p[1]) * self.k }
    fn frame(&self, page: u32, r: [f32; 4]) -> Rect { Rect::from_min_size(self.screen(page, [r[0], r[1]]), vec2(r[2], r[3]) * self.k) }
    fn page_at(&self, y: f32) -> u32 {
        let y = y - self.rect.top() + self.scroll[1];
        self.tops[..self.sizes.len()].iter().rposition(|t| *t - GAP / 2.0 <= y).unwrap_or(0) as u32
    }
    /// A place on a certain page (also outside of it).
    fn on(&self, page: u32, p: Pos2) -> [f32; 2] { let d = (p - self.origin(page)) / self.k; [d.x, d.y] }
    fn doc(&self, p: Pos2) -> (u32, [f32; 2]) { let n = self.page_at(p.y); (n, self.on(n, p)) }
    fn max(&self) -> [f32; 2] { [(self.wide - self.rect.width()).max(0.0), (self.tops[self.sizes.len()] - self.rect.height()).max(0.0)] }
}

pub fn id() -> Wid { Wid::unique("page") }

pub fn ui(ui: &mut Ui, app: &mut App) {
    let ppp = ui.ctx().pixels_per_point();
    let r = ui.available_rect_before_wrap();
    // whole pixels, so text stays sharp
    let snap = |p: Pos2| pos2((p.x * ppp).round() / ppp, (p.y * ppp).round() / ppp);
    let rect = Rect::from_min_max(snap(r.min), snap(r.max));
    if rect.width() < 40.0 || rect.height() < 40.0 { return; }
    let resp = ui.allocate_rect(rect, Sense::click_and_drag());
    let resp = ui.interact(rect, id(), Sense::click_and_drag()) | resp;
    pen::set_area([rect.left() * ppp, rect.top() * ppp, rect.right() * ppp, rect.bottom() * ppp]);

    let Some(i) = app.tab else { return };
    app.tabs[i].fresh(&mut app.sh);
    focus(ui, app);
    view(ui, app, rect, &resp);
    if ui.memory(|m| m.has_focus(id())) { keys(ui, app); }
    app.tabs[i].fresh(&mut app.sh);
    let geo = Geo::new(&app.tabs[i], rect);
    input(ui, app, &geo, ppp);
    let Some(i) = app.tab else { return };
    app.tabs[i].fresh(&mut app.sh);
    if app.find.open { app.search(); }
    app.tabs[i].fresh(&mut app.sh);
    reveal(&mut app.tabs[i], rect);
    let geo = Geo::new(&app.tabs[i], rect);
    app.canvas.middle = geo.doc(rect.center());
    app.canvas.pages = geo.page_at(rect.top()) as usize..geo.page_at(rect.bottom()) as usize + 1;
    paint(ui, app, &geo, ppp);
    over(ui, app, &geo, &resp);
    context(app, &geo, &resp);
}

/// The page has the keyboard whenever nothing else needs it.
fn focus(ui: &mut Ui, app: &mut App) {
    let free = ui.memory(|m| m.focused().is_none()) && app.ask.is_none() && !app.settings_open && !egui::Popup::is_any_open(ui.ctx());
    if std::mem::take(&mut app.canvas.focus) || free { ui.memory_mut(|m| m.request_focus(id())); }
    ui.memory_mut(|m| m.set_focus_lock_filter(id(), egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true }));
}

// ------------------------------------------------------------------------------------------------------ view

/// Keep the point under `c` in place while zooming.
fn zoom_to(e: &mut Editor, rect: Rect, z: f32, c: Pos2) {
    let z = z.clamp(0.2, 6.0);
    let g = Geo::new(e, rect);
    let (page, p) = g.doc(c);
    e.zoom = z;
    e.fit = false;
    let g = Geo::new(e, rect);
    let d = g.screen(page, p) - c;
    e.scroll = [e.scroll[0] + d.x, e.scroll[1] + d.y];
    hold(e, rect);
}
fn hold(e: &mut Editor, rect: Rect) { let m = Geo::new(e, rect).max(); e.scroll = [e.scroll[0].clamp(0.0, m[0]), e.scroll[1].clamp(0.0, m[1])]; }

pub fn zoom_step(app: &mut App, d: i32) {
    let Some(e) = app.ed() else { return };
    if d == 0 { e.fit = true; return; }
    const S: [f32; 13] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0];
    let z = e.zoom;
    let n = if d > 0 { S.iter().find(|s| **s > z * 1.02) } else { S.iter().rev().find(|s| **s < z * 0.98) };
    let k = n.copied().unwrap_or(z) / z;
    // around the top of what is visible
    e.scroll[1] = (e.scroll[1] - GAP).max(0.0) * k + GAP.min(e.scroll[1]);
    e.zoom = n.copied().unwrap_or(z);
    e.fit = false;
}

fn view(ui: &mut Ui, app: &mut App, rect: Rect, resp: &egui::Response) {
    let over = resp.contains_pointer();
    let e = app.tabs.get_mut(app.tab.unwrap()).unwrap();
    if e.fit {
        let z = ((rect.width() - GAP * 2.0) / (e.widest() * crate::editor::FULL)).clamp(0.2, 1.25);
        if (z - e.zoom).abs() > 1e-4 { let k = z / e.zoom; e.scroll[1] *= k; e.zoom = z; }
    }
    if over {
        let (z, d, c) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()));
        if z != 1.0 && let Some(c) = c { let to = e.zoom * z; zoom_to(e, rect, to, c); }
        else if d != Vec2::ZERO { e.scroll = [e.scroll[0] - d.x, e.scroll[1] - d.y]; }
    }
    // a page that was pushed with the finger rolls on
    let (v, t) = app.canvas.fling;
    if v.length() > 20.0 && app.canvas.fingers.is_empty() {
        let dt = t.elapsed().as_secs_f32().min(0.05);
        let e = &mut app.tabs[app.tab.unwrap()];
        e.scroll = [e.scroll[0] - v.x * dt, e.scroll[1] - v.y * dt];
        app.canvas.fling = (v * (-3.2 * dt).exp(), Instant::now());
        ui.ctx().request_repaint();
    }
    hold(&mut app.tabs[app.tab.unwrap()], rect);
}

fn reveal(e: &mut Editor, rect: Rect) {
    if std::mem::take(&mut e.reveal) {
        let g = Geo::new(e, rect);
        let (page, x, y, h) = e.layout.caret(e.sel.to);
        let (a, b) = (g.screen(page, [x, y]), g.screen(page, [x, y + h]));
        let (m, side) = (rect.height().min(200.0) * 0.18, 24.0);
        if a.y < rect.top() + m { e.scroll[1] += a.y - rect.top() - m; } else if b.y > rect.bottom() - m { e.scroll[1] += b.y - rect.bottom() + m; }
        if a.x < rect.left() + side { e.scroll[0] += a.x - rect.left() - side; } else if a.x > rect.right() - side { e.scroll[0] += a.x - rect.right() + side; }
    }
    hold(e, rect);
}

// ------------------------------------------------------------------------------------------------------ keyboard

fn keys(ui: &mut Ui, app: &mut App) {
    let events = ui.input(|i| i.events.clone());
    for ev in events {
        match ev {
            egui::Event::Text(t) => { if !t.is_empty() && !t.chars().all(char::is_control) { typed(app, &t); } }
            egui::Event::Ime(egui::ImeEvent::Commit(t)) => typed(app, &t),
            egui::Event::Key { key, pressed: true, modifiers, .. } => key_down(ui, app, key, modifiers),
            _ => continue,
        }
        app.canvas.active = Instant::now();
        if let Some(i) = app.tab { app.tabs[i].fresh(&mut app.sh); }
    }
}

fn typed(app: &mut App, t: &str) {
    if let Some(e) = app.ed() { if e.picked.is_empty() { e.type_text(t); } }
    if app.tool != Tool::Text && app.ed().is_some_and(|e| e.picked.is_empty()) { app.tool = Tool::Text; }
}

fn key_down(ui: &Ui, app: &mut App, key: Key, m: Modifiers) {
    let (ctrl, shift, alt) = (m.ctrl || m.command, m.shift, m.alt);
    let page = ui.max_rect().height();
    let Some(i) = app.tab else { return };
    let e = &mut app.tabs[i];
    let extend = shift;
    if ctrl {
        match key {
            Key::C | Key::Insert => return app.copy(false),
            Key::X if !shift => return app.copy(true),
            Key::V => return app.paste(shift),
            Key::A if !shift => { if app.tool == Tool::Lasso { let p = app.canvas.pages.start as u32; e.picked = e.doc.items.iter().filter(|i| i.page == p).map(|i| i.id).collect(); } else { e.select_all(); } return; }
            Key::Z => return e.undo(shift),
            Key::Y => return e.undo(true),
            Key::D if !e.picked.is_empty() => return e.duplicate(),
            Key::Enter => { e.enter(); let p = e.sel.to.para; if e.doc.paras[p].place == Place::Body { e.doc.para(p).break_before = true; e.touched(); } return; }
            Key::K => { app.ask = Some(crate::app::Ask::Link(link_at(e).unwrap_or_default())); return; }
            Key::Num0 | Key::Num1 | Key::Num2 | Key::Num3 if alt => { let s = match key { Key::Num0 => Style::Normal, Key::Num1 => Style::H1, Key::Num2 => Style::H2, _ => Style::H3 }; return super::toolbar::set_style(e, s); }
            _ => if !alt && super::toolbar::shortcut(e, key, shift) { return; },
        }
    }
    if !e.picked.is_empty() {
        let mut nudge = |x: f32, y: f32| { let d = if shift { 10.0 } else { 1.0 }; e.before(Step::Setting(91)); for id in e.picked.clone() { if let Some(i) = e.doc.item_mut(id) { ink::transform(i, 1.0, [x * d, y * d]); i.anchor = None; } } e.touched(); };
        match key {
            Key::Delete | Key::Backspace => return e.delete_picked(),
            Key::Escape => return e.picked.clear(),
            Key::ArrowLeft => return nudge(-1.0, 0.0), Key::ArrowRight => return nudge(1.0, 0.0),
            Key::ArrowUp => return nudge(0.0, -1.0), Key::ArrowDown => return nudge(0.0, 1.0),
            _ => {}
        }
    }
    let p = e.sel.to;
    // an arrow without Shift first closes a selection at that end
    let closing = !extend && !e.sel.empty();
    let mut column = None;
    match key {
        Key::Escape => { if e.sel.empty() { app.tool = Tool::Text; app.find.open = false; } else { e.sel = Sel::at(p); } }
        Key::Insert if shift => app.paste(false),
        Key::Backspace => e.erase(false, ctrl),
        Key::Delete if shift => app.copy(true),
        Key::Delete => e.erase(true, ctrl),
        Key::Enter if shift => e.type_text("\u{2028}"),
        Key::Enter => e.enter(),
        Key::Tab if !ctrl => {
            if e.in_table().is_some() { if let Some(q) = { e.before(Step::Once); let q = e.doc.next_cell(p, shift); e.touched(); q } { e.fresh(&mut app.sh); e.go(q, false); } }
            else if e.para().list.is_some() || !e.sel.empty() || shift { super::toolbar::indent(e, !shift); }
            else { e.type_text("\t"); }
        }
        Key::ArrowLeft => { let q = if closing { e.sel.range().0 } else if ctrl { e.doc.prev_word(p) } else { e.doc.prev(p) }; e.go(q, extend); }
        Key::ArrowRight => { let q = if closing { e.sel.range().1 } else if ctrl { e.doc.next_word(p) } else { e.doc.next(p) }; e.go(q, extend); }
        Key::ArrowUp | Key::ArrowDown => {
            let down = key == Key::ArrowDown;
            let x = e.column.unwrap_or_else(|| e.layout.caret(p).1);
            let (a, b) = e.doc.scope_range(p.para);
            let q = e.layout.vertical(&e.doc, p, x, down).unwrap_or(if down { Pos::new(b, e.doc.paras[b].text.len()) } else { Pos::new(a, 0) });
            e.go(q, extend);
            column = Some(x);
        }
        Key::PageUp | Key::PageDown => {
            let x = e.column.unwrap_or_else(|| e.layout.caret(p).1);
            let mut left = page * 0.85 / e.k();
            let mut q = p;
            while left > 0.0 { let Some(n) = e.layout.vertical(&e.doc, q, x, key == Key::PageDown) else { break }; left -= e.layout.caret(n).3.max(4.0); q = n; }
            e.go(q, extend);
            column = Some(x);
        }
        Key::Home | Key::End => {
            let (a, b) = e.doc.scope_range(p.para);
            let l = &e.layout.paras[p.para].shaped;
            let line = l.caret(p.off).0;
            let q = match (key == Key::Home, ctrl) { (true, true) => Pos::new(a, 0), (false, true) => Pos::new(b, e.doc.paras[b].text.len()), (true, false) => Pos::new(p.para, l.lines[line].start), (false, false) => Pos::new(p.para, l.line_end(line)) };
            e.go(q, extend);
        }
        _ => return,
    }
    if let Some(e) = app.ed() { e.column = column; }
}

pub fn link_at(e: &Editor) -> Option<String> { let p = e.sel.range().1; e.doc.paras.get(p.para)?.fmt_at(p.off).link.as_ref().map(|l| l.to_string()) }

// ------------------------------------------------------------------------------------------------------ pointer

#[derive(Clone, Copy, PartialEq)]
enum By { Mouse, Finger, Pen }

fn input(ui: &mut Ui, app: &mut App, g: &Geo, ppp: f32) {
    let free = |p: Pos2| g.rect.contains(p) && ui.ctx().layer_id_at(p).is_none_or(|l| l == ui.layer_id());
    let m = ui.input(|i| i.modifiers);
    // ---- pen
    let mut pen_busy = false;
    for ev in pen::take() {
        let p = pos2(ev.x / ppp, ev.y / ppp);
        let press = ev.pressure.max(0.02);
        match ev.what {
            pen::What::Down => { if free(p) { grab(ui); down(app, g, p, press, By::Pen, ev.eraser, ev.button, m); } }
            pen::What::Move => moved(app, g, p, press, By::Pen, m),
            pen::What::Up => up(app, g, p),
            pen::What::Cancel => cancel(app),
            pen::What::Hover | pen::What::Leave => {}
        }
        pen_busy |= matches!(ev.what, pen::What::Down | pen::What::Move | pen::What::Up);
        app.canvas.pen_at = (ev.what != pen::What::Leave).then_some(p);
    }
    let events = ui.input(|i| i.events.clone());
    // ---- fingers; the mouse events egui makes of them are left out
    let touch = !app.canvas.fingers.is_empty() || events.iter().any(|e| matches!(e, egui::Event::Touch { .. }));
    for ev in &events {
        match ev {
            egui::Event::Touch { id, phase, pos, .. } => finger(ui, app, g, id.0, *phase, *pos, pen_busy, free(*pos), m),
            egui::Event::PointerMoved(p) if !touch => { app.canvas.pen_at = None; moved(app, g, *p, 0.5, By::Mouse, m); }
            egui::Event::PointerButton { pos, button, pressed, modifiers } if !touch => {
                app.canvas.pen_at = None;
                match (button, pressed) {
                    (egui::PointerButton::Primary, true) if free(*pos) => { grab(ui); down(app, g, *pos, 0.5, By::Mouse, false, false, *modifiers); }
                    (egui::PointerButton::Primary, false) => up(app, g, *pos),
                    (egui::PointerButton::Middle, true) if free(*pos) => app.canvas.drag = Drag::Pan(*pos),
                    (egui::PointerButton::Middle, false) => if matches!(app.canvas.drag, Drag::Pan(_)) { app.canvas.drag = Drag::None; },
                    (egui::PointerButton::Secondary, true) if free(*pos) => { grab(ui); right(app, g, *pos); }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    // ---- things that go on while nothing moves
    let hold_after = Duration::from_millis(550);
    let shapes = app.set.shapes;
    if let Drag::Ink(l) = &mut app.canvas.drag && shapes && !l.clean && l.s.pts.len() > 6 {
        let t = l.still.0.elapsed();
        if t >= hold_after { l.clean = true; if let Some((_, s)) = shape::recognise(&l.s) { l.s = s; } } else { ui.ctx().request_repaint_after(hold_after - t); }
    }
    if let (Drag::Text { .. }, Some(p)) = (&app.canvas.drag, ui.input(|i| i.pointer.latest_pos())) && !g.rect.shrink(8.0).contains(p) {
        let d = if p.y < g.rect.top() + 8.0 { p.y - g.rect.top() - 8.0 } else if p.y > g.rect.bottom() - 8.0 { p.y - g.rect.bottom() + 8.0 } else { 0.0 };
        if d != 0.0 { if let Some(e) = app.ed() { e.scroll[1] += d.clamp(-40.0, 40.0) * 0.4; hold(e, g.rect); } moved(app, g, p, 0.5, By::Mouse, m); ui.ctx().request_repaint(); }
    }
}

/// The page takes the keyboard back from a text field.
fn grab(ui: &Ui) { ui.memory_mut(|m| m.request_focus(id())); }

fn finger(ui: &Ui, app: &mut App, g: &Geo, id: u64, phase: egui::TouchPhase, p: Pos2, pen_busy: bool, free: bool, m: Modifiers) {
    let draws = matches!(app.tool, Tool::Pen | Tool::Eraser | Tool::Lasso | Tool::Box) && app.set.finger;
    let c = &mut app.canvas;
    match phase {
        egui::TouchPhase::Start => {
            // the palm rests on the screen while the pen writes
            if !free || pen_busy || matches!(c.drag, Drag::Ink(_)) && c.fingers.is_empty() { return; }
            grab(ui);
            c.fling.0 = Vec2::ZERO;
            c.fingers.insert(id, p);
            if c.fingers.len() == 1 { c.tap = Some((p, Instant::now())); if draws { down(app, g, p, 0.5, By::Finger, false, false, m); } }
            else { c.tap = None; c.pinch = None; cancel(app); }
        }
        egui::TouchPhase::Move => {
            let Some(old) = c.fingers.insert(id, p) else { c.fingers.remove(&id); return };
            if c.fingers.len() >= 2 {
                let v: Vec<Pos2> = c.fingers.values().take(2).copied().collect();
                let (mid, far) = (v[0] + (v[1] - v[0]) / 2.0, (v[1] - v[0]).length().max(20.0));
                let was = c.pinch.replace((mid, far));
                if let (Some((m0, f0)), Some(e)) = (was, app.ed()) {
                    e.scroll = [e.scroll[0] - (mid.x - m0.x), e.scroll[1] - (mid.y - m0.y)];
                    if (far / f0 - 1.0).abs() > 1e-3 { let z = e.zoom * far / f0; zoom_to(e, g.rect, z, mid); } else { hold(e, g.rect); }
                }
                return;
            }
            if c.tap.is_some_and(|t| (t.0 - p).length() > 8.0) { c.tap = None; }
            if !matches!(c.drag, Drag::None) { moved(app, g, p, 0.5, By::Finger, m); return; }
            if c.tap.is_none() {
                let d = p - old;
                let dt = ui.input(|i| i.stable_dt).clamp(0.004, 0.05);
                c.fling = (c.fling.0 * 0.6 + d / dt * 0.4, Instant::now());
                if let Some(e) = app.ed() { e.scroll = [e.scroll[0] - d.x, e.scroll[1] - d.y]; hold(e, g.rect); }
            }
        }
        egui::TouchPhase::End | egui::TouchPhase::Cancel => {
            if c.fingers.remove(&id).is_none() { return; }
            c.pinch = None;
            if c.fling.1.elapsed() > Duration::from_millis(60) { c.fling.0 = Vec2::ZERO; }
            c.fling.1 = Instant::now();
            let tap = c.tap.take();
            if phase == egui::TouchPhase::Cancel { cancel(app); return; }
            if !matches!(c.drag, Drag::None) { up(app, g, p); return; }
            // a tap places the caret, holding selects the word
            if let Some((q, t)) = tap { if app.tool != Tool::Hand && !draws {
                let tool = std::mem::replace(&mut app.tool, Tool::Text);
                down(app, g, q, 0.5, By::Finger, false, false, m);
                if t.elapsed() > Duration::from_millis(500) { if let Some(e) = app.ed() { let (a, b) = e.doc.word_at(e.sel.to); e.sel = Sel { from: a, to: b }; } }
                up(app, g, q);
                if tool != Tool::Pen { app.tool = tool; }
            } }
        }
    }
}

/// Half the size of what can be grabbed, on the screen.
const GRIP: f32 = 11.0;

/// Corners of the frame around what is picked; a lone text box is pulled at its sides.
fn grips(e: &Editor) -> Vec<(u32, [f32; 2], [f32; 2])> {
    let Some((page, b)) = e.frame() else { return Vec::new() };
    if let [one] = e.picked[..] && matches!(e.doc.item(one).map(|i| &i.kind), Some(Kind::Text { .. })) {
        let y = (b[1] + b[3]) / 2.0;
        return vec![(page, [b[0], y], [b[2], y]), (page, [b[2], y], [b[0], y])];
    }
    vec![(page, [b[0], b[1]], [b[2], b[3]]), (page, [b[2], b[1]], [b[0], b[3]]), (page, [b[0], b[3]], [b[2], b[1]]), (page, [b[2], b[3]], [b[0], b[1]])]
}

fn down(app: &mut App, g: &Geo, p: Pos2, pressure: f32, by: By, eraser: bool, button: bool, m: Modifiers) {
    let (page, q) = g.doc(p);
    app.canvas.active = Instant::now();
    // several clicks at one place select more
    let c = app.canvas.clicks;
    app.canvas.clicks = (Instant::now(), p, if c.0.elapsed() < Duration::from_millis(450) && (c.1 - p).length() < 6.0 { c.2 % 3 + 1 } else { 1 });
    let clicks = app.canvas.clicks.2;
    // the pen draws also while the keyboard is in use
    let mut tool = app.tool;
    if by == By::Pen { if tool == Tool::Text { app.tool = Tool::Pen; tool = Tool::Pen; } if eraser { tool = Tool::Eraser; } else if button { tool = Tool::Lasso; } }
    let e = &mut app.tabs[app.tab.unwrap()];
    let reach = if by == By::Finger { GRIP * 1.8 } else { GRIP };
    if tool != Tool::Eraser && !e.picked.is_empty() {
        if let Some((pg, pull, hold)) = grips(e).into_iter().find(|h| (g.screen(h.0, h.1) - p).length() < reach) {
            app.canvas.drag = Drag::Size { page: pg, hold, pull, items: e.doc.items.iter().filter(|i| e.picked.contains(&i.id)).cloned().collect(), begun: false };
            return;
        }
        if let Some((pg, b)) = e.frame() {
            let single_text = e.picked.len() == 1 && matches!(e.doc.item(e.picked[0]).map(|i| &i.kind), Some(Kind::Text { .. }));
            let fr = g.frame(pg, [b[0], b[1], b[2] - b[0], b[3] - b[1]]);
            // a text box is moved at its edge; inside it is text
            let hit = if single_text && tool == Tool::Text { fr.expand(8.0).contains(p) && !fr.shrink(5.0).contains(p) } else { fr.expand(6.0).contains(p) };
            if hit { app.canvas.drag = Drag::Move { page: pg, from: g.on(pg, p), items: e.doc.items.iter().filter(|i| e.picked.contains(&i.id)).cloned().collect(), begun: false }; return; }
        }
        e.picked.clear();
    }
    match tool {
        Tool::Hand => app.canvas.drag = Drag::Pan(p),
        Tool::Pen => {
            let i = app.set.pen as usize;
            let start = if by == By::Pen { pressure } else { 0.5 };
            let mut l = Live { page, s: Stroke { pen: app.set.pen, color: app.set.colors[i], width: app.set.widths[i], pts: Vec::new(), closed: false }, smooth: Default::default(), start: q, last: q, at: Instant::now(), speed: 0.0, still: (Instant::now(), q), clean: false };
            l.smooth.add([q[0], q[1], start], 0.35, &mut l.s.pts);
            e.pause();
            app.canvas.drag = Drag::Ink(Box::new(l));
        }
        Tool::Eraser => { app.canvas.drag = Drag::Erase { page, last: q, begun: false }; erase(app, g, p); }
        Tool::Lasso => app.canvas.drag = Drag::Lasso { page, pts: vec![q] },
        Tool::Box => app.canvas.drag = Drag::Box { page, from: q, to: q },
        Tool::Text => {
            // a check box
            if let Some(i) = (0..e.doc.paras.len()).find(|i| e.layout.check_box(&e.doc, *i).is_some_and(|(pg, r)| pg == page && g.frame(pg, r).expand(if by == By::Finger { 8.0 } else { 3.0 }).contains(p))) {
                e.edit(Step::Once, |d, _| if let Some(l) = &mut d.para(i).list { l.checked = !l.checked; });
                return;
            }
            // a picture on the page, or the edge of a text box
            let hit = e.doc.items.iter().rev().find(|i| i.page == page && match i.kind {
                Kind::Image { rect: r, .. } => g.frame(page, r).contains(p),
                Kind::Text { rect: r, .. } => { let f = g.frame(page, r); f.expand(6.0).contains(p) && !f.shrink(4.0).contains(p) }
                _ => false,
            }).map(|i| i.id);
            if let Some(i) = hit {
                e.picked = vec![i];
                e.sel = Sel::at(e.sel.to);
                app.canvas.drag = Drag::Move { page, from: q, items: e.doc.items.iter().filter(|x| x.id == i).cloned().collect(), begun: false };
                return;
            }
            let at = if m.shift && clicks == 1 { e.layout.hit_scope(&e.doc, page, q[0], q[1], e.sel.from.para) } else { e.layout.hit(&e.doc, page, q[0], q[1]) };
            if (m.ctrl || m.command) && clicks == 1 && let Some(u) = e.doc.paras[at.para].fmt_at(at.off + 1).link.clone().or_else(|| e.doc.paras[at.para].fmt_at(at.off).link.clone()) { open_link(&u); return; }
            let keep = e.reveal;
            let unit = match clicks { 2 => e.doc.word_at(at), 3 => (Pos::new(at.para, 0), Pos::new(at.para, e.doc.paras[at.para].text.len())), _ => (at, at) };
            if m.shift && clicks == 1 { e.go(at, true); app.canvas.drag = Drag::Text { like: e.sel.from.para, from: (e.sel.from, e.sel.from), by: 1 }; }
            else { e.go(unit.0, false); e.sel = Sel { from: unit.0, to: unit.1 }; app.canvas.drag = Drag::Text { like: at.para, from: unit, by: clicks }; }
            e.column = None;
            e.reveal = keep;
            // inside a text box its frame shows
            if let Place::Box(b) = e.doc.paras[at.para].place { e.picked = Vec::new(); app.canvas.word = None; let _ = b; }
        }
    }
}

/// Only addresses that open a browser or mail program, never files or programs.
pub fn open_link(u: &str) {
    let u = u.trim();
    let low = u.to_lowercase();
    if ["http://", "https://", "mailto:"].iter().any(|s| low.starts_with(s)) { crate::system::open_url(u); } else if !low.contains(':') && low.contains('.') && !low.starts_with(['/', '\\', '.']) { crate::system::open_url(&format!("https://{u}")); }
}

fn moved(app: &mut App, g: &Geo, p: Pos2, pressure: f32, by: By, m: Modifiers) {
    let Some(t) = app.tab else { return };
    let e = &mut app.tabs[t];
    match &mut app.canvas.drag {
        Drag::None => return,
        Drag::Pan(last) => { let d = p - *last; *last = p; e.scroll = [e.scroll[0] - d.x, e.scroll[1] - d.y]; hold(e, g.rect); }
        Drag::Ink(l) => {
            let q = g.on(l.page, p);
            let d = [q[0] - l.last[0], q[1] - l.last[1]];
            let len = d[0].hypot(d[1]);
            if len < 1e-3 { return; }
            if (q[0] - l.still.1[0]).hypot(q[1] - l.still.1[1]) * g.k > 5.0 { l.still = (Instant::now(), q); }
            if l.clean { return; }
            if m.shift { l.s.pts = vec![[l.start[0], l.start[1], 0.5], [q[0], q[1], 0.5]]; l.last = q; return; }
            // without a pen the line gets thinner the faster it is drawn, like ink does
            let pr = if by == By::Pen { pressure } else {
                let dt = l.at.elapsed().as_secs_f32().clamp(0.002, 0.1);
                l.speed += (len / dt - l.speed) * 0.18;
                (0.72 - l.speed / 2600.0).clamp(0.26, 0.72)
            };
            (l.at, l.last) = (Instant::now(), q);
            l.smooth.add([q[0], q[1], pr], 0.35, &mut l.s.pts);
        }
        Drag::Erase { .. } => erase(app, g, p),
        Drag::Lasso { page, pts } => { let q = g.on(*page, p); if pts.last().is_none_or(|l| (l[0] - q[0]).hypot(l[1] - q[1]) * g.k > 2.0) { pts.push(q); } }
        Drag::Box { page, to, .. } => *to = g.on(*page, p),
        Drag::Text { like, from, by } => {
            let (page, q) = g.doc(p);
            let at = e.layout.hit_scope(&e.doc, page, q[0], q[1], *like);
            let (a, b) = match by { 2 => e.doc.word_at(at), 3 => (Pos::new(at.para, 0), Pos::new(at.para, e.doc.paras[at.para].text.len())), _ => (at, at) };
            e.sel = if a < from.0 { Sel { from: from.1, to: a } } else { Sel { from: from.0, to: b.max(from.1) } };
            e.typing = None;
        }
        Drag::Move { page, from, items, begun } => {
            let to = g.page_at(p.y);
            let q = g.on(to, p);
            let d = [q[0] - from[0], q[1] - from[1]];
            if !*begun { if (g.screen(*page, *from) - p).length() < 4.0 { return; } *begun = true; e.before(Step::Once); }
            for i in items { let mut n = (**i).clone(); ink::transform(&mut n, 1.0, d); n.page = (i.page as i64 + to as i64 - *page as i64).max(0) as u32; n.anchor = None; let id = n.id; if let Some(x) = e.doc.item_mut(id) { *x = n; } }
            e.touched();
        }
        Drag::Size { page, hold: h, pull, items, begun } => {
            let q = g.on(*page, p);
            if !*begun { if (g.screen(*page, *pull) - p).length() < 3.0 { return; } *begun = true; e.before(Step::Once); }
            let (was, now) = ([pull[0] - h[0], pull[1] - h[1]], [q[0] - h[0], q[1] - h[1]]);
            if let [i] = &items[..] && let Kind::Text { rect, fill } = i.kind {
                let w = (now[0] * was[0].signum()).max(30.0);
                if let Some(x) = e.doc.item_mut(i.id) { x.kind = Kind::Text { rect: [if was[0] > 0.0 { h[0] } else { h[0] - w }, rect[1], w, rect[3]], fill }; }
            } else {
                let k = ((was[0] * now[0] + was[1] * now[1]) / (was[0] * was[0] + was[1] * was[1]).max(1.0)).clamp(0.05, 20.0);
                for i in items { let mut n = (**i).clone(); ink::transform(&mut n, k, [h[0] * (1.0 - k), h[1] * (1.0 - k)]); n.anchor = None; let id = n.id; if let Some(x) = e.doc.item_mut(id) { *x = n; } }
            }
            e.touched();
        }
    }
}

fn erase(app: &mut App, g: &Geo, p: Pos2) {
    let (r, whole) = (app.set.eraser / 2.0, app.set.whole);
    let e = &mut app.tabs[app.tab.unwrap()];
    let Drag::Erase { page, last, begun } = &mut app.canvas.drag else { return };
    // the eraser may go on to the next page
    let now = g.page_at(p.y);
    let b = g.on(now, p);
    let a = if now == *page { *last } else { b };
    (*page, *last) = (now, b);
    let hit: Vec<usize> = e.doc.items.iter().enumerate().filter(|(_, i)| i.page == now && matches!(&i.kind, Kind::Stroke(s) if ink::touches(s, a, b, r))).map(|(i, _)| i).collect();
    if hit.is_empty() { return; }
    if !*begun { *begun = true; e.before(Step::Once); }
    for i in hit.into_iter().rev() {
        let old = e.doc.items[i].clone();
        let Kind::Stroke(s) = &old.kind else { continue };
        let rest = if whole { Vec::new() } else { ink::erase(s, a, b, r).unwrap_or_default() };
        let new: Vec<Arc<Item>> = rest.into_iter().map(|s| Arc::new(Item { id: e.doc.id(), page: old.page, anchor: old.anchor, kind: Kind::Stroke(s) })).collect();
        e.doc.items.splice(i..=i, new);
    }
    e.touched();
}

fn up(app: &mut App, g: &Geo, p: Pos2) {
    let Some(t) = app.tab else { return };
    let e = &mut app.tabs[t];
    match std::mem::take(&mut app.canvas.drag) {
        Drag::Ink(mut l) => {
            if !l.clean && l.s.pts.len() > 1 { l.smooth.end(&mut l.s.pts); }
            if l.s.pts.is_empty() { return; }
            e.before(Step::Once);
            e.add(l.page, Kind::Stroke(l.s));
            e.touched();
        }
        Drag::Lasso { page, pts } => {
            let far = pts.iter().map(|q| (q[0] - pts[0][0]).hypot(q[1] - pts[0][1])).fold(0.0, f32::max) * g.k;
            e.picked = if far < 6.0 {
                // a tap takes what is there
                let (q, r) = (pts[0], 5.0 / g.k);
                e.doc.items.iter().rev().find(|i| i.page == page && match &i.kind { Kind::Stroke(s) => ink::touches(s, q, q, r), _ => { let b = ink::item_bounds(i); q[0] >= b[0] && q[0] <= b[2] && q[1] >= b[1] && q[1] <= b[3] } }).map(|i| vec![i.id]).unwrap_or_default()
            } else { e.doc.items.iter().filter(|i| i.page == page && ink::lassoed(i, &pts)).map(|i| i.id).collect() };
            if !e.picked.is_empty() { app.tool = Tool::Lasso; }
        }
        Drag::Box { page, from, .. } => {
            let to = g.on(page, p);
            let (x, y) = (from[0].min(to[0]), from[1].min(to[1]));
            let wide = (from[0] - to[0]).abs();
            let w = if wide * g.k < 12.0 { 200.0 } else { wide.max(40.0) };
            let pw = g.sizes[(page as usize).min(g.sizes.len() - 1)][0];
            e.before(Step::Once);
            let id = e.add(page, Kind::Text { rect: [x.min(pw - 44.0).max(4.0), y.max(4.0), w.min(pw - x.max(4.0) - 4.0).max(40.0), 24.0], fill: None });
            e.doc.normalize();
            e.touched();
            if let Some(i) = e.doc.paras.iter().position(|q| q.place == Place::Box(id)) { e.sel = Sel::at(Pos::new(i, 0)); }
            app.tool = Tool::Text;
        }
        Drag::Move { items, begun: true, .. } => {
            for i in &items {
                let Some((page, b)) = e.doc.item(i.id).map(|x| (x.page, ink::item_bounds(x))) else { continue };
                let a = e.anchor(page, b[1]);
                // an item stays reachable: at least a bit of it is on the page
                let [w, h] = e.doc.page_size(page as usize);
                let d = [(12.0 - b[2]).max(0.0) + (w - 12.0 - b[0]).min(0.0), (12.0 - b[3]).max(0.0) + (h - 12.0 - b[1]).min(0.0)];
                if let Some(x) = e.doc.item_mut(i.id) { ink::transform(x, 1.0, d); x.anchor = a; }
            }
            e.touched();
        }
        Drag::Size { items, begun: true, .. } => {
            for i in &items { if let Some((page, b)) = e.doc.item(i.id).map(|x| (x.page, ink::item_bounds(x))) { let a = e.anchor(page, b[1]); if let Some(x) = e.doc.item_mut(i.id) { x.anchor = a; } } }
            e.touched();
        }
        _ => {}
    }
}

fn cancel(app: &mut App) {
    match std::mem::take(&mut app.canvas.drag) {
        Drag::Erase { begun: true, .. } | Drag::Move { begun: true, .. } | Drag::Size { begun: true, .. } => if let Some(e) = app.ed() { e.undo(false); },
        _ => {}
    }
}

/// Right click: the caret goes there, unless it's in the selection; the word is looked up.
fn right(app: &mut App, g: &Geo, p: Pos2) {
    let (page, q) = g.doc(p);
    app.canvas.word = None;
    let e = &mut app.tabs[app.tab.unwrap()];
    if !e.picked.is_empty() { return; }
    if let Some(i) = e.doc.items.iter().rev().find(|i| i.page == page && matches!(i.kind, Kind::Image { rect: r, .. } if g.frame(page, r).contains(p))) { e.picked = vec![i.id]; return; }
    let at = e.layout.hit(&e.doc, page, q[0], q[1]);
    let (a, b) = e.sel.range();
    if e.sel.empty() || at < a || at > b { e.go(at, false); e.reveal = false; }
    let para = e.doc.paras[at.para].clone();
    if app.set.spelling && let Some(r) = app.spell.wrong(&para).iter().find(|r| r.start <= at.off && at.off <= r.end).cloned() {
        let w = para.text[r.clone()].to_string();
        let s = app.spell.suggest(&w);
        app.canvas.word = Some((Pos::new(at.para, r.start), Pos::new(at.para, r.end), w, s));
    }
}

fn context(app: &mut App, _g: &Geo, resp: &egui::Response) {
    if app.tab.is_none() { return; }
    resp.context_menu(|ui| {
        ui.set_min_width(200.0);
        if let Some((a, b, w, list)) = app.canvas.word.clone() {
            for s in &list { if super::menu_item(ui, "", &s.clone(), "").clicked() { if let Some(e) = app.ed() { let p = e.edit(Step::Once, |d, _| d.replace(a, b, s)); e.sel = Sel::at(p); } app.canvas.word = None; ui.close(); } }
            if list.is_empty() { ui.weak("No suggestions"); }
            if super::menu_item(ui, "", &format!("Add “{w}” to the dictionary"), "").clicked() { app.spell.add(&w); app.canvas.word = None; ui.close(); }
            ui.separator();
        }
        let (some, picked) = app.ed().map_or((false, false), |e| (!e.sel.empty() || !e.picked.is_empty(), !e.picked.is_empty()));
        use super::icons as i;
        ui.add_enabled_ui(some, |ui| {
            if super::menu_item(ui, "", "Cut", "Ctrl+X").clicked() { app.copy(true); ui.close(); }
            if super::menu_item(ui, i::COPY, "Copy", "Ctrl+C").clicked() { app.copy(false); ui.close(); }
        });
        if super::menu_item(ui, "", "Paste", "Ctrl+V").clicked() { app.paste(false); ui.close(); }
        if super::menu_item(ui, "", "Paste as plain text", "Ctrl+Shift+V").clicked() { app.paste(true); ui.close(); }
        if picked {
            if super::menu_item(ui, i::PLUS, "Duplicate", "Ctrl+D").clicked() { if let Some(e) = app.ed() { e.duplicate(); } ui.close(); }
            if super::menu_item(ui, i::TRASH, "Delete", "Del").clicked() { if let Some(e) = app.ed() { e.delete_picked(); } ui.close(); }
        } else {
            ui.separator();
            if super::menu_item(ui, i::LINK, "Link…", "Ctrl+K").clicked() { let u = app.ed().and_then(|e| link_at(e)).unwrap_or_default(); app.ask = Some(crate::app::Ask::Link(u)); ui.close(); }
            super::toolbar::table_menu(ui, app);
        }
    });
}

// ------------------------------------------------------------------------------------------------------ drawing

fn target(slot: &mut Option<Target>, app_draw: &crate::draw::Draw, out: &mut Vec<(u64, ID3D11ShaderResourceView)>, tex: u64, w: u32, h: u32) -> bool {
    if slot.as_ref().is_some_and(|t| t.w == w && t.h == h) { return true; }
    let Ok((t, bmp)) = app_draw.target(w, h) else { return false };
    let Some(srv) = app_draw.view(&t) else { return false };
    out.push((tex, srv));
    *slot = Some(Target { w, h, bmp });
    true
}

fn paint(ui: &mut Ui, app: &mut App, g: &Geo, ppp: f32) {
    let (w, h) = (((g.rect.width() * ppp).round() as u32).clamp(1, 16384), ((g.rect.height() * ppp).round() as u32).clamp(1, 16384));
    let t = app.tab.unwrap();
    let e = &app.tabs[t];
    let pages = app.canvas.pages.clone();
    let k = g.k * ppp;
    let new_pdf = app.pdf.want(&e.doc, pages.clone(), (g.sizes[pages.start.min(g.sizes.len() - 1)][0] * k) as u32, &mut app.draw);
    if app.set.spelling { app.spell.poll(); }
    let ac = accent();
    let key = Key_ { doc: (e.key, e.rev), size: (w, h, ppp.to_bits()), place: [e.scroll[0].to_bits(), e.scroll[1].to_bits(), e.zoom.to_bits()], sel: (!e.sel.empty()).then_some(e.sel),
        find: if app.find.open { (app.find.at, app.find.hits.len(), app.find.key.1) } else { (0, 0, 0) }, spell: if app.set.spelling { app.spell.rev } else { u64::MAX }, look: (app.set.palette, e.doc.page.paper, app.canvas.busy()) };
    let fresh = target(&mut app.canvas.base, &app.draw, &mut app.textures, BASE_TEX, w, h);
    if fresh && (app.canvas.key.as_ref() != Some(&key) || new_pdf) {
        let t0 = Instant::now();
        let marks = |v: &[(Pos, Pos)]| v.iter().flat_map(|(a, b)| e.layout.selection(&e.doc, *a, *b)).collect::<Vec<_>>();
        let sel = if e.sel.empty() { Vec::new() } else { let (a, b) = e.sel.range(); marks(&[(a, b)]) };
        let finds = if app.find.open { marks(&app.find.hits) } else { Vec::new() };
        let mut wrong = Vec::new();
        if app.set.spelling {
            for (i, l) in e.layout.paras.iter().enumerate() {
                let (Some(a), Some(b), Some(p)) = (l.lines.first(), l.lines.last(), e.doc.paras.get(i)) else { continue };
                if (b.0 as usize) < pages.start || a.0 as usize >= pages.end || p.text.is_empty() || p.style == Style::Code { continue; }
                for r in app.spell.wrong(p) {
                    // not while the word is still being typed
                    if e.sel.to.para == i && e.sel.empty() && e.sel.to.off == r.end { continue; }
                    wrong.extend(e.layout.selection(&e.doc, Pos::new(i, r.start), Pos::new(i, r.end)));
                }
            }
            app.spell.tidy();
        }
        let look = Look { paper: e.doc.page.paper, selection: &sel, finds: &finds, wrong: &wrong, accent: [ac.r(), ac.g(), ac.b()], ..Look::file() };
        let c = bg(1);
        let f = |v: u8| v as f32 / 255.0;
        app.draw.begin(&app.canvas.base.as_ref().unwrap().bmp, Some([f(c.r()), f(c.g()), f(c.b()), 1.0]));
        for n in pages {
            if n >= g.sizes.len() { break; }
            let o = (g.origin(n as u32) - g.rect.min) * ppp;
            app.draw.page(&e.doc, &e.layout, &mut app.sh, n, at(k, o.x.round(), o.y.round()), &look);
        }
        if app.draw.end() { app.canvas.key = Some(key); } else { app.canvas.base = None; }
        app.draw.tidy();
        crate::perf::op("page_draw_ms", t0.elapsed().as_secs_f32() * 1000.0);
    }
    let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let show = |tex: u64| egui::epaint::RectShape::filled(g.rect, CornerRadius::same(GROUP_R), Color32::WHITE).with_texture(egui::TextureId::User(tex), full);
    if app.canvas.base.is_some() { ui.painter().add(show(BASE_TEX)); }
    // the line that is being drawn lies on top, so the pages aren't drawn again for every point
    if let Drag::Ink(l) = &app.canvas.drag {
        if target(&mut app.canvas.over, &app.draw, &mut app.textures, OVER_TEX, w, h) {
            app.draw.begin(&app.canvas.over.as_ref().unwrap().bmp, Some([0.0; 4]));
            let o = (g.origin(l.page) - g.rect.min) * ppp;
            unsafe { app.draw.dc.SetTransform(&at(k, o.x.round(), o.y.round())); }
            let e = &app.tabs[t];
            app.draw.stroke(&l.s, if (l.page as usize) < e.doc.pdf_pages.len() { Paper::White } else { e.doc.page.paper });
            if app.draw.end() { ui.painter().add(show(OVER_TEX)); }
        }
        app.canvas.over_on = true;
    } else if std::mem::take(&mut app.canvas.over_on) { app.canvas.over = None; }
}

/// Caret, frames, handles and pointers.
fn over(ui: &mut Ui, app: &mut App, g: &Geo, resp: &egui::Response) {
    let p = ui.painter().with_clip_rect(g.rect);
    let ac = accent();
    let t = app.tab.unwrap();
    let e = &app.tabs[t];
    // ---- caret
    if app.tool == Tool::Text && e.picked.is_empty() && ui.memory(|m| m.has_focus(id())) {
        let (page, x, y, h) = e.layout.caret(e.sel.to);
        let a = g.screen(page, [x, y]);
        let r = Rect::from_min_size(a - vec2(0.75, 0.0), vec2((1.4f32).max(1.2 * g.k.sqrt()), h * g.k));
        // blinks for a few seconds, then stands still: an idle window draws nothing
        let since = app.canvas.active.elapsed().as_millis() as u64;
        let focused = ui.input(|i| i.focused);
        if focused && since < 6000 { ui.ctx().request_repaint_after(Duration::from_millis(530 - since % 530)); }
        if focused && (since >= 6000 || since / 530 % 2 == 0) { p.rect_filled(r, 1.0, ac); }
        if focused { ui.ctx().output_mut(|o| o.ime = Some(egui::output::IMEOutput { purpose: Default::default(), rect: g.rect, cursor_rect: r, should_interrupt_composition: false })); }
        // the text box the caret is in
        if let Place::Box(b) = e.para().place && let Some(Item { page, kind: Kind::Text { rect, .. }, .. }) = e.doc.item(b).map(|i| &**i) { p.rect_stroke(g.frame(*page, *rect), 5.0, Line::new(1.0, ac.gamma_multiply(0.55)), egui::StrokeKind::Outside); }
    }
    // ---- faint edges of text boxes that nobody would find otherwise
    if matches!(app.tool, Tool::Text | Tool::Lasso | Tool::Box) {
        for i in &e.doc.items { if let Kind::Text { rect, .. } = i.kind && app.canvas.pages.contains(&(i.page as usize)) {
            let r = g.frame(i.page, rect);
            if ui.input(|i| i.pointer.hover_pos()).is_some_and(|m| r.expand(6.0).contains(m)) || e.doc.paras.iter().any(|q| q.place == Place::Box(i.id) && q.text.is_empty()) { p.rect_stroke(r, 5.0, Line::new(1.0, Color32::from_rgba_unmultiplied(128, 128, 134, 130)), egui::StrokeKind::Outside); }
        } }
    }
    match &app.canvas.drag {
        Drag::Lasso { page, pts } if pts.len() > 1 => {
            let v: Vec<Pos2> = pts.iter().map(|q| g.screen(*page, *q)).collect();
            p.extend(egui::Shape::dashed_line(&v, Line::new(1.6, ac), 6.0, 4.0));
            p.line_segment([v[0], v[v.len() - 1]], Line::new(1.0, ac.gamma_multiply(0.4)));
        }
        Drag::Box { page, from, to } => { let r = Rect::from_two_pos(g.screen(*page, *from), g.screen(*page, *to)); p.rect_stroke(r, 5.0, Line::new(1.5, ac), egui::StrokeKind::Outside); }
        _ => {}
    }
    // ---- frame around what is picked
    let still = !app.canvas.busy();
    if let Some((page, b)) = e.frame() {
        let r = g.frame(page, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).expand(1.0);
        p.rect_stroke(r, 4.0, Line::new(1.4, ac), egui::StrokeKind::Outside);
        for (pg, q, _) in grips(e) { let c = g.screen(pg, q); p.circle_filled(c, 5.5, Color32::WHITE); p.circle_stroke(c, 5.5, Line::new(2.0, ac)); }
        if still { super::toolbar::picked_bar(ui.ctx(), app, r, g.rect); }
    }
    // ---- pointer
    let m = app.canvas.pen_at.or_else(|| ui.input(|i| i.pointer.hover_pos())).filter(|m| g.rect.contains(*m) && (resp.contains_pointer() || app.canvas.busy() || app.canvas.pen_at.is_some()));
    let Some(m) = m else { return };
    use egui::CursorIcon as C;
    let e = &app.tabs[t];
    let icon = match app.tool {
        Tool::Eraser => { let r = app.set.eraser / 2.0 * g.k; p.circle_filled(m, r, Color32::from_white_alpha(40)); p.circle_stroke(m, r, Line::new(1.2, Color32::from_gray(120))); C::None }
        Tool::Pen => {
            let i = app.set.pen as usize;
            let r = (app.set.widths[i] / 2.0 * g.k).max(1.8);
            let c = on_paper(app.set.colors[i], e.doc.page.paper);
            if !matches!(app.canvas.drag, Drag::Ink(_)) { p.circle_filled(m, r, Color32::from_rgb(c[0], c[1], c[2])); p.circle_stroke(m, r + 0.8, Line::new(0.8, Color32::from_rgba_unmultiplied(255, 255, 255, 150))); }
            C::None
        }
        Tool::Hand => if matches!(app.canvas.drag, Drag::Pan(_)) { C::Grabbing } else { C::Grab },
        Tool::Lasso | Tool::Box => C::Crosshair,
        Tool::Text => {
            let (page, q) = g.doc(m);
            let item = e.doc.items.iter().any(|i| i.page == page && match i.kind { Kind::Image { rect: r, .. } => q[0] >= r[0] && q[0] <= r[0] + r[2] && q[1] >= r[1] && q[1] <= r[1] + r[3], Kind::Text { rect: r, .. } => { let f = g.frame(page, r); f.expand(6.0).contains(m) && !f.shrink(4.0).contains(m) } _ => false });
            let check = (0..e.doc.paras.len()).any(|i| e.doc.paras[i].list.is_some() && e.layout.check_box(&e.doc, i).is_some_and(|(pg, r)| pg == page && g.frame(pg, r).expand(3.0).contains(m)));
            let size = g.sizes[(page as usize).min(g.sizes.len() - 1)];
            if item { C::Move } else if check { C::PointingHand } else if q[0] < 0.0 || q[0] > size[0] { C::Default } else { C::Text }
        }
    };
    let icon = if !e.picked.is_empty() && still { grips(e).iter().find(|h| (g.screen(h.0, h.1) - m).length() < GRIP).map(|h| if h.1[1] == h.2[1] { C::ResizeHorizontal } else if (h.1[0] < h.2[0]) == (h.1[1] < h.2[1]) { C::ResizeNwSe } else { C::ResizeNeSw }).or_else(|| e.frame().filter(|(pg, b)| app.tool == Tool::Lasso && g.frame(*pg, [b[0], b[1], b[2] - b[0], b[3] - b[1]]).contains(m)).map(|_| C::Move)).unwrap_or(icon) } else { icon };
    ui.ctx().set_cursor_icon(icon);
}
