//! Cosmos Desktop: its widgets, desktop icons, grid, weather units and wallpaper, from
//! %LOCALAPPDATA%\GalaxyStudio\Desktop\desktop.json (Cosmos Desktop's defaults when a key is
//! missing). Cosmos Desktop reloads the file when Cosmos Settings announces a change.

use egui::{RichText, Ui};
use serde_json::{Value, json};

use super::*;
use crate::actions::{Op, Plan};
use crate::reg::Val;
use crate::sys::{appcfg, shell, suite};

const F: &str = "Desktop";
const PAGE: &str = "Cosmos Desktop";

/// Widget kinds (desktop.json `kind`), their names and default size in cells (apps/desktop/src/config.rs).
const KINDS: [(&str, &str, u8, u8); 13] = [
    ("clock", "Clock", 4, 2), ("weather", "Weather", 4, 2), ("battery", "Battery", 2, 2), ("phone", "Phone", 2, 2), ("media", "Now playing", 4, 2),
    ("system", "System monitor", 4, 2), ("notes", "Notes", 2, 2), ("photo", "Photo frame", 2, 2), ("toggles", "Quick toggles", 2, 2),
    ("apps", "Cosmos apps", 4, 2), ("agenda", "Calendar", 4, 2), ("mail", "Mail", 2, 2), ("recent", "Recent files", 4, 2),
];
/// Widgets added by Cosmos Desktop 0.3 (search) and 0.4 (weatherclock). They live in `widgets_new`: older versions throw the whole layout
/// away when `widgets` holds a kind they don't know, so these must never be written there.
/// The nine widgets after them need this Cosmos Desktop build too (gated like weatherclock).
const NEW_KINDS: [(&str, &str, u8, u8); 11] = [("weatherclock", "Weather and clock", 4, 2), ("search", "Search", 4, 2),
    ("month", "Month", 4, 3), ("timer", "Focus timer", 4, 2), ("todo", "To-do", 4, 3), ("countdown", "Countdown", 2, 2),
    ("calc", "Calculator", 4, 2), ("links", "Quick links", 4, 2), ("internet", "Internet", 4, 2), ("downloads", "Downloads", 4, 3), ("clipboard", "Clipboard", 4, 3)];

fn kind_name(kind: &str) -> Option<&'static str> { KINDS.iter().chain(&NEW_KINDS).find(|k| k.0 == kind).map(|k| k.1) }

const GRADIENTS: [&str; 5] = ["One UI Blue", "Midnight", "Aurora", "Horizon", "Deep sea"];

fn s(v: &str) -> Value { json!(v) }

