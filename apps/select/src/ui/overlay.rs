//! The frozen-screen overlay: draw a circle/scribble, drag a box, or tap words; the selection
//! gets a glowing Cosmos AI (purple → blue) outline, and a bottom sheet shows the recognized text, tappable
//! chips (links, addresses, numbers, dates, QR codes) and the actions.
//!
//! The UI only describes what the user asked for (`Command`s); host.rs carries them out.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::config::{DefaultAction, Mode};
use crate::detect::{self, Date, Entity, Kind};
use crate::imaging::{Bgra, PxRect};
use crate::ocr::Word;
use crate::ui::{R_CARD, bold, frosted, gradient, gradient_button, ic, pal};

pub const SCREEN_TEXTURE: u64 = 1;

/// Cosmos Suite apps found next to us (actions for missing ones are hidden).
#[derive(Default)]
pub struct Siblings {
    pub photo: Option<PathBuf>,
    pub share: Option<PathBuf>,
    pub mail: Option<PathBuf>,
    pub chat: Option<PathBuf>,
    pub record: Option<PathBuf>,
}

pub enum Command {
    Close,
    /// The selection changed: read it (OCR + QR).
    Read,
    Google(String),
    Lens,
    Translate(String),
    CopyText(String),
    CopyImage,
    Save,
    Share(String),
    EditInPhoto,
    MailImage,
    AskChat(String),
    /// Close the frozen picture and record the live screen with Cosmos Record.
    RecordScreen,
    OpenUrl(String),
    Email(String),
    CopyNumber(String),
    Calendar(Date, String),
}

enum Phase {
    Idle,
    /// Free-form stroke (screen points).
    Drawing(Vec<Pos2>),
    /// Box from a fixed corner to the pointer (screen points).
    Boxing(Pos2, Pos2),
    /// Dragging a corner of the selection (0 = top-left, clockwise); the selection before the drag.
    Resizing(usize, Rect),
    /// Swiping over words from this word index.
    Picking(usize),
}

pub struct Overlay {
    pub session: u64,
    pub img: Arc<Bgra>,
    /// A picture passed with `--image` (letterboxed) rather than the screen.
    pub from_file: bool,
    pub mode: Mode,
    phase: Phase,
    /// The selection in image pixels.
    pub sel: Option<Rect>,
    sel_time: f64,
    /// Bumped on every new selection; older worker results are ignored.
    pub generation: u64,
    pub reading: bool,
    pub text: String,
    pub error: Option<String>,
    pub entities: Vec<Entity>,
    pub qr: Vec<String>,
    /// Whole-screen words for tap-to-select (None while reading).
    pub words: Option<Vec<Word>>,
    picked: BTreeSet<usize>,
    toast: Option<(String, f64)>,
    pub siblings: Siblings,
    pub default_action: DefaultAction,
    text_focused: bool,
    /// The text-edit selection (char range), so actions can use just that part.
    text_sel: Option<std::ops::Range<usize>>,
}

impl Overlay {
    pub fn new(session: u64, img: Arc<Bgra>, from_file: bool, mode: Mode, siblings: Siblings, default_action: DefaultAction) -> Self {
        Overlay {
            session, img, from_file, mode, phase: Phase::Idle, sel: None, sel_time: 0.0, generation: 0, reading: false,
            text: String::new(), error: None, entities: Vec::new(), qr: Vec::new(), words: None, picked: BTreeSet::new(), toast: None,
            siblings, default_action, text_focused: false, text_sel: None,
        }
    }

