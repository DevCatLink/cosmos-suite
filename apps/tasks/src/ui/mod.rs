//! UI: Task Manager style side menu, search strip and page header, one module per page, shared
//! widgets (cards, pills, chips, switch, graphs), the confirmation dialog and toasts.

mod galaxy;
mod details;
mod options;
mod performance;
mod processes;
mod services;
mod slow;
mod speedup;
mod startup;
mod table;
mod theme;

pub use options::set_topmost;
pub use theme::*;

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::{App, Tab};
use crate::ring::Ring;

pub mod ic {
    pub const SEARCH: &str = "\u{E721}";
    pub const SHIELD: &str = "\u{EA18}";
    pub const LEAF: &str = "\u{E8BE}";
    pub const CHEVRON_R: &str = "\u{E76C}";
    pub const CHEVRON_D: &str = "\u{E70D}";
    pub const LOCK: &str = "\u{E72E}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const FOLDER: &str = "\u{E8B7}";
    pub const GLOBE: &str = "\u{E774}";
    pub const INFO: &str = "\u{E946}";
    pub const HOT: &str = "\u{E9CA}";
    pub const MENU: &str = "\u{E700}";
    pub const RUN: &str = "\u{E8A7}";
    pub const STOP: &str = "\u{E733}";
    pub const CHECK: &str = "\u{E73E}";
    pub const PLAY: &str = "\u{E768}";
    pub const VIEW: &str = "\u{E8A9}";
    pub const SPEED: &str = "\u{EC4A}";
}

pub fn bold(t: impl Into<String>, size: f32) -> RichText { RichText::new(t).family(egui::FontFamily::Name("bold".into())).size(size) }
pub fn muted(t: impl Into<String>) -> RichText { RichText::new(t).color(MUTED).size(13.0) }

/// Card colour for this window (see `glass`); computed before `card` so its contents may change `app`.
pub fn card_fill(app: &App) -> Color32 { glass(bg(2), app) }

/// One UI card.
pub fn card<R>(ui: &mut Ui, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new().fill(fill).corner_radius(CARD_R).inner_margin(egui::Margin::symmetric(16, 12))
        .show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner
}

/// Section label above a card (One UI: 13 px semibold, secondary colour, aligned with the card text).
pub fn header(ui: &mut Ui, title: &str) {
    ui.add_space(12.0);
    ui.horizontal(|ui| { ui.add_space(16.0); ui.label(RichText::new(title).size(13.0).color(MUTED).family(egui::FontFamily::Name("bold".into()))); });
}

/// Filled button (accent = primary).
pub fn pill(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, col) = if primary { (accent(), pal().on_accent) } else { (bg(4), TEXT) };
    ui.add(egui::Button::new(RichText::new(label).size(14.0).color(col)).fill(fill).corner_radius(BTN_R).min_size(vec2(0.0, 34.0)))
}

/// Admin action: shield icon, Windows will ask.
pub fn shield(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(format!("{}  {label}", ic::SHIELD)).size(14.0).color(if enabled { pal().on_accent } else { MUTED }))
        .fill(if enabled { accent() } else { bg(3) }).corner_radius(BTN_R).min_size(vec2(0.0, 34.0)))
}

/// Small coloured label chip.
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, fill: Color32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), fg);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(16.0, 8.0), Sense::hover());
    ui.painter().rect_filled(rect, BTN_R, fill);
    ui.painter().galley(rect.min + vec2(8.0, 4.0), g, fg);
    resp
}

pub fn group_colors(g: galaxy_procinfo::Group) -> (Color32, Color32) {
    match g {
        galaxy_procinfo::Group::Essential => (pal().accent_text, pal().accent_bg),
        galaxy_procinfo::Group::Optional => (MUTED, bg(4)),
        galaxy_procinfo::Group::Bloat => (WARN, tint(WARN)),
    }
}

