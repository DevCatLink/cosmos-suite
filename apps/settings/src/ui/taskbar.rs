//! Cosmos Taskbar: every option of %LOCALAPPDATA%\GalaxyStudio\Taskbar\settings.json (the
//! taskbar's own defaults when a key is missing), plus sub-pages for the glass options, the Control
//! Center tiles and the pinned apps. Writes follow the settings change contract (sys/appcfg.rs).

use egui::{RichText, Ui};
use serde_json::{Value, json};

use super::*;
use crate::actions::Plan;
use crate::reg::Val;
use crate::sys::{appcfg, suite};

const F: &str = "Taskbar";
const PAGE: &str = "Cosmos Taskbar";

/// Control Center tiles in the taskbar's default order, with its labels and icons (taskbar ui/control.rs).
pub const TILES: [(&str, &str, &str); 17] = [
    ("wifi", "\u{E701}", "Wi-Fi"), ("bluetooth", "\u{E702}", "Bluetooth"), ("airplane", "\u{E709}", "Airplane mode"), ("dnd", "\u{E8F8}", "Do not disturb"),
    ("saver", "\u{EBA6}", "Energy saver"), ("dark", "\u{E708}", "Dark mode"), ("night", "\u{E706}", "Night light"), ("quickshare", "\u{E72D}", "Quick Share"),
    ("link", "\u{E8EA}", "Cosmos Link"), ("record", "\u{E7C8}", "Screen recorder"), ("select", "\u{E8B3}", "Cosmos Select"), ("hotspot", "\u{E704}", "Mobile hotspot"),
    ("display", "\u{E7F4}", "Second screen"), ("location", "\u{E81D}", "Location"), ("keyboard", "\u{E765}", "Keyboard"), ("rotation", "\u{E7AD}", "Rotation lock"),
    ("share", "\u{E72D}", "Quick Share (separate app)"),
];

fn s(v: &str) -> Value { json!(v) }

