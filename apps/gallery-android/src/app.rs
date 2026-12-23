//! Cosmos Gallery screens. Three sections (Pictures · Albums · Settings) in a One UI bottom bar;
//! the viewer covers everything. Layout adapts to width:
//! - cover (Z Flip FlexWindow ≈ 360 × 400 pt): a strip of recent photos, tap to view, nothing else;
//! - phone: grid columns follow the width (pinch to change density);
//! - wide (≥ 600 pt): albums list and the open album side by side.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, RichText, Sense, Stroke, Ui, UiBuilder};
use galaxykit::icons::{self, Icon};
use galaxykit::jvm::ui_call;
use galaxykit::theme::*;
use galaxykit::widgets::*;
use galaxykit::{Kit, MenuItem};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::media::{self, Library, Loader};
use crate::thumbs::{Cache, Req};
use crate::viewer::{Action, Viewer};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page { Pictures, Albums, Album(usize), Settings, More, Debug, About }

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Settings { show_videos: bool, show_screenshots: bool, density: u8 }

impl Default for Settings { fn default() -> Self { Settings { show_videos: true, show_screenshots: true, density: 4 } } }

/// Grid layout cache for the virtualised Pictures/album grids.
#[derive(Default)]
struct Grid { key: (usize, u32, u8, bool, usize), rows: Vec<Row>, height: f32, cell: f32 }

#[derive(Clone, Copy)]
enum Row { Header { y: f32, day: i32 }, Cells { y: f32, start: usize, n: usize } }

pub struct App {
    kit: Kit,
    files: PathBuf,
    s: Settings,
    lib: Library,
    loader: Loader,
    loaded_once: bool,
    query_ms: u128,
    perms: (bool, bool), // (full, partial)
    page: Page,
    back: Vec<Page>,
    pictures: Vec<u32>,
    grid: Grid,
    album_grid: Grid,
    thumbs: Cache,
    full: Cache,
    viewer: Option<Viewer>,
    select: Option<HashSet<i64>>,
    pinch: f32,
    pending_delete: Vec<String>,
    offset_ms: i64,
}

impl App {
    pub fn new(files: PathBuf) -> App {
        let s = std::fs::read(files.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let offset_ms = ui_call("tz", json!({}))["offset_ms"].as_i64().unwrap_or(0);
        let mut a = App {
            kit: Kit::default(), files, s, lib: Library::default(), loader: Loader::default(), loaded_once: false, query_ms: 0,
            perms: (false, false), page: Page::Pictures, back: Vec::new(), pictures: Vec::new(), grid: Grid::default(),
            album_grid: Grid::default(),
            thumbs: Cache::new("thumb", 2, 40 << 20, 12),
            full: Cache::new("decode", 1, 72 << 20, 1),
            viewer: None, select: None, pinch: 1.0, pending_delete: Vec::new(), offset_ms,
        };
        a.check_perms();
        a
    }

    fn save(&self) {
        // never half a file, or the next start would forget everything
        let (p, tmp) = (self.files.join("settings.json"), self.files.join("settings.tmp"));
        if std::fs::write(&tmp, serde_json::to_vec(&self.s).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, &p); }
    }

    fn check_perms(&mut self) {
        let p = ui_call("media_perms", json!({}));
        let new = (p["full"].as_bool().unwrap_or(false), p["partial"].as_bool().unwrap_or(false));
        let changed = new != self.perms;
        self.perms = new;
        if (new.0 || new.1) && (changed || !self.loaded_once) { self.loader.start(); }
    }

    fn rebuild_pictures(&mut self) {
        let (v, sc) = (self.s.show_videos, self.s.show_screenshots);
        self.pictures = self.lib.items.iter().enumerate()
            .filter(|(_, it)| (v || !it.video) && (sc || !self.lib.is_screenshot(it)))
            .map(|(i, _)| i as u32).collect();
        self.grid.key.0 = usize::MAX; // relayout
        self.album_grid.key.0 = usize::MAX;
    }

    fn go(&mut self, p: Page) { if self.page != p { self.back.push(self.page); self.page = p; } }