    /// The selection as an integer pixel rectangle.
    pub fn sel_px(&self) -> Option<PxRect> {
        let r = self.sel?;
        let x0 = r.min.x.max(0.0).floor() as u32;
        let y0 = r.min.y.max(0.0).floor() as u32;
        let x1 = (r.max.x.ceil() as u32).min(self.img.w);
        let y1 = (r.max.y.ceil() as u32).min(self.img.h);
        (x1 > x0 && y1 > y0).then(|| PxRect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }

    /// OCR finished for the current selection.
    pub fn set_text(&mut self, text: String) {
        self.text = text;
        self.reading = false;
        self.refresh_entities();
    }

    fn refresh_entities(&mut self) {
        self.entities = detect::detect(&self.text, crate::actions::today());
    }

    pub fn toast(&mut self, ctx: &egui::Context, msg: impl Into<String>) {
        let until = ctx.input(|i| i.time) + 1.8;
        self.toast = Some((msg.into(), until));
        ctx.request_repaint();
    }

    /// Text the actions use: the highlighted part of the text box, else all of it.
    fn action_text(&self) -> String {
        if let Some(r) = &self.text_sel {
            let s: String = self.text.chars().skip(r.start).take(r.end - r.start).collect();
            if !s.trim().is_empty() { return s; }
        }
        self.text.clone()
    }

    /// Where the image is drawn (screen points): the whole screen, or a letterboxed picture.
    fn image_rect(&self, screen: Rect) -> Rect {
        if !self.from_file { return screen; }
        let avail = screen.shrink(24.0);
        // fit, but never blow a small picture up more than 2×
        let k = (avail.width() / self.img.w as f32).min(avail.height() / self.img.h as f32).min(2.0);
        Rect::from_center_size(avail.center(), vec2(self.img.w as f32 * k, self.img.h as f32 * k))
    }

    fn new_selection(&mut self, r: Rect, time: f64) {
        self.clear_selection();
        self.sel = Some(r);
        self.sel_time = time;
    }

    /// Nothing selected; a reading that is still under way is ignored when it arrives.
    fn clear_selection(&mut self) {
        self.sel = None;
        self.generation += 1;
        self.reading = false;
        self.text.clear();
        self.error = None;
        self.entities.clear();
        self.qr.clear();
        self.text_sel = None;
        self.picked.clear();
    }

    pub fn ui(&mut self, ui: &mut Ui, barrel: bool, touch: bool) -> Vec<Command> {
        let mut cmds = Vec::new();
        let p = pal();
        let ctx = ui.ctx().clone();
        let screen = ui.max_rect();
        let now = ctx.input(|i| i.time);
        let ir = self.image_rect(screen);
        let k = ir.width() / self.img.w as f32;
        let to_screen = |r: Rect| Rect::from_min_max(ir.min + r.min.to_vec2() * k, ir.min + r.max.to_vec2() * k);
        let to_px = |p: Pos2| ((p - ir.min) / k).to_pos2();

        // frozen screen
        let painter = ui.painter().clone();
        if self.from_file { painter.rect_filled(screen, 0.0, Color32::BLACK); }
        painter.image(egui::TextureId::User(SCREEN_TEXTURE), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);

        // input on the canvas (the toolbar and sheet sit on higher layers and win their own hits)
        let canvas = ui.interact(screen, egui::Id::unique("galaxy-select-canvas"), Sense::click_and_drag());
        let slop = if touch { 28.0 } else { 14.0 };
        if canvas.hovered() && self.mode != Mode::Text { ctx.set_cursor_icon(egui::CursorIcon::Crosshair); }
        let word_at = |words: &Option<Vec<Word>>, pt: Pos2| -> Option<usize> {
            let px = to_px(pt);
            words.as_ref()?.iter().position(|w| Rect::from_min_size(pos2(w.rect[0], w.rect[1]), vec2(w.rect[2], w.rect[3])).expand(4.0 / k).contains(px))
        };
        if canvas.drag_started() {
            let origin = ctx.input(|i| i.pointer.press_origin()).unwrap_or(screen.center());
            let corner = self.sel.and_then(|sel| {
                let r = to_screen(sel);
                [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()].iter().position(|c| c.distance(origin) < slop).map(|c| (c, sel))
            });
            self.phase = if let Some((c, before)) = corner {
                Phase::Resizing(c, before)
            } else if self.mode == Mode::Text {
                match word_at(&self.words, origin) { Some(i) => { self.picked.clear(); self.picked.insert(i); Phase::Picking(i) } None => Phase::Idle }
            } else if self.mode == Mode::Rectangle || barrel {
                Phase::Boxing(origin, origin)
            } else {
                Phase::Drawing(vec![origin])
            };
        }
        if canvas.dragged() && let Some(pt) = canvas.interact_pointer_pos() {
            match &mut self.phase {
                Phase::Drawing(pts) => { if pts.last().is_none_or(|l| l.distance(pt) > 1.5) { pts.push(pt); } }
                Phase::Boxing(_, b) => *b = pt,
                Phase::Resizing(c, _) => {
                    if let Some(r) = self.sel.as_mut() {
                        let px = to_px(pt);
                        match c { 0 => r.min = px, 1 => { r.max.x = px.x; r.min.y = px.y } 2 => r.max = px, _ => { r.min.x = px.x; r.max.y = px.y } }
                    }
                }
                Phase::Picking(start) => {
                    if let Some(i) = word_at(&self.words, pt) {
                        let (a, b) = ((*start).min(i), (*start).max(i));
                        self.picked = (a..=b).collect();
                        self.apply_picked();
                    }
                }
                _ => {}
            }
        }
        if canvas.drag_stopped() {
            match std::mem::replace(&mut self.phase, Phase::Idle) {
                Phase::Drawing(pts) => {
                    let mut r = Rect::from_points(&pts).expand(6.0);
                    if r.width() < 24.0 || r.height() < 24.0 { r = Rect::from_center_size(r.center(), r.size().max(vec2(24.0, 24.0))); }
                    if let Some(sel) = self.screen_to_sel(r, ir, k) { self.new_selection(sel, now); cmds.push(Command::Read); }
                }
                Phase::Boxing(a, b) => {
                    if let Some(sel) = self.screen_to_sel(Rect::from_two_pos(a, b), ir, k) { self.new_selection(sel, now); cmds.push(Command::Read); }
                }
                Phase::Resizing(_, before) => {
                    if let Some(r) = self.sel {
                        let r = Rect::from_two_pos(r.min, r.max);
                        match self.screen_to_sel(to_screen(r), ir, k) {
                            Some(sel) => { self.new_selection(sel, self.sel_time); cmds.push(Command::Read); }
                            // squeezed to nothing: back to what it was (an empty selection would copy the whole screen)
                            None => self.sel = Some(before),
                        }
                    }
                }
                Phase::Picking(_) => {}
                Phase::Idle => {}
            }
        }
        if canvas.clicked() {
            // a tap on a word: that word (text mode) or its whole line
            if let Some(pt) = canvas.interact_pointer_pos() && let Some(i) = word_at(&self.words, pt) {
                if self.mode == Mode::Text {
                    if !self.picked.remove(&i) { self.picked.insert(i); }
                } else {
                    let line = self.words.as_ref().unwrap()[i].line;
                    self.picked = self.words.as_ref().unwrap().iter().enumerate().filter(|(_, w)| w.line == line).map(|(j, _)| j).collect();
                }
                self.apply_picked();
                self.sel_time = now;
            }
        }

        // dim everything but the selection
        // (a corner dragged past its opposite flips the rectangle; draw it normalized)
        let sel_norm = self.sel.map(|r| Rect::from_two_pos(r.min, r.max));
        let dim = Color32::from_black_alpha(if self.sel.is_some() { 120 } else { 70 });
        match sel_norm.map(to_screen) {
            Some(s) => {
                for r in [
                    Rect::from_min_max(screen.min, pos2(screen.max.x, s.min.y)),
                    Rect::from_min_max(pos2(screen.min.x, s.max.y), screen.max),
                    Rect::from_min_max(pos2(screen.min.x, s.min.y), pos2(s.min.x, s.max.y)),
                    Rect::from_min_max(pos2(s.max.x, s.min.y), pos2(screen.max.x, s.max.y)),
                ] { painter.rect_filled(r, 0.0, dim); }
            }
            None => { painter.rect_filled(screen, 0.0, dim); }
        }

        // words (text mode shows every word; picked words are highlighted in any mode)
        if let Some(words) = &self.words {
            for (i, w) in words.iter().enumerate() {
                let r = to_screen(Rect::from_min_size(pos2(w.rect[0], w.rect[1]), vec2(w.rect[2], w.rect[3]))).expand(2.0);
                if self.picked.contains(&i) {
                    painter.rect_filled(r, 4.0, p.accent.gamma_multiply(0.38));
                } else if self.mode == Mode::Text {
                    painter.rect_filled(r, 4.0, Color32::from_white_alpha(28));
                }
            }
        }

        // the live stroke / box
        match &self.phase {
            Phase::Drawing(pts) if pts.len() > 1 => {
                painter.line(pts.clone(), Stroke::new(16.0, p.accent.gamma_multiply(0.18)));
                painter.line(pts.clone(), Stroke::new(8.0, p.accent.gamma_multiply(0.35)));
                painter.line(pts.clone(), Stroke::new(3.5, Color32::WHITE));
            }
            Phase::Boxing(a, b) => glow(&painter, Rect::from_two_pos(*a, *b), 1.0, 0.0),
            _ => {}
        }

        // the selection: grows in softly, glows while it is being read
        if let (Some(sel), false) = (sel_norm, matches!(self.phase, Phase::Drawing(_) | Phase::Boxing(..))) {
            let t = ((now - self.sel_time) / 0.22).clamp(0.0, 1.0) as f32;
            let ease = 1.0 - (1.0 - t).powi(3);
            let r = to_screen(sel);
            let r = Rect::from_center_size(r.center(), r.size() * (0.94 + 0.06 * ease));
            let pulse = if self.reading { (0.5 + 0.5 * (now * 5.0).sin()) as f32 } else { 0.0 };
            glow(&painter, r, ease, pulse);
            if !matches!(self.phase, Phase::Resizing(..)) {
                for (c, dx, dy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.right_bottom(), -1.0, -1.0), (r.left_bottom(), 1.0, -1.0)] {
                    let s = Stroke::new(4.0, Color32::WHITE);
                    painter.line_segment([c, c + vec2(14.0 * dx, 0.0)], s);
                    painter.line_segment([c, c + vec2(0.0, 14.0 * dy)], s);
                }
            }
            if t < 1.0 || self.reading { ctx.request_repaint(); }
        }

        self.toolbar(&ctx, screen, &mut cmds);
        if self.sel.is_some() || !self.picked.is_empty() {
            self.sheet(&ctx, screen, ir, k, &mut cmds);
        } else {
            self.hint(&ctx, screen);
        }
        if let Some((msg, until)) = &self.toast {
            if now > *until { self.toast = None; } else {
                egui::Area::new(egui::Id::unique("galaxy-select-toast")).order(egui::Order::Tooltip).anchor(Align2::CENTER_TOP, vec2(0.0, 76.0)).interactable(false).show(&ctx, |ui| {
                    frosted(255).inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
                        ui.label(RichText::new(format!("{}  {msg}", ic::CHECK)).color(p.text));
                    });
                });
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((*until - now).max(0.05)));
            }
        }

        // keys
        let (esc, enter) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::Enter)));
        if esc { cmds.push(Command::Close); }
        if enter && !self.text_focused && self.sel.is_some() { cmds.push(self.default_command()); }
        cmds
    }

    /// Clamp a screen-point rectangle to the image and convert it to pixels.
    fn screen_to_sel(&self, r: Rect, ir: Rect, k: f32) -> Option<Rect> {
        let r = r.intersect(ir);
        if r.width() < 4.0 || r.height() < 4.0 { return None; }
        Some(Rect::from_min_max(((r.min - ir.min) / k).to_pos2(), ((r.max - ir.min) / k).to_pos2()))
    }

    /// Picked words → text (lines kept), entities and a selection around them.
    fn apply_picked(&mut self) {
        let Some(words) = &self.words else { return };
        let mut text = String::new();
        let mut last_line = None;
        let mut bounds = Rect::NOTHING;
        for &i in &self.picked {
            let w = &words[i];
            match last_line {
                Some(l) if l == w.line => { if !is_cjk(&w.text) { text.push(' '); } }
                Some(_) => text.push('\n'),
                None => {}
            }
            text.push_str(&w.text);
            last_line = Some(w.line);
            bounds = bounds.union(Rect::from_min_size(pos2(w.rect[0], w.rect[1]), vec2(w.rect[2], w.rect[3])));
        }
        if self.picked.is_empty() { self.clear_selection(); return; }
        let pad = 4.0;
        self.sel = Some(bounds.expand(pad).intersect(Rect::from_min_size(Pos2::ZERO, vec2(self.img.w as f32, self.img.h as f32))));
        self.generation += 1;
        self.reading = false;
        self.error = None;
        self.qr.clear();
        self.text = text;
        self.text_sel = None;
        self.refresh_entities();
    }

    fn default_command(&self) -> Command {
        let t = self.action_text();
        match self.default_action {
            DefaultAction::Google if !t.trim().is_empty() => Command::Google(t),
            DefaultAction::Translate if !t.trim().is_empty() => Command::Translate(t),
            DefaultAction::CopyText if !t.trim().is_empty() => Command::CopyText(t),
            _ => Command::Lens,
        }
    }

    fn hint(&self, ctx: &egui::Context, _screen: Rect) {
        let p = pal();
        let msg = match self.mode {
            Mode::Circle => "Circle, scribble or tap what you want to search".to_string(),
            Mode::Rectangle => "Drag a box around what you want to search".to_string(),
            Mode::Text => match &self.words {
                None => "Finding text…".to_string(),
                Some(w) if w.is_empty() => "No text found on this screen".to_string(),
                Some(_) => "Tap words or swipe across them".to_string(),
            },
        };
        egui::Area::new(egui::Id::unique("galaxy-select-hint")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)).interactable(false).show(ctx, |ui| {
            frosted(255).inner_margin(egui::Margin::symmetric(16, 10)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if self.mode == Mode::Text && self.words.is_none() { ui.add(egui::Spinner::new().size(14.0).color(p.accent)); }
                    ui.label(RichText::new(msg).color(p.text).size(14.0));
                });
            });
        });
    }

    fn toolbar(&mut self, ctx: &egui::Context, _screen: Rect, cmds: &mut Vec<Command>) {
        let p = pal();
        egui::Area::new(egui::Id::unique("galaxy-select-toolbar")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, 16.0)).show(ctx, |ui| {
            frosted(255).inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_space(12.0);
                    ui.label(bold("Cosmos Select", 15.0).color(p.text));
                    ui.add_space(8.0);
                    for (mode, icon, label) in [(Mode::Circle, ic::CIRCLE, "Circle"), (Mode::Rectangle, ic::RECT, "Box"), (Mode::Text, ic::TEXT, "Text")] {
                        let on = self.mode == mode;
                        let (fill, col) = if on { (p.accent_bg, p.accent_text) } else { (Color32::TRANSPARENT, p.text) };
                        let b = egui::Button::new(RichText::new(format!("{icon}  {label}")).color(col).size(14.0)).fill(fill).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 40.0));
                        if ui.add(b).clicked() && !on {
                            self.mode = mode;
                            if mode == Mode::Text { self.clear_selection(); }
                        }
                    }
                    let full = egui::Button::new(RichText::new(format!("{}  Full screen", ic::FULLSCREEN)).color(p.text).size(14.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 40.0));
                    if ui.add(full).clicked() {
                        self.picked.clear();
                        let all = Rect::from_min_size(Pos2::ZERO, vec2(self.img.w as f32, self.img.h as f32));
                        self.new_selection(all, ctx.input(|i| i.time));
                        cmds.push(Command::Read);
                    }
                    if self.siblings.record.is_some() {
                        let rec = egui::Button::new(RichText::new(ic::RECORD).color(p.text).size(14.0)).fill(Color32::TRANSPARENT).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(40.0, 40.0));
                        if ui.add(rec).on_hover_text("Record screen").clicked() { cmds.push(Command::RecordScreen); }
                    }
                    let close = egui::Button::new(RichText::new(ic::CLOSE).color(p.text).size(14.0)).fill(p.raised).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(40.0, 40.0));
                    if ui.add(close).on_hover_text("Close (Esc)").clicked() { cmds.push(Command::Close); }
                });
            });
        });
    }

    fn sheet(&mut self, ctx: &egui::Context, screen: Rect, ir: Rect, k: f32, cmds: &mut Vec<Command>) {
        let p = pal();
        let width = (screen.width() - 24.0).min(720.0);
        // keep the sheet off the selection: bottom unless the selection sits low on the screen
        let sel_screen = self.sel.map(|r| Rect::from_min_max(ir.min + r.min.to_vec2() * k, ir.min + r.max.to_vec2() * k));
        let at_top = sel_screen.is_some_and(|s| s.center().y > screen.height() * 0.6 && s.min.y > screen.height() * 0.35);
        let (align, offset) = if at_top { (Align2::CENTER_TOP, vec2(0.0, 76.0)) } else { (Align2::CENTER_BOTTOM, vec2(0.0, -16.0)) };
        let appear = ctx.animate_bool_with_time(egui::Id::unique(("galaxy-select-sheet-in", self.session)), true, 0.2);
        let offset = offset + vec2(0.0, (1.0 - appear) * if at_top { -24.0 } else { 24.0 });
        egui::Area::new(egui::Id::unique("galaxy-select-sheet")).order(egui::Order::Foreground).anchor(align, offset).show(ctx, |ui| {
            ui.set_width(width);
            frosted(R_CARD).inner_margin(egui::Margin { left: 24, right: 24, top: 12, bottom: 24 })
                .show(ui, |ui| {
                    ui.set_width(width - 48.0);
                    // One UI grab handle
                    let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                    ui.painter().rect_filled(Rect::from_center_size(h.center(), vec2(36.0, 4.0)), 2.0, p.hover);
                    ui.add_space(12.0);
                    self.sheet_body(ui, cmds);
                });
        });
    }

    fn sheet_body(&mut self, ui: &mut Ui, cmds: &mut Vec<Command>) {
        let p = pal();
        ui.horizontal(|ui| {
            if self.reading {
                ui.add(egui::Spinner::new().size(16.0).color(p.accent));
                ui.label(RichText::new("Reading text…").color(p.muted));
            } else if let Some(e) = &self.error {
                ui.label(RichText::new(format!("{}  {e}", ic::WARNING)).color(p.muted));
            } else if self.text.trim().is_empty() {
                ui.label(RichText::new("No text here — search the image with Google Lens").color(p.muted));
            } else {
                ui.label(bold("Text", 16.0).color(p.text));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{}  On this device", ic::SHIELD)).color(p.muted).size(12.0))
                    .on_hover_text("Text recognition runs on this PC. Only a web action you tap sends the text (or the image you paste) to Google.");
            });
        });

        // chips: QR codes first, then what the text contains
        let mut chips: Vec<(String, String, Command)> = Vec::new();
        for q in &self.qr {
            let is_link = q.starts_with("http://") || q.starts_with("https://");
            let short: String = q.chars().take(40).collect();
            chips.push((ic::QR.into(), format!("QR: {short}"), if is_link { Command::OpenUrl(q.clone()) } else { Command::CopyText(q.clone()) }));
        }
        for e in &self.entities {
            let label: String = e.label.chars().take(40).collect();
            match e.kind {
                Kind::Url => chips.push((ic::LINK.into(), label, Command::OpenUrl(e.value.clone()))),
                Kind::Email => chips.push((ic::MAIL.into(), label, Command::Email(e.value.clone()))),
                Kind::Phone => chips.push((ic::PHONE.into(), label, Command::CopyNumber(e.value.clone()))),
                Kind::Date => {
                    let Some(date) = e.date else { continue };
                    let title = self.text.lines().find(|l| l.contains(e.label.split_whitespace().next().unwrap_or(""))).unwrap_or(&self.text).trim().to_string();
                    chips.push((ic::CALENDAR.into(), format!("Add {label}"), Command::Calendar(date, title)));
                }
            }
        }
        if !chips.is_empty() {
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                for (icon, label, cmd) in chips {
                    let b = egui::Button::new(RichText::new(format!("{icon}  {label}")).color(p.accent_text).size(13.0))
                        .fill(p.accent_bg).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 36.0));
                    if ui.add(b).clicked() { cmds.push(cmd); }
                }
            });
        }

        if !self.text.is_empty() || !self.reading {
            ui.add_space(8.0);
            egui::Frame::new().fill(p.raised).corner_radius(crate::ui::R_GROUP).inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(132.0).auto_shrink([false, true]).show(ui, |ui| {
                    let out = egui::TextEdit::multiline(&mut self.text)
                        .frame(egui::Frame::NONE)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .hint_text(RichText::new("Recognized text appears here").color(p.muted))
                        .show(ui);
                    self.text_focused = out.response.has_focus();
                    if out.response.changed() { self.refresh_entities(); }
                    self.text_sel = out.cursor_range.filter(|c| !c.is_empty()).map(|c| { let r = c.as_sorted_char_range(); r.start.0..r.end.0 });
                });
            });
        }

        ui.add_space(16.0);
        let has_text = !self.action_text().trim().is_empty();
        let t = self.action_text();
        let mut actions: Vec<(&str, &str, Command, DefaultAction)> = Vec::new();
        if has_text { actions.push((ic::SEARCH, "Search Google", Command::Google(t.clone()), DefaultAction::Google)); }
        actions.push((ic::LENS, "Google Lens", Command::Lens, DefaultAction::Lens));
        if has_text { actions.push((ic::TRANSLATE, "Translate", Command::Translate(t.clone()), DefaultAction::Translate)); }
        if has_text && self.default_action == DefaultAction::CopyText { actions.push((ic::COPY, "Copy text", Command::CopyText(t.clone()), DefaultAction::CopyText)); }
        // the default action leads, highlighted
        actions.sort_by_key(|a| a.3 != self.default_action);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (i, (icon, label, cmd, _)) in actions.into_iter().enumerate() {
                if action_button(ui, icon, label, i == 0) { cmds.push(cmd); }
            }
            if self.siblings.chat.is_some() && action_button(ui, ic::CHAT, "Ask in Cosmos AI", false) { cmds.push(Command::AskChat(t.clone())); }
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            if has_text && self.default_action != DefaultAction::CopyText && small_button(ui, ic::COPY, "Copy text") { cmds.push(Command::CopyText(t.clone())); }
            if small_button(ui, ic::PHOTO, "Copy image") { cmds.push(Command::CopyImage); }
            if small_button(ui, ic::SAVE, "Save") { cmds.push(Command::Save); }
            let share = if self.siblings.share.is_some() { "Cosmos Share" } else { "Share" };
            if small_button(ui, ic::SHARE, share) { cmds.push(Command::Share(t.clone())); }
            if self.siblings.photo.is_some() && small_button(ui, ic::EDIT, "Edit in Cosmos Photo") { cmds.push(Command::EditInPhoto); }
            if self.siblings.mail.is_some() && small_button(ui, ic::MAIL, "Cosmos Mail") { cmds.push(Command::MailImage); }
        });
    }
}