pub fn page(ui: &mut Ui, app: &mut App) {
    let Some(a) = suite::app("GalaxyTaskbar") else { return };
    let Some(Some(_)) = app.cfgs.get(F) else {
        section(ui, app, "Taskbar", |ui, app| {
            if !app.cfgs.contains_key(F) { skeleton(ui, 3); } else { ui.label(muted("Cosmos Taskbar's settings file can't be read right now (it may be saving). Open this page again in a moment.")); }
        });
        return;
    };
    match app.sub {
        Some("glass") => return glass(ui, app),
        Some("tiles") => return tiles(ui, app),
        Some("pins") => return pins(ui, app),
        _ => {}
    }
    let installed = suite::installed(a);
    section(ui, app, "Taskbar", |ui, app| {
        if !installed { ui.label(muted("Cosmos Taskbar isn't installed next to Cosmos Settings; these are the settings it will use.")); }
        if installed {
            row(ui, "Cosmos Taskbar running", "Off asks it to quit; it puts the Windows taskbar back itself.", |ui| {
                if switch(ui, app.taskbar_running) {
                    if app.taskbar_running { suite::stop_taskbar(); app.say("Asked Cosmos Taskbar to quit."); }
                    else if let Err(e) = suite::launch(a) { app.say(format!("Couldn't start it: {e}")); }
                    app.taskbar_running = !app.taskbar_running;
                }
            });
            sep(ui);
        }
        cfg_choice(ui, app, F, "align", "Position", "Where the app icons sit.", &[(s("Left"), "Left"), (s("Center"), "Centre")], s("Center"));
        sep(ui);
        cfg_choice(ui, app, F, "size", "Size", "", &[(json!(56), "Large"), (json!(48), "Medium"), (json!(40), "Small")], json!(48));
        sep(ui);
        let mut styles = vec![(s("Floating"), "Floating")];
        if app.islands { styles.push((s("Islands"), "Islands")); }
        styles.push((s("Docked"), "Edge to edge"));
        cfg_choice(ui, app, F, "shape", "Style", "", &styles, s("Docked"));
        sep(ui);
        cfg_switch(ui, app, F, "autohide", "Hide when not in use", "The bar slides away until the pointer reaches the screen edge.", false);
        if installed {
            sep(ui);
            autostart(ui, app, a);
        }
    });
    section(ui, app, "Animations", |ui, app| {
        // Icon motion after OpenTaskbar (off by default)
        cfg_switch(ui, app, F, "motion.enabled", "Icon animations", "Icons hop, bounce and grow like in OpenTaskbar. Off with Windows' animations off or Battery saver too.", false);
        sep(ui);
        cfg_switch(ui, app, F, "motion.magnify", "Magnify under the pointer", "Icons near the pointer grow and the bar widens with them.", true);
        sep(ui);
        cfg_choice(ui, app, F, "motion.magnify_size", "Magnified size", "", &[(json!(115), "115 %"), (json!(130), "130 %"), (json!(150), "150 %"), (json!(200), "200 %")], json!(130));
        sep(ui);
        motion_effect(ui, app, "mouseover", "Pointing at an icon", json!({"effect": "Hop", "strength": 150, "duration_ms": 600, "repeat": 2}));
        sep(ui);
        motion_effect(ui, app, "launch", "Starting an app", json!({"effect": "Bounce", "strength": 100, "duration_ms": 680, "repeat": 1}));
        sep(ui);
        motion_effect(ui, app, "restore", "Bringing a window back", json!({"effect": "Hop", "strength": 100, "duration_ms": 260, "repeat": 1}));
        sep(ui);
        motion_effect(ui, app, "attention", "An app wants attention", json!({"effect": "Swing", "strength": 100, "duration_ms": 550, "repeat": 3}));
        sep(ui);
        cfg_switch(ui, app, F, "window_previews", "Window previews", "Pointing at an app shows its windows. Off: only its name. A click cycles through its windows either way.", true);
    });
    section(ui, app, "Windows taskbar", |ui, app| {
        cfg_switch(ui, app, F, "hide_windows_taskbar", "Hide the Windows taskbar", "While Cosmos Taskbar runs. It comes back when Cosmos Taskbar quits.", true);
        if installed {
            sep(ui);
            row(ui, "Windows taskbar missing?", "Runs Cosmos Taskbar's restore command, which turns the Windows taskbar's auto-hide off again.", |ui| {
                if pill(ui, "Restore Windows taskbar", false).clicked() {
                    match suite::restore_windows_taskbar() { Ok(()) => app.say("Windows taskbar restored."), Err(e) => app.say(e) }
                }
            });
        }
    });
    section(ui, app, "Search", |ui, app| {
        cfg_switch(ui, app, F, "search_box", "Search box", "Type right in the bar, like Windows. Off: a magnifier button.", true);
        sep(ui);
        cfg_choice(ui, app, F, "search_action", "Search button opens", "", &[(s("Launcher"), "Cosmos"), (s("WindowsSearch"), "Windows")], s("Launcher"));
        sep(ui);
        cfg_switch(ui, app, F, "alt_space", "Left Alt+Space opens search", "Instead of the window menu while the bar runs.", true);
        sep(ui);
        let hist = appcfg::get_bool(&cfg(app, F), "search_history", true);
        row(ui, "Search history", "Shows what you opened from the search. Off also clears it.", |ui| {
            if switch(ui, hist) {
                app.cfg_set(F, "search_history", format!("Search history: {} → {}", onoff(hist), onoff(!hist)), &[("search_history", Some(json!(!hist)))]);
                if hist { clear_history(); }
            }
            undo_chip(ui, app, "cfg:Taskbar:search_history");
        });
        sep(ui);
        row(ui, "Clear search history", "Forgets what you opened from the search. Can't be undone.", |ui| {
            if pill(ui, "Clear", false).clicked() {
                app.confirm = Some(Confirm { title: "Clear search history?".into(), body: vec!["Cosmos Taskbar forgets the apps, files and photos you opened from its search. This can't be undone.".into()],
                    admin: false, danger: true, button: "Clear".into(), act: Act::ClearSearchHistory });
            }
        });
    });
    section(ui, app, "Buttons", |ui, app| {
        let select = suite::app("GalaxySelect").is_some_and(suite::installed);
        if select {
            cfg_switch(ui, app, F, "show_select_button", "Cosmos Select button", "Right Ctrl and the Control Center open it too.", false);
            sep(ui);
            cfg_switch(ui, app, F, "rctrl_select", "Right Ctrl opens Cosmos Select", "Tap Right Ctrl on its own.", true);
            sep(ui);
        }
        cfg_switch(ui, app, F, "show_keyboard_button", "Touch keyboard button", "The Control Center has a Keyboard tile too.", false);
        sep(ui);
        cfg_choice(ui, app, F, "tray_action", "^ button", "What the arrow next to the status icons opens.", &[(s("QuickSettings"), "Quick settings"), (s("Overflow"), "Hidden icons")], s("Overflow"));
        sep(ui);
        // the choice came with Cosmos Taskbar 0.3.20; an older one only knows the percentage
        if app.taskbar_battery {
            cfg_choice(ui, app, F, "battery_style", "Battery", "", &[(s("Pill"), "Icon"), (s("Number"), "Number")], s("Pill"));
            sep(ui);
        }
        let number = app.taskbar_battery && appcfg::get_str(&cfg(app, F), "battery_style", "Pill") == "Number";
        if !number {
            cfg_switch(ui, app, F, "show_battery_percent", "Percentage in the battery icon", "", true);
            sep(ui);
        }
        cfg_switch(ui, app, F, "show_phone_battery", "Phone battery in the taskbar", "The Control Center's Cosmos Link card always shows it.", false);
    });
    section(ui, app, "Now Bar", |ui, app| {
        cfg_choice(ui, app, F, "now_bar_pos", "Now Bar position", "Music, recordings, transfers and other live activities.", &[(s("Status"), "Next to the icons"), (s("Left"), "Left edge")], s("Left"));
        sep(ui);
        let saved = appcfg::get_str(&cfg(app, F), "spotify_client_id", "").to_string();
        row(ui, "Spotify Client ID", "For the heart (Add to Liked Songs) on the Now Bar card. From a free app at developer.spotify.com.", |ui| {
            undo_chip(ui, app, "cfg:Taskbar:spotify_client_id");
            let text = app.edit_text.entry("spotify").or_insert_with(|| saved.clone());
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(220.0).hint_text("32 letters and digits"));
            let t = text.trim().to_string();
            if (r.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter))) && t != saved {
                if t.is_empty() || (t.len() == 32 && t.chars().all(|c| c.is_ascii_alphanumeric())) {
                    app.cfg_set(F, "spotify_client_id", "Spotify Client ID changed".into(), &[("spotify_client_id", Some(json!(t)))]);
                } else { app.say("A Spotify Client ID is 32 letters and digits."); }
            }
            if !r.has_focus() && t == saved { app.edit_text.remove("spotify"); }
        });
        sep(ui);
        row(ui, "Spotify", "Connecting signs in through Spotify's own page, so it starts in Cosmos Taskbar's settings (right-click the bar → Settings → More settings).", |_| {});
    });
    section(ui, app, "Control Center", |ui, app| {
        cfg_switch(ui, app, F, "combine_panels", "One panel for both", "Control Center and notifications together.", false);
        sep(ui);
        cfg_switch(ui, app, F, "cc_hotkey", "Ctrl+Alt+A opens it", "", true);
        sep(ui);
        cfg_switch(ui, app, F, "cc_expanded", "Show all toggles", "Off: the first two rows, tap to expand.", false);
        sep(ui);
        let hidden = appcfg::get_strings(&cfg(app, F), "cc_hidden").len();
        if nav_row(ui, "Tiles", &format!("Order and which tiles show{}", if hidden > 0 { format!(" · {hidden} hidden") } else { String::new() })) { app.sub = Some("tiles"); }
    });
    section(ui, app, "Notifications", |ui, app| {
        cfg_switch(ui, app, F, "notification_panel", "Cosmos notifications", "The clock (and Win+N) opens the Cosmos notification panel with your phone's notifications and calendar.", true);
        sep(ui);
        cfg_switch(ui, app, F, "disable_windows_center", "Replace Windows' notifications", "Banners and list from every app show in Cosmos' notification center. Undone when Cosmos Taskbar quits.", true);
        // newer taskbars add this key; show it once it's there
        if appcfg::get(&cfg(app, F), "calendar_collapsed").is_some() {
            sep(ui);
            cfg_switch(ui, app, F, "calendar_collapsed", "Calendar starts collapsed", "Only the agenda until you tap the month.", false);
        }
    });
    section(ui, app, "Built into the taskbar", |ui, app| {
        ui.label(muted("Fewer apps running and less memory. Run one separately if it misbehaves."));
        let opts = [(json!(false), "Run separately"), (json!(true), "Built in")];
        cfg_choice(ui, app, F, "host_select", "Cosmos Select", "", &opts, json!(true));
        sep(ui);
        cfg_choice(ui, app, F, "host_share", "Quick Share", "Cosmos Share and your phone link.", &opts, json!(true));
        sep(ui);
        cfg_choice(ui, app, F, "host_record", "Cosmos Record", "Recording itself always runs separately.", &opts, json!(true));
        sep(ui);
        cfg_switch(ui, app, F, "safe_mode", "Safe mode", "Built-in apps, previews, search and Control Center radios off, to find a misbehaving part. After a restart of the taskbar.", false);
    });
    section(ui, app, "Look", |ui, app| {
        cfg_switch(ui, app, F, "frosted", "Blur behind panels", "One UI frosted glass on the bar and everything it opens. Solid with Transparency effects off or Energy saver on.", true);
        sep(ui);
        if nav_row(ui, "Glass (advanced)", "How the blur is made, and its tint. For testing on new Windows builds.") { app.sub = Some("glass"); }
    });
    section(ui, app, "Pinned apps", |ui, app| {
        let n = appcfg::get(&cfg(app, F), "pins").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        if nav_row(ui, "Pinned apps", &format!("{n} app{} · reorder, unpin, import Windows pins", if n == 1 { "" } else { "s" })) { app.sub = Some("pins"); }
    });
}