/// One UI switch. Returns true when tapped.
pub fn switch(ui: &mut Ui, on: bool, enabled: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(54.0, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    let t = ui.ctx().animate_bool(resp.id, on);
    let p = ui.painter();
    let track = if on { accent() } else { bg(4) };
    p.rect_filled(rect, PILL, if enabled { track } else { track.gamma_multiply(0.5) });
    if !on { p.rect_stroke(rect, PILL, Stroke::new(1.5, DISABLED), egui::StrokeKind::Inside); }
    let x = egui::lerp(rect.left() + 16.0..=rect.right() - 16.0, t);
    p.circle_filled(pos2(x, rect.center().y), 11.0, if on { Color32::WHITE } else { Color32::from_gray(200) });
    enabled && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Segmented buttons. Returns the tapped index.
pub fn segmented(ui: &mut Ui, items: &[&str], selected: usize) -> Option<usize> {
    let mut out = None;
    egui::Frame::new().fill(bg(3)).corner_radius(BTN_R + 2).inner_margin(3).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (i, it) in items.iter().enumerate() {
                let on = selected == i;
                let b = egui::Button::new(RichText::new(*it).size(13.5).color(if on { pal().on_accent } else { TEXT }))
                    .fill(if on { accent() } else { Color32::TRANSPARENT }).corner_radius(BTN_R).min_size(vec2(0.0, 30.0));
                if ui.add(b).clicked() { out = Some(i); }
            }
        });
    });
    out
}

/// Line graph of one or two 60 s rings (second one dashed-looking, dimmer). `max` 0 = auto.
pub fn graph(ui: &mut Ui, size: egui::Vec2, a: &Ring, b: Option<&Ring>, color: Color32, max: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    let p = ui.painter_at(rect);
    let grid = Stroke::new(1.0, color.gamma_multiply(0.18));
    let small = rect.height() < 70.0;
    if !small {
        for i in 1..10 { p.hline(rect.x_range(), rect.top() + rect.height() * i as f32 / 10.0, grid); }
        for i in 1..12 { p.vline(rect.left() + rect.width() * i as f32 / 12.0, rect.y_range(), grid); }
    }
    let top = if max > 0.0 { max } else { a.max().max(b.map(|r| r.max()).unwrap_or(0.0)).max(1e-3) * 1.15 };
    let plot = |r: &Ring, c: Color32, fill: bool| {
        let n = r.len();
        if n < 2 { return; }
        let step = rect.width() / (crate::ring::LEN - 1) as f32;
        let x0 = rect.right() - step * (n - 1) as f32;
        let pts: Vec<egui::Pos2> = r.iter().enumerate()
            .map(|(i, v)| pos2(x0 + i as f32 * step, rect.bottom() - (v / top).clamp(0.0, 1.0) * (rect.height() - 4.0) - 2.0)).collect();
        if fill {
            let mut mesh = egui::Mesh::default();
            let fc = c.gamma_multiply(0.16);
            for (i, q) in pts.iter().enumerate() {
                mesh.colored_vertex(*q, fc);
                mesh.colored_vertex(pos2(q.x, rect.bottom()), fc);
                if i > 0 {
                    let k = (i * 2) as u32;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k, k + 1);
                }
            }
            p.add(mesh);
        }
        p.add(egui::Shape::line(pts, Stroke::new(1.3, c)));
    };
    plot(a, color, true);
    if let Some(b) = b { plot(b, c_mix(color), false); }
    p.rect_stroke(rect, 0, Stroke::new(1.0, color.gamma_multiply(0.75)), egui::StrokeKind::Inside);
    resp
}

/// Second-series colour: lighter version.
fn c_mix(c: Color32) -> Color32 { Color32::from_rgb(c.r() / 2 + 120, c.g() / 2 + 120, c.b() / 2 + 120) }

/// Flat command button of a page header (icon + label), like Task Manager's command bar.
pub fn cmd(ui: &mut Ui, icon: &str, label: &str, enabled: bool) -> egui::Response {
    let c = if enabled { TEXT } else { DISABLED };
    ui.add_enabled(enabled, egui::Button::new(RichText::new(format!("{icon}  {label}")).size(14.0).color(c)).fill(Color32::TRANSPARENT).corner_radius(BTN_R).min_size(vec2(0.0, 34.0)))
}

/// Page title on the left, its commands on the right (added right to left), a line below.
pub fn page_head(ui: &mut Ui, title: &str, commands: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        ui.add_space(8.0);
        ui.label(bold(title, 18.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.spacing_mut().item_spacing.x = 4.0; commands(ui) });
    });
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, line()));
}