    fn section(&self) -> usize {
        match self.page { Page::Pictures => 0, Page::Albums | Page::Album(_) => 1, _ => 2 }
    }

    fn open_viewer(&mut self, list: Vec<u32>, pos: usize) {
        self.kit.text.end();
        self.viewer = Some(Viewer::new(list, pos));
    }

    /// One walk over the library (looking up every id on its own takes seconds for thousands of items).
    fn items_of(&self, ids: &[i64]) -> Vec<&media::Item> {
        let ids: HashSet<i64> = ids.iter().copied().collect();
        self.lib.items.iter().filter(|i| ids.contains(&i.id)).collect()
    }

    fn uris(&self, ids: &[i64]) -> Vec<String> { self.items_of(ids).iter().map(|i| i.uri()).collect() }

    fn mime_of(&self, ids: &[i64]) -> &'static str {
        let items = self.items_of(ids);
        if items.iter().all(|i| !i.video) { "image/*" } else if items.iter().all(|i| i.video) { "video/*" } else { "*/*" }
    }

    fn act_on(&mut self, ids: Vec<i64>, what: &str) {
        if ids.is_empty() { return; }
        let uris = self.uris(&ids);
        match what {
            "send" => { ui_call("link_send", json!({ "uris": uris, "open": false })); }
            "open_laptop" => { ui_call("link_send", json!({ "uris": uris, "open": true })); }
            "share" => { ui_call("share", json!({ "uris": uris, "mime": self.mime_of(&ids) })); }
            "delete" => {
                let n = uris.len();
                self.pending_delete = uris;
                let what = if n == 1 { "this item".to_string() } else { format!("{n} items") };
                self.kit.confirm("delete", &format!("Delete {what}?"), "It's removed from this phone for good. Android asks once more.", "Delete", true);
            }
            _ => {}
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 1.0] }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        for ev in self.kit.begin(&ctx) {
            match ev["ev"].as_str() {
                Some("media_changed") => self.loader.start(),
                Some("perms") => { self.check_perms(); if self.perms.0 || self.perms.1 { self.loader.start(); } } // "some" can be another selection
                Some("resumed") => self.check_perms(), // allowed in Android's settings
                Some("deleted") => {
                    if ev["ok"].as_bool() == Some(true) { self.select = None; self.kit.toast("Deleted"); }
                    else if ev["failed"].as_bool() == Some(true) { self.kit.toast("Android couldn't delete that many at once. Select fewer."); }
                    self.loader.start();
                }
                _ => {}
            }
        }
        if let Some((lib, ms)) = self.loader.take() {
            let old = self.viewer.as_ref().map(|v| v.ids(&self.lib));
            // albums are re-sorted by size on every load: keep the open one open, wherever it moved to
            for p in self.back.iter_mut().chain(std::iter::once(&mut self.page)) {
                if let Page::Album(i) = *p { *p = lib.find_album(self.lib.albums.get(i)).map_or(Page::Albums, Page::Album); }
            }
            self.lib = lib;
            self.query_ms = ms;
            self.loaded_once = true;
            let alive: HashMap<i64, u64> = self.lib.items.iter().map(|i| (i.id, i.version())).collect();
            self.thumbs.keep(&alive);
            self.full.keep(&alive);
            if let (Some(v), Some(old)) = (self.viewer.as_mut(), old) {
                v.remap(&old, &self.lib);
                if v.list.is_empty() { self.viewer = None; }
            }
            if let Some(sel) = &mut self.select { sel.retain(|id| alive.contains_key(id)); }
            self.rebuild_pictures();
        }
        self.thumbs.pump(&ctx);
        self.full.pump(&ctx);

        if self.kit.back(&ctx) {
            if self.viewer.is_some() { self.viewer = None; }
            else if self.select.is_some() { self.select = None; }
            else if let Some(p) = self.back.pop() { self.page = p; }
            else if self.page != Page::Pictures { self.page = Page::Pictures; }
            else { ui_call("finish", json!({})); }
        }

        let sc = self.kit.screen(&ctx);
        let content = self.kit.content(&ctx);
        let ppp = ctx.pixels_per_point();

        if let Some(mut v) = self.viewer.take() {
            v.want(&self.lib, &mut self.full, &mut self.thumbs, ctx.content_rect().size().max_elem() * ppp);
            let act = v.ui(ui, &self.lib, &mut self.full, &mut self.thumbs, self.kit.insets, sc.cover);
            let id = v.current(&self.lib).map(|i| i.id);
            let mut keep = true;
            match act {
                Some(Action::Close) => keep = false,
                Some(Action::Play) => if let Some(it) = v.current(&self.lib) {
                    ui_call("play", json!({ "uri": it.uri(), "title": it.name.to_string() }));
                },
                Some(Action::Menu(at)) => self.kit.menu("viewer", at, vec![
                    MenuItem::new("details", if v.details { "Hide details" } else { "Details" }, Icon::Info),
                    MenuItem::new("open_with", "Open in another app", Icon::Open),
                ]),
                Some(a) => if let Some(id) = id {
                    let what = match a { Action::SendLaptop => "send", Action::OpenLaptop => "open_laptop", Action::Share => "share", _ => "delete" };
                    self.act_on(vec![id], what);
                },
                None => {}
            }
            if keep { self.viewer = Some(v); }
        } else if !self.perms.0 && !self.perms.1 {
            self.area(ui, content, |s, ui| s.ask_access(ui));
        } else if sc.cover {
            self.area(ui, content.shrink2(vec2(12.0, 8.0)), |s, ui| s.cover(ui));
        } else {
            let nav_h = 64.0;
            let main = Rect::from_min_max(content.min, pos2(content.right(), content.bottom() - nav_h));
            let bar = Rect::from_min_max(pos2(content.left() + 8.0, main.bottom()), pos2(content.right() - 8.0, content.bottom()));
            self.area(ui, main.shrink2(vec2(14.0, 6.0)), |s, ui| s.page(ui, sc.wide, ppp));
            if self.select.is_some() {
                self.area(ui, bar, |s, ui| s.selection_bar(ui));
            } else {
                self.area(ui, bar, |s, ui| {
                    let items = [(Icon::Photo, "Pictures"), (Icon::Album, "Albums"), (Icon::Gear, "Settings")];
                    if let Some(i) = nav_bar(ui, &items, s.section()) {
                        s.back.clear();
                        s.page = [Page::Pictures, Page::Albums, Page::Settings][i];
                    }
                });
            }
        }

        let o = self.kit.end(&ctx);
        if let Some((tag, id)) = o.menu {
            if tag == "viewer" {
                if let Some(v) = &mut self.viewer {
                    match id.as_str() {
                        "details" => v.details = !v.details,
                        "open_with" => if let Some(it) = v.current(&self.lib) { ui_call("open_with", json!({ "uri": it.uri(), "mime": it.mime.to_string() })); },
                        _ => {}
                    }
                }
            } else if tag == "grid" {
                match id.as_str() {
                    "select" => self.select = Some(HashSet::new()),
                    "refresh" => self.loader.start(),
                    _ => {}
                }
            }
        }
        if let Some((tag, ok)) = o.dialog {
            if tag == "delete" && ok && !self.pending_delete.is_empty() {
                ui_call("delete", json!({ "uris": std::mem::take(&mut self.pending_delete) }));
            }
        }
    }
}