fn autostart(ui: &mut Ui, app: &mut App, a: &'static suite::GApp) {
    let on = suite::autostart_value(a).is_some();
    row(ui, "Start with Windows", "", |ui| {
        if switch(ui, on) {
            let key = "autostart:GalaxyTaskbar";
            let mut plan = if on {
                let cur = suite::autostart_value(a).unwrap_or_else(|| "GalaxyTaskbar".into());
                Plan::reg(key, PAGE, "Cosmos Taskbar won't start with Windows".into(), &[(suite::RUN, &cur, Val::None)])
            } else {
                let (name, data) = suite::autostart_entry(a).unwrap();
                Plan::reg(key, PAGE, "Cosmos Taskbar starts with Windows".into(), &[(suite::RUN, &name, Val::Sz(data))])
            };
            plan.ops.push(crate::actions::Op::Notify(appcfg::ID_TASKBAR));
            app.change(plan, "");
        }
        undo_chip(ui, app, "autostart:GalaxyTaskbar");
    });
}

/// Empty the search history file (the taskbar reloads it on the settings message).
pub fn clear_history() {
    let p = crate::sys::shell::suite_dir().join("Taskbar").join("search_recent.json");
    if p.exists() {
        let tmp = p.with_extension("json.galaxysettings.tmp");
        if std::fs::write(&tmp, b"[]").and_then(|_| std::fs::rename(&tmp, &p)).is_err() { let _ = std::fs::remove_file(&tmp); }
    }
    appcfg::broadcast(appcfg::ID_TASKBAR);
}

