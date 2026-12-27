//! Message list (One UI Email style): big title, search pill, filter chips, conversations grouped
//! by day in rounded cards, swipe actions on touch, long-press / avatar / Ctrl-click multi-select
//! with a floating action bar, and the floating Compose button. Only visible rows are laid out.

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Ui, pos2, vec2};

use super::*;
use crate::app::{App, ListFilter, Row, Swipe};
use crate::mail::store::Scope;
use crate::mail::util;

const ROW_H: f32 = 80.0;
const HEAD_H: f32 = 36.0;

/// One line of the laid-out list: a day header, or row `i` (first / last in its day group).
#[derive(Clone)]
pub enum Item { Head(String), Row(usize, bool, bool) }

/// The list layout (day headers + rows with their y offsets), rebuilt only when the rows or the
/// day change, so a frame never formats 2,000 day labels.
#[derive(Default)]
pub struct Layout { pub items: Vec<Item>, pub ys: Vec<f32>, pub height: f32, pub rows: usize, pub day: i64, pub stamp: u64 }

#[derive(Clone, Copy, Default)]
struct SwipeState { dx: f32, horizontal: Option<bool> }

pub fn ui(ui: &mut Ui, app: &mut App) {
    header(ui, app);
    if app.show_outbox { outbox(ui, app); return; }
    let area = ui.available_rect_before_wrap();
    rows(ui, app);
    if !app.selected.is_empty() { selection_bar(ui, app, area); } else { fab(ui, app, area); }
}

fn header(ui: &mut Ui, app: &mut App) {
    ui.horizontal(|ui| {
        if !app.drawer_docked && icon_button(ui, ic::MENU, "Folders").clicked() { app.drawer = !app.drawer; }
        ui.vertical(|ui| {
            if !app.selected.is_empty() {
                ui.label(bold(format!("{} selected", app.selected.len()), 28.0));
                if ui.add(egui::Label::new(RichText::new("Select all").size(12.5).color(accent_text())).sense(Sense::click())).clicked() {
                    app.selected = app.rows.iter().map(|r| r.key.clone()).collect();
                }
            } else {
                ui.label(bold(app.scope_title(), 28.0));
                let unread: usize = app.rows.iter().map(|r| r.unread.min(1)).sum();
                let sub = if app.show_outbox { format!("{} waiting to send", app.outbox.0) }
                    else if app.search_on && !app.search.is_empty() { format!("{} result{}", app.rows.len(), if app.rows.len() == 1 { "" } else { "s" }) }
                    else if unread > 0 { format!("{unread} unread") } else { String::new() };
                if !sub.is_empty() { ui.label(RichText::new(sub).size(13.0).color(accent_text())); }
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !app.selected.is_empty() {
                if icon_button(ui, ic::CLOSE, "Cancel selection").clicked() { app.selected.clear(); }
                return;
            }
            if icon_button(ui, ic::SYNC, "Sync now (F5)").clicked() { app.sync_now(); }
            if let Some(f) = app.scope_folder().filter(|f| f.role == "trash" || f.role == "junk") {
                let (id, name) = (f.id, crate::app::folder_label(f));
                if !app.rows.is_empty() && chip(ui, "Empty", false).on_hover_text("Delete everything in this folder forever").clicked() { app.confirm = Some(crate::app::Confirm::EmptyFolder(name, app.db.list(Scope::Folder(id), false, false, 100_000))); }
            }
            if app.metered {
                status_chip(ui, ic::PHONE, "Using phone data", pal().accent_bg, accent_text())
                    .on_hover_text("Metered connection: only headers sync. Messages and attachments load when you open them, and remote images stay off.");
            }
        });
    });
    ui.add_space(8.0);
    if app.show_outbox { return; }
    // search pill
    egui::Frame::new().fill(bg(3)).corner_radius(PILL).inner_margin(egui::Margin { left: 14, right: 6, top: 4, bottom: 4 }).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(ic::SEARCH).size(14.0).color(MUTED));
            let te = egui::TextEdit::singleline(&mut app.search).hint_text("Search mail").frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(0, 10))).desired_width(ui.available_width() - 40.0).font(egui::FontId::proportional(14.5));
            let r = ui.add(te);
            if app.focus_search { r.request_focus(); app.focus_search = false; }
            if r.changed() { app.search_changed(); }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) { app.server_search(); }
            if app.search_on && ui.add(egui::Button::new(RichText::new(ic::CLOSE).size(11.0)).fill(Color32::TRANSPARENT).corner_radius(PILL)).clicked() {
                app.search.clear();
                app.search_changed();
            }
        });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if app.search_on {
            let label = if app.server_searching > 0 { "Searching the server…".to_string() } else if app.server_hits.is_some() { "Server results included".into() } else { format!("{}  Search on server", ic::GLOBE) };
            if chip(ui, &label, app.server_hits.is_some()).on_hover_text("Also search messages that aren't downloaded yet (Enter)").clicked() && app.server_searching == 0 { app.server_search(); }
        } else {
            for (f, name) in [(ListFilter::All, "All"), (ListFilter::Unread, "Unread"), (ListFilter::Flagged, "Flagged")] {
                if chip(ui, name, app.filter == f).clicked() { app.filter = f; app.list_dirty = true; }
            }
        }
    });
    ui.add_space(6.0);
}

