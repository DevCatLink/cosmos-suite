//! A host's apps as a box-art grid (cached on disk). The running app gets Resume / Quit.

use egui::{Color32, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Dialog, Screen, Status};

pub fn page(ui: &mut Ui, app: &mut App, i: usize) {
    if i >= app.hosts.len() { app.open(Screen::Hosts); return; }
    let h = app.hosts[i].clone();
    let rt_status = app.rt[i].status;
    let running = app.rt[i].info.as_ref().map(|s| s.current_game).unwrap_or(0);
    let s = &h.stream;
    let quality = s.preset().map(|k| crate::config::PRESETS[k].name).unwrap_or("Custom");
    let sub = format!("{}  ·  {quality} quality", match rt_status {
        Status::Online => "Ready", Status::Busy => "Playing", Status::Offline => "Offline", Status::Unknown => "Checking…" });
    let back = title_bar(ui, true, &h.name, &sub, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
        let m = more_dots(ui, r, ui.scope_id().with("apps-more"));
        egui::Popup::menu(&m).id(m.id.with("menu")).show(|ui| {
            ui.set_width(220.0);
            if menu_item(ui, ic::SETTINGS, "Stream settings", false) { app.open(Screen::HostSettings(i)); ui.close(); }
            if menu_item(ui, ic::REFRESH, "Refresh", false) { app.reload_apps(i); ui.close(); }
            if running != 0 && menu_item(ui, ic::STOP, "Quit running game", true) { app.dialog = Some(Dialog::QuitApp(i)); ui.close(); }
        });
    });
    if back { app.open(Screen::Hosts); return; }
    if !h.paired() {
        if notice(ui, ic::LOCK, "Not paired", "This PC doesn't know Cosmos Play (yet, or any more).", Some(&format!("{}  Pair now", ic::LOCK))) { app.start_pairing(i); }
        return;
    }
    if rt_status == Status::Offline {
        let wake = (!h.mac.is_empty()).then(|| format!("{}  Wake PC", ic::POWER));
        if notice(ui, ic::POWER, "The PC is offline", "Turn it on, or wake it over the network if it supports wake-on-LAN.", wake.as_deref()) { app.wake_host(i); }
        ui.add_space(16.0);
    }
    let apps = app.rt[i].apps.clone();
    if apps.is_empty() {
        if app.rt[i].apps_loading {
            ui.add_space(32.0);
            ui.vertical_centered(|ui| { ui.spinner(); ui.label(muted("Loading games…")); });
        } else if let Some(e) = app.rt[i].apps_error.clone() {
            if notice(ui, ic::WARN, "Couldn't load the games", &e, Some("Try again")) { app.load_apps(i); }
        } else if app.rt[i].apps_loaded {
            if notice(ui, ic::GAME, "No games yet", "Add games on the PC in Sunshine, under Applications.", Some("Refresh")) { app.reload_apps(i); }
        } else if rt_status != Status::Offline { app.load_apps(i); }
        return;
    }
    egui::ScrollArea::vertical().id_salt(("games", i)).auto_shrink([false, false]).show(ui, |ui| {
        let w = ui.available_width();
        let tile_w = 168.0;
        let gap = 16.0;
        let cols = (((w + gap) / (tile_w + gap)).floor().max(1.0) as usize).min(apps.len()).max(1);
        let pad = ((w - (cols as f32 * (tile_w + gap) - gap)) / 2.0).max(0.0);
        for r in 0..apps.len().div_ceil(cols) {
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.spacing_mut().item_spacing.x = gap;
                for c in 0..cols {
                    let k = r * cols + c;
                    let Some(a) = apps.get(k) else { break };
                    tile(ui, app, i, a, running == a.id, running != 0, tile_w);
                }
            });
            ui.add_space(gap);
        }
    });
}

/// A centred status card with one primary action (or none). True when the action was tapped.
fn notice(ui: &mut Ui, icon: &str, title: &str, text: &str, action: Option<&str>) -> bool {
    let mut hit = false;
    column(ui, 720.0, |ui| card(ui, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 22.0, bg(3));
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(18.0), MUTED);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.label(bold(title, 17.0));
                ui.add(egui::Label::new(muted(text)).wrap());
            });
        });
        if let Some(a) = action {
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { hit = pill(ui, a, true).clicked(); });
        }
    }));
    hit
}

fn tile(ui: &mut Ui, app: &mut App, host: usize, a: &crate::nv::host::App, is_running: bool, other_running: bool, w: f32) {
    let h = w * 4.0 / 3.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h + 44.0), Sense::click());
    let art = egui::Rect::from_min_size(rect.min, vec2(w, h));
    let tex = app.boxart(host, a.id);
    let p = ui.painter();
    p.rect_filled(art, R_GROUP, bg(3));
    match tex {
        Some(t) => { egui::Image::new(&t).corner_radius(R_GROUP).paint_at(ui, art); }
        None => { p.text(art.center(), egui::Align2::CENTER_CENTER, ic::GAME, egui::FontId::proportional(40.0), DISABLED); }
    }
    let p = ui.painter();
    if resp.hovered() || resp.has_focus() { p.rect_stroke(art, R_GROUP, Stroke::new(2.5, accent()), egui::StrokeKind::Inside); }
    if is_running {
        p.rect_stroke(art, R_GROUP, Stroke::new(3.0, GOOD), egui::StrokeKind::Inside);
        let g = ui.painter().layout_no_wrap(format!("{}  Running", ic::PLAY), egui::FontId::proportional(13.0), GOOD);
        let b = egui::Rect::from_min_size(art.min + vec2(8.0, 8.0), vec2(g.size().x + 20.0, 28.0));
        let p = ui.painter();
        p.rect_filled(b, PILL, Color32::from_black_alpha(200));
        p.galley(b.center() - g.size() / 2.0, g, GOOD);
    }
    let title = egui::WidgetText::from(RichText::new(&a.title).size(14.0)).into_galley(ui, Some(egui::TextWrapMode::Truncate), w, egui::FontId::proportional(14.0));
    ui.painter().galley(pos2(rect.left() + 4.0, art.bottom() + 12.0), title, TEXT);
    let resp = resp.on_hover_text(if is_running { "Resume" } else { "Start streaming" });
    if resp.clicked() {
        if is_running { app.request_stream(host, a, true); }
        else if other_running { app.dialog = Some(Dialog::QuitApp(host)); app.toast("Another app is running: quit it first."); }
        else { app.request_stream(host, a, false); }
    }
    resp.context_menu(|ui| {
        ui.set_width(200.0);
        if is_running {
            if menu_item(ui, ic::PLAY, "Resume", false) { app.request_stream(host, a, true); ui.close(); }
            if menu_item(ui, ic::STOP, "Quit app", true) { app.dialog = Some(Dialog::QuitApp(host)); ui.close(); }
        } else if menu_item(ui, ic::PLAY, "Start", false) { app.request_stream(host, a, false); ui.close(); }
    });
}