fn glass(ui: &mut Ui, app: &mut App) {
    sub_header(ui, app, "Glass (advanced)", "Only for testing on new Windows builds: \"Automatic\" picks what works best.");
    section(ui, app, "Glass (advanced)", |ui, app| {
        cfg_choice(ui, app, F, "glass_bar", "Bar blur method", "Docked: window acrylic; floating: composition backdrop.",
            &[(s("auto"), "Automatic"), (s("accent"), "Accent"), (s("backdrop"), "Backdrop")], s("auto"));
        sep(ui);
        cfg_choice(ui, app, F, "glass_popup", "Panel blur method", "Control Center, notifications, menus, previews, search and banners.",
            &[(s("auto"), "Automatic"), (s("accent"), "Accent"), (s("blurbehind"), "Blur behind"), (s("hostbackdrop"), "Host backdrop")], s("auto"));
        sep(ui);
        let cur = appcfg::get_f64(&cfg(app, F), "glass_tint");
        row(ui, "Glass tint", "How dark the glass is. Restart Cosmos Taskbar after changing it.", |ui| {
            undo_chip(ui, app, "cfg:Taskbar:glass_tint");
            if cur.is_some() && pill(ui, "Default", false).clicked() {
                app.cfg_set(F, "glass_tint", "Glass tint: custom → default".into(), &[("glass_tint", None)]);
            }
            let id = ui.scope_id().with("tint");
            let mut f = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(cur.unwrap_or(0.40) as f32);
            ui.label(if cur.is_none() && !ui.ctx().data(|d| d.get_temp::<f32>(id).is_some()) { "Default".to_string() } else { format!("{:.0} %", f * 100.0) });
            let r = slider(ui, &mut f, 0.0..=1.0, SLIDER_W);
            if r.changed() { ui.ctx().data_mut(|d| d.insert_temp(id, f)); }
            if r.drag_stopped() || (r.clicked() && !r.dragged()) {
                let v = (f * 100.0).round() / 100.0;
                ui.ctx().data_mut(|d| d.remove::<f32>(id));
                let from = cur.map(|c| format!("{:.0} %", c * 100.0)).unwrap_or_else(|| "default".into());
                app.cfg_set(F, "glass_tint", format!("Glass tint: {from} → {:.0} %", v * 100.0), &[("glass_tint", Some(json!(v)))]);
            }
        });
    });
}