const NAV_WIDE: f32 = 216.0;
const NAV_SLIM: f32 = 52.0;

pub fn draw(ui: &mut Ui, app: &mut App) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::TRANSPARENT)).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let all = ui.max_rect();
        // labels need room: narrow windows always get the icon-only menu
        let nav_w = if app.settings.nav && all.width() >= 860.0 { NAV_WIDE } else { NAV_SLIM };
        let top = 48.0;
        let part = |ui: &mut Ui, r: Rect| { let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::top_down(egui::Align::Min))); c.spacing_mut().item_spacing = vec2(8.0, 8.0); c };
        let strip = Rect::from_min_size(all.min, vec2(all.width(), top));
        top_strip(&mut part(ui, strip), app, strip);
        let nav_r = Rect::from_min_max(pos2(all.left(), all.top() + top), pos2(all.left() + nav_w, all.bottom()));
        nav(&mut part(ui, nav_r), app, nav_r);
        let body = Rect::from_min_max(pos2(nav_r.right(), nav_r.top()), all.max);
        let edge = Stroke::new(1.0, line());
        ui.painter().rect_stroke(Rect::from_min_max(body.min, body.max + vec2(12.0, 12.0)), CARD_R, edge, egui::StrokeKind::Inside);
        let mut page = part(ui, Rect::from_min_max(body.min + vec2(12.0, 4.0), body.max - vec2(8.0, 4.0)));
        let ui = &mut page;
        match app.tab {
            Tab::Processes => processes::page(ui, app),
            Tab::Performance => performance::page(ui, app),
            Tab::Startup => startup::page(ui, app),
            Tab::Details => details::page(ui, app),
            Tab::Services => services::page(ui, app),
            Tab::Slow => slow::page(ui, app),
            Tab::Galaxy => galaxy::page(ui, app),
            Tab::Options => options::page(ui, app),
        }
    });
    processes::properties(ui.ctx(), app);
    speedup::sheet(ui.ctx(), app);
    run_dialog(ui.ctx(), app);
    affinity_dialog(ui.ctx(), app);
    dialog(ui.ctx(), app);
    toast(ui.ctx(), app);
}

/// Above everything: menu button, the search box in the middle, state chips on the right.
fn top_strip(ui: &mut Ui, app: &mut App, r: Rect) {
    let resp = ui.interact(Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(40.0, 36.0)), ui.scope_id().with("menu"), Sense::click());
    if resp.hovered() { ui.painter().rect_filled(resp.rect, BTN_R, bg(4)); }
    ui.painter().text(resp.rect.center(), egui::Align2::CENTER_CENTER, ic::MENU, egui::FontId::proportional(16.0), TEXT);
    if resp.on_hover_text("Show or hide the menu labels").clicked() { app.settings.nav = !app.settings.nav; app.settings.save(); }

    let w = (r.width() - 2.0 * 180.0).clamp(200.0, 440.0);
    let x = (r.center().x - w / 2.0).max(r.left() + 56.0);
    let bx = Rect::from_min_size(pos2(x, r.top() + 8.0), vec2(w, 32.0));
    ui.painter().rect(bx, BTN_R, bg(3), Stroke::new(1.0, line()), egui::StrokeKind::Inside);
    ui.painter().text(pos2(bx.left() + 18.0, bx.center().y), egui::Align2::CENTER_CENTER, ic::SEARCH, egui::FontId::proportional(13.0), MUTED);
    let hint = if app.tab == Tab::Services { "Type a service name to search" } else if app.tab == Tab::Startup { "Type an app name to search" } else { "Type a name, publisher, or PID to search" };
    let edit = egui::TextEdit::singleline(&mut app.search).hint_text(hint).frame(egui::Frame::NONE).align(egui::Align2::LEFT_CENTER).font(egui::FontId::proportional(13.5));
    let e = ui.put(Rect::from_min_max(pos2(bx.left() + 34.0, bx.top()), bx.max - vec2(8.0, 0.0)), edit);
    if e.has_focus() { ui.painter().hline(bx.x_range().shrink(2.0), bx.bottom() - 1.0, Stroke::new(2.0, accent())); }
    // typing on a page without a list searches the processes, like Task Manager
    if e.changed() && !app.tab.searchable() { let q = std::mem::take(&mut app.search); app.open_tab(Tab::Processes); app.search = q; }

    let right = Rect::from_min_max(pos2(bx.right() + 8.0, r.top()), pos2(r.right() - 10.0, r.bottom()));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if app.elevated { chip(&mut c, &format!("{} Admin", ic::SHIELD), pal().accent_text, pal().accent_bg); }
    if app.snap.cpu.throttling { chip(&mut c, &format!("{} Hot", ic::HOT), WARN, tint(WARN)).on_hover_text(format!("Hot, slowed down. {}", app.snap.cpu.why)); }
    if app.upd.chip(&mut c) { app.quit = true; }
    if app.busy > 0 { c.spinner(); }
}