fn build_layout(app: &App, day: i64) -> Layout {
    let n = app.rows.len();
    let secs: Vec<String> = app.rows.iter().map(|r| util::day_section(r.latest.date)).collect();
    let mut items = Vec::with_capacity(n + 16);
    for i in 0..n {
        let first = i == 0 || secs[i] != secs[i - 1];
        if first { items.push(Item::Head(secs[i].clone())); }
        let last_in = i + 1 == n || secs[i + 1] != secs[i];
        items.push(Item::Row(i, first, last_in));
    }
    let mut ys = Vec::with_capacity(items.len());
    let mut y = 0.0;
    for it in &items { ys.push(y); y += match it { Item::Head(_) => HEAD_H, Item::Row(..) => ROW_H }; }
    Layout { items, ys, height: y, rows: n, day, stamp: app.rows_stamp }
}

fn rows(ui: &mut Ui, app: &mut App) {
    if app.rows.is_empty() {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            let t = if app.search_on { "No matches" } else if app.status.values().any(|s| s.syncing) { "Syncing…" } else { "Nothing here" };
            ui.label(RichText::new(t).size(15.0).color(MUTED));
        });
        return;
    }
    let day = util::today();
    if app.layout.stamp != app.rows_stamp || app.layout.day != day || app.layout.rows != app.rows.len() {
        app.layout = build_layout(app, day);
    }
    let layout = std::mem::take(&mut app.layout);
    let (list, ys, y) = (&layout.items, &layout.ys, layout.height);
    let can_older = matches!(app.scope, Scope::Folder(_)) && !app.search_on;
    let total = y + if can_older { 56.0 } else { 0.0 } + 90.0;
    let swipe_id = egui::Id::unique("swipe");
    let mut action: Option<(String, &'static str)> = None;
    egui::ScrollArea::vertical().id_salt(("list", format!("{:?}{:?}", app.scope, app.filter))).auto_shrink([false, false]).scroll_source(egui::scroll_area::ScrollSource { scroll_bar: true, drag: egui::scroll_area::DragScroll::Never, mouse_wheel: true })
        .show_viewport(ui, |ui, vp| {
            ui.set_height(total);
            let origin = ui.max_rect().min;
            let w = ui.available_width();
            let first = ys.partition_point(|&y| y + ROW_H < vp.min.y);
            for (k, it) in list.iter().enumerate().skip(first) {
                let y = ys[k];
                if y > vp.max.y { break; }
                match it {
                    Item::Head(t) => {
                        ui.painter().text(origin + vec2(16.0, y + HEAD_H - 12.0), egui::Align2::LEFT_BOTTOM, t, egui::FontId::new(13.0, egui::FontFamily::Name("bold".into())), MUTED);
                    }
                    Item::Row(i, top, bottom) => {
                        let rect = Rect::from_min_size(origin + vec2(0.0, y), vec2(w, ROW_H));
                        if let Some(a) = row(ui, app, *i, rect, *top, *bottom, swipe_id) { action = Some(a); }
                    }
                }
            }
            if can_older {
                let r = Rect::from_min_size(origin + vec2(0.0, y + 10.0), vec2(w, 40.0));
                if ui.put(r, egui::Button::new(RichText::new("Load older messages").size(13.0).color(accent_text())).fill(bg(3)).corner_radius(PILL)).clicked()
                    && let Some(f) = app.scope_folder().cloned() {
                        if app.metered { app.toast("Loading older headers (small download)…"); }
                        app.engine.load_older(&f);
                        app.list_limit += 500;
                    }
            }
        });
    app.layout = layout;
    if let Some((key, act)) = action { run_row_action(app, &key, act); }
}