/// The order the Control Center shows: the saved order, then any tile it doesn't list yet.
fn tile_order(v: &Value) -> Vec<String> {
    let mut o = appcfg::get_strings(v, "cc_order");
    for (id, _, _) in TILES { if !o.iter().any(|x| x == id) { o.push(id.to_string()); } }
    o
}

fn tiles(ui: &mut Ui, app: &mut App) {
    sub_header(ui, app, "Control Center tiles", "Wi-Fi and Bluetooth are the two big pills on top; the rest is the round grid. The first 10 show when it's collapsed.");
    section(ui, app, "Control Center tiles", |ui, app| {
        let v = cfg(app, F);
        let order = tile_order(&v);
        let hidden = appcfg::get_strings(&v, "cc_hidden");
        let mut act: Option<(usize, i32)> = None;
        let mut toggle: Option<String> = None;
        for (i, id) in order.iter().enumerate() {
            let Some((_, icon, label)) = TILES.iter().find(|t| t.0 == id) else { continue };
            if i > 0 { sep(ui); }
            let shown = !hidden.contains(id);
            row(ui, label, if shown { "" } else { "Hidden" }, |ui| {
                if switch(ui, shown) { toggle = Some(id.clone()); }
                ui.add_space(8.0);
                if ui.add_enabled(i + 1 < order.len(), egui::Button::new(RichText::new("\u{E74B}").size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(CTRL_H, CTRL_H))).on_hover_text("Move down").clicked() { act = Some((i, 1)); }
                if ui.add_enabled(i > 0, egui::Button::new(RichText::new("\u{E74A}").size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(CTRL_H, CTRL_H))).on_hover_text("Move up").clicked() { act = Some((i, -1)); }
                ui.label(RichText::new(*icon).size(16.0).color(MUTED));
            });
        }
        if let Some((i, d)) = act {
            let mut o = order.clone();
            let j = (i as i32 + d) as usize;
            o.swap(i, j);
            let name = TILES.iter().find(|t| t.0 == order[i]).map(|t| t.2).unwrap_or("");
            app.cfg_set(F, "cc_order", format!("Control Center: {name} moved {}", if d < 0 { "up" } else { "down" }), &[("cc_order", Some(json!(o)))]);
        }
        if let Some(id) = toggle {
            let mut h = hidden.clone();
            let name = TILES.iter().find(|t| t.0 == id).map(|t| t.2).unwrap_or("");
            let label = if let Some(k) = h.iter().position(|x| *x == id) { h.remove(k); format!("Control Center: {name} shown") } else { h.push(id); format!("Control Center: {name} hidden") };
            app.cfg_set(F, "cc_hidden", label, &[("cc_hidden", Some(json!(h)))]);
        }
        sep(ui);
        row(ui, "Default order", "All tiles shown, in the taskbar's own order.", |ui| {
            for k in ["cc_order", "cc_hidden", "cc_reset"] { undo_chip(ui, app, &format!("cfg:Taskbar:{k}")); }
            if pill(ui, "Reset", false).clicked() {
                app.cfg_set(F, "cc_reset", "Control Center tiles reset".into(), &[("cc_order", Some(json!([]))), ("cc_hidden", Some(json!([])))]);
            }
        });
    });
}