pub fn page(ui: &mut Ui, app: &mut App) {
    let Some(a) = suite::app("GalaxyDesktop") else { return };
    let Some(Some(_)) = app.cfgs.get(F) else {
        section(ui, app, "Cosmos Desktop", |ui, app| {
            if !app.cfgs.contains_key(F) { skeleton(ui, 3); } else { ui.label(muted("Cosmos Desktop's settings file can't be read right now. Open this page again in a moment.")); }
        });
        return;
    };
    let installed = suite::installed(a);
    section(ui, app, "Cosmos Desktop", |ui, app| {
        if !installed { ui.label(muted("Cosmos Desktop isn't installed next to Cosmos Settings; these are the settings it will use.")); return; }
        row(ui, "Cosmos Desktop running", "One UI widgets on your desktop. Off quits it; Explorer's icons come back.", |ui| {
            if switch(ui, app.desktop_running) {
                let r = if app.desktop_running { shell::launch(&suite::exe(a), &["--quit"]) } else { suite::launch(a) };
                if let Err(e) = r { app.say(format!("Couldn't do that: {e}")); }
                app.desktop_running = !app.desktop_running;
            }
        });
        sep(ui);
        let on = suite::autostart_value(a).is_some();
        row(ui, "Start with Windows", "", |ui| {
            if switch(ui, on) {
                let key = "autostart:GalaxyDesktop";
                let mut plan = if on {
                    let cur = suite::autostart_value(a).unwrap_or_else(|| "GalaxyDesktop".into());
                    Plan::reg(key, PAGE, "Cosmos Desktop won't start with Windows".into(), &[(suite::RUN, &cur, Val::None)])
                } else {
                    let (name, data) = suite::autostart_entry(a).unwrap();
                    Plan::reg(key, PAGE, "Cosmos Desktop starts with Windows".into(), &[(suite::RUN, &name, Val::Sz(data))])
                };
                plan.ops.push(Op::Notify(appcfg::ID_DESKTOP));
                app.change(plan, "");
            }
            undo_chip(ui, app, "autostart:GalaxyDesktop");
        });
        sep(ui);
        row(ui, "Edit widgets on the desktop", "Move, resize and add widgets right on the desktop.", |ui| {
            if pill(ui, "Edit", true).clicked() { if let Err(e) = shell::launch(&suite::exe(a), &["--edit"]) { app.say(e); } }
        });
        sep(ui);
        row(ui, "Restore Windows desktop", "Explorer's icons and your Windows wallpaper back, no start with Windows, then it quits. Widgets are kept.", |ui| {
            if pill(ui, "Restore", false).clicked() {
                app.confirm = Some(Confirm { title: "Restore the Windows desktop?".into(),
                    body: vec!["Cosmos Desktop shows Explorer's desktop icons again, removes its own wallpaper, stops starting with Windows and quits. Your widgets and notes are kept for next time.".into()],
                    admin: false, danger: false, button: "Restore".into(), act: Act::Launch(suite::exe(a), vec!["--restore".into()]) });
            }
        });
    });
    widgets(ui, app);
    section(ui, app, "Desktop icons", |ui, app| {
        cfg_switch(ui, app, F, "icon_grid", "Replace desktop icons", "Cosmos Desktop's own icon grid with the Cosmos right-click menu. Explorer's icons come back when it quits.", false);
        let own = appcfg::get_bool(&cfg(app, F), "icon_grid", false);
        if own {
            sep(ui);
            cfg_switch(ui, app, F, "auto_arrange", "Auto arrange", "Icons fill the columns from the top left and flow around widgets.", true);
            sep(ui);
            cfg_choice(ui, app, F, "sort", "Sort by", "", &[(s("Name"), "Name"), (s("Type"), "Type"), (s("Date"), "Date"), (s("Size"), "Size")], s("Name"));
            sep(ui);
            cfg_choice(ui, app, F, "icon_size", "Icon size", "", &[(json!(32), "Small"), (json!(48), "Medium"), (json!(64), "Large")], json!(48));
        }
        sep(ui);
        cfg_switch(ui, app, F, "edit_button", "Edit button", "Small pencil button at the bottom right of the desktop.", true);
    });
    section(ui, app, "Grid", |ui, app| {
        ui.label(muted("Widgets and icons snap to the same grid of cells, like a One UI home screen."));
        cfg_choice(ui, app, F, "density", "Grid density", "", &[(s("Comfortable"), "Comfortable"), (s("Compact"), "Compact")], s("Comfortable"));
        sep(ui);
        cfg_switch(ui, app, F, "show_grid", "Show grid while editing", "Faint outlines of the cells in edit mode.", true);
    });
    section(ui, app, "Weather", |ui, app| {
        let place = appcfg::get_str(&cfg(app, F), "weather.place", "").to_string();
        row(ui, "Place", if place.is_empty() { "No place chosen yet. Search for your city in Cosmos Desktop's settings." } else { &place }, |ui| {
            if installed && pill(ui, "Change", false).clicked() { if let Err(e) = shell::launch(&suite::exe(a), &["--settings"]) { app.say(e); } }
        });
        sep(ui);
        cfg_choice(ui, app, F, "weather.fahrenheit", "Units", "", &[(json!(false), "°C"), (json!(true), "°F")], json!(false));
        sep(ui);
        cfg_switch(ui, app, F, "weather.use_windows_location", "Use Windows location", "Instead of the place above. Needs \"Let desktop apps access your location\" (Privacy).", false);
        if appcfg::get_bool(&cfg(app, F), "weather.use_windows_location", false) && !crate::sys::network::consent("location", true) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}  Desktop apps can't use your location right now.", ic::WARN)).size(13.0).color(WARN));
                if ui.link("Privacy").clicked() { app.open(Page::Privacy); app.point_at("Location", "Let desktop apps access your location"); }
            });
        }
    });
    section(ui, app, "Desktop wallpaper", |ui, app| {
        let v = cfg(app, F);
        cfg_choice(ui, app, F, "wallpaper.mode", "Wallpaper", "Cosmos Desktop can draw a One UI gradient or a video behind the widgets.",
            &[(s("Windows"), "Windows"), (s("Gradient"), "Gradient"), (s("Video"), "Video")], s("Windows"));
        match appcfg::get_str(&v, "wallpaper.mode", "Windows") {
            "Gradient" => {
                sep(ui);
                let g = appcfg::get_u64(&v, "wallpaper.gradient", 0) as usize;
                row(ui, "Gradient", "", |ui| {
                    undo_chip(ui, app, "cfg:Desktop:wallpaper.gradient");
                    egui::ComboBox::from_id_salt("gradient").width(180.0).selected_text(GRADIENTS.get(g).copied().unwrap_or("?")).show_ui(ui, |ui| {
                        for (i, n) in GRADIENTS.iter().enumerate() {
                            if ui.selectable_label(i == g, *n).clicked() && i != g {
                                app.cfg_set(F, "wallpaper.gradient", format!("Desktop gradient: {} → {n}", GRADIENTS.get(g).copied().unwrap_or("?")), &[("wallpaper.gradient", Some(json!(i)))]);
                            }
                        }
                    });
                });
            }
            "Video" => {
                sep(ui);
                let video = appcfg::get_str(&v, "wallpaper.video", "").to_string();
                let name = std::path::Path::new(&video).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "No video chosen".into());
                row(ui, "Video", &name, |ui| {
                    undo_chip(ui, app, "cfg:Desktop:wallpaper.video");
                    if pill(ui, "Choose…", false).clicked() { app.pick("desktop_video", false, crate::picker::Filter::Videos); }
                });
                sep(ui);
                cfg_switch(ui, app, F, "wallpaper.pause_on_battery", "Pause on battery", "Plays only while plugged in. It also pauses behind maximized windows.", true);
            }
            _ => { ui.label(muted("Your Windows wallpaper stays (Personalization → Wallpaper).")); }
        }
    });
    if installed {
        ui.add_space(GAP);
        ui.horizontal(|ui| {
            if pill(ui, "Open Cosmos Desktop's own settings", false).clicked() { if let Err(e) = shell::launch(&suite::exe(a), &["--settings"]) { app.say(e); } }
        });
    }
}