fn is_cjk(s: &str) -> bool {
    s.chars().next().is_some_and(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF))
}

/// The Cosmos AI selection outline: soft purple → blue glow, crisp light edge.
fn glow(painter: &egui::Painter, r: Rect, alpha: f32, pulse: f32) {
    let p = pal();
    let (ga, gb) = gradient();
    let rad = CornerRadius::same(18);
    let a = alpha * (0.75 + 0.25 * pulse);
    painter.rect_stroke(r, rad, Stroke::new(18.0, ga.gamma_multiply(0.12 * a)), StrokeKind::Outside);
    painter.rect_stroke(r, rad, Stroke::new(10.0, gb.gamma_multiply(0.22 * a)), StrokeKind::Outside);
    painter.rect_stroke(r, rad, Stroke::new(5.0, p.accent.gamma_multiply(0.55 * a)), StrokeKind::Outside);
    painter.rect_stroke(r, rad, Stroke::new(2.0, p.accent_text.gamma_multiply(alpha)), StrokeKind::Outside);
}

/// Big action pill: the default action leads in the Cosmos AI gradient, the rest are raised pills.
fn action_button(ui: &mut Ui, icon: &str, label: &str, primary: bool) -> bool {
    let p = pal();
    let text = RichText::new(format!("{icon}  {label}")).size(15.0);
    if primary { return gradient_button(ui, text, 46.0).clicked(); }
    let b = egui::Button::new(text.color(p.text)).fill(p.raised).stroke(Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 46.0));
    ui.add(b).clicked()
}

