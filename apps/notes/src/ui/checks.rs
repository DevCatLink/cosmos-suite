//! The tile with the spelling and grammar mistakes of the open document.

use std::sync::Arc;

use cosmos_notes_core::proof::{self, What};
use cosmos_notes_core::*;
use egui::{Align, Color32, FontFamily, FontId, RichText, Sense, Ui, vec2};

use super::icons as ic;
use super::*;
use crate::app::{App, Tool};
use crate::editor::Step;
use crate::spell::{Hit, Source};

pub const RED: Color32 = Color32::from_rgb(0xFF, 0x7B, 0x74);
pub const BLUE: Color32 = Color32::from_rgb(0x7D, 0xB4, 0xFF);
/// More than anyone reads at once; the next ones come up when these are done.
const SHOWN: usize = 150;

/// What the tile keeps between two pictures.
#[derive(Default)]
pub struct Tile { only: Option<What>, /** The caret, to notice that it went to another mistake. */ caret: Option<Pos> }

fn color(w: What) -> Color32 { if w == What::Spelling { RED } else { BLUE } }

impl App {
    /// All mistakes of the open document, or those on the pages in view while nobody wants more.
    pub fn mistakes(&mut self) -> Arc<[Hit]> {
        self.spell.poll();
        let Some(i) = self.tab else { return Arc::from([]) };
        let e = &self.tabs[i];
        if !self.set.spelling && !self.set.tile { return Arc::from([]); }
        let all = 0..e.doc.paras.len();
        let paras = if self.tile() { all } else {
            let (from, to) = (self.canvas.pages.start as u32, self.canvas.pages.end as u32);
            let seen = |l: &crate::layout::Placed| l.lines.first().zip(l.lines.last()).is_some_and(|(a, b)| b.0 >= from && a.0 < to);
            let a = e.layout.paras.iter().position(seen).unwrap_or(0);
            a..e.layout.paras.iter().rposition(seen).map_or(a, |b| b + 1).min(all.end)
        };
        self.spell.hits(e, paras)
    }
    /// The tile is open. A page with nothing but handwriting has no use for it.
    pub fn tile(&self) -> bool {
        self.set.tile && self.tab.and_then(|i| self.tabs.get(i)).is_some_and(|e| (e.doc.page.template == Template::Blank && e.doc.pdf.is_none()) || e.doc.paras.iter().any(|p| !p.text.is_empty()))
    }

    pub fn correct(&mut self, h: &Hit, fix: &str) {
        let Some(e) = self.ed() else { return };
        // the caret stays in its place when it is somewhere else
        if e.doc.paras.get(h.para).and_then(|p| p.text.get(h.m.at.clone())) != Some(&*h.word) { return; }
        let p = e.edit(Step::Once, |d, _| proof::correct(d, h.para, h.m.at.clone(), &h.word, fix));
        if let Some(p) = p { e.go(p, false); }
    }
    /// Every mistake with a clear correction, as one step.
    pub fn correct_all(&mut self, list: &[Hit]) {
        let Some(e) = self.ed() else { return };
        let caret = e.sel.to;
        // from the end, so the places of the others stay right
        let n = e.edit(Step::Once, |d, _| list.iter().rev().filter(|h| h.m.sure(&h.word) && h.m.fixes.first().is_some_and(|f| proof::correct(d, h.para, h.m.at.clone(), &h.word, f).is_some())).count());
        if n == 0 { e.undo(false); return; }
        e.sel = Sel::at(e.doc.clamp(caret));
        self.say(format!("Corrected {n} {}. Ctrl+Z brings the old text back.", if n == 1 { "mistake" } else { "mistakes" }));
    }
    pub fn ignore(&mut self, h: &Hit) { if let Some(t) = self.ed().and_then(|e| e.doc.paras.get(h.para)).map(|p| p.text.clone()) { self.spell.ignore(h, &t); } }

    fn select(&mut self, h: &Hit) {
        let (a, b) = h.range();
        self.tool = Tool::Text;
        self.canvas.focus = true;
        if let Some(e) = self.ed() { e.go(a, false); e.sel = Sel { from: a, to: b }; }
    }
    /// F7: opens the tile, then goes from mistake to mistake.
    pub fn next_mistake(&mut self) {
        self.set.tile = true;
        let list = self.mistakes();
        let Some(c) = self.ed().map(|e| e.sel.range()) else { return };
        let next = list.iter().find(|h| h.range().0 > c.0 || (h.range().0 == c.0 && h.range().1 != c.1)).or(list.first()).cloned();
        match next { Some(h) => self.select(&h), None => if !self.spell.busy() && !matches!(self.spell.source, Source::Unknown | Source::None) { self.say("No mistakes found."); } }
    }
}