fn widgets(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Widgets", |ui, app| {
        let v = cfg(app, F);
        let read = |key: &str| appcfg::get(&v, key).and_then(Value::as_array).cloned();
        let old = read("widgets").unwrap_or_default();
        // the key is only there once a Cosmos Desktop that knows it has saved its file
        let new = read("widgets_new");
        let all: Vec<(&'static str, usize, &Value)> = old.iter().enumerate().map(|(i, w)| ("widgets", i, w))
            .chain(new.iter().flatten().enumerate().map(|(i, w)| ("widgets_new", i, w))).collect();
        if all.is_empty() { ui.label(muted("No widgets yet.")); }
        let mut remove = None;
        for (n, (key, i, w)) in all.iter().enumerate() {
            if n > 0 { sep(ui); }
            let kind = w.get("kind").and_then(Value::as_str).unwrap_or("");
            let name = kind_name(kind).unwrap_or(kind);
            let size = format!("{} × {} cells", w.get("w").and_then(Value::as_u64).unwrap_or(0), w.get("h").and_then(Value::as_u64).unwrap_or(0));
            row(ui, name, &size, |ui| {
                if ui.add(egui::Button::new(RichText::new("Remove").size(14.0).color(DANGER)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                    remove = Some((*key, *i, kind_name(kind).unwrap_or("Widget")));
                }
            });
        }
        if let Some((key, i, name)) = remove {
            let mut l = if key == "widgets" { old.clone() } else { new.clone().unwrap_or_default() };
            l.remove(i);
            app.cfg_set(F, key, format!("Desktop widget removed: {name}"), &[(key, Some(json!(l)))]);
        }
        sep(ui);
        row(ui, "Add a widget", "It lands on the nearest free cells; move it in edit mode.", |ui| {
            undo_chip(ui, app, "cfg:Desktop:widgets");
            undo_chip(ui, app, "cfg:Desktop:widgets_new");
            let add = egui::Button::new(RichText::new("+  Add").size(14.5)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H));
            egui::containers::menu::MenuButton::from_button(add).ui(ui, |ui| {
                ui.set_min_width(220.0);
                // ids are unique across both lists
                let id = all.iter().filter_map(|(_, _, x)| x.get("id").and_then(Value::as_u64)).max().unwrap_or(0) + 1;
                let kinds = KINDS.iter().map(|k| ("widgets", k)).chain(NEW_KINDS.iter().filter(|k| new.is_some() && supported_widget(k.0, app.desktop_04, &app.desktop_features)).map(|k| ("widgets_new", k))).collect::<Vec<_>>();
                for (key, &(k, name, w, h)) in kinds {
                    if ui.button(name).clicked() {
                        let mut l = if key == "widgets" { old.clone() } else { new.clone().unwrap_or_default() };
                        l.push(json!({"id": id, "kind": k, "w": w, "h": h, "monitor": ""}));
                        app.cfg_set(F, key, format!("Desktop widget added: {name}"), &[(key, Some(json!(l)))]);
                        ui.close();
                    }
                }
            });
        });
    });
}

fn supported_widget(kind: &str, desktop_04: bool, features: &str) -> bool {
    match kind {
        "search" => true,
        "weatherclock" => desktop_04,
        _ => features.split_whitespace().any(|f| f == "widgets-v1"),
    }
}

#[test]
fn only_offer_widgets_the_installed_desktop_understands() {
    for (kind, ..) in NEW_KINDS {
        assert_eq!(supported_widget(kind, false, ""), kind == "search");
        assert_eq!(supported_widget(kind, true, ""), matches!(kind, "search" | "weatherclock"));
        assert!(supported_widget(kind, true, "widgets-v1"));
    }
    assert!(!supported_widget("downloads", true, "widgets-v10"));
}
