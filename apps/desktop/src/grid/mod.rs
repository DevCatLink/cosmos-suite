//! "Replace desktop icons": our own icon grid of the desktop (user + public Desktop + This PC,
//! Recycle Bin…) with real shell icons, selection (click, Ctrl, rubber band, Ctrl+A), open,
//! rename (F2), delete to the Recycle Bin (Del), copy/cut/paste, the shell's right-click menu,
//! drag in/out, and auto-arrange or free placement on the shared home-screen cell grid (one icon
//! per cell, flowing around widgets), saved per display setup.

pub mod dnd;
pub mod shell;

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use egui::{Color32, Pos2, Rect, Stroke, Ui, pos2, vec2};

use crate::cells::{CellGrid, Occ};
use crate::config::{Config, SortBy};
use crate::textures::Tex;
use crate::theme::{self, pal};
pub use shell::Item;

/// Snapshot for the drop target (it can be called while the app is busy).
static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static SELECTED: Mutex<Vec<String>> = Mutex::new(Vec::new());

pub fn item_by_key(k: &str) -> Option<Item> { ITEMS.lock().unwrap().iter().find(|i| i.key == k).cloned() }
pub fn is_selected(k: &str) -> bool { SELECTED.lock().unwrap().iter().any(|s| s == k) }

/// What the grid asks the app to do.
pub enum Act {
    Open(String),
    /// Shell menu for the selection (at the cursor).
    Menu,
    BackgroundMenu,
    /// Alt+Enter
    Properties,
    /// Shift+F10: Windows' own menu for the selection, or for the desktop.
    MoreOptions,
    Rename(String, String),
    Delete,
    Clipboard { cut: bool },
    Paste,
    StartDrag,
    Refresh,
    EditMode,
}

#[derive(Default)]
pub struct Grid {
    pub items: Vec<Item>,
    pub tex: HashMap<String, Tex>,
    requested: HashSet<String>,
    pub selected: HashSet<String>,
    /// (key, text being typed, focus requested yet)
    pub rename: Option<(String, String, bool)>,
    band: Option<Pos2>,
    press: Option<Instant>,
    /// Last laid-out cell rect of each icon (points).
    pub pos: HashMap<String, Rect>,
    /// Icons just moved: they win their cells in the next layout.
    priority: Vec<String>,
    /// File name (lower-case) of an item we just created: rename it once it appears.
    pub rename_new: Option<String>,
    /// Dropped files waiting to appear: (lower-case file name, point, when).
    pub pending: Vec<(String, Pos2, Instant)>,
    pub loaded_ms: f32,
    /// Widgets of a display that is away are here for now: icons that step aside for them aren't
    /// moved for good.
    pub make_way: bool,
}