fn nav(ui: &mut Ui, app: &mut App, r: Rect) {
    let wide = r.width() > NAV_SLIM;
    let item = |ui: &mut Ui, app: &mut App, t: Tab, y: f32| {
        let rect = Rect::from_min_size(pos2(r.left() + 6.0, y), vec2(r.width() - 12.0, 38.0));
        let resp = ui.interact(rect, ui.scope_id().with(t.name()), Sense::click());
        let on = app.tab == t;
        if on || resp.hovered() { ui.painter().rect_filled(rect, BTN_R, if on { bg(4) } else { bg(3) }); }
        if on { ui.painter().rect_filled(Rect::from_center_size(pos2(rect.left() + 1.5, rect.center().y), vec2(3.0, 18.0)), 2, accent()); }
        ui.painter().text(pos2(rect.left() + 20.0, rect.center().y), egui::Align2::CENTER_CENTER, t.icon(), egui::FontId::proportional(16.0), TEXT);
        if wide { ui.painter().text(pos2(rect.left() + 44.0, rect.center().y), egui::Align2::LEFT_CENTER, t.name(), egui::FontId::proportional(14.0), TEXT); }
        let resp = if wide { resp } else { resp.on_hover_text(t.name()) };
        if resp.clicked() { app.open_tab(t); }
    };
    let mut y = r.top() + 2.0;
    for t in Tab::MAIN { item(ui, app, t, y); y += 40.0; }
    ui.painter().hline(r.x_range().shrink(12.0), y + 4.0, Stroke::new(1.0, line()));
    y += 9.0;
    for t in Tab::EXTRA { item(ui, app, t, y); y += 40.0; }
    item(ui, app, Tab::Options, (r.bottom() - 44.0).max(y));
}

/// "Run new task", like the box Windows Task Manager opens.
fn run_dialog(ctx: &egui::Context, app: &mut App) {
    let Some((mut text, mut admin)) = app.run.take() else { return };
    let (mut go, mut close) = (false, false);
    let elevated = app.elevated;
    let m = egui::Modal::new(egui::Id::unique("run"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(20).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(bold("Create new task", 18.0));
            ui.add(egui::Label::new(muted("Type the name of a program, folder, document, or website, and Windows will open it for you.")).wrap());
            ui.add_space(4.0);
            let e = ui.add(egui::TextEdit::singleline(&mut text).hint_text("Open").desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)));
            if !e.has_focus() && !e.lost_focus() { e.request_focus(); }
            if e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { go = true; }
            if elevated { ui.label(muted("Cosmos Tasks runs as administrator, so the new task will too.")); }
            else { ui.checkbox(&mut admin, "Create this task with administrator rights"); }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill(ui, "Cancel", false).clicked() { close = true; }
                if pill(ui, "OK", true).clicked() { go = true; }
            });
        });
    if go && !text.trim().is_empty() { app.run_task(text, admin); }
    else if !close && !m.should_close() { app.run = Some((text, admin)); }
}