/// Paint and handle one row. Returns an action for the row (swipe or context menu).
fn row(ui: &mut Ui, app: &mut App, i: usize, rect: Rect, top: bool, bottom: bool, swipe_id: egui::Id) -> Option<(String, &'static str)> {
    let r: Row = app.rows[i].clone();
    let id = egui::Id::unique(("row", &r.key));
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let mut out = None;
    // ---- swipe (touch or mouse drag): horizontal → action, vertical → scroll the list
    let mut st: SwipeState = ui.ctx().data(|d| d.get_temp(swipe_id.with(&r.key))).unwrap_or_default();
    if resp.dragged() {
        let d = resp.drag_delta();
        if st.horizontal.is_none() {
            let total = resp.total_drag_delta().unwrap_or_default();
            if total.length() > 8.0 { st.horizontal = Some(total.x.abs() > total.y.abs() * 1.3); }
        }
        match st.horizontal {
            Some(true) => st.dx += d.x,
            Some(false) => ui.scroll_with_delta(vec2(0.0, d.y)),
            None => {}
        }
        ui.ctx().data_mut(|m| m.insert_temp(swipe_id.with(&r.key), st));
    }
    if resp.drag_stopped() {
        let threshold = rect.width() * 0.32;
        if st.horizontal == Some(true) && st.dx.abs() > threshold {
            let s = if st.dx < 0.0 { app.s.swipe_left } else { app.s.swipe_right };
            out = swipe_action(s).map(|a| (r.key.clone(), a));
        }
        ui.ctx().data_mut(|m| m.remove::<SwipeState>(swipe_id.with(&r.key)));
        st = SwipeState::default();
    }
    let dx = if resp.dragged() && st.horizontal == Some(true) { st.dx } else { 0.0 };
    let radius = CornerRadius { nw: if top { 22 } else { 0 }, ne: if top { 22 } else { 0 }, sw: if bottom { 22 } else { 0 }, se: if bottom { 22 } else { 0 } };
    let selected = app.selected.contains(&r.key);
    let is_open = app.open.as_ref().is_some_and(|o| o.key == r.key) || app.cursor.as_deref() == Some(r.key.as_str()) && app.open.is_some();
    let p = ui.painter_at(rect);
    // swipe background
    if dx.abs() > 1.0 {
        let s = if dx < 0.0 { app.s.swipe_left } else { app.s.swipe_right };
        let (icon, color) = swipe_look(s, &r);
        let armed = dx.abs() > rect.width() * 0.32;
        p.rect_filled(rect, radius, if armed { color } else { color.gamma_multiply(0.55) });
        let at = if dx < 0.0 { rect.right_center() - vec2(34.0, 0.0) } else { rect.left_center() + vec2(34.0, 0.0) };
        p.text(at, egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(20.0), Color32::WHITE);
    }
    let card = rect.translate(vec2(dx, 0.0));
    let fill = if selected || is_open { pal().accent_bg } else if resp.hovered() { bg(3) } else { glass(bg(2), app) };
    p.rect_filled(card, radius, fill);
    if !bottom && !selected { p.hline(egui::Rangef::new(card.left() + 70.0, card.right() - 16.0), card.bottom() - 0.5, egui::Stroke::new(1.0, line())); }
    // account colour stripe in the unified views
    if app.s.accounts.len() > 1 && !matches!(app.scope, Scope::Folder(_)) {
        p.rect_filled(Rect::from_min_size(card.min + vec2(4.0, 22.0), vec2(3.0, ROW_H - 44.0)), 2.0, app.account_color(&r.latest.account));
    }
    // avatar (click = select)
    let av = Rect::from_center_size(card.left_center() + vec2(36.0, 0.0), vec2(42.0, 42.0));
    let name = if r.latest.from_name.is_empty() { r.latest.from_addr.clone() } else { r.latest.from_name.clone() };
    let mut avui = ui.new_child(egui::UiBuilder::new().max_rect(av));
    if avatar(&mut avui, &name, 42.0, selected).clicked() { toggle(app, &r.key); }
    let unread = r.unread > 0;
    let x0 = card.left() + 68.0;
    let wtext = card.right() - 14.0 - x0;
    let fonts = (egui::FontId::new(15.0, if unread { egui::FontFamily::Name("bold".into()) } else { egui::FontFamily::Proportional }), egui::FontId::proportional(13.5), egui::FontId::proportional(12.5));
    let date = util::short_date(r.latest.date);
    let dg = p.layout_no_wrap(date, egui::FontId::proportional(12.0), if unread { accent_text() } else { MUTED });
    let dw = dg.size().x;
    p.galley(pos2(card.right() - 16.0 - dw, card.top() + 14.0), dg, MUTED);
    let people = if app.s.conversations && r.ids.len() > 1 { r.people.clone() } else { name.clone() };
    let mut y = card.top() + 12.0;
    let g = elide(&p, people, fonts.0.clone(), TEXT, wtext - dw - 40.0);
    let gw = g.size().x;
    p.galley(pos2(x0, y), g, TEXT);
    if r.ids.len() > 1 {
        let c = pos2(x0 + gw + 16.0, y + 10.0);
        let t = p.layout_no_wrap(r.ids.len().to_string(), egui::FontId::proportional(11.0), MUTED);
        p.rect_filled(Rect::from_center_size(c, t.size() + vec2(10.0, 2.0)), PILL, bg(4));
        p.galley(c - t.size() / 2.0, t, MUTED);
    }
    y += 22.0;
    let mut icons = String::new();
    if r.latest.answered { icons.push_str(ic::REPLY); }
    if r.flagged { if !icons.is_empty() { icons.push(' '); } icons.push_str(ic::FLAG); }
    if r.attach { if !icons.is_empty() { icons.push(' '); } icons.push_str(ic::ATTACH); }
    let iw = if icons.is_empty() { 0.0 } else { 56.0 };
    let mut subj = if r.latest.subject.is_empty() { "(no subject)".to_string() } else { r.latest.subject.clone() };
    if r.latest.draft { subj = format!("[Draft] {subj}"); }
    let g = elide(&p, subj, if unread { egui::FontId::new(13.5, egui::FontFamily::Name("bold".into())) } else { fonts.1.clone() }, if unread { TEXT } else { TEXT.gamma_multiply(0.85) }, wtext - iw);
    p.galley(pos2(x0, y), g, TEXT);
    if !icons.is_empty() {
        p.text(pos2(card.right() - 16.0, y + 1.0), egui::Align2::RIGHT_TOP, icons, egui::FontId::proportional(13.0), if r.flagged { FLAG_COLOR } else { MUTED });
    }
    y += 20.0;
    let snip = if r.latest.snippet.is_empty() { if r.latest.has_body { String::new() } else if app.metered { "Opens on demand (phone data)".into() } else { String::new() } } else { r.latest.snippet.clone() };
    let g = elide(&p, snip, fonts.2.clone(), MUTED, wtext);
    p.galley(pos2(x0, y), g, MUTED);
    if unread { p.circle_filled(pos2(card.left() + 12.0, card.center().y), 4.0, accent()); }

    // ---- clicks
    if resp.clicked() {
        let m = ui.input(|i| i.modifiers);
        if m.ctrl || m.command || !app.selected.is_empty() { toggle(app, &r.key); }
        else if m.shift && app.cursor.is_some() {
            let a = app.rows.iter().position(|x| Some(&x.key) == app.cursor.as_ref()).unwrap_or(i);
            for k in a.min(i)..=a.max(i) { app.selected.insert(app.rows[k].key.clone()); }
        } else { open(app, &r.key); }
    }
    if resp.long_touched() { toggle(app, &r.key); }
    resp.context_menu(|ui| {
        one_ui_menu(ui);
        let items: [(&str, &str, &'static str, bool); 9] = [
            (ic::REPLY, "Reply", "reply", false), (ic::REPLY_ALL, "Reply all", "reply_all", false), (ic::FORWARD, "Forward", "forward", false),
            (if unread { ic::READ } else { ic::UNREAD }, if unread { "Mark as read" } else { "Mark as unread" }, "toggle_read", false),
            (ic::FLAG, if r.flagged { "Remove flag" } else { "Flag" }, "flag", false),
            (ic::ARCHIVE, "Archive", "archive", false), (ic::MOVE, "Move to…", "move", false), (ic::SPAM, "Mark as spam", "spam", false),
            (ic::DELETE, "Delete", "delete", true),
        ];
        for (k, (icon, label, act, danger)) in items.into_iter().enumerate() {
            if k == 3 || k == 8 { ui.separator(); }
            let t = RichText::new(format!("{icon}   {label}"));
            if ui.button(if danger { t.color(DANGER) } else { t }).clicked() { out = Some((r.key.clone(), act)); ui.close(); }
        }
        ui.separator();
        if ui.button(format!("{}   Select", ic::CHECK)).clicked() { toggle(app, &r.key); ui.close(); }
    });
    out
}

fn elide(p: &egui::Painter, text: String, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.replace(['\n', '\r'], " "), font, color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    p.layout_job(job)
}

fn toggle(app: &mut App, key: &str) {
    if !app.selected.remove(key) { app.selected.insert(key.to_string()); }
    app.cursor = Some(key.to_string());
}

fn open(app: &mut App, key: &str) {
    // opening a message puts what you were writing into Drafts (One UI behaviour)
    if app.close_compose() { app.open_row(key); }
}

fn swipe_action(s: Swipe) -> Option<&'static str> {
    match s { Swipe::Archive => Some("archive"), Swipe::Delete => Some("delete"), Swipe::ReadUnread => Some("toggle_read"), Swipe::Flag => Some("flag"), Swipe::Nothing => None }
}

