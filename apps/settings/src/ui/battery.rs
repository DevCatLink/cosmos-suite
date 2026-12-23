//! Power & battery: power mode (PowerSetActiveOverlayScheme), battery health and drain, Samsung's
//! battery protection (a link: it's Samsung Settings' own setting and stays untouched), energy
//! saver, screen-off / sleep / hibernate times and the lid and power button. Power plan values are
//! written as the user like Windows Settings does; only if Windows refuses one does it go through
//! one UAC prompt.

use egui::Ui;

use super::*;
use crate::actions::{Op, Plan};
use crate::sys::powercfg::{self, Kind, Source};
use crate::sys::shell;
use crate::undo::Change;

const PAGE: &str = "Power & battery";
const TIMES: &[u32] = &[0, 60, 120, 180, 300, 600, 900, 1200, 1800, 2700, 3600, 7200, 10800, 18000];

pub fn page(ui: &mut Ui, app: &mut App) {
    power_mode(ui, app);
    // a desktop PC has no battery to show and nothing to save
    if crate::sys::about::has_battery() { battery_cards(ui, app); }
    section(ui, app, "Screen and sleep", |ui, app| { settings(ui, app, &["display_off", "sleep_after", "hibernate_after"]); });
    let laptop = crate::sys::about::has_battery();
    section(ui, app, if laptop { "Lid and power button" } else { "Power button" }, |ui, app| {
        settings(ui, app, if laptop { &["lid", "power_button"] } else { &["power_button"] });
        ui.horizontal(|ui| { link(ui, "Power & sleep in Windows Settings", "ms-settings:powersleep"); });
    });
}

/// Everything about the battery itself: health, the live reading, Samsung's limit, energy saver.
fn battery_cards(ui: &mut Ui, app: &mut App) {
    app.monitor.want_battery();
    let live = app.monitor.live_light();
    section(ui, app, "Battery health", |ui, app| {
        let Some(b) = &app.battery else { ui.label(muted("No battery found.")); return };
        ui.horizontal_wrapped(|ui| {
            stat(ui, "Condition", &b.health().map(|h| format!("{h:.0} %")).unwrap_or_else(|| "–".into()), 110.0);
            stat(ui, "Holds now", &format!("{:.1} Wh", b.full as f32 / 1000.0), 120.0);
            stat(ui, "When new", &format!("{:.1} Wh", b.designed as f32 / 1000.0), 110.0);
            stat(ui, "Charge cycles", &if b.cycles > 0 { b.cycles.to_string() } else { "not reported".into() }, 130.0);
        });
        ui.label(muted(format!("{} {} {}", b.maker, b.name, b.chemistry)));
        if let Some(h) = b.health() {
            bar(ui, h / 100.0, if h > 80.0 { GOOD } else if h > 60.0 { WARN } else { DANGER }, ui.available_width().min(500.0));
        }
    });
    section(ui, app, "Right now", |ui, _app| {
        let Some(n) = live.battery else { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Reading…")); }); return };
        ui.horizontal_wrapped(|ui| {
            stat(ui, "Charge", &format!("{:.1} Wh", n.capacity_mwh as f32 / 1000.0), 110.0);
            let rate = match n.rate_mw { Some(r) if r < 0 => format!("{:.1} W drain", -r as f32 / 1000.0), Some(r) if r > 0 => format!("{:.1} W charging", r as f32 / 1000.0), _ => if n.charging { "Charging".into() } else if n.plugged { "Plugged in".into() } else { "–".into() } };
            stat(ui, "Power", &rate, 140.0);
            let left = n.remaining_s.map(|s| shell::duration(s as u64)).or_else(|| match n.rate_mw { Some(r) if r < 0 => Some(shell::duration((n.capacity_mwh as f32 / -r as f32 * 3600.0) as u64)), _ => None });
            stat(ui, "Time left", &left.unwrap_or_else(|| "–".into()), 130.0);
        });
    });
    // Samsung Settings' own charge limit: only on the Galaxy Book
    if crate::sys::about::samsung_pc() {
        section(ui, app, "Protect battery", |ui, app| {
            row(ui, "Stop charging before it is full", "Keeps the battery healthy when you're mostly plugged in. Samsung Settings owns this; Cosmos Settings never changes it.", |ui| {
                match app.samsung_settings.clone() {
                    Some(aumid) => { if pill(ui, "Open Samsung Settings", true).clicked() { shell::open(&format!("shell:AppsFolder\\{aumid}")); } }
                    None => { if pill(ui, "Get Samsung Settings", false).clicked() { shell::open("ms-windows-store://search/?query=Samsung%20Settings"); } }
                }
            });
        });
    }
    section(ui, app, "Energy saver", |ui, app| {
        if let Some(s) = powercfg::setting("saver_threshold") {
            if let Some(&cur) = app.power.get(&(s.key, Source::Dc)) {
                let always = cur >= 100;
                row(ui, "Always on battery", "Energy saver whenever the laptop is unplugged (dimmer screen, fewer background tasks).", |ui| {
                    if switch(ui, always) {
                        let v = if always { 20 } else { 100 };
                        let mut p = Plan::power(PAGE, s, Source::Dc, cur, v);
                        p.label = format!("Energy saver always on battery: {} → {}", onoff(always), onoff(!always));
                        app.change(p, "");
                    }
                    undo_chip(ui, app, "power:saver_threshold:dc");
                });
                if !always {
                    sep(ui);
                    percent(ui, app, s, Source::Dc, cur, "Energy saver turns on at");
                }
            }
        }
        sep(ui);
        row(ui, "Battery usage per app", "Which apps used the battery, in Windows Settings.", |ui| link(ui, "Open in Windows Settings", "ms-settings:batterysaver-usagedetails"));
    });
}

fn power_mode(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Power mode", |ui, app| {
        let cur = app.perf.mode;
        let sel = cur.and_then(|g| powercfg::MODES.iter().position(|m| m.0 == g));
        let names: Vec<&str> = powercfg::MODES.iter().map(|m| m.1).collect();
        if let Some(i) = segmented(ui, &names, sel) {
            let g = powercfg::MODES[i].0;
            let prev = cur.unwrap_or(powercfg::MODE_BALANCED);
            if Some(g) != cur {
                app.change(Plan { key: "power_mode".into(), page: PAGE, label: format!("Power mode: {} → {}", powercfg::mode_name(prev), powercfg::MODES[i].1),
                    changes: vec![Change::Mode { prev: powercfg::guid_str(&prev) }], ops: vec![Op::Mode(g)] }, "");
            }
        }
        ui.horizontal(|ui| {
            ui.label(muted(match sel { Some(i) => powercfg::MODES[i].2.to_string(), None => format!("Current: {}", cur.map(powercfg::mode_name).unwrap_or_else(|| "unknown".into())) }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { undo_chip(ui, app, "power_mode"); });
        });
    });
}