/// "Set affinity": which cores an app may use.
fn affinity_dialog(ctx: &egui::Context, app: &mut App) {
    let Some((list, mut mask)) = app.affinity.take() else { return };
    let (mut go, mut close) = (false, false);
    let all = crate::sys::actions::all_cores();
    let dev = galaxy_device_info::device();
    let cores: Vec<usize> = (0..usize::BITS as usize).filter(|i| all >> i & 1 == 1).collect();
    let fast = cores.iter().filter(|&&i| dev.fast_core(i)).fold(0usize, |m, i| m | 1 << i);
    let m = egui::Modal::new(egui::Id::unique("affinity"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(20).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(bold("Processor affinity", 18.0));
            let name = list.first().map(|p| p.label().to_string()).unwrap_or_default();
            let who = if list.len() > 1 { format!("{name} and its {} other processes", list.len() - 1) } else { name };
            ui.add(egui::Label::new(muted(format!("Which cores may {who} use? This lasts until the app is closed."))).wrap());
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if pill(ui, "All cores", mask == all).clicked() { mask = all; }
                if dev.mixed_cores() {
                    if pill(ui, "Performance cores", mask == fast).clicked() { mask = fast; }
                    if pill(ui, "Efficiency cores", mask == all & !fast).clicked() { mask = all & !fast; }
                }
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt("affinity").max_height(260.0).show(ui, |ui| {
                egui::Grid::new("cores").num_columns(4).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
                    for (n, &i) in cores.iter().enumerate() {
                        let mut on = mask >> i & 1 == 1;
                        if ui.checkbox(&mut on, format!("CPU {i}")).changed() { mask ^= 1 << i; }
                        if n % 4 == 3 { ui.end_row(); }
                    }
                });
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill(ui, "Cancel", false).clicked() { close = true; }
                if ui.add_enabled_ui(mask != 0, |ui| pill(ui, "OK", true)).inner.clicked() { go = true; }
            });
        });
    if go { app.set_affinity(&list, mask); }
    else if !close && !m.should_close() { app.affinity = Some((list, mask)); }
}

fn dialog(ctx: &egui::Context, app: &mut App) {
    let Some(c) = &app.confirm else { return };
    let mut close = false;
    let mut accept = false;
    let m = egui::Modal::new(egui::Id::unique("confirm"))
        .frame(egui::Frame::new().fill(bg(2)).corner_radius(CARD_R).inner_margin(24).stroke(Stroke::new(1.0, line())))
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                if c.admin { ui.label(RichText::new(ic::SHIELD).size(22.0).color(accent())); }
                ui.add(egui::Label::new(bold(&c.title, 19.0)).wrap());
            });
            ui.add_space(8.0);
            for l in &c.body { ui.add(egui::Label::new(RichText::new(l).size(14.0)).wrap()); ui.add_space(2.0); }
            if c.admin {
                ui.add_space(4.0);
                ui.label(muted("Windows will ask for administrator permission for this one change."));
            }
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let fill = if c.danger { DANGER } else { accent() };
                let label = if c.admin { format!("{}  {}", ic::SHIELD, c.button) } else { c.button.clone() };
                if ui.add(egui::Button::new(bold(label, 14.5).color(Color32::WHITE)).fill(fill).corner_radius(BTN_R).min_size(vec2(120.0, 36.0))).clicked() { accept = true; }
                if ui.add(egui::Button::new("Cancel").fill(bg(3)).corner_radius(BTN_R).min_size(vec2(104.0, 36.0))).clicked() { close = true; }
            });
        });
    if m.should_close() { close = true; }
    if accept {
        let c = app.confirm.take().unwrap();
        app.accept(c.act);
    } else if close { app.confirm = None; }
}

fn toast(ctx: &egui::Context, app: &mut App) {
    let Some((msg, at)) = &app.toast else { return };
    let age = at.elapsed().as_secs_f32();
    if age > 3.5 + msg.len() as f32 / 40.0 { app.toast = None; return; }
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast")).order(egui::Order::Tooltip).interactable(false)
        .fixed_pos(pos2(screen.center().x, screen.bottom() - 32.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .show(ctx, |ui| {
            egui::Frame::new().fill(bg(4)).stroke(Stroke::new(1.0, Color32::from_white_alpha(20))).corner_radius(CARD_R).inner_margin(egui::Margin::symmetric(20, 10))
                .show(ui, |ui| { ui.set_max_width(ui.available_width().min(620.0)); ui.label(RichText::new(msg.as_str()).size(14.0)); });
        });
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
}