fn swipe_look(s: Swipe, r: &Row) -> (&'static str, Color32) {
    match s {
        Swipe::Archive => (ic::ARCHIVE, Color32::from_rgb(0x1E, 0x9E, 0x5A)),
        Swipe::Delete => (ic::DELETE, DANGER_FILL),
        Swipe::ReadUnread => (if r.unread > 0 { ic::READ } else { ic::UNREAD }, accent()),
        Swipe::Flag => (ic::FLAG, Color32::from_rgb(0xD9, 0x8E, 0x10)),
        Swipe::Nothing => ("", bg(3)),
    }
}

/// Run an action on one row (swipe, context menu) without disturbing the selection.
fn run_row_action(app: &mut App, key: &str, act: &str) {
    let saved = std::mem::take(&mut app.selected);
    app.selected.insert(key.to_string());
    match act {
        "reply" | "reply_all" | "forward" => {
            app.selected = saved;
            if app.open.as_ref().is_none_or(|o| o.key != key) { app.open_row(key); }
            crate::shortcuts::run(act, app);
            return;
        }
        "move" => app.move_ids = Some(app.targets()),
        a => crate::shortcuts::run(a, app),
    }
    app.selected = saved.into_iter().filter(|k| app.row(k).is_some()).collect();
}

fn selection_bar(ui: &mut Ui, app: &mut App, area: Rect) {
    let pos = pos2(area.center().x, area.bottom() - 18.0);
    let mut act = None;
    egui::Area::new(egui::Id::unique("selbar")).order(egui::Order::Foreground).fixed_pos(pos).pivot(egui::Align2::CENTER_BOTTOM).show(ui.ctx(), |ui| {
        floating_bar().show(ui, |ui| {
            ui.horizontal(|ui| {
                let t = app.targets();
                let any_unread = t.iter().any(|m| !m.seen);
                for (icon, tip, a) in [(if any_unread { ic::READ } else { ic::UNREAD }, if any_unread { "Mark read" } else { "Mark unread" }, "toggle_read"),
                    (ic::FLAG, "Flag", "flag"), (ic::ARCHIVE, "Archive", "archive"), (ic::MOVE, "Move", "move"), (ic::SPAM, "Spam", "spam"), (ic::DELETE, "Delete", "delete")] {
                    if ui.add_sized(vec2(48.0, 44.0), egui::Button::new(RichText::new(icon).size(17.0)).fill(Color32::TRANSPARENT).corner_radius(PILL)).on_hover_text(tip).clicked() { act = Some(a); }
                }
            });
        });
    });
    match act {
        Some("move") => { app.move_ids = Some(app.targets()); }
        Some(a) => crate::shortcuts::run(a, app),
        None => {}
    }
}