// ====================================================================== pages

impl App {
    fn area(&mut self, ui: &mut Ui, r: Rect, f: impl FnOnce(&mut Self, &mut Ui)) {
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| { ui.set_clip_rect(r); f(self, ui) });
    }

    fn scroll(&mut self, ui: &mut Ui, id: &str, f: impl FnOnce(&mut Self, &mut Ui)) {
        egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
            column(ui, 720.0, |ui| f(self, ui));
            ui.add_space(16.0);
        });
    }

    fn page(&mut self, ui: &mut Ui, wide: bool, ppp: f32) {
        match self.page {
            Page::Pictures => self.pictures_page(ui, ppp),
            Page::Albums if wide => self.albums_wide(ui, ppp, None),
            Page::Album(i) if wide => self.albums_wide(ui, ppp, Some(i)),
            Page::Albums => self.scroll(ui, "albums", |s, ui| s.albums(ui, ppp, None)),
            Page::Album(i) => self.album_page(ui, i, ppp, true),
            Page::Settings => self.scroll(ui, "settings", |s, ui| s.settings(ui)),
            Page::More => self.scroll(ui, "more", |s, ui| s.more(ui)),
            Page::Debug => self.scroll(ui, "debug", |s, ui| s.debug(ui)),
            Page::About => self.scroll(ui, "about", |s, ui| s.about(ui)),
        }
    }

    fn ask_access(&mut self, ui: &mut Ui) {
        column(ui, 520.0, |ui| {
            ui.add_space(60.0);
            empty(ui, Icon::Photo, "Your photos and videos", "Cosmos Gallery needs access to show them. Nothing leaves your phone unless you send it.");
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                if primary(ui, "Allow access").clicked() { ui_call("media_request", json!({})); }
                ui.add_space(8.0);
                if flat_button(ui, "Open app settings").clicked() { ui_call("app_settings", json!({})); }
            });
        });
    }

    fn title_row(&mut self, ui: &mut Ui, title: &str, sub: &str, menu: bool) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(title).size(28.0).strong());
                if !sub.is_empty() { ui.label(RichText::new(sub).color(MUTED).size(14.0)); }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if menu {
                    let r = icon_button(ui, Icon::More, 44.0);
                    if r.clicked() {
                        self.kit.menu("grid", r.rect.left_bottom(), vec![
                            MenuItem::new("select", "Select", Icon::Select),
                            MenuItem::new("refresh", "Refresh", Icon::Refresh),
                        ]);
                    }
                }
                if self.kit.update.ready() && chip(ui, "Update ready").clicked() { self.go(Page::More); }
            });
        });
        ui.add_space(6.0);
    }

    fn pictures_page(&mut self, ui: &mut Ui, ppp: f32) {
        let n = self.pictures.len();
        let sub = if !self.loaded_once { "Loading…".to_string() } else { format!("{n} items") };
        self.title_row(ui, "Pictures", &sub, true);
        if self.perms.1 && !self.perms.0 {
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
            ui.painter().rect_filled(r, CornerRadius::same(R_ITEM), ACCENT_BG);
            text1(ui.painter(), pos2(r.left() + 14.0, r.center().y - 10.0), "You allowed only some photos · Tap to allow all", 15.0, ACCENT_TEXT, w - 28.0);
            if resp.clicked() { ui_call("media_request", json!({})); }
            ui.add_space(6.0);
        }
        if self.loaded_once && n == 0 {
            empty(ui, Icon::Photo, "No pictures yet", "Photos and videos you take appear here.");
            return;
        }
        let list = std::mem::take(&mut self.pictures);
        let mut grid = std::mem::take(&mut self.grid);
        self.grid_view(ui, "pictures", &list, &mut grid, true, ppp);
        self.grid = grid;
        self.pictures = list;
    }

    /// Virtualised photo grid: only visible rows are laid out and drawn; thumbnails for them (plus a
    /// row of look-ahead) are requested, visible first.
    fn grid_view(&mut self, ui: &mut Ui, salt: &str, list: &[u32], grid: &mut Grid, headers: bool, ppp: f32) {
        let w = ui.available_width();
        // pinch to change density (One UI gallery behaviour)
        if let Some(mt) = ui.ctx().input(|i| i.multi_touch()) {
            self.pinch *= mt.zoom_delta;
            if self.pinch > 1.3 && self.s.density > 2 { self.s.density -= 1; self.pinch = 1.0; self.save(); }
            if self.pinch < 0.77 && self.s.density < 7 { self.s.density += 1; self.pinch = 1.0; self.save(); }
        } else { self.pinch = 1.0; }
        let cols = ((w / (400.0 / self.s.density as f32)).round() as usize).clamp(2, 16);
        let key = (list.len(), w as u32, self.s.density, headers, list.first().copied().unwrap_or(0) as usize);
        if grid.key != key {
            let gap = 2.0;
            let cell = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
            let mut rows = Vec::new();
            let mut y = 0.0;
            let mut i = 0;
            while i < list.len() {
                let day = self.lib.items[list[i] as usize].day;
                let mut j = i;
                if headers {
                    while j < list.len() && self.lib.items[list[j] as usize].day == day { j += 1; }
                    rows.push(Row::Header { y, day });
                    y += 46.0;
                } else { j = list.len(); }
                let mut k = i;
                while k < j {
                    let n = cols.min(j - k);
                    rows.push(Row::Cells { y, start: k, n });
                    y += cell + gap;
                    k += n;
                }
                i = j;
            }
            *grid = Grid { key, rows, height: y, cell };
        }
        let today = media::today(self.offset_ms);
        let cell = grid.cell;
        let req_size = (((cell * ppp) / 64.0).ceil() * 64.0).clamp(128.0, 512.0) as u32;
        let mut wanted: Vec<Req> = Vec::new();
        let mut look_ahead: Vec<Req> = Vec::new();
        let mut open: Option<usize> = None;
        let mut toggle: Option<i64> = None;
        let mut start_select: Option<i64> = None;
        egui::ScrollArea::vertical().id_salt(salt).auto_shrink([false, false]).show_viewport(ui, |ui, vp| {
            ui.set_height(grid.height);
            let origin = ui.max_rect().min;
            let first = grid.rows.partition_point(|r| row_y(r) + cell < vp.top() - cell);
            for row in grid.rows[first..].iter() {
                let y = row_y(row);
                if y > vp.bottom() + cell * 1.5 { break; }
                let ahead = y > vp.bottom();
                match *row {
                    Row::Header { day, .. } => {
                        if ahead { continue; }
                        ui.painter().text(origin + vec2(2.0, y + 30.0), Align2::LEFT_BOTTOM, media::day_label(day, today), FontId::proportional(16.0), TEXT);
                    }
                    Row::Cells { start, n, .. } => for k in 0..n {
                        let idx = start + k;
                        let it = &self.lib.items[list[idx] as usize];
                        let req = it.req(req_size);
                        if ahead { look_ahead.push(req); continue; }
                        let r = Rect::from_min_size(origin + vec2(k as f32 * (cell + 2.0), y), vec2(cell, cell));
                        let resp = ui.interact(r, ui.scope_id().with(("cell", it.id)), Sense::click());
                        let sel = self.select.as_ref().map(|s| s.contains(&it.id));
                        let shrink = if sel == Some(true) { cell * 0.08 } else { 0.0 };
                        let ir = r.shrink(shrink);
                        let p = ui.painter();
                        if !self.thumbs.has_at_least(it.id, req_size) { wanted.push(req); }
                        match self.thumbs.get(it.id).and_then(|t| t.tex.as_ref().map(|x| (x.id(), t.w, t.h))) {
                            Some((tid, tw, th)) => { p.image(tid, ir, crop_uv(tw as f32, th as f32, 1.0), Color32::WHITE); }
                            None => { p.rect_filled(ir, 0.0, CARD); }
                        }
                        if it.video {
                            let t = media::duration(it.dur_ms);
                            let pos = ir.right_bottom() - vec2(6.0, 5.0);
                            p.text(pos + vec2(1.0, 1.0), Align2::RIGHT_BOTTOM, &t, FontId::proportional(12.5), Color32::from_black_alpha(160));
                            p.text(pos, Align2::RIGHT_BOTTOM, &t, FontId::proportional(12.5), Color32::WHITE);
                        }
                        if let Some(on) = sel {
                            let c = r.left_top() + vec2(16.0, 16.0);
                            p.circle(c, 10.0, if on { ACCENT } else { Color32::from_black_alpha(90) }, Stroke::new(1.5, Color32::WHITE));
                            if on { icons::paint(p, Rect::from_center_size(c, vec2(14.0, 14.0)), Icon::Check, Color32::WHITE); }
                        }
                        if resp.long_touched() || resp.secondary_clicked() { start_select = Some(it.id); }
                        else if resp.clicked() { if sel.is_some() { toggle = Some(it.id); } else { open = Some(idx); } }
                    },
                }
            }
        });
        wanted.extend(look_ahead);
        self.thumbs.want(wanted);
        if let Some(id) = start_select {
            ui_call("haptic", json!({}));
            let s = self.select.get_or_insert_with(HashSet::new);
            s.insert(id);
        }
        if let Some(id) = toggle {
            if let Some(s) = &mut self.select { if !s.remove(&id) { s.insert(id); } }
        }
        if let Some(i) = open { self.open_viewer(list.to_vec(), i); }
    }

    fn selection_bar(&mut self, ui: &mut Ui) {
        let n = self.select.as_ref().map(|s| s.len()).unwrap_or(0);
        ui.horizontal(|ui| {
            if icon_button(ui, Icon::Close, 48.0).clicked() { self.select = None; return; }
            ui.label(RichText::new(if n == 0 { "Select items".to_string() } else { format!("{n} selected") }).size(17.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let ids: Vec<i64> = self.select.iter().flatten().copied().collect();
                if n > 0 {
                    if icon_button_col(ui, Icon::Trash, 48.0, DANGER).clicked() { self.act_on(ids.clone(), "delete"); }
                    if icon_button(ui, Icon::Share, 48.0).clicked() { self.act_on(ids.clone(), "share"); }
                    if icon_button_col(ui, Icon::Laptop, 48.0, ACCENT_TEXT).clicked() { self.act_on(ids, "send"); self.select = None; }
                }
            });
        });
    }

    fn albums(&mut self, ui: &mut Ui, ppp: f32, open: Option<usize>) {
        self.title_row(ui, "Albums", &format!("{} albums", self.lib.albums.len()), false);
        if self.loaded_once && self.lib.albums.is_empty() { empty(ui, Icon::Album, "No albums yet", "Folders with photos show up here."); return; }
        let w = ui.available_width();
        let cols = ((w / 180.0).floor() as usize).clamp(2, 4);
        let gap = 14.0;
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let req_size = (((cw * ppp) / 64.0).ceil() * 64.0).clamp(128.0, 512.0) as u32;
        let mut wanted = Vec::new();
        let mut tapped = None;
        for chunk in self.lib.albums.chunks(cols).enumerate() {
            let (ci, albums) = chunk;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (k, a) in albums.iter().enumerate() {
                    let idx = ci * cols + k;
                    let (r, resp) = ui.allocate_exact_size(vec2(cw, cw + 52.0), Sense::click());
                    let img = Rect::from_min_size(r.min, vec2(cw, cw));
                    let p = ui.painter();
                    let cover = a.items.first().map(|&i| &self.lib.items[i as usize]);
                    let selected = open == Some(idx);
                    match cover.and_then(|c| self.thumbs.get(c.id).and_then(|t| t.tex.as_ref().map(|x| (x.id(), t.w, t.h)))) {
                        Some((tid, tw, th)) => {
                            let shape = egui::epaint::RectShape::filled(img, CornerRadius::same(R_ITEM), Color32::WHITE)
                                .with_texture(tid, crop_uv(tw as f32, th as f32, 1.0));
                            p.add(shape);
                        }
                        None => { p.rect_filled(img, CornerRadius::same(R_ITEM), CARD); }
                    }
                    if let Some(c) = cover { if !self.thumbs.has_at_least(c.id, req_size) { wanted.push(c.req(req_size)); } }
                    if selected || resp.is_pointer_button_down_on() { p.rect_stroke(img, CornerRadius::same(R_ITEM), Stroke::new(3.0, ACCENT), egui::StrokeKind::Inside); }
                    text1(p, pos2(r.left() + 2.0, img.bottom() + 8.0), &a.name, 16.0, TEXT, cw - 4.0);
                    text1(p, pos2(r.left() + 2.0, img.bottom() + 30.0), &a.items.len().to_string(), 13.5, MUTED, cw - 4.0);
                    if resp.clicked() { tapped = Some(idx); }
                }
            });
            ui.add_space(10.0);
        }
        self.thumbs.want(wanted);
        if let Some(i) = tapped {
            if open.is_some() { self.page = Page::Album(i); } else { self.go(Page::Album(i)); }
        }
    }

    fn album_page(&mut self, ui: &mut Ui, i: usize, ppp: f32, back: bool) {
        let Some(a) = self.lib.albums.get(i) else { self.page = Page::Albums; return };
        let (name, list, salt) = (a.name.clone(), a.items.clone(), format!("album {} {}", a.path, a.name)); // each album scrolls on its own
        ui.horizontal(|ui| {
            if back && icon_button(ui, Icon::Back, 44.0).clicked() { self.page = self.back.pop().unwrap_or(Page::Albums); }
            ui.vertical(|ui| {
                ui.label(RichText::new(&name).size(26.0).strong());
                ui.label(RichText::new(format!("{} items", list.len())).color(MUTED).size(14.0));
            });
        });
        ui.add_space(6.0);
        let mut grid = std::mem::take(&mut self.album_grid);
        self.grid_view(ui, &salt, &list, &mut grid, false, ppp);
        self.album_grid = grid;
    }

    /// Wide screens: albums on the left, the open album on the right.
    fn albums_wide(&mut self, ui: &mut Ui, ppp: f32, open: Option<usize>) {
        let left_w = 360.0_f32.min(ui.available_width() * 0.4);
        let full = ui.available_rect_before_wrap();
        let l = Rect::from_min_size(full.min, vec2(left_w, full.height()));
        let r = Rect::from_min_max(pos2(l.right() + 20.0, full.top()), full.max);
        ui.scope_builder(UiBuilder::new().max_rect(l), |ui| {
            egui::ScrollArea::vertical().id_salt("albums_l").auto_shrink([false, false]).show(ui, |ui| self.albums(ui, ppp, Some(open.unwrap_or(0))));
        });
        ui.scope_builder(UiBuilder::new().max_rect(r), |ui| self.album_page(ui, open.unwrap_or(0), ppp, false));
    }

    fn cover(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Recent").size(20.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{}", self.pictures.len())).color(MUTED).size(14.0));
            });
        });
        if self.loaded_once && self.pictures.is_empty() { empty(ui, Icon::Photo, "No pictures", "Take a photo to see it here."); return; }
        let recent: Vec<u32> = self.pictures.iter().take(60).copied().collect();
        let h = (ui.available_height() - 8.0).min(ui.available_width() * 0.62).max(96.0);
        let mut wanted = Vec::new();
        let mut open = None;
        egui::ScrollArea::horizontal().id_salt("strip").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (k, &i) in recent.iter().enumerate() {
                    let it = &self.lib.items[i as usize];
                    let (r, resp) = ui.allocate_exact_size(vec2(h * 0.8, h), Sense::click());
                    let visible = ui.is_rect_visible(r.expand(h));
                    if visible && !self.thumbs.has_at_least(it.id, 384) { wanted.push(it.req(384)); }
                    match self.thumbs.get(it.id).and_then(|t| t.tex.as_ref().map(|x| (x.id(), t.w, t.h))) {
                        Some((tid, tw, th)) => {
                            ui.painter().add(egui::epaint::RectShape::filled(r, CornerRadius::same(R_ITEM), Color32::WHITE).with_texture(tid, crop_uv(tw as f32, th as f32, 1.25)));
                        }
                        None => { ui.painter().rect_filled(r, CornerRadius::same(R_ITEM), CARD); }
                    }
                    if it.video { icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(28.0, 28.0)), Icon::Play, Color32::WHITE); }
                    if resp.clicked() { open = Some(k); }
                }
            });
        });
        self.thumbs.want(wanted);
        if let Some(k) = open { self.open_viewer(recent, k); }
    }

    fn settings(&mut self, ui: &mut Ui) {
        let _ = header(ui, "Settings", false);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut changed = false;
            changed |= switch_row(ui, "Show videos in Pictures", "Videos always stay in the Videos album", &mut self.s.show_videos);
            changed |= switch_row(ui, "Show screenshots in Pictures", "They always stay in the Screenshots album", &mut self.s.show_screenshots);
            if changed { self.save(); self.rebuild_pictures(); }
        });
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Gear, "More settings", "Photo access, updates, about").clicked() { self.go(Page::More); }
        });
    }

    fn more(&mut self, ui: &mut Ui) {
        if header(ui, "More settings", true) { self.page = self.back.pop().unwrap_or(Page::Settings); }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            let (t, d) = if self.perms.0 { ("Photos and videos: all", "Cosmos Gallery can show everything on this phone") }
                else if self.perms.1 { ("Photos and videos: some", "Only the items you picked are shown") }
                else { ("Photos and videos: not allowed", "Nothing can be shown") };
            ui.label(RichText::new(t).size(17.0));
            muted(ui, d);
            ui.add_space(4.0);
            if !self.perms.0 && flat_button(ui, "Allow all").clicked() { ui_call("media_request", json!({})); }
            if self.perms.0 && flat_button(ui, "Change in Android settings").clicked() { ui_call("app_settings", json!({})); }
        });
        ui.add_space(10.0);
        let u = self.kit.update.clone();
        galaxykit::update::card(ui, &u, &mut self.kit.text, &mut self.kit.update_server);
        ui.add_space(10.0);
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if nav_row(ui, Icon::Battery, "Battery & memory", "What Cosmos Gallery uses").clicked() { self.go(Page::Debug); }
            if nav_row(ui, Icon::Info, "About Cosmos Gallery", "").clicked() { self.go(Page::About); }
        });
    }

    fn debug(&mut self, ui: &mut Ui) {
        if header(ui, "Battery & memory", true) { self.page = self.back.pop().unwrap_or(Page::More); }
        let rows = vec![
            ("Photos and videos".to_string(), self.lib.items.len().to_string()),
            ("Library load".to_string(), format!("{} ms", self.query_ms)),
            ("Thumbnails in memory".to_string(), format!("{} · {:.0} MB", self.thumbs.count(), self.thumbs.mb())),
            ("Thumbnail time (avg)".to_string(), format!("{} ms", self.thumbs.avg_ms())),
            ("Full-size images".to_string(), format!("{} · {:.0} MB", self.full.count(), self.full.mb())),
            ("Decode time (avg)".to_string(), format!("{} ms", self.full.avg_ms())),
            ("Background work".to_string(), "none (only while open)".to_string()),
        ];
        galaxykit::debug::screen(ui, &rows, "Target: under 150 MB while browsing; nothing runs after you close the app.");
    }

    fn about(&mut self, ui: &mut Ui) {
        if header(ui, "About", true) { self.page = self.back.pop().unwrap_or(Page::More); }
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Cosmos Gallery").size(22.0).strong());
            ui.label(RichText::new(format!("Version {} · Cosmos Suite for phone", self.kit.update.current)).color(MUTED));
            ui.add_space(8.0);
            muted(ui, "Send to Galaxy Book and Open on laptop use Cosmos Link. Install it and pair your laptop once.");
            muted(ui, "Deleting removes the file from this phone. Android asks for confirmation every time.");
        });
    }
}

fn row_y(r: &Row) -> f32 { match *r { Row::Header { y, .. } | Row::Cells { y, .. } => y } }

/// UVs that centre-crop a w×h texture to the given aspect (width / height).
fn crop_uv(w: f32, h: f32, aspect_h_over_w: f32) -> Rect {
    if w <= 0.0 || h <= 0.0 { return Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)); }
    let target = 1.0 / aspect_h_over_w; // width / height of the cell
    let a = w / h;
    if a > target {
        let f = target / a;
        Rect::from_min_max(pos2((1.0 - f) / 2.0, 0.0), pos2((1.0 + f) / 2.0, 1.0))
    } else {
        let f = a / target;
        Rect::from_min_max(pos2(0.0, (1.0 - f) / 2.0), pos2(1.0, (1.0 + f) / 2.0))
    }
}
