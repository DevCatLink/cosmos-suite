//! The window: a text box to try the checker, and its settings. It only exists while it is open and
//! talks to the background part through settings.json.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use egui::{Color32, CornerRadius, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use galaxy_write::engine::{Issue, Kind, Options};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::*;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

use galaxy_gfx::{Gfx, painter::Painter};
use crate::theme::*;
use crate::win::config::{self, APP, Config};
use crate::win::{background, host::Host, perf::Perf};

const CLASS: &str = "GalaxyStudio.Write";
const SAMPLE: &str = "now add a grammar checker that scans life what i am tipping\nIch habe gestern ein Hund gesehen und die Haus war groß.";

static PROXY: OnceLock<EventLoopProxy<()>> = OnceLock::new();
static WAKE: AtomicBool = AtomicBool::new(false);

/// Asks the event loop for a frame from any thread; many requests at once become one wake-up.
fn wake() {
    if !WAKE.swap(true, Ordering::AcqRel) && let Some(p) = PROXY.get() { let _ = p.send_event(()); }
}

#[derive(Clone, Copy, PartialEq)]
enum Page { Home, Apps, Words }

type Checked = (String, Option<Vec<Issue>>);

struct App {
    page: Page,
    cfg: Config,
    autostart: bool,
    upd: galaxy_update::ui::Updater,
    quit: bool,
    text: String,
    /// The text box's marks and the text they belong to.
    found: Option<Checked>,
    asked: Option<(String, Options)>,
    changed: Instant,
    ask: Sender<(String, Options)>,
    answers: Receiver<Checked>,
    new_app: String,
    new_word: String,
    translucent: bool,
    look: (usize, usize),
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let (ask, questions) = channel::<(String, Options)>();
        let (tx, answers) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut host = Host::default();
            loop {
                let wait = host.idle().unwrap_or(Duration::from_secs(3600)).max(Duration::from_millis(50));
                let mut q = match questions.recv_timeout(wait) {
                    Ok(q) => q,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(_) => return,
                };
                while let Ok(newer) = questions.try_recv() { q = newer; }
                let v = host.check(&q.0, &q.1);
                if tx.send((q.0, v)).is_err() { return; }
                ctx.request_repaint();
            }
        });
        App { page: Page::Home, cfg: Config::load(), autostart: config::autostart(), upd: galaxy_update::ui::Updater::new(APP, env!("CARGO_PKG_VERSION")), quit: false,
            text: SAMPLE.into(), found: None, asked: None, changed: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now), ask, answers, new_app: String::new(), new_word: String::new(),
            translucent: false, look: load_look() }
    }

    fn poll(&mut self) { while let Ok(a) = self.answers.try_recv() { self.found = Some(a); } }

    fn edit(&mut self, f: impl FnOnce(&mut Config)) { self.cfg = Config::edit(f); }

    fn reload(&mut self) { self.cfg.reload(); self.autostart = config::autostart(); self.look = load_look(); }

    fn issues(&self) -> &[Issue] { match &self.found { Some((t, Some(v))) if *t == self.text => v, _ => &[] } }
}

// ---------------------------------------------------------------------------------- widgets

fn bold(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).family(egui::FontFamily::Name("bold".into())).size(size) }
fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(13.0) }

fn card<R>(ui: &mut Ui, app: &App, add: impl FnOnce(&mut Ui) -> R) -> R { framed(ui, glass(bg(2), app.translucent, app.look.0), add) }
fn framed<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(fill).corner_radius(CARD_R).inner_margin(Margin::symmetric(20, 12))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

fn header(ui: &mut Ui, title: &str) {
    ui.add_space(16.0);
    ui.horizontal(|ui| { ui.add_space(20.0); ui.label(bold(title, 13.0).color(MUTED)); });
}

fn pill(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, col) = if primary { (accent(), pal().on_accent) } else { (bg(4), TEXT) };
    ui.add(egui::Button::new(RichText::new(label).size(14.0).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(0.0, 40.0)))
}

