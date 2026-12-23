//! Cards in the bottom-right corner (One UI style), never captured:
//! - "Recording saved" / "Screenshot saved" / "Replay saved" with a thumbnail and Edit (Galaxy
//!   Video / Cosmos Photo), Show in Cosmos Files, Share (Cosmos Share), Delete (to the Recycle Bin),
//! - a question while recording (battery low, the laptop throttling, little disk space).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Align, Color32, Layout, RichText, vec2};

use super::{bold, ic, item_fill, pal};

pub const THUMB_TEXTURE: u64 = 1;
/// The card hides itself after this long unless the pointer is on it.
const LINGER: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Video, Replay, Screenshot }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ask { BatteryLow, Hot, DiskLow }

pub struct Saved {
    pub path: PathBuf,
    pub kind: Kind,
    pub secs: f64,
    pub bytes: u64,
    pub note: Option<String>,
    pub thumb: Option<(u32, u32)>,
    pub edit_app: Option<&'static str>,
    pub files: bool,
    pub share: bool,
    pub confirm_delete: bool,
    pub since: Instant,
}

pub struct Question { pub ask: Ask, pub title: String, pub body: String, pub yes: String, pub no: String }

pub enum Card { Saved(Saved), Question(Question), Info { title: String, body: String, since: Instant } }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd { Open, Edit, Reveal, Share, Delete, Copy, Close, Yes(Ask), No(Ask) }

/// Transparent margin around the card for its shadow (points).
const M: f32 = 12.0;

/// Width of a card's text (400 minus the padding), and the longest text it shows.
const TEXT_W: f32 = 360.0;
const MAX_LINES: usize = 8;

fn with_icon(note: &str) -> String { format!("{}  {note}", ic::WARNING) }

/// A card's running text: wrapped, 13 pt, cut with "…" after `MAX_LINES`.
fn body(text: &str, color: Color32) -> egui::text::LayoutJob {
    let mut j = egui::text::LayoutJob::simple(text.to_owned(), egui::FontId::proportional(13.0), color, TEXT_W);
    j.wrap.max_rows = MAX_LINES;
    j
}

/// How high that text is, known before the card's window exists.
fn text_height(text: &str) -> f32 {
    thread_local! {
        static CTX: egui::Context = {
            let c = egui::Context::default();
            super::apply_theme(&c);
            c.run_ui(Default::default(), |_| {}).textures_delta.clear();
            c
        };
    }
    CTX.with(|c| c.fonts_mut(|f| f.layout_job(body(text, Color32::WHITE))).size().y.ceil())
}

/// Window size in points (card + shadow margin).
pub fn size(c: &Card) -> (f32, f32) {
    let (w, h) = match c {
        Card::Saved(s) => (400.0, 172.0 + s.note.as_ref().map_or(0.0, |n| 8.0 + text_height(&with_icon(n)))),
        Card::Question(q) => (400.0, 128.0 + text_height(&q.body)),
        Card::Info { body, .. } => (400.0, 76.0 + text_height(body)),
    };
    (w + 2.0 * M, h + 2.0 * M)
}

/// Round ghost close button (32 px), top-right of a card.
fn close_button(ui: &mut egui::Ui) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
    if resp.hovered() { ui.painter().circle_filled(r.center(), 16.0, if super::glass_on() { super::GLASS_HOVER } else { pal().hover }); }
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::CLOSE, egui::FontId::proportional(12.0), pal().muted);
    resp.on_hover_text("Close").clicked()
}

/// Round icon action (36 px) for a card's secondary actions.
fn icon_action(ui: &mut egui::Ui, glyph: &str, tip: &str, danger: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::click());
    let hot = resp.is_pointer_button_down_on() || resp.hovered();
    let fill = if !hot { item_fill() } else if super::glass_on() { super::GLASS_HOVER } else { pal().hover };
    ui.painter().circle_filled(r.center(), 20.0, fill);
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(16.0), if danger { super::DANGER } else { pal().text });
    resp.on_hover_text(tip).clicked()
}

fn primary(ui: &mut egui::Ui, label: &str) -> bool {
    let p = pal();
    ui.add(egui::Button::new(RichText::new(label).size(14.0).color(p.on_accent)).fill(p.accent).corner_radius(255).min_size(vec2(0.0, 40.0))).clicked()
}

fn secondary(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(label).size(14.0)).fill(item_fill()).corner_radius(255).min_size(vec2(0.0, 40.0))).clicked()
}

/// True once the card should go away (nobody is touching it).
pub fn expired(c: &Card, hovered: bool) -> bool {
    match c {
        Card::Saved(s) => !hovered && !s.confirm_delete && s.since.elapsed() > LINGER,
        Card::Info { since, .. } => !hovered && since.elapsed() > LINGER,
        Card::Question(_) => false,
    }
}