/// One UI floating "Compose" button.
fn fab(ui: &mut Ui, app: &mut App, area: Rect) {
    if app.s.accounts.is_empty() { return; }
    let pos = pos2(area.right() - 14.0, area.bottom() - 18.0);
    egui::Area::new(egui::Id::unique("fab")).order(egui::Order::Foreground).fixed_pos(pos).pivot(egui::Align2::RIGHT_BOTTOM).show(ui.ctx(), |ui| {
        let b = egui::Button::new(bold(format!("{}  Compose", ic::PEN), 15.0).color(pal().on_accent)).fill(accent()).stroke(egui::Stroke::NONE).corner_radius(PILL).min_size(vec2(138.0, 52.0));
        let f = egui::Frame::new().corner_radius(PILL).shadow(egui::epaint::Shadow { offset: [0, 6], blur: 20, spread: 0, color: Color32::from_black_alpha(150) });
        f.show(ui, |ui| { if ui.add(b).on_hover_text("New message (Ctrl+N)").clicked() { nav_open_new(app); } });
    });
}

pub fn nav_open_new(app: &mut App) {
    if app.s.accounts.is_empty() { app.settings = Some(settings::SettingsState::add_account()); return; }
    let c = compose::Compose::new(app, app.default_account());
    app.new_compose(c);
    app.drawer = false;
}

