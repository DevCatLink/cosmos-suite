//! Search: photos by what's in them, PDFs and documents by their text, through Cosmos Index (on
//! this device). A search starts on Enter, never while typing: the query server loads its models on
//! demand and leaves again by itself. Without Cosmos Index the widget is not offered.
//!
//! The client blocks (starting the server can take seconds), so requests run on a worker of
//! their own; `State::seq` drops an answer that a newer search has overtaken.

use std::path::{Path, PathBuf};

use egui::{Align2, Color32, Rect, Ui, pos2, vec2};
use galaxy_index_client as gi;

use crate::config::WidgetCfg;
use crate::jobs::{Update, send};
use crate::theme::{self, ic, pal};
use crate::widgets::{Action, Data};

const LIMIT: usize = 30;
const PILL_H: f32 = 40.0;
const ROW_H: f32 = 46.0;

#[derive(Clone, Debug)]
pub struct Hit { pub name: String, pub path: PathBuf, pub why: String, pub image: bool, pub thumb: Option<PathBuf> }

/// One search widget's text and results (not saved).
#[derive(Default)]
pub struct State {
    pub query: String,
    pub seq: u32,
    pub busy: bool,
    pub hits: Vec<Hit>,
    /// Shown instead of results ("Nothing found", or why it didn't work).
    pub note: Option<String>,
}

impl State {
    /// Back to the empty search box; an answer still on its way is ignored.
    pub fn clear(&mut self) { *self = State { seq: self.seq.wrapping_add(1), ..Default::default() }; }
}

pub fn installed() -> bool { gi::index_exe().is_some() }

pub fn icon_key(p: &Path) -> String { format!("search:{}", p.to_string_lossy().to_lowercase()) }

/// Run a search (worker thread).
pub fn run(id: u32, seq: u32, query: String) {
    let r = gi::search(&query, &[], LIMIT).map_err(|e| e.to_string()).map(|hits| {
        hits.into_iter().filter(|h| h.path.is_file()).map(|h| Hit {
            name: h.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            why: h.reason_label().unwrap_or_default().to_string(),
            image: h.kind == gi::Kind::Image,
            thumb: h.thumb.filter(|t| t.is_file()),
            path: h.path,
        }).collect()
    });
    send(Update::Search { id, seq, r });
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &mut Data, out: &mut Vec<Action>) {
    let p = pal();
    let Data { search, icons, .. } = d;
    let st = search.entry(w.id).or_default();

    let pill = Rect::from_min_size(r.min, vec2(r.width(), PILL_H));
    ui.painter().rect_filled(pill, PILL_H / 2.0, Color32::from_white_alpha(24));
    ui.painter().text(pill.left_center() + vec2(16.0, 0.0), Align2::LEFT_CENTER, ic::SEARCH, theme::font(15.0), p.text);
    let has_text = !st.query.is_empty();
    let text_r = Rect::from_min_max(pill.min + vec2(42.0, 2.0), pill.max - vec2(if has_text { 44.0 } else { 16.0 }, 2.0));
    let edit = egui::TextEdit::singleline(&mut st.query)
        .id_salt(("search-text", w.id))
        .frame(egui::Frame::NONE)
        .hint_text(egui::RichText::new("Search photos and documents").color(p.muted))
        .font(egui::FontId::proportional(14.5))
        .align(egui::Align2::LEFT_CENTER)
        .background_color(Color32::TRANSPARENT);
    let te = ui.put(text_r, edit);
    let enter = te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if enter && !st.query.trim().is_empty() {
        st.seq = st.seq.wrapping_add(1);
        st.busy = true;
        st.note = None;
        out.push(Action::Search { id: w.id, seq: st.seq, query: st.query.trim().to_string() });
    }
    if has_text {
        let x = super::round_button(ui, pill.right_center() - vec2(PILL_H / 2.0, 0.0), 13.0, "\u{E711}", false);
        if x.clicked() { st.clear(); }
        x.on_hover_text("Clear");
    }

    let body = Rect::from_min_max(pos2(r.left(), pill.bottom() + 10.0), r.max);
    if body.height() < 18.0 { return; }
    let msg = if st.busy { Some("Searching…") } else if let Some(n) = &st.note { Some(n.as_str()) }
        else if st.hits.is_empty() { Some("Describe a photo or type words from a document, then press Enter.") } else { None };
    if let Some(m) = msg {
        let g = ui.painter().layout(m.to_string(), theme::font(13.0), p.muted, body.width() - 8.0);
        ui.painter().with_clip_rect(body.intersect(ui.clip_rect())).galley(body.min + vec2(4.0, 4.0), g, p.muted);
        return;
    }
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt(("search-hits", w.id)));
    child.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().id_salt(("search-scroll", w.id)).auto_shrink([false, false]).show_rows(&mut child, ROW_H, st.hits.len(), |ui, range| {
        for h in &st.hits[range] {
            let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), egui::Sense::click());
            if resp.hovered() { ui.painter().rect_filled(row, 12.0, Color32::from_white_alpha(20)); }
            let ir = Rect::from_center_size(pos2(row.left() + 24.0, row.center().y), vec2(34.0, 34.0));
            match icons.get(&icon_key(&h.path)) {
                Some(t) => {
                    // photos fill the square, document icons keep their shape
                    let a = t.w as f32 / t.h.max(1) as f32;
                    let uv = if h.image { vec2((1.0 / a).min(1.0), a.min(1.0)) } else { vec2(1.0, 1.0) };
                    egui::Image::new((t.id, ir.size())).uv(Rect::from_center_size(pos2(0.5, 0.5), uv)).corner_radius(if h.image { 8 } else { 0 }).paint_at(ui, ir);
                }
                None => { ui.painter().rect_filled(ir, 8.0, Color32::from_white_alpha(18)); }
            }
            let (x, tw) = (row.left() + 50.0, row.width() - 60.0);
            let two = !h.why.is_empty();
            theme::text_fit(ui.painter(), pos2(x, row.center().y - if two { 8.0 } else { 0.0 }), Align2::LEFT_CENTER, &h.name, theme::font(14.0), p.text, tw);
            if two { theme::text_fit(ui.painter(), pos2(x, row.center().y + 10.0), Align2::LEFT_CENTER, &h.why, theme::font(12.0), p.muted, tw); }
            if resp.clicked() { out.push(if h.image { super::photo::open(&h.path) } else { Action::Open(h.path.to_string_lossy().to_string()) }); }
            if resp.secondary_clicked() { out.push(super::recent::show_in_folder(&h.path)); }
            resp.on_hover_text(format!("{}\nRight-click: show in folder", h.path.display()));
        }
    });
}