pub fn ui(ui: &mut egui::Ui, card: &mut Card) -> Vec<Cmd> {
    let mut out = Vec::new();
    let r = ui.max_rect().shrink(M);
    // frosted like Cosmos Taskbar's pop-ups (hosted, the taskbar shows these cards above itself)
    super::surface(ui.painter(), r, super::R_CARD, true);
    ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink2(vec2(20.0, 16.0))), |ui| {
        match card {
            Card::Saved(s) => saved(ui, s, &mut out),
            Card::Question(q) => question(ui, q, &mut out),
            Card::Info { title, body, .. } => {
                ui.horizontal(|ui| {
                    ui.label(bold(title.as_str(), 16.0));
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| { if close_button(ui) { out.push(Cmd::Close); } });
                });
                ui.label(self::body(body, pal().muted));
            }
        }
    });
    let since = match card { Card::Saved(s) => Some(s.since), Card::Info { since, .. } => Some(*since), Card::Question(_) => None };
    if let Some(since) = since {
        let left = LINGER.saturating_sub(since.elapsed());
        ui.ctx().request_repaint_after(left.max(Duration::from_millis(500)));
    }
    out
}

fn saved(ui: &mut egui::Ui, s: &mut Saved, out: &mut Vec<Cmd>) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        // thumbnail (tap: open)
        let tw = 132.0;
        let th = s.thumb.map(|(w, h)| (tw * h as f32 / w.max(1) as f32).min(84.0)).unwrap_or(74.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(tw, th), egui::Sense::click());
        if s.thumb.is_some() {
            let shape = egui::epaint::RectShape::filled(rect, 12.0, Color32::WHITE)
                .with_texture(egui::TextureId::User(THUMB_TEXTURE), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)));
            ui.painter().add(shape);
        } else {
            ui.painter().rect_filled(rect, 12.0, item_fill());
        }
        if s.kind != Kind::Screenshot {
            ui.painter().circle_filled(rect.center(), 18.0, Color32::from_black_alpha(150));
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ic::PLAY, egui::FontId::proportional(16.0), Color32::WHITE);
        }
        if resp.on_hover_text("Open").clicked() { out.push(Cmd::Open); }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                let title = match s.kind { Kind::Video => "Recording saved", Kind::Replay => "Replay saved", Kind::Screenshot => "Screenshot saved" };
                ui.label(bold(title, 16.0));
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| { if close_button(ui) { out.push(Cmd::Close); } });
            });
            let what = if s.kind == Kind::Screenshot { super::size(s.bytes) } else { format!("{} · {}", super::clock(s.secs), super::size(s.bytes)) };
            ui.label(RichText::new(what).color(p.muted).size(13.0));
            let name = s.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            ui.add(egui::Label::new(RichText::new(name).color(p.muted).size(12.0)).truncate());
        });
    });
    if let Some(n) = &s.note {
        ui.add_space(4.0);
        ui.label(body(&with_icon(n), super::WARN));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if s.confirm_delete {
            // the question replaces the row: one clear choice, nothing else to hit by mistake
            ui.label(RichText::new("Move it to the Recycle Bin?").size(14.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if secondary(ui, "Cancel") { s.confirm_delete = false; }
                if ui.add(egui::Button::new(RichText::new("Delete").size(14.0).color(Color32::WHITE)).fill(super::DANGER).corner_radius(255).min_size(vec2(0.0, 40.0))).clicked() {
                    out.push(Cmd::Delete);
                }
            });
            return;
        }
        // one primary action, the rest as round icons (they all fit at 125 % without cutting labels)
        match s.edit_app {
            Some(app) => if primary(ui, &format!("{}  Edit in {}", ic::PEN, app.trim_start_matches("Cosmos "))) { out.push(Cmd::Edit); },
            None => if primary(ui, &format!("{}  Open", ic::PLAY)) { out.push(Cmd::Open); },
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_action(ui, ic::DELETE, "Delete (to the Recycle Bin)", true) { s.confirm_delete = true; }
            if s.share && icon_action(ui, ic::SHARE, "Share with Cosmos Share", false) { out.push(Cmd::Share); }
            if icon_action(ui, ic::FOLDER, if s.files { "Show in Cosmos Files" } else { "Show in folder" }, false) { out.push(Cmd::Reveal); }
            if s.kind == Kind::Screenshot && icon_action(ui, ic::COPY, "Copy", false) { out.push(Cmd::Copy); }
        });
    });
}

fn question(ui: &mut egui::Ui, q: &Question, out: &mut Vec<Cmd>) {
    let p = pal();
    ui.horizontal(|ui| {
        ui.label(RichText::new(ic::WARNING).size(20.0).color(super::WARN));
        ui.label(bold(&q.title, 16.0));
    });
    ui.label(body(&q.body, p.muted));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if primary(ui, &q.yes) { out.push(Cmd::Yes(q.ask)); }
        if secondary(ui, &q.no) { out.push(Cmd::No(q.ask)); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_text_makes_the_card_higher() {
        let h = |t: &str| size(&Card::Info { title: "Cosmos Record".into(), body: t.into(), since: Instant::now() }).1;
        let short = h("Short.");
        let long = h(&"The data specified for the media type is invalid. ".repeat(4));
        assert!(long > short + 30.0, "{short} {long}");
        assert_eq!(h(&"word ".repeat(400)), h(&"word ".repeat(4000)));
    }
}
