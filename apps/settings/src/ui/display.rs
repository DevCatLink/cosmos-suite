//! Display: brightness (WMI), adaptive brightness (power plan), resolution, refresh rate and
//! orientation (ChangeDisplaySettingsEx with Windows' 15-second "Keep changes?"), every screen, and
//! links for night light, scale, HDR, touch and pen. The Cosmos Suite look (suite.json: every
//! Cosmos app follows it) is drawn here but shown once, on the Cosmos Suite page.

use egui::{RichText, Ui};

use super::*;
use crate::actions::{Op, Plan};
use crate::undo::Change;

const PAGE: &str = "Display";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Brightness", |ui, app| {
        match app.brightness.get() {
            None if app.brightness.missing() => row(ui, "Brightness", "Windows can't change this screen's brightness. Use the buttons on the screen itself.", |_| {}),
            None => { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Asking the display…")); }); }
            Some(cur) => {
                row(ui, "Brightness", "", |ui| {
                    undo_chip(ui, app, "brightness");
                    let mut f = cur as f32;
                    ui.label(format!("{} %", f.round() as u8));
                    let r = slider(ui, &mut f, 0.0..=100.0, SLIDER_W);
                    if r.drag_started() || (r.is_pointer_button_down_on() && app.brightness_drag.is_none()) { app.brightness_drag = Some(cur); }
                    if r.changed() { app.brightness.set(f.round() as u8); }
                    if r.drag_stopped() || r.clicked() {
                        // one undo entry per drag, holding the brightness from before it
                        if let Some(prev) = app.brightness_drag.take() {
                            let v = f.round() as u8;
                            if v != prev {
                                app.note_done("brightness", PAGE, format!("Brightness: {prev} % → {v} %"), Change::Brightness { prev });
                            }
                        }
                    }
                });
            }
        }
        adaptive(ui, app);
        sep(ui);
        row(ui, "Night light", "Warmer colours in the evening. Windows has no documented switch for it.", |ui| link(ui, "Open in Windows Settings", "ms-settings:nightlight"));
    });
    screen(ui, app);
    if app.monitors.len() > 1 || crate::sys::suite::app("GalaxyDisplay").is_some_and(crate::sys::suite::installed) { displays(ui, app); }
    section(ui, app, "Touch and pen", |ui, _app| {
        row(ui, "Touch keyboard", "Size, theme, sounds and when it appears.", |ui| link(ui, "Open in Windows Settings", "ms-settings:typing"));
        sep(ui);
        row(ui, "Pen & Windows Ink", "Handwriting, shortcuts and pen buttons.", |ui| link(ui, "Open in Windows Settings", "ms-settings:pen"));
        sep(ui);
        row(ui, "Touch gestures", "Three- and four-finger gestures.", |ui| link(ui, "Open in Windows Settings", "ms-settings:devices-touch"));
    });
}

pub(super) fn look(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Cosmos Suite look", |ui, app| {
        row(ui, "Material", "Shared by every Cosmos app; the others switch when you next open them.", |ui| {
            if let Some(i) = segmented(ui, &BACKDROPS, Some(app.backdrop)) {
                if i != app.backdrop { set_look(app, "backdrop", BACKDROPS[i], format!("Cosmos Suite material: {} → {}", BACKDROPS[app.backdrop], BACKDROPS[i])); }
            }
        });
        sep(ui);
        ui.add_space(4.0);
        ui.label(RichText::new("Palette").size(15.0));
        let names: Vec<&str> = PALETTES.iter().map(|p| p.name).collect();
        if let Some(i) = segmented(ui, &names, Some(app.palette)) {
            if i != app.palette { set_look(app, "palette", PALETTES[i].name, format!("Cosmos Suite palette: {} → {}", PALETTES[app.palette].name, PALETTES[i].name)); }
        }
        if app.journal.find("suite:backdrop").is_some() || app.journal.find("suite:palette").is_some() {
            ui.horizontal(|ui| { undo_chip(ui, app, "suite:backdrop"); undo_chip(ui, app, "suite:palette"); });
        }
    });
}

fn set_look(app: &mut App, key: &str, value: &str, label: String) {
    let Some(prev) = crate::sys::appcfg::read_retry("Suite").map(|v| v.get(key).cloned()) else {
        app.say("The shared Cosmos settings file (suite.json) can't be read right now, so nothing was changed.");
        return;
    };
    app.change(Plan { key: format!("suite:{key}"), page: "Cosmos Suite", label, changes: vec![Change::Suite { key: key.into(), prev }],
        ops: vec![Op::Suite { key: key.into(), value: Some(serde_json::json!(value)) }] }, "");
}

/// Adaptive brightness is a power plan value (plugged in and on battery): one switch sets both.
fn adaptive(ui: &mut Ui, app: &mut App) {
    use crate::sys::powercfg::{self, Source};
    let Some(s) = powercfg::setting("adaptive") else { return };
    let (ac, dc) = (app.power.get(&(s.key, Source::Ac)).copied(), app.power.get(&(s.key, Source::Dc)).copied());
    let (Some(ac), Some(dc)) = (ac, dc) else { return };
    sep(ui);
    let on = ac == 1 || dc == 1;
    row(ui, "Adaptive brightness", s.help, |ui| {
        if switch(ui, on) {
            let v = if on { 0 } else { 1 };
            let mut plan = Plan::power(PAGE, s, Source::Ac, ac, v);
            let dcp = Plan::power(PAGE, s, Source::Dc, dc, v);
            plan.key = "power:adaptive".into();
            plan.label = format!("Adaptive brightness: {} → {}", onoff(on), onoff(!on));
            plan.changes.extend(dcp.changes);
            plan.ops.extend(dcp.ops);
            app.change(plan, "");
        }
        undo_chip(ui, app, "power:adaptive");
    });
}