fn switch(ui: &mut Ui, on: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(54.0, 32.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    p.rect_filled(rect, PILL, if on { accent() } else { bg(4) });
    if !on { p.rect_stroke(rect, PILL, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    p.circle_filled(pos2(egui::lerp(rect.left() + 16.0..=rect.right() - 16.0, t), rect.center().y), 11.0, if on { Color32::WHITE } else { Color32::from_gray(200) });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A settings row: title, one line about it, something on the right.
fn row<R>(ui: &mut Ui, title: &str, sub: &str, trailing: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 56.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(56.0);
        let r = trailing(ui);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let lines = if sub.is_empty() { 20.0 } else { 38.0 };
            ui.add_space(((ui.available_height() - lines) / 2.0).max(0.0));
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).truncate()); }
        }));
        r
    }).inner
}

fn divider(ui: &mut Ui) {
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, line()));
}

/// A row that opens a page. The whole row is the button.
fn link(ui: &mut Ui, title: &str, sub: &str) -> bool {
    let r = ui.scope(|ui| row(ui, title, sub, |ui| { ui.label(RichText::new("\u{E76C}").size(12.0).color(MUTED)); })).response;
    ui.interact(r.rect, ui.scope_id().with(title), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn color(k: Kind) -> Color32 { match k { Kind::Spelling => DANGER, Kind::Grammar => accent(), Kind::Comma | Kind::Capital => WARN } }

// ---------------------------------------------------------------------------------- pages

fn draw(ui: &mut Ui, app: &mut App) {
    let base = bg(1);
    let fill = if app.translucent && app.look.0 != 0 { Color32::TRANSPARENT } else { base };
    egui::CentralPanel::default().frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt(app.page as u8).auto_shrink([false, false]).show(ui, |ui| {
            let w = (ui.available_width() - 32.0).min(720.0);
            let side = ((ui.available_width() - w) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(side);
                ui.allocate_ui_with_layout(vec2(w, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.add_space(20.0);
                    match app.page { Page::Home => home(ui, app), Page::Apps => apps(ui, app), Page::Words => words(ui, app) }
                    ui.add_space(32.0);
                });
            });
        });
    });
}

fn title(ui: &mut Ui, app: &mut App, text: &str, back: bool) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        if back && ui.add(egui::Button::new(RichText::new("\u{E72B}").size(16.0)).fill(Color32::TRANSPARENT).corner_radius(PILL).min_size(vec2(44.0, 44.0))).clicked() { app.page = Page::Home; }
        if !back { ui.add_space(20.0); }
        ui.label(bold(text, 28.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if app.upd.chip(ui) { app.quit = true; });
    });
    ui.add_space(12.0);
}

fn home(ui: &mut Ui, app: &mut App) {
    title(ui, app, "Cosmos Write", false);
    let on = app.cfg.enabled;
    let flip = card(ui, app, |ui| row(ui, if on { "Checking while you type" } else { "Checking is off" },
        "Mistakes get a wavy line. Rest the pointer on one to fix it.", |ui| switch(ui, on)));
    if flip { app.edit(|c| c.enabled = !on); if !on { background::ensure(); } }

    header(ui, "Try it");
    try_it(ui, app);

    header(ui, "Languages");
    let (en, de) = (app.cfg.check.english, app.cfg.check.german);
    let (a, b) = card(ui, app, |ui| {
        let a = row(ui, "English", "", |ui| switch(ui, en));
        divider(ui);
        (a, row(ui, "German", if config::german_there() { "" } else { "The folder \"german\" next to GalaxyWrite.exe is missing" }, |ui| switch(ui, de)))
    });
    if a { app.edit(|c| c.check.english = !en); }
    if b { app.edit(|c| c.check.german = !de); }

    header(ui, "Options");
    let c = app.cfg.clone();
    let auto = app.autostart;
    let (casual, counter, start, page) = card(ui, app, |ui| {
        let casual = row(ui, "Relaxed", "Ignore small letters and missing commas, for chats", |ui| switch(ui, c.check.casual));
        divider(ui);
        let counter = row(ui, "Counter", "Show the number of mistakes in the corner of the text box", |ui| switch(ui, c.counter));
        divider(ui);
        let start = row(ui, "Start with Windows", "", |ui| switch(ui, auto));
        divider(ui);
        let apps = link(ui, "Apps to leave alone", &format!("{} {}", c.excluded.len(), if c.excluded.len() == 1 { "app" } else { "apps" }));
        divider(ui);
        let words = link(ui, "My words", &if c.check.words.is_empty() { "Words that are never marked".to_string() } else { format!("{} {}", c.check.words.len(), if c.check.words.len() == 1 { "word" } else { "words" }) });
        (casual, counter, start, if apps { Some(Page::Apps) } else if words { Some(Page::Words) } else { None })
    });
    if casual { app.edit(|x| x.check.casual = !c.check.casual); }
    if counter { app.edit(|x| x.counter = !c.counter); }
    if start { config::set_autostart(!auto); app.autostart = config::autostart(); }
    if let Some(p) = page { app.page = p; }

    ui.add_space(16.0);
    if app.upd.settings_card(ui) { app.quit = true; }
    header(ui, "About");
    card(ui, app, |ui| {
        ui.add_space(4.0);
        ui.label(muted(format!("Version {}. Your text stays on this PC: it is never saved or sent.", env!("CARGO_PKG_VERSION"))));
        ui.label(muted("English by Harper. German by LanguageTool rules and the igerman98 dictionary. Their licences are in the folder \"licences\"."));
        ui.add_space(4.0);
    });
}