fn small_button(ui: &mut Ui, icon: &str, label: &str) -> bool {
    let p = pal();
    let b = egui::Button::new(RichText::new(format!("{icon}  {label}")).color(p.text).size(13.0)).fill(Color32::TRANSPARENT).stroke(Stroke::new(1.0, p.hover)).corner_radius(255).min_size(vec2(0.0, 40.0));
    ui.add(b).clicked()
}

/// Lay out the overlay's widgets once without a window, so the glyphs it uses are already in the
/// font atlas when the first capture opens.
pub fn warm_ui(ui: &mut Ui) {
    let p = pal();
    ui.label(bold("Cosmos Select Text", 15.0));
    ui.label(RichText::new("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 äöüß —…:/.,-+@()").size(15.0).color(p.text));
    ui.label(RichText::new("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 äöüß").size(14.0));
    ui.label(RichText::new("ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789").size(13.0));
    let icons = [ic::SEARCH, ic::LENS, ic::TRANSLATE, ic::CHAT, ic::COPY, ic::PHOTO, ic::SAVE, ic::SHARE, ic::EDIT, ic::MAIL, ic::LINK,
        ic::PHONE, ic::CALENDAR, ic::QR, ic::CLOSE, ic::CIRCLE, ic::RECT, ic::TEXT, ic::FULLSCREEN, ic::SHIELD, ic::WARNING, ic::CHECK];
    for size in [12.0, 13.0, 14.0, 15.0] { ui.label(RichText::new(icons.concat()).size(size)); }
}