/// The words around a mistake.
fn around(text: &str, h: &Hit, width: f32, size: f32) -> egui::text::LayoutJob {
    let (a, b) = (h.m.at.start, h.m.at.end);
    let cut = |t: &str, n: usize, back: bool| -> String {
        let t = if back { t.rsplit('\u{2028}').next() } else { t.split('\u{2028}').next() }.unwrap_or("").replace([OBJ, '\t'], " ");
        let c = t.chars().count();
        if c <= n { return t; }
        // whole words only
        if back { let s: String = t.chars().skip(c - n).collect(); format!("…{}", s.split_once(' ').map_or(&*s, |x| x.1)) } else { let s: String = t.chars().take(n).collect(); format!("{}…", s.rsplit_once(' ').map_or(&*s, |x| x.0)) }
    };
    let mut j = egui::text::LayoutJob::default();
    let f = |fam: FontFamily, c: Color32| egui::TextFormat { font_id: FontId::new(size, fam), color: c, ..Default::default() };
    j.append(cut(&text[..a], 28, true).trim_start(), 0.0, f(FontFamily::Proportional, MUTED));
    j.append(&text[a..b], 0.0, f(FontFamily::Name("bold".into()), color(h.m.what)));
    j.append(cut(&text[b..], 30, false).trim_end(), 0.0, f(FontFamily::Proportional, MUTED));
    j.wrap.max_width = width;
    j.wrap.max_rows = 3;
    j
}

enum Act { Go(Hit), Fix(Hit, String), All, Ignore(Hit), Add(Hit) }

pub fn tile(ui: &mut Ui, app: &mut App, list: &Arc<[Hit]>) {
    egui::Frame::new().fill(bg(2)).corner_radius(GROUP_R).inner_margin(egui::Margin { left: 12, right: 12, top: 12, bottom: 12 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(ui.available_height());
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let busy = app.spell.busy() || (app.spell.source == Source::Unknown && app.ed().is_some_and(|e| !e.doc.is_empty()));
        let count = |w: What| list.iter().filter(|h| h.m.what == w).count();
        let (words, rest) = (count(What::Spelling), count(What::Grammar));
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                title(ui, "Spelling and grammar");
                let t = match list.len() { 0 if app.spell.source == Source::None => "No checker found".into(), 0 if busy => "Checking…".into(), 0 => "No mistakes".into(), 1 => "1 mistake".into(), n => format!("{n} mistakes") };
                ui.label(RichText::new(if busy && !list.is_empty() { format!("{t}, still checking…") } else { t }).color(MUTED).size(12.5));
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| if icon_sized(ui, ic::CLOSE, "Close (the button is in the bar above)", false, 30.0, 17.0).clicked() { app.set.tile = false; app.canvas.focus = true; });
        });
        if app.checks.only.is_some_and(|w| count(w) == 0) { app.checks.only = None; }
        if words > 0 && rest > 0 {
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding.x = 11.0;
                for (w, n) in [(None, "All".into()), (Some(What::Spelling), format!("Spelling {words}")), (Some(What::Grammar), format!("Grammar {rest}"))] { if chip(ui, &n, app.checks.only == w).clicked() { app.checks.only = w; } }
            });
        }
        let only = app.checks.only;
        let shown: Vec<&Hit> = list.iter().filter(|h| only.is_none_or(|w| w == h.m.what)).collect();
        let fixable = shown.iter().filter(|h| h.m.sure(&h.word)).count();
        let mut act = None;
        // ---- below the list
        let windows = matches!(app.spell.source, Source::Windows | Source::None);
        let below = if fixable > 1 { 46.0 } else { 0.0 } + if windows { 62.0 } else { 0.0 };
        let Some(i) = app.tab else { return };
        let caret = app.tabs[i].sel.to;
        let moved = app.checks.caret.replace(caret).is_some_and(|c| c != caret);
        if shown.is_empty() {
            ui.allocate_ui(vec2(ui.available_width(), (ui.available_height() - below).max(80.0)), |ui| ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.32).max(8.0));
                if app.spell.source == Source::None { ui.label(RichText::new("Nothing was checked.").color(MUTED).size(13.0)); return; }
                if busy { ui.add(egui::Spinner::new().size(26.0).color(accent())); return; }
                let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 28.0, pal().accent_bg);
                ic::paint(ui.painter(), r.shrink(15.0), "4,12.5 9.5,18 20,6.5", accent_text());
                ui.add_space(4.0);
                ui.label(RichText::new(if app.tabs[i].doc.is_empty() { "Mistakes show up here while you write." } else { "Everything looks right." }).color(MUTED).size(13.0));
            }));
        } else {
            egui::ScrollArea::vertical().auto_shrink([false, false]).max_height((ui.available_height() - below).max(60.0)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for h in shown.iter().take(SHOWN) { if let Some(a) = card(ui, &app.tabs[i].doc, h, caret, moved, app.spell.source == Source::Write) { act = Some(a); } }
                if shown.len() > SHOWN { ui.label(RichText::new(format!("And {} more", shown.len() - SHOWN)).color(MUTED).size(12.5)); }
            });
        }
        if fixable > 1 && accent_wide(ui, &if fixable == shown.len() { format!("Correct all {fixable}") } else { format!("Correct {fixable} clear ones") }).on_hover_text("Words that could be a name or have several possible corrections are left for you. One Ctrl+Z undoes it.").clicked() { act = Some(Act::All); }
        if windows {
            let t = if app.spell.source == Source::Windows { "Only spelling, with Windows' dictionaries. With Cosmos Write installed, grammar is checked too." } else { "Install Cosmos Write to check spelling and grammar." };
            ui.label(RichText::new(t).color(MUTED).size(12.0));
        }
        match act {
            None => {}
            Some(Act::Go(h)) => app.select(&h),
            Some(Act::Fix(h, f)) => { app.correct(&h, &f); app.canvas.focus = true; }
            Some(Act::Ignore(h)) => app.ignore(&h),
            Some(Act::Add(h)) => { app.spell.add(&h.word); app.say(format!("“{}” is in your dictionary now.", h.word)); }
            Some(Act::All) => { let v: Vec<Hit> = shown.into_iter().cloned().collect(); app.correct_all(&v); app.canvas.focus = true; }
        }
    });
}