fn try_it(ui: &mut Ui, app: &mut App) {
    let marks: Vec<Issue> = app.issues().to_vec();
    let failed = matches!(&app.found, Some((t, None)) if *t == app.text);
    let waiting = app.found.as_ref().is_none_or(|f| f.0 != app.text);
    let fill = glass(bg(2), app.translucent, app.look.0);
    let mut fix = None;
    let text = &mut app.text;
    let changed = framed(ui, fill, |ui| {
        ui.add_space(4.0);
        let mut layouter = |ui: &Ui, t: &dyn egui::TextBuffer, wrap: f32| {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = wrap;
            let chars: Vec<char> = t.as_str().chars().collect();
            let plain = egui::TextFormat { font_id: egui::FontId::proportional(16.0), color: TEXT, line_height: Some(26.0), ..Default::default() };
            let mut at = 0;
            for m in marks.iter().filter(|m| m.start + m.len <= chars.len()) {
                if m.start < at { continue; }
                job.append(&chars[at..m.start].iter().collect::<String>(), 0.0, plain.clone());
                job.append(&chars[m.start..m.start + m.len].iter().collect::<String>(), 0.0, egui::TextFormat { underline: Stroke::new(2.0, color(m.kind)), ..plain.clone() });
                at = m.start + m.len;
            }
            job.append(&chars[at..].iter().collect::<String>(), 0.0, plain);
            ui.fonts_mut(|f| f.layout_job(job))
        };
        let r = ui.add(egui::TextEdit::multiline(text).id_salt("try").desired_rows(3).desired_width(f32::INFINITY).frame(egui::Frame::NONE)
            .hint_text("Type or paste something").layouter(&mut layouter));
        ui.add_space(8.0);
        divider(ui);
        ui.add_space(8.0);
        if marks.is_empty() {
            ui.label(muted(if failed { "The checker didn't start. Please open Cosmos Write again." } else if waiting { "Checking…" } else if text.trim().is_empty() { "Mistakes show up here." } else { "No mistakes found." }));
        }
        let chars: Vec<char> = text.chars().collect();
        for m in marks.iter().take(8) {
            if m.start + m.len > chars.len() { continue; }
            let word: String = chars[m.start..m.start + m.len].iter().collect();
            ui.horizontal_wrapped(|ui| {
                ui.set_min_height(40.0);
                let (dot, _) = ui.allocate_exact_size(vec2(8.0, 40.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, color(m.kind));
                ui.label(bold(word.clone(), 15.0));
                for (i, f) in m.fixes.iter().take(3).enumerate() {
                    let label = if f.is_empty() { "Remove".to_string() } else { f.clone() };
                    if pill(ui, &label, i == 0).clicked() { fix = Some((m.start, m.len, f.clone())); }
                }
            });
            ui.label(muted(&m.message));
            ui.add_space(4.0);
        }
        r.changed()
    });
    // the marks belong to the text before this frame
    if let Some((s, n, f)) = fix.filter(|_| !changed) {
        let c: Vec<char> = app.text.chars().collect();
        app.text = c[..s].iter().collect::<String>() + &f + &c[s + n..].iter().collect::<String>();
        app.changed = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    } else if changed { app.changed = Instant::now(); }
    // ask after a short pause in typing, once per text and setting
    let q = (app.text.clone(), app.cfg.check.clone());
    if app.asked.as_ref() != Some(&q) {
        const PAUSE: Duration = Duration::from_millis(250);
        let e = app.changed.elapsed();
        if e >= PAUSE { let _ = app.ask.send(q.clone()); app.asked = Some(q); } else { ui.ctx().request_repaint_after(PAUSE - e); }
    }
}

/// A list of names with a field to add one. Returns (add, remove).
fn names(ui: &mut Ui, app: &App, list: &[String], input: &mut String, hint: &str, empty: &str) -> (Option<String>, Option<String>) {
    let (mut add, mut del) = (None, None);
    card(ui, app, |ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(56.0);
            let w = ui.available_width() - 80.0;
            let r = ui.add(egui::TextEdit::singleline(input).hint_text(hint).desired_width(w).margin(Margin::symmetric(16, 10)));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (pill(ui, "Add", true).clicked() || enter) && !input.trim().is_empty() { add = Some(input.trim().to_string()); input.clear(); }
        });
    });
    ui.add_space(12.0);
    card(ui, app, |ui| {
        if list.is_empty() { ui.add_space(8.0); ui.label(muted(empty)); ui.add_space(8.0); }
        for (i, n) in list.iter().enumerate() {
            if i > 0 { divider(ui); }
            if row(ui, n, "", |ui| ui.add(egui::Button::new(RichText::new("\u{E711}").size(14.0).color(MUTED)).fill(Color32::TRANSPARENT)
                .corner_radius(CornerRadius::same(22)).min_size(vec2(44.0, 44.0))).on_hover_text("Remove").clicked()) { del = Some(n.clone()); }
        }
    });
    (add, del)
}