fn outbox(ui: &mut Ui, app: &mut App) {
    let items = app.db.outbox_all();
    if items.is_empty() { app.show_outbox = false; return; }
    if accent_pill(ui, "  Send all now  ").clicked() { app.db.outbox_retry_now(None); app.engine.kick_outbox(); }
    ui.add_space(8.0);
    let mut act: Option<(i64, &str)> = None;
    egui::ScrollArea::vertical().id_salt("outbox").auto_shrink([false, false]).show(ui, |ui| {
        for it in &items {
            card(app).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(bold(if it.subject.is_empty() { "(no subject)" } else { &it.subject }, 15.0));
                ui.label(RichText::new(format!("To {}", it.rcpts.join(", "))).size(12.5).color(MUTED));
                let from = app.account(&it.account).map(|a| a.label()).unwrap_or_default();
                ui.label(RichText::new(format!("From {from} · {}", util::short_date(it.created))).size(12.0).color(MUTED));
                if !it.error.is_empty() { ui.label(RichText::new(&it.error).size(12.5).color(DANGER)); }
                ui.horizontal(|ui| {
                    if chip(ui, "Send now", true).clicked() { act = Some((it.id, "retry")); }
                    ui.menu_button(RichText::new(ic::MORE).size(15.0), |ui| {
                        one_ui_menu(ui);
                        if ui.button(format!("{}   Edit", ic::EDIT)).clicked() { act = Some((it.id, "edit")); ui.close(); }
                        if ui.button(RichText::new(format!("{}   Delete", ic::DELETE)).color(DANGER)).clicked() { act = Some((it.id, "delete")); ui.close(); }
                    });
                });
            });
            ui.add_space(8.0);
        }
    });
    match act {
        Some((id, "retry")) => { app.db.outbox_retry_now(Some(id)); app.engine.kick_outbox(); app.toast("Sending…"); }
        Some((id, _)) if app.engine.is_sending(id) => app.toast("This message is being sent right now."),
        Some((id, "edit")) => {
            // out of the outbox only once everything of it is safely in the draft
            if let Some(it) = items.into_iter().find(|i| i.id == id) {
                let mut c = match compose::Compose::from_raw(&it.account, &it.raw, it.draft_uid.clone().map(|(f, uid)| (f, uid, 0))) { Ok(c) => c, Err(e) => { app.toast(e); return; } };
                // Bcc is only in the envelope of a queued message
                let bcc = crate::mail::mime::hidden_rcpts(&it.rcpts, &crate::mail::mime::parse_addresses(&c.to), &crate::mail::mime::parse_addresses(&c.cc));
                if !bcc.is_empty() { c.bcc = crate::mail::mime::format_addresses(&bcc); c.show_cc = true; }
                c.reply_to_id = it.reply_to;
                if !c.save_local(&app.db) { app.toast("Couldn't save the draft: is the disk full?"); return; }
                if app.db.outbox_take(id).is_none() { c.forget_local(&app.db); app.toast("This message has already been sent."); return; }
                app.new_compose(c);
                app.folders_dirty = true;
            }
        }
        Some((id, "delete")) => { app.db.outbox_done(id); app.folders_dirty = true; app.toast("Removed from the outbox"); }
        _ => {}
    }
}