impl Grid {
    /// Take a new list. Returns the icons nobody shows any more (to be freed).
    #[must_use]
    pub fn set_items(&mut self, mut items: Vec<Item>, sort: SortBy) -> Vec<Tex> {
        // virtual items (This PC, Recycle Bin) first, then folders, then files in the chosen order
        let meta = |i: &Item| i.path.as_ref().and_then(|p| std::fs::metadata(p).ok());
        let key = |i: &Item| -> (bool, bool, String, i64, String) {
            let (ext, num) = match sort {
                SortBy::Type => (i.path.as_ref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default(), 0),
                // newest and largest first
                SortBy::Date => (String::new(), -meta(i).and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)),
                SortBy::Size => (String::new(), -(meta(i).map(|m| m.len()).unwrap_or(0) as i64)),
                SortBy::Name => (String::new(), 0),
            };
            (i.path.is_some(), !i.folder, ext, num, i.name.to_lowercase())
        };
        items.sort_by_cached_key(key);
        // a just-created "New folder" goes straight into rename
        if let Some(n) = self.rename_new.take() {
            if let Some(it) = items.iter().find(|i| i.path.as_ref().and_then(|p| p.file_name()).is_some_and(|f| f.to_string_lossy().to_lowercase() == n)) {
                self.selected = [it.key.clone()].into_iter().collect();
                self.rename = Some((it.key.clone(), it.name.clone(), false));
            } else { self.rename_new = Some(n); }
        }
        let keys: HashSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        self.selected.retain(|k| keys.contains(k.as_str()));
        let gone = self.tex.extract_if(|k, _| !keys.contains(k.as_str())).map(|t| t.1).collect();
        if self.rename.as_ref().is_some_and(|r| !keys.contains(r.0.as_str())) { self.rename = None; }
        self.requested.retain(|k| keys.contains(k.as_str()));
        *ITEMS.lock().unwrap() = items.clone();
        self.items = items;
        self.sync_selection();
        gone
    }

    fn sync_selection(&self) { *SELECTED.lock().unwrap() = self.selected.iter().cloned().collect(); }

    /// Items whose icon still has to be loaded (marks them requested).
    pub fn wanted_icons(&mut self) -> Vec<Item> {
        let out: Vec<Item> = self.items.iter().filter(|i| !self.requested.contains(&i.key)).cloned().collect();
        for i in &out { self.requested.insert(i.key.clone()); }
        out
    }

    /// Forget an icon so it reloads (shell said the item changed).
    pub fn invalidate_icons(&mut self) { self.requested.clear(); }

    pub fn selection(&self) -> Vec<&Item> { self.items.iter().filter(|i| self.selected.contains(&i.key)).collect() }

    pub fn start_rename(&mut self) {
        if let Some(it) = self.selection().first().filter(|i| i.can_rename) {
            self.rename = Some((it.key.clone(), it.name.clone(), false));
        }
    }

    /// Compute which cell every icon takes on the shared home-screen grid. Cells taken by widgets
    /// (`occ`) are skipped: auto-arrange flows around them, saved icons under a widget move to
    /// the nearest free cell.
    fn layout(&mut self, cfg: &mut Config, sig: &str, g: &CellGrid, occ: &Occ) {
        let mut used: HashSet<(i32, i32)> = HashSet::new();
        let free = |c: i32, r: i32, used: &HashSet<(i32, i32)>| !occ.taken(c, r) && !used.contains(&(c, r));
        self.pos.clear();
        let saved = cfg.icon_cells.entry(sig.to_string()).or_default();
        // dropped files appear where they were dropped
        let now = Instant::now();
        self.pending.retain(|p| now.duration_since(p.2).as_secs() < 30);
        for it in &self.items {
            let fname = it.path.as_ref().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().to_lowercase());
            if let Some(i) = self.pending.iter().position(|p| Some(&p.0) == fname.as_ref()) {
                let p = self.pending.remove(i);
                let (c, r) = g.at(p.1);
                saved.insert(it.key.clone(), [c, r]);
                self.priority.push(it.key.clone());
            }
        }
        let place = |key: &str, c: i32, r: i32, used: &mut HashSet<(i32, i32)>, pos: &mut HashMap<String, Rect>| {
            used.insert((c, r));
            pos.insert(key.to_string(), g.rect(c, r, 1, 1));
        };
        if !cfg.auto_arrange {
            // just-moved icons first, so they win their cells; the others step aside
            let mut order: Vec<&Item> = self.items.iter().filter(|i| self.priority.contains(&i.key)).collect();
            order.extend(self.items.iter().filter(|i| !self.priority.contains(&i.key)));
            for it in order {
                let Some(&[c, r]) = saved.get(&it.key) else { continue };
                let (c, r) = (c.clamp(0, g.cols - 1), r.clamp(0, g.rows - 1));
                let spot = if free(c, r, &used) { Some((c, r)) } else {
                    (0..g.cols).flat_map(|x| (0..g.rows).map(move |y| (x, y))).filter(|&(x, y)| free(x, y, &used))
                        .min_by_key(|&(x, y)| (x - c).pow(2) + (y - r).pow(2))
                };
                if let Some((c, r)) = spot {
                    place(&it.key, c, r, &mut used, &mut self.pos);
                    if !self.make_way { saved.insert(it.key.clone(), [c, r]); }
                }
            }
        }
        // the rest: column by column from the top left, like Explorer
        let mut slots = (0..g.cols).flat_map(|c| (0..g.rows).map(move |r| (c, r)));
        for it in &self.items {
            if self.pos.contains_key(&it.key) { continue; }
            let Some((c, r)) = slots.by_ref().find(|&(c, r)| free(c, r, &used)) else { break };
            place(&it.key, c, r, &mut used, &mut self.pos);
            if !cfg.auto_arrange { saved.insert(it.key.clone(), [c, r]); }
        }
    }

    /// Move the selection so the first selected icon lands in the cell under `to`.
    pub fn move_selection(&mut self, cfg: &mut Config, sig: &str, g: &CellGrid, to: Pos2) {
        let sel: Vec<String> = self.selection().iter().map(|i| i.key.clone()).collect();
        let Some(anchor) = sel.first().and_then(|k| self.pos.get(k)).map(|r| g.at(r.center())) else { return };
        let saved = cfg.icon_cells.entry(sig.to_string()).or_default();
        if cfg.auto_arrange {
            // dragging an icon switches to free placement, keeping everything else where it is
            cfg.auto_arrange = false;
            for (k, r) in &self.pos { let (c, rr) = g.at(r.center()); saved.insert(k.clone(), [c, rr]); }
        }
        let (tc, tr) = g.at(to);
        let (dc, dr) = (tc - anchor.0, tr - anchor.1);
        for k in &sel {
            if let Some(r) = self.pos.get(k) {
                let (c, rr) = g.at(r.center());
                saved.insert(k.clone(), [(c + dc).clamp(0, g.cols - 1), (rr + dr).clamp(0, g.rows - 1)]);
            }
        }
        self.priority = sel;
    }

    /// Draw the grid and handle its input. `area` = the monitor's work area (points).
    #[allow(clippy::too_many_arguments)]
    pub fn ui(&mut self, ui: &mut Ui, cfg: &mut Config, sig: &str, g: &CellGrid, occ: &Occ, editing: bool, acts: &mut Vec<Act>) {
        self.layout(cfg, sig, g, occ);
        let p = pal();
        // keys belong to a text field that has the focus now, also the Enter that ends its input
        let typing = self.rename.is_some() || ui.ctx().egui_wants_keyboard_input();
        // the icon (and its two-line label) must fit in one cell
        let isz = (cfg.icon_size as f32).min(g.cell - 44.0).max(24.0);
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl, i.modifiers.shift));

        // empty space: deselect, background menu, rubber band, long-press → edit mode
        let bg = ui.interact(ui.max_rect(), ui.scope_id().with("desk-bg"), egui::Sense::click_and_drag());
        if bg.is_pointer_button_down_on() && !bg.dragged() {
            let t = *self.press.get_or_insert_with(Instant::now);
            if t.elapsed().as_millis() > 650 && ui.input(|i| i.pointer.primary_down()) { self.press = None; acts.push(Act::EditMode); }
            else { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
        } else { self.press = None; }
        if bg.clicked() {
            if !ctrl { self.selected.clear(); }
            self.commit_rename(acts);
        }
        if bg.secondary_clicked() { self.selected.clear(); acts.push(Act::BackgroundMenu); }
        if bg.drag_started() && !editing { self.band = bg.interact_pointer_pos(); if !ctrl { self.selected.clear(); } }
        let band_rect = self.band.zip(ui.input(|i| i.pointer.interact_pos())).map(|(a, b)| Rect::from_two_pos(a, b));
        if bg.drag_stopped() { self.band = None; }

        let hover_target = dnd::HOVER.lock().unwrap().clone();
        let mut zones = Vec::with_capacity(self.items.len());
        let mut open = None;
        let mut sel_changed = false;
        let mut commit = false;
        for it in &self.items {
            let Some(&r) = self.pos.get(&it.key) else { continue };
            zones.push((r, it.key.clone()));
            let resp = ui.interact(r, ui.scope_id().with(("icon", &it.key)), egui::Sense::click_and_drag());
            let selected = self.selected.contains(&it.key);
            if let Some(b) = band_rect && b.intersects(r.shrink(10.0)) && !selected { self.selected.insert(it.key.clone()); sel_changed = true; }
            if resp.clicked() {
                if ctrl { if !self.selected.remove(&it.key) { self.selected.insert(it.key.clone()); } }
                else if !(shift && selected) { self.selected.clear(); self.selected.insert(it.key.clone()); }
                sel_changed = true;
                if self.rename.as_ref().is_some_and(|r| r.0 != it.key) { commit = true; }
            }
            if resp.double_clicked() { open = Some(it.key.clone()); }
            if resp.secondary_clicked() {
                if !selected { self.selected.clear(); self.selected.insert(it.key.clone()); sel_changed = true; }
                acts.push(Act::Menu);
            }
            if resp.drag_started() && !editing {
                if !selected { self.selected.clear(); self.selected.insert(it.key.clone()); sel_changed = true; }
                acts.push(Act::StartDrag);
            }
            // draw
            let selected = self.selected.contains(&it.key);
            let target = hover_target.as_deref() == Some(it.key.as_str());
            let fill = if target { p.accent.gamma_multiply(0.5) } else if selected { p.accent.gamma_multiply(0.32) } else if resp.hovered() { Color32::from_white_alpha(22) } else { Color32::TRANSPARENT };
            if fill != Color32::TRANSPARENT { ui.painter().rect(r.shrink(2.0), 12.0, fill, if selected { Stroke::new(1.0, p.accent.gamma_multiply(0.8)) } else { Stroke::NONE }, egui::StrokeKind::Inside); }
            let ir = Rect::from_min_size(pos2(r.center().x - isz / 2.0, r.top() + 6.0), vec2(isz, isz));
            if let Some(t) = self.tex.get(&it.key) {
                // keep the image's aspect inside the icon box (thumbnails can be wide)
                let s = (isz / t.w as f32).min(isz / t.h as f32);
                let sz = vec2(t.w as f32 * s, t.h as f32 * s);
                let ir = Rect::from_center_size(ir.center(), sz);
                egui::Image::new((t.id, sz)).paint_at(ui, ir);
            }
            let label_r = Rect::from_min_max(pos2(r.left() + 4.0, ir.bottom() + 4.0), pos2(r.right() - 4.0, r.bottom()));
            if self.rename.as_ref().is_some_and(|x| x.0 == it.key) {
                let (_, text, focused) = self.rename.as_mut().unwrap();
                let te = egui::TextEdit::singleline(text).font(theme::font(13.0)).align(egui::Align2::CENTER_CENTER).margin(egui::Margin::symmetric(4, 2));
                let out = ui.put(Rect::from_min_size(label_r.min, vec2(label_r.width(), 22.0)), te);
                if !*focused {
                    out.request_focus();
                    *focused = true;
                    // select the name without its extension, like Explorer
                    let stem = if it.folder { text.chars().count() } else { text.rfind('.').filter(|i| *i > 0).map(|i| text[..i].chars().count()).unwrap_or(text.chars().count()) };
                    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), out.id).unwrap_or_default();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(stem))));
                    st.store(ui.ctx(), out.id);
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) { self.rename = None; }
                else if out.lost_focus() { commit = true; }
            } else {
                label(ui, label_r, &it.name, selected);
            }
        }
        if commit { self.commit_rename(acts); }
        if let Some(k) = open { acts.push(Act::Open(k)); }
        if let Some(b) = band_rect && self.band.is_some() {
            ui.painter().rect(b, 4.0, p.accent.gamma_multiply(0.18), Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
        }
        *dnd::ZONES.lock().unwrap() = zones;

        // keyboard (only when no text field has focus)
        if !typing {
            ui.input(|i| {
                let k = |key| i.key_pressed(key);
                if k(egui::Key::Delete) && !self.selected.is_empty() { acts.push(Act::Delete); }
                if k(egui::Key::Enter) && i.modifiers.alt { if !self.selected.is_empty() { acts.push(Act::Properties); } }
                else if k(egui::Key::Enter) { for s in &self.selected { acts.push(Act::Open(s.clone())); } }
                if k(egui::Key::F5) { acts.push(Act::Refresh); }
                if k(egui::Key::F10) && i.modifiers.shift { acts.push(Act::MoreOptions); }
                if i.modifiers.ctrl && k(egui::Key::A) { self.selected = self.items.iter().map(|i| i.key.clone()).collect(); sel_changed = true; }
                if i.modifiers.ctrl && (k(egui::Key::C) || k(egui::Key::X)) && !self.selected.is_empty() { acts.push(Act::Clipboard { cut: k(egui::Key::X) }); }
                if i.modifiers.ctrl && k(egui::Key::V) { acts.push(Act::Paste); }
            });
        }
        if !typing && ui.input(|i| i.key_pressed(egui::Key::F2)) { self.start_rename(); }
        if sel_changed { self.sync_selection(); }
    }

    fn commit_rename(&mut self, acts: &mut Vec<Act>) {
        if let Some((key, text, _)) = self.rename.take() {
            let old = self.items.iter().find(|i| i.key == key).map(|i| i.name.clone()).unwrap_or_default();
            let t = text.trim().to_string();
            if !t.is_empty() && t != old { acts.push(Act::Rename(key, t)); }
        }
    }
}