/// A percentage setting: the slider applies when it's let go (one change, one undo entry).
fn percent(ui: &mut Ui, app: &mut App, s: &'static powercfg::Setting, src: Source, cur: u32, title: &str) {
    row(ui, title, s.help, |ui| {
        undo_chip(ui, app, &format!("power:{}:{}", s.key, src.id()));
        let id = egui::Id::unique(("pct", s.key, src.id()));
        let mut f = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(cur as f32);
        ui.label(format!("{} %", f.round() as u32));
        let r = slider(ui, &mut f, 0.0..=99.0, SLIDER_W);
        if r.changed() { ui.ctx().data_mut(|d| d.insert_temp(id, f)); }
        if r.drag_stopped() || (r.clicked() && !r.dragged()) {
            ui.ctx().data_mut(|d| d.remove::<f32>(id));
            let v = f.round() as u32;
            if v != cur { app.change(Plan::power(PAGE, s, src, cur, v), ""); }
        }
    });
}

/// One row per setting, with a picker for "On battery" (on a PC that has one) and one for
/// "Plugged in"; a pick applies at once.
fn settings(ui: &mut Ui, app: &mut App, keys: &[&str]) {
    let sources: &[Source] = if crate::sys::about::has_battery() { &[Source::Dc, Source::Ac] } else { &[Source::Ac] };
    let mut first = true;
    for k in keys {
        let Some(s) = powercfg::setting(k) else { continue };
        if !sources.iter().any(|src| app.power.contains_key(&(s.key, *src))) { continue; }
        if !first { sep(ui); }
        first = false;
        // a row (no controls) so search can outline it; the pickers sit under it
        row(ui, s.name, s.help, |_| {});
        for &src in sources {
            let Some(&cur) = app.power.get(&(s.key, src)) else { continue };
            let mut v = cur;
            ui.horizontal(|ui| {
                ui.add_sized(egui::vec2(96.0, 32.0), egui::Label::new(muted(src.label())));
                let id = (s.key, src.id());
                match s.kind {
                    Kind::Percent | Kind::Seconds => {
                        egui::ComboBox::from_id_salt(id).width(200.0).selected_text(powercfg::format(s, v)).show_ui(ui, |ui| {
                            for t in TIMES.iter().filter(|t| **t <= s.max) { ui.selectable_value(&mut v, *t, powercfg::format(s, *t)); }
                        });
                    }
                    Kind::Choice(list) => {
                        egui::ComboBox::from_id_salt(id).width(200.0).selected_text(powercfg::format(s, v)).show_ui(ui, |ui| {
                            for (val, name) in list.iter().filter(|c| c.0 <= s.max) { ui.selectable_value(&mut v, *val, *name); }
                        });
                    }
                }
                undo_chip(ui, app, &format!("power:{}:{}", s.key, src.id()));
            });
            if v != cur { app.change(Plan::power(PAGE, s, src, cur, v), ""); }
        }
    }
    if first { ui.label(muted("Not available on this power plan.")); }
}