fn pins(ui: &mut Ui, app: &mut App) {
    sub_header(ui, app, "Pinned apps", "The apps on Cosmos Taskbar, left to right.");
    section(ui, app, "Pinned apps", |ui, app| {
        let list: Vec<Value> = appcfg::get(&cfg(app, F), "pins").and_then(Value::as_array).cloned().unwrap_or_default();
        if list.is_empty() { ui.label(muted("Nothing pinned yet.")); }
        let mut act: Option<(usize, i32)> = None;
        for (i, p) in list.iter().enumerate() {
            if i > 0 { sep(ui); }
            let name = p.get("name").and_then(Value::as_str).unwrap_or("App");
            let what = p.get("path").and_then(Value::as_str).or_else(|| p.get("aumid").and_then(Value::as_str)).unwrap_or("");
            let what = what.rsplit('\\').next().unwrap_or(what);
            row(ui, name, what, |ui| {
                if ui.add(egui::Button::new(RichText::new(format!("{}  Unpin", "\u{E77A}")).size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H))).clicked() { act = Some((i, 0)); }
                if ui.add_enabled(i + 1 < list.len(), egui::Button::new(RichText::new("\u{E76C}").size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(CTRL_H, CTRL_H))).on_hover_text("Move right").clicked() { act = Some((i, 1)); }
                if ui.add_enabled(i > 0, egui::Button::new(RichText::new("\u{E76B}").size(14.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(CTRL_H, CTRL_H))).on_hover_text("Move left").clicked() { act = Some((i, -1)); }
            });
        }
        if let Some((i, d)) = act {
            let mut l = list.clone();
            let name = list[i].get("name").and_then(Value::as_str).unwrap_or("App").to_string();
            let label = if d == 0 { l.remove(i); format!("Unpinned {name}") } else { l.swap(i, (i as i32 + d) as usize); format!("Moved {name} {}", if d < 0 { "left" } else { "right" }) };
            app.cfg_set(F, "pins", label, &[("pins", Some(json!(l)))]);
        }
        sep(ui);
        row(ui, "Import Windows taskbar pins", "Adds the apps pinned to the Windows taskbar that aren't here yet.", |ui| {
            undo_chip(ui, app, "cfg:Taskbar:pins");
            if pill(ui, "Import", false).clicked() {
                let mut l = list.clone();
                let n = crate::sys::pins::import_windows_pins(&mut l);
                if n == 0 { app.say("Nothing new to import."); }
                else { app.cfg_set(F, "pins", format!("Imported {n} Windows taskbar pin{}", if n == 1 { "" } else { "s" }), &[("pins", Some(json!(l)))]); }
            }
        });
    });
}

/// One icon effect choice; writes the whole effect (strength, length, plays) so the taskbar always
/// reads a complete one, keeping the values that were there.
fn motion_effect(ui: &mut Ui, app: &mut App, event: &str, title: &str, default: serde_json::Value) {
    const OPTS: [&str; 8] = ["None", "Hop", "Bounce", "Pulse", "Swing", "Jelly", "Shake", "Blink"];
    let key = format!("motion.{event}");
    let mut cur_obj = crate::sys::appcfg::get(&super::cfg(app, F), &key).cloned().filter(|v| v.is_object()).unwrap_or(default.clone());
    if let (Some(o), Some(d)) = (cur_obj.as_object_mut(), default.as_object()) { for (k, v) in d { o.entry(k.clone()).or_insert(v.clone()); } }
    let cur = OPTS.iter().position(|o| cur_obj.get("effect").and_then(|e| e.as_str()) == Some(*o));
    row(ui, title, "", |ui| {
        undo_chip(ui, app, &format!("cfg:{F}:{key}"));
        if let Some(i) = segmented(ui, &OPTS, cur) && Some(i) != cur {
            let from = cur.map(|c| OPTS[c]).unwrap_or("?");
            let mut v = cur_obj.clone();
            v["effect"] = json!(OPTS[i]);
            app.cfg_set(F, &key, format!("{title}: {from} → {}", OPTS[i]), &[(key.as_str(), Some(v))]);
        }
    });
}