/// The main button, as wide as the tile.
fn accent_wide(ui: &mut Ui, label: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    ui.painter().rect_filled(r, 255.0, if resp.hovered() { accent().lerp_to_gamma(Color32::WHITE, 0.12) } else { accent() });
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, FontId::new(14.0, FontFamily::Name("bold".into())), pal().on_accent);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp
}

fn card(ui: &mut Ui, d: &Doc, h: &Hit, caret: Pos, moved: bool, taught: bool) -> Option<Act> {
    let text = &d.paras.get(h.para)?.text;
    text.get(h.m.at.clone())?;
    let (a, b) = h.range();
    let here = a <= caret && caret <= b;
    let mut act = None;
    let r = egui::Frame::new().fill(bg(3)).stroke(egui::Stroke::new(1.0, if here { accent() } else { Color32::TRANSPARENT })).corner_radius(16).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
        let w = ui.available_width();
        ui.set_width(w);
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        let go = |r: egui::Response| r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
        if go(ui.add(egui::Label::new(around(text, h, w, 14.0)).selectable(false).sense(Sense::click()))) { act = Some(Act::Go(h.clone())); }
        if !h.m.message.is_empty() && go(ui.add(egui::Label::new(RichText::new(&h.m.message).color(MUTED).size(12.0)).selectable(false).sense(Sense::click()))) { act = Some(Act::Go(h.clone())); }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 12.0;
            for (n, f) in h.m.fixes.iter().take(3).enumerate() {
                let shown = if f.is_empty() { "Remove it".to_owned() } else if f.chars().count() > 34 { format!("{}…", f.chars().take(33).collect::<String>()) } else { f.clone() };
                let (fill, c) = if n == 0 { (pal().accent_bg, accent_text()) } else { (bg(4), TEXT) };
                let b = egui::Button::new(RichText::new(shown).color(c).size(13.0)).fill(fill).stroke(egui::Stroke::NONE).corner_radius(255).min_size(vec2(0.0, 32.0));
                if ui.add(b).on_hover_text(if f.is_empty() { format!("Remove “{}”", h.word) } else { format!("{} → {f}", h.word) }).clicked() { act = Some(Act::Fix(h.clone(), f.clone())); }
            }
            if icon_sized(ui, ic::EYE_OFF, if h.m.what == What::Spelling { "Ignore this word" } else { "Ignore here" }, false, 32.0, 17.0).clicked() { act = Some(Act::Ignore(h.clone())); }
            if h.m.what == What::Spelling && icon_sized(ui, ic::PLUS, if taught { "Add to the dictionary (also for Cosmos Write)" } else { "Add to the dictionary" }, false, 32.0, 17.0).clicked() { act = Some(Act::Add(h.clone())); }
        });
    }).response;
    if here && moved { r.scroll_to_me(None); }
    act
}

/// The button in the bar, with the number of mistakes on it.
pub fn button(ui: &mut Ui, app: &mut App, list: &[Hit]) {
    let r = icon_button(ui, ic::PROOF, "Spelling and grammar (F7 goes to the next mistake)", app.set.tile);
    if !list.is_empty() {
        let t = if list.len() > 99 { "99+".into() } else { list.len().to_string() };
        let g = ui.painter().layout_no_wrap(t, FontId::new(10.0, FontFamily::Name("bold".into())), Color32::from_rgb(0x20, 0x08, 0x06));
        let b = Rect::from_center_size(r.rect.right_top() + vec2(-6.0, 7.0), vec2((g.size().x + 8.0).max(16.0), 16.0));
        ui.painter().rect_filled(b, 8.0, RED);
        ui.painter().galley(b.center() - g.size() / 2.0, g, Color32::BLACK);
    }
    if r.clicked() { app.set.tile = !app.set.tile; }
}