/// Two-line centred label with a soft shadow (readable on any wallpaper).
fn label(ui: &Ui, r: Rect, text: &str, selected: bool) {
    let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat { font_id: theme::font(13.0), color: Color32::WHITE, ..Default::default() });
    job.wrap = egui::text::TextWrapping { max_width: r.width(), max_rows: if selected { 4 } else { 2 }, break_anywhere: true, overflow_character: Some('…') };
    job.halign = egui::Align::Center;
    let g = ui.painter().layout_job(job);
    let pos = pos2(r.center().x, r.top());
    ui.painter().galley_with_override_text_color(pos + vec2(0.0, 1.0), g.clone(), Color32::from_black_alpha(200));
    ui.painter().galley(pos, g, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame with these keys pressed; returns what the grid asked for.
    fn frame(ctx: &egui::Context, grid: &mut Grid, cfg: &mut Config, keys: &[(egui::Key, egui::Modifiers)]) -> Vec<Act> {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        let modifiers = keys.first().map(|k| k.1).unwrap_or_default();
        let events = std::iter::once(egui::Event::ModifiersChanged(modifiers))
            .chain(keys.iter().map(|&(key, modifiers)| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers })).collect();
        let raw = egui::RawInput { screen_rect: Some(r), events, focused: true, ..Default::default() };
        let mut acts = Vec::new();
        let g = CellGrid::new(r, Default::default());
        ctx.run_ui(raw, |ui| grid.ui(ui, cfg, "x", &g, &Occ::new(g.cols, g.rows), false, &mut acts)).textures_delta.clear();
        acts
    }

    fn setup() -> (egui::Context, Grid, Config) {
        let ctx = egui::Context::default();
        crate::theme::apply_theme(&ctx);
        let it = Item { key: "a".into(), name: "a.txt".into(), path: Some("C:\\a.txt".into()), pidl: vec![0, 0], folder: false, can_rename: true };
        let mut g = Grid::default();
        assert!(g.set_items(vec![it], SortBy::Name).is_empty());
        g.selected.insert("a".into());
        (ctx, g, Config::default())
    }

    #[test]
    fn enter_after_renaming_doesnt_open_the_file() {
        let (ctx, mut g, mut cfg) = setup();
        g.start_rename();
        frame(&ctx, &mut g, &mut cfg, &[]);
        frame(&ctx, &mut g, &mut cfg, &[]);
        g.rename.as_mut().unwrap().1 = "b.txt".into();
        let acts = frame(&ctx, &mut g, &mut cfg, &[(egui::Key::Enter, egui::Modifiers::NONE)]);
        assert!(matches!(&acts[..], [Act::Rename(k, n)] if k == "a" && n == "b.txt"), "{} actions", acts.len());
        assert!(matches!(&frame(&ctx, &mut g, &mut cfg, &[(egui::Key::Enter, egui::Modifiers::NONE)])[..], [Act::Open(k)] if k == "a"));
        assert!(matches!(&frame(&ctx, &mut g, &mut cfg, &[(egui::Key::Enter, egui::Modifiers::ALT)])[..], [Act::Properties]));
        assert!(matches!(&frame(&ctx, &mut g, &mut cfg, &[(egui::Key::C, egui::Modifiers::CTRL)])[..], [Act::Clipboard { cut: false }]));
    }

    #[test]
    fn a_file_that_disappears_ends_its_renaming_and_frees_its_icon() {
        let (_, mut g, _) = setup();
        g.start_rename();
        g.tex.insert("a".into(), Tex { id: egui::TextureId::User(1), w: 1, h: 1 });
        assert_eq!(g.set_items(Vec::new(), SortBy::Name).len(), 1);
        assert!(g.rename.is_none() && g.selected.is_empty() && g.tex.is_empty());
    }
}