fn apps(ui: &mut Ui, app: &mut App) {
    title(ui, app, "Apps to leave alone", true);
    let (list, mut input) = (app.cfg.excluded.clone(), std::mem::take(&mut app.new_app));
    let (add, del) = names(ui, app, &list, &mut input, "Program name, like notepad.exe", "Cosmos Write checks in every app.");
    app.new_app = input;
    if let Some(mut n) = add { if !n.to_lowercase().ends_with(".exe") { n += ".exe"; } app.edit(|c| if !c.excludes(&n) { c.excluded.insert(0, n); }); }
    if let Some(n) = del { app.edit(|c| c.excluded.retain(|x| *x != n)); }
}

fn words(ui: &mut Ui, app: &mut App) {
    title(ui, app, "My words", true);
    let (list, mut input) = (app.cfg.check.words.clone(), std::mem::take(&mut app.new_word));
    let (add, del) = names(ui, app, &list, &mut input, "A word or name", "Words you add here are never marked.");
    app.new_word = input;
    if let Some(n) = add { app.edit(|c| if !c.check.words.contains(&n) { c.check.words.push(n); c.check.words.sort(); }); }
    if let Some(n) = del { app.edit(|c| c.check.words.retain(|x| *x != n)); }
}

// ---------------------------------------------------------------------------------- window

struct Runtime {
    ws: galaxy_window_state::WindowState,
    window: Arc<Window>,
    hwnd: HWND,
    applied: Option<(usize, usize)>,
    gfx: Gfx,
    painter: Painter,
    egui: egui::Context,
    state: egui_winit::State,
    app: App,
    next: Option<Instant>,
    hidden: bool,
    perf: Option<Perf>,
    start: Instant,
    frames: (u32, f32),
    first_ms: Option<f32>,
    /// The graphics device is gone.
    lost: bool,
}

