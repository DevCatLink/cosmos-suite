//! Shared UI kit of the Cosmos Suite phone apps (Gallery, Mail, Chat).
//!
//! An app calls [`run`] from `android_main` and keeps a [`Kit`]. Every frame:
//! `kit.begin(ctx)` (events for the app) → `kit.back(ctx)` (Back key) → the app's own UI inside
//! `kit.content(ctx)` → `kit.end(ctx)` (menu/dialog answers; draws the overlays).
//!
//! The Java half (`com.galaxystudio.kit`, `com.galaxystudio.update`) lives in `java/` and is copied into
//! each app. Nothing here polls: the app redraws on input, on a Java event or on `jvm::repaint()`.

pub mod debug;
pub mod icons;
pub mod jvm;
mod overlay;
pub mod text;
pub mod theme;
pub mod update;
pub mod widgets;

use std::path::PathBuf;

use egui::{pos2, Context, Pos2, Rect};
use serde_json::{json, Value};
use winit::platform::android::activity::AndroidApp;

pub use overlay::MenuItem;

/// Starts the app's event loop. `make` gets the app's private files folder.
pub fn run<A: eframe::App + 'static>(app: AndroidApp, title: &str, make: impl FnOnce(&Context, PathBuf) -> A + 'static) {
    jvm::init(&app);
    update::keep_jni();
    let files = app.internal_data_path().unwrap_or_else(|| {
        let pkg = jvm::ui_call("version", json!({}))["package"].as_str().unwrap_or("com.galaxystudio").to_string();
        PathBuf::from(format!("/data/data/{pkg}/files"))
    });
    let _ = std::fs::create_dir_all(&files);
    let opts = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let _ = eframe::run_native(title, opts, Box::new(move |cc| {
        theme::fonts(&cc.egui_ctx);
        theme::apply(&cc.egui_ctx);
        jvm::set_ctx(&cc.egui_ctx);
        Ok(Box::new(make(&cc.egui_ctx, files)))
    }));
}

/// Which layout fits the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    /// Z Flip cover screen (or a similarly small window).
    pub cover: bool,
    /// Unfolded, tablet or landscape: two columns fit.
    pub wide: bool,
}

impl Screen {
    pub fn of(w: f32, h: f32) -> Screen {
        let cover = h < 520.0 || w < 330.0;
        Screen { cover, wide: w >= 600.0 && !cover }
    }
}

/// What the user answered this frame.
#[derive(Default, Debug)]
pub struct Output {
    /// (menu tag, item id)
    pub menu: Option<(String, String)>,
    /// (dialog tag, confirmed)
    pub dialog: Option<(String, bool)>,
}

#[derive(Default)]
pub struct Kit {
    pub text: text::Text,
    pub update: update::Update,
    /// Text of the "Update server" field while it's edited.
    pub update_server: String,
    /// System bars, cut-out and keyboard, in points.
    pub insets: jvm::Insets,
    overlay: overlay::Overlay,
    started: bool,
    size: egui::Vec2,
}

impl Kit {
    /// Call first in every frame. Returns the events meant for the app; keyboard and update events
    /// are handled here.
    pub fn begin(&mut self, ctx: &Context) -> Vec<Value> {
        let resized = ctx.content_rect().size() != self.size;
        if jvm::take_refresh() || !self.started || resized {
            self.size = ctx.content_rect().size();
            self.insets = jvm::insets(ctx.pixels_per_point());
            self.text.reveal();
        }
        if !self.started {
            self.started = true;
            self.update = update::Update::load();
        }
        let mut out = Vec::new();
        for ev in jvm::take_events() {
            match ev["ev"].as_str() {
                Some("text") => self.text.on_text(&ev),
                Some("text_action") => self.text.on_action(&ev),
                Some("update") => self.update = update::Update::load(),
                _ => out.push(ev),
            }
        }
        self.text.begin(ctx);
        out
    }

    /// True when the app should go one step back. An open menu, dialog or keyboard takes the key first.
    pub fn back(&mut self, ctx: &Context) -> bool {
        if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack)) { return false; }
        if self.overlay.back() { ctx.request_repaint(); return false; }
        if self.text.is_active() { self.text.end(); ctx.request_repaint(); return false; }
        true
    }

    pub fn screen(&self, ctx: &Context) -> Screen {
        // The whole window counts, not what the keyboard leaves free: typing must not switch layouts.
        let s = ctx.content_rect().size();
        Screen::of(s.x, s.y)
    }

    /// The part of the window not covered by system bars, the cut-out or the keyboard.
    pub fn content(&self, ctx: &Context) -> Rect {
        let (r, i) = (ctx.content_rect(), self.insets);
        let bottom = i.bottom.max(i.ime);
        let min = pos2(r.left() + i.left, r.top() + i.top);
        Rect::from_min_max(min, pos2((r.right() - i.right).max(min.x), (r.bottom() - bottom).max(min.y)))
    }

    /// Call last in every frame: draws menu, dialog and toast above the app.
    pub fn end(&mut self, ctx: &Context) -> Output {
        self.text.finish();
        let area = self.content(ctx);
        self.overlay.show(ctx, area)
    }

    /// Opens a popup menu near `at` (kept inside the screen).
    pub fn menu(&mut self, tag: &str, at: Pos2, items: Vec<MenuItem>) {
        self.text.end();
        self.overlay.open_menu(tag, at, items);
    }

    /// Asks before something happens; `danger` colours the confirming button.
    pub fn confirm(&mut self, tag: &str, title: &str, text: &str, ok: &str, danger: bool) {
        self.text.end();
        self.overlay.open_dialog(tag, title, text, ok, danger);
    }

    pub fn toast(&mut self, text: &str) { self.overlay.toast(text); }
}