fn screen(ui: &mut Ui, app: &mut App) {
    use crate::sys::displaymode::{orientation_name, rotate};
    section(ui, app, "Screen", |ui, app| {
        if app.monitors.is_empty() { skeleton(ui, 3); return; }
        let sel_id = egui::Id::unique("display-sel");
        let mut sel = ui.ctx().data(|d| d.get_temp::<usize>(sel_id)).unwrap_or(0).min(app.monitors.len() - 1);
        if app.monitors.len() > 1 {
            let names: Vec<String> = app.monitors.iter().enumerate().map(|(i, m)| format!("{} {}", i + 1, if m.primary { "(main)" } else { "" })).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            row(ui, "Screen", "Which screen these settings change.", |ui| {
                if let Some(i) = segmented(ui, &refs, Some(sel)) { sel = i; ui.ctx().data_mut(|d| d.insert_temp(sel_id, i)); }
            });
            sep(ui);
        }
        let m = app.monitors[sel].clone();
        let modes = app.modes.get(&m.device).cloned().unwrap_or_default();
        let cur = m.mode;
        let undo_key = format!("display:{}", m.device);
        // resolutions (each once), refresh rates of the current resolution
        let mut res: Vec<(u32, u32)> = vec![];
        for (w, h, _) in &modes { if !res.contains(&(*w, *h)) { res.push((*w, *h)); } }
        let mut rates: Vec<u32> = modes.iter().filter(|x| x.0 == cur[0] && x.1 == cur[1]).map(|x| x.2).collect();
        rates.sort_unstable_by(|a, b| b.cmp(a));
        rates.dedup();
        row(ui, "Resolution", if Some(&(cur[0], cur[1])) == res.first() { "Recommended (the screen's own)" } else { "" }, |ui| {
            undo_chip(ui, app, &undo_key);
            egui::ComboBox::from_id_salt(("res", &m.device)).width(200.0).selected_text(format!("{} × {}", cur[0], cur[1])).show_ui(ui, |ui| {
                for (w, h) in &res {
                    if ui.selectable_label(*w == cur[0] && *h == cur[1], format!("{w} × {h}")).clicked() && (*w, *h) != (cur[0], cur[1]) {
                        // keep the refresh rate if the new size has it, else the highest it offers
                        let hz = modes.iter().filter(|x| x.0 == *w && x.1 == *h).map(|x| x.2).find(|z| *z == cur[2])
                            .or_else(|| modes.iter().filter(|x| x.0 == *w && x.1 == *h).map(|x| x.2).max()).unwrap_or(cur[2]);
                        app.try_mode(m.device.clone(), cur, [*w, *h, hz, cur[3]], format!("Resolution: {} × {} → {w} × {h}", cur[0], cur[1]));
                    }
                }
            });
        });
        sep(ui);
        row(ui, "Refresh rate", "", |ui| {
            egui::ComboBox::from_id_salt(("hz", &m.device)).width(200.0).selected_text(format!("{} Hz", cur[2])).show_ui(ui, |ui| {
                for hz in &rates {
                    if ui.selectable_label(*hz == cur[2], format!("{hz} Hz")).clicked() && *hz != cur[2] {
                        app.try_mode(m.device.clone(), cur, [cur[0], cur[1], *hz, cur[3]], format!("Refresh rate: {} Hz → {hz} Hz", cur[2]));
                    }
                }
            });
        });
        sep(ui);
        row(ui, "Orientation", "", |ui| {
            egui::ComboBox::from_id_salt(("rot", &m.device)).width(200.0).selected_text(orientation_name(cur[3])).show_ui(ui, |ui| {
                for o in [0u32, 1, 2, 3] {
                    if ui.selectable_label(o == cur[3], orientation_name(o)).clicked() && o != cur[3] {
                        app.try_mode(m.device.clone(), cur, rotate(&cur, o), format!("Orientation: {} → {}", orientation_name(cur[3]), orientation_name(o)));
                    }
                }
            });
        });
        sep(ui);
        row(ui, "Scale", &format!("{} % here. Windows has no documented way for apps to change it.", app.screen.scale), |ui| link(ui, "Open in Windows Settings", "ms-settings:display"));
        sep(ui);
        row(ui, "HDR", "If the screen supports it.", |ui| link(ui, "Open in Windows Settings", "ms-settings:display-advancedcolorsupport"));
    });
}

fn displays(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Multiple displays", |ui, app| {
        for (i, m) in app.monitors.iter().enumerate() {
            if i > 0 { sep(ui); }
            let title = format!("Screen {}{}", i + 1, if m.primary { " · main" } else { "" });
            let name = if m.name.is_empty() { m.adapter.clone() } else { m.name.clone() };
            row(ui, &title, &format!("{name} · {} × {} at {} Hz", m.mode[0], m.mode[1], m.mode[2]), |_| {});
        }
        sep(ui);
        let gd = crate::sys::suite::app("GalaxyDisplay");
        row(ui, "Cosmos Display", "Use your Galaxy Tab as a second screen.", |ui| {
            if let Some(a) = gd.filter(|a| crate::sys::suite::installed(a)) {
                if pill(ui, "Open Cosmos Display", true).clicked() { if let Err(e) = crate::sys::suite::launch(a) { app.say(e); } }
            }
        });
        sep(ui);
        row(ui, "Arrange screens", "Order, main screen, extend or duplicate.", |ui| link(ui, "Open in Windows Settings", "ms-settings:display"));
    });
}