impl Runtime {
    fn new(el: &ActiveEventLoop, start: Instant) -> Result<Self, String> {
        let icon = winit::window::Icon::from_resource(1, None).ok();
        let ws = galaxy_window_state::WindowState::load(APP);
        let attrs = Window::default_attributes().with_title("Cosmos Write").with_visible(false).with_window_icon(icon.clone()).with_taskbar_icon(icon)
            .with_inner_size(winit::dpi::LogicalSize::new(780.0, 760.0)).with_min_inner_size(winit::dpi::LogicalSize::new(440.0, 420.0))
            .with_class_name(CLASS).with_no_redirection_bitmap(true);
        let window = Arc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let hwnd = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => HWND(h.hwnd.get() as *mut _),
            _ => return Err("not a Win32 window".into()),
        };
        if ws.place(hwnd, false) { window.set_maximized(true); }
        window.set_visible(true);
        let size = window.inner_size();
        galaxy_gfx::shader_cache::init(crate::win::config::dir().join("shaders"));
        let mut gfx = Gfx::new(Default::default(), hwnd, size.width, size.height).map_err(|e| format!("Direct3D: {e}"))?;
        gfx.watch(wake);
        let painter = Painter::new(&gfx.device)?;
        let egui = egui::Context::default();
        // the checker's thread and the updater ask for a frame: wake the event loop, once
        egui.set_request_repaint_callback(|i| if i.delay.is_zero() { wake(); });
        let state = egui_winit::State::new(egui.clone(), egui::ViewportId::ROOT, &window, Some(window.scale_factor() as f32), None, Some(4096));
        let mut app = App::new(&egui);
        app.translucent = gfx.translucent_ok;
        set_palette(app.look.1);
        apply_theme(&egui);
        Ok(Runtime { ws, window, hwnd, applied: None, gfx, painter, egui, state, app, next: None, hidden: false, perf: Perf::new("window"), start, frames: (0, 0.0), first_ms: None, lost: false })
    }

    fn apply_look(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        use winit::platform::windows::{BackdropType, WindowExtWindows};
        let (b, p) = self.app.look;
        set_palette(p);
        apply_visuals(&self.egui);
        let translucent = self.gfx.translucent_ok && b != 0;
        self.window.set_system_backdrop(match b { 0 => BackdropType::None, 1 => BackdropType::MainWindow, _ => BackdropType::TransientWindow });
        let c = bg(1);
        self.painter.clear = if translucent { [0.0; 4] } else { [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, 1.0] };
        let dark: i32 = 1;
        let border = c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
        let caption = if translucent { 0xFFFF_FFFEu32 } else { border };
        unsafe {
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_CAPTION_COLOR, &caption as *const _ as _, 4);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_BORDER_COLOR, &border as *const _ as _, 4);
        }
        self.applied = Some((b, p));
    }

    fn frame(&mut self) {
        let t = Instant::now();
        self.app.poll();
        if self.applied != Some(self.app.look) { self.apply_look(); }
        let raw = self.state.take_egui_input(&self.window);
        let app = &mut self.app;
        let mut out = self.egui.run_ui(raw, |ui| draw(ui, app));
        self.state.handle_platform_output(&self.window, out.platform_output);
        let prims = self.egui.tessellate(out.shapes, out.pixels_per_point);
        let rtv = self.gfx.backbuffer();
        self.painter.paint(&self.gfx.ctx, rtv.as_ref(), self.gfx.size, out.pixels_per_point, &prims, &mut out.textures_delta);
        if rtv.is_some() { self.gfx.present(); }
        self.lost = self.gfx.lost();
        self.app.upd.frame(&self.egui); // the first call marks this version as working
        self.first_ms.get_or_insert(self.start.elapsed().as_secs_f32() * 1000.0);
        self.frames = (self.frames.0 + 1, self.frames.1.max(t.elapsed().as_secs_f32() * 1000.0));
        let d = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        self.next = if d < Duration::from_secs(3600) { Some(Instant::now() + d) } else { None };
    }
}

#[derive(Default)]
struct Handler { rt: Option<Runtime>, error: Option<String>, start: Option<Instant>, renewed: u32 }

impl Handler {
    /// Opens the window again on the new graphics device, with the text that was in the box.
    fn renew(&mut self, el: &ActiveEventLoop) {
        let Some(mut old) = self.rt.take() else { return };
        old.ws.save_now();
        let (text, page) = (std::mem::take(&mut old.app.text), old.app.page);
        drop(old);
        self.renewed += 1;
        if self.renewed > 5 { self.error = Some("The graphics driver keeps restarting.".into()); el.exit(); return; }
        self.resumed(el);
        if let Some(rt) = &mut self.rt { rt.app.text = text; rt.app.page = page; }
    }
}

impl ApplicationHandler for Handler {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.rt.is_some() { return; }
        match Runtime::new(el, self.start.unwrap_or_else(Instant::now)) {
            Ok(rt) => { rt.window.request_redraw(); self.rt = Some(rt); }
            Err(e) => { self.error = Some(e); el.exit(); }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        WAKE.store(false, Ordering::Release);
        if let Some(rt) = &self.rt && !rt.hidden { rt.window.request_redraw(); }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(rt) = self.rt.as_mut().filter(|rt| rt.window.id() == id) else { return };
        // before egui-winit sees it, or the window redraws nonstop (SUITE-ADDENDUM.md)
        if matches!(event, WindowEvent::RedrawRequested) { if !rt.hidden { rt.frame(); } if rt.lost { self.renew(el); } return; }
        let resp = rt.state.on_window_event(&rt.window, &event);
        match event {
            WindowEvent::CloseRequested => { rt.ws.save_now(); el.exit(); }
            WindowEvent::Moved(_) => rt.ws.changed(),
            WindowEvent::Resized(s) => {
                rt.ws.changed();
                rt.hidden = s.width == 0 || s.height == 0 || rt.window.is_minimized() == Some(true);
                if !rt.hidden { rt.gfx.resize(s.width, s.height); rt.window.request_redraw(); }
            }
            // another part (the tray menu, "Add to my words") may have changed the file meanwhile
            WindowEvent::Focused(true) => { rt.app.reload(); rt.window.request_redraw(); }
            _ => {}
        }
        if resp.repaint && !rt.hidden { rt.window.request_redraw(); }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(rt) = &mut self.rt else { return };
        // Poll: winit waits once more after this, for as long as the control flow says (SUITE-ADDENDUM.md)
        if rt.app.quit { rt.ws.save_now(); el.set_control_flow(ControlFlow::Poll); el.exit(); return; }
        let mut until = rt.next.filter(|_| !rt.hidden);
        if until.is_some_and(|t| t <= Instant::now()) { rt.next = None; until = None; rt.window.request_redraw(); }
        if let Some(p) = &mut rt.perf {
            p.tick(serde_json::json!({ "start_ms": rt.first_ms, "frames_total": rt.frames.0, "frame_max_ms": rt.frames.1 }));
            let t = Instant::now() + Duration::from_secs(1);
            until = Some(until.map_or(t, |u| u.min(t)));
        }
        el.set_control_flow(until.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn run() {
    let start = Instant::now();
    unsafe {
        if let Ok(h) = FindWindowW(&windows::core::HSTRING::from(CLASS), None) && !h.is_invalid() {
            if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
            let _ = SetForegroundWindow(h);
            return;
        }
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::w!("GalaxyStudio.Write"));
    }
    galaxy_update::app_start(APP, env!("CARGO_PKG_VERSION"));
    background::ensure();
    let el = match EventLoop::<()>::with_user_event().build() { Ok(e) => e, Err(e) => return background::message(&format!("Cosmos Write couldn't open its window:\n\n{e}")) };
    let _ = PROXY.set(el.create_proxy());
    let mut h = Handler { start: Some(start), ..Default::default() };
    let _ = el.run_app(&mut h);
    if let Some(rt) = &h.rt { rt.app.upd.on_exit(&[]); }
    if let Some(e) = h.error { background::message(&format!("Cosmos Write couldn't open its window:\n\n{e}")); }
}
