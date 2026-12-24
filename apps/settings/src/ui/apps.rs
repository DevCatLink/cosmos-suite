//! Cosmos Suite: every app (installed?, version), open it, set as default, start with Windows,
//! each app's own settings, Cosmos Update (background checks, status.json), Cosmos Index (its
//! settings.json), the shared look and the update server settings.

use egui::{RichText, Ui};

use super::*;
use crate::actions::{Op, Plan};
use crate::reg::Val;
use crate::sys::suite;
use crate::undo::Change;

const PAGE: &str = "Cosmos Suite";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Apps", |ui, app| {
        let rows: Vec<(&'static str, bool, String, bool, bool)> = app.apps.iter().map(|r| (r.stem, r.installed, r.version.clone(), r.registered, r.autostart)).collect();
        for (n, (stem, installed, version, registered, autostart)) in rows.into_iter().enumerate() {
            let Some(a) = suite::app(stem) else { continue };
            if n > 0 { sep(ui); }
            let sub = if installed { format!("{} · {}", a.what, version) } else { format!("{} · not installed", a.what) };
            row(ui, a.name, &sub, |ui| {
                if !installed { return; }
                // one primary action per row; the rest live in the ⋯ menu
                let default_key = format!("default:{stem}");
                let auto_key = format!("autostart:{stem}");
                let can_default = suite::can_be_default(a);
                let auto = suite::autostart_entry(a);
                if can_default || auto.is_some() || app.journal.find(&default_key).is_some() {
                    let more = egui::Button::new(RichText::new("\u{E712}").size(16.0)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(CTRL_H, CTRL_H));
                    egui::containers::menu::MenuButton::from_button(more).ui(ui, |ui| {
                        ui.set_min_width(240.0);
                        if can_default && ui.button(if registered { "Default apps…" } else { "Set as default" }).clicked() {
                            let changes = if registered { vec![] } else { vec![Change::DefaultApp { app: stem.into() }] };
                            app.change(Plan { key: default_key.clone(), page: PAGE, label: format!("{} registered for its file types", a.name), changes, ops: vec![Op::DefaultApp(stem.into())] }, "");
                            ui.close();
                        }
                        if let Some((name, data)) = &auto {
                            let label = if autostart { "Don't start with Windows" } else { "Start with Windows" };
                            if ui.button(label).clicked() {
                                let plan = if autostart {
                                    let cur = suite::autostart_value(a).unwrap_or(name.clone());
                                    Plan::reg(&auto_key, PAGE, format!("{} won't start with Windows", a.name), &[(suite::RUN, &cur, Val::None)])
                                } else {
                                    Plan::reg(&auto_key, PAGE, format!("{} starts with Windows", a.name), &[(suite::RUN, name, Val::Sz(data.clone()))])
                                };
                                app.change(plan, "");
                                ui.close();
                            }
                        }
                        for (k, what) in [(&default_key, "Undo default app"), (&auto_key, "Undo start with Windows")] {
                            if app.journal.find(k).is_some() && ui.button(format!("{}  {what}", ic::UNDO)).clicked() { app.undo_key(k); ui.close(); }
                        }
                    });
                }
                if a.stem != "GalaxySettings" && pill(ui, "Open", false).clicked() {
                    if let Err(e) = suite::launch(a) { app.say(format!("Couldn't start {}: {e}", a.name)); }
                }
                if autostart { ui.label(muted("Starts with Windows")); }
            });
        }
        ui.label(muted("Set as default registers the app for your account; Windows then opens Default apps so you confirm."));
        sep(ui);
        row(ui, "Remember window size and position", "Every Cosmos app reopens the way you left it: same size, place, maximized and view.", |ui| {
            if switch(ui, app.remember_windows) {
                app.remember_windows = !app.remember_windows;
                if let Err(e) = galaxy_window_state::set_remember(app.remember_windows) { app.say(format!("Couldn't save that: {e}")); }
            }
        });
    });
    app_settings(ui, app);
    update(ui, app);
    messenger(ui, app);
    index(ui, app);
    super::display::look(ui, app);
    // Cosmos Update draws its own "Updates" card (status, Check now / Restart, server settings)
    ui.add_space(GAP);
    if foreign_card(ui, app, "Updates", |ui, app| app.upd.settings_card(ui)) { app.quit = true; }
}

/// Apps with settings of their own: a page here (Taskbar, Desktop) or their window (`--settings`).
fn app_settings(ui: &mut Ui, app: &mut App) {
    section(ui, app, "App settings", |ui, app| {
        let mut n = 0;
        for stem in ["GalaxyTaskbar", "GalaxyDesktop", "GalaxyRecord", "GalaxySelect", "GalaxyShare"] {
            let Some(a) = suite::app(stem) else { continue };
            if !suite::installed(a) { continue; }
            if n > 0 { sep(ui); }
            n += 1;
            match stem {
                "GalaxyTaskbar" => if nav_row(ui, a.name, "Layout, search, Now Bar, Control Center, pins") { app.open(Page::Taskbar); },
                "GalaxyDesktop" => if nav_row(ui, a.name, "Widgets, icons, grid, wallpaper") { app.open(Page::Desktop); },
                _ => {
                    let deep = suite::has_settings_arg(stem);
                    row(ui, a.name, if deep { "Its own settings window." } else { "Its settings are inside the app." }, |ui| {
                        if pill(ui, if deep { "Open settings" } else { "Open" }, false).clicked() {
                            let r = if deep { crate::sys::shell::launch(&suite::exe(a), &["--settings"]) } else { suite::launch(a) };
                            if let Err(e) = r { app.say(format!("Couldn't start {}: {e}", a.name)); }
                        }
                    });
                }
            }
        }
        if n == 0 { ui.label(muted("No Cosmos app with settings of its own is installed.")); }
    });
}

fn ago(t: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let d = now.saturating_sub(t);
    if d < 90 { "just now".into() } else if d < 5400 { format!("{} min ago", d / 60) } else if d < 172_800 { format!("{} h ago", d / 3600) } else { format!("{} days ago", d / 86400) }
}

/// Cosmos Update: its background checker and the result of the last check (Update\status.json).
fn update(ui: &mut Ui, app: &mut App) {
    let Some(a) = suite::app("GalaxyUpdate").filter(|a| suite::installed(a)) else { return };
    section(ui, app, "Cosmos Update", |ui, app| {
        let st = app.update_status.clone();
        let line = match &st {
            None => "Not checked yet.".to_string(),
            Some(v) => {
                let n = v.get("updates_available").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let when = v.get("checked_at").and_then(serde_json::Value::as_u64).filter(|t| *t > 0).map(ago).unwrap_or_else(|| "never".into());
                let err = v.get("error").and_then(serde_json::Value::as_str).unwrap_or("");
                let head = match n { 0 => "Everything is up to date".to_string(), 1 => "1 update available".to_string(), n => format!("{n} updates available") };
                if err.is_empty() { format!("{head} · checked {when}") } else { format!("{head} · last check failed: {err}") }
            }
        };
        row(ui, "Open Cosmos Update", &line, |ui| {
            if pill(ui, "Open", true).clicked() { if let Err(e) = suite::launch(a) { app.say(format!("Couldn't start Cosmos Update: {e}")); } }
        });
        sep(ui);
        let on = suite::update_background_on();
        row(ui, "Check for updates in the background", "Once a day, only when plugged in and not on your phone's data. Installs nothing on its own.", |ui| {
            if switch(ui, on) {
                let mut p = if on { Plan::reg("update:background", PAGE, "Cosmos Update background checks off".into(), &[(suite::RUN, suite::UPDATE_RUN, Val::None)]) }
                    else { Plan::reg("update:background", PAGE, "Cosmos Update background checks on".into(), &[(suite::RUN, suite::UPDATE_RUN, Val::Sz(suite::update_run_value()))]) };
                p.ops.push(Op::UpdateTray(!on));
                app.change(p, "");
            }
            undo_chip(ui, app, "update:background");
        });
    });
}

/// Cosmos Messenger's options (its settings.json; it takes a change over while running).
fn messenger(ui: &mut Ui, app: &mut App) {
    use serde_json::json;
    const F: &str = "Messenger";
    if !suite::app("GalaxyMessenger").is_some_and(suite::installed) { return; }
    section(ui, app, "Cosmos Messenger", |ui, app| {
        let Some(Some(_)) = app.cfgs.get(F) else { ui.label(muted("Cosmos Messenger's settings file can't be read right now.")); return };
        cfg_switch(ui, app, F, "close_to_tray", "Keep running when closed", "Closing the window hides it to the tray, so messages keep arriving.", true);
        sep(ui);
        cfg_switch(ui, app, F, "notifications", "Message notifications", "Show a Windows notification for new messages.", true);
        sep(ui);
        let zoom = crate::sys::appcfg::get_u64(&cfg(app, F), "zoom_pct", 100);
        cfg_choice(ui, app, F, "zoom_pct", "Chat zoom", &format!("Now {zoom} %. Ctrl + and Ctrl − in the app change it in steps of 10 %."),
            &[(json!(90), "90 %"), (json!(100), "100 %"), (json!(110), "110 %"), (json!(130), "130 %")], json!(100));
    });
}

/// "Index all drives now": the AI model download first, then start, progress, pause and resume.
fn index_all(ui: &mut Ui, app: &mut App) {
    use crate::pure::indexall::{Models, State, size_mb};
    use std::time::{Duration, Instant};
    const T: &str = "Index all drives now";

    // the progress file is only read again while something can change in it
    let live = app.index.status.state == State::Running || app.index.sent.is_some();
    // an interrupted run may continue by itself, e.g. when the PC wakes up
    let slow = app.index.status.state == State::Interrupted;
    if (live || slow) && app.index.polled.is_none_or(|t| t.elapsed() >= Duration::from_millis(if live { 900 } else { 4900 })) {
        app.index.polled = Some(Instant::now());
        if let Some(s) = crate::sys::indexall::read() { app.index.status = s; }
    }
    if let Some((cmd, at, before)) = &app.index.sent {
        if app.index.status != *before { app.index.sent = None; }
        else if at.elapsed() > Duration::from_secs(30) {
            let c = *cmd;
            app.index.sent = None;
            app.say(if c == "start" { "Cosmos Index didn't start indexing." } else { "Cosmos Index didn't answer." });
        }
    }
    if live || slow { ui.ctx().request_repaint_after(Duration::from_secs(if live { 1 } else { 5 })); }

    if let Some(d) = app.index.job.as_ref().map(|j| j.state.lock().unwrap().clone()) {
        let sub = if d.converting { "Preparing the downloaded AI models. This takes a few minutes.".to_string() }
            else { format!("Downloading the AI models: {} of {}. Keep Cosmos Settings open. Indexing starts afterwards.", size_mb(d.done() / 1_000_000), size_mb(d.total / 1_000_000)) };
        row(ui, T, &sub, |ui| {
            if pill(ui, "Stop", false).clicked() { if let Some(j) = &app.index.job { j.cancel(); } }
            bar(ui, d.fraction(), accent(), 200.0);
        });
        return;
    }

    let st = app.index.status.clone();
    let busy = app.index.sent.as_ref().map(|s| s.0);
    let mut send = None;
    let with_note = |s: String| if st.note().is_empty() { s } else { format!("{s} {}", st.note()) };
    match st.state {
        State::Running => {
            let place = if st.drive.is_empty() { String::new() } else { format!(" Now on drive {}.", crate::pure::indexall::letter(&st.drive)) };
            row(ui, T, &with_note(format!("{}.{place}", st.counts())), |ui| {
                ui.add_enabled_ui(busy.is_none(), |ui| {
                    if pill(ui, "Stop", false).on_hover_text("Ends this run. What is indexed already stays searchable.").clicked() { send = Some("stop"); }
                    if pill(ui, if busy == Some("pause") { "Pausing…" } else { "Pause" }, true).clicked() { send = Some("pause"); }
                });
                if let Some(f) = st.fraction() {
                    ui.label(muted(format!("{:.0} %", (f * 100.0).floor())));
                    bar(ui, f, accent(), 120.0);
                }
            });
        }
        State::Paused | State::Interrupted => {
            let sub = if st.state == State::Paused { format!("Paused. {}.", st.counts()) } else { format!("Interrupted, for example by a restart. {}.", st.counts()) };
            row(ui, T, &sub, |ui| {
                ui.add_enabled_ui(busy.is_none(), |ui| {
                    if pill(ui, "Stop", false).on_hover_text("Ends this run. What is indexed already stays searchable.").clicked() { send = Some("stop"); }
                    if pill(ui, if busy == Some("start") { "Starting…" } else { "Resume" }, true).clicked() { send = Some("start"); }
                });
                if let Some(f) = st.fraction() {
                    ui.label(muted(format!("{:.0} %", (f * 100.0).floor())));
                    bar(ui, f, MUTED, 120.0);
                }
            });
        }
        State::Never | State::Done | State::Failed => {
            let what = "Makes the photos and documents on every built-in drive searchable, however many there are. Windows and program folders are left out.";
            let sub = match st.state {
                State::Failed => format!("The last run stopped: {}", if st.error.is_empty() { "unknown error" } else { &st.error }),
                State::Done if st.stopped() && st.photos.1 + st.documents.1 == 0 => "The last run was stopped while it was still looking for files.".to_string(),
                State::Done if st.stopped() => format!("The last run was stopped at {}.", st.counts()),
                State::Done => with_note(format!("Finished{}: {}.", if st.drives.is_empty() { String::new() } else { format!(" on {}", st.drive_list()) }, st.counts())),
                _ => what.to_string(),
            };
            match app.index.models.clone() {
                None => row(ui, T, &sub, |ui| { ui.label(muted("Checking Cosmos Index…")); }),
                Some(Models::Unsupported) => row(ui, T, "Needs Cosmos Index 0.5.0 or newer. Update Cosmos Index first.", |ui| {
                    if let Some(u) = suite::app("GalaxyUpdate").filter(|u| suite::installed(u)) {
                        if pill(ui, "Open Cosmos Update", false).clicked() { if let Err(e) = suite::launch(u) { app.say(format!("Couldn't start Cosmos Update: {e}")); } }
                    }
                }),
                Some(Models::Missing { download_mb }) => {
                    let sub = format!("{sub} Finding photos by what is in them needs a one-time download of {}.", size_mb(download_mb));
                    row(ui, T, &sub, |ui| {
                        ui.add_enabled_ui(busy.is_none(), |ui| {
                            if pill(ui, &format!("Download {}", size_mb(download_mb)), true).on_hover_text("Downloads the AI models, then indexes all drives. They run only on this PC.").clicked() { app.index_download(false); }
                            if pill(ui, if busy.is_some() { "Starting…" } else { "Skip download" }, false).on_hover_text("Index now without the AI models: documents are found by their words only.").clicked() { send = Some("start"); }
                        });
                    });
                }
                Some(Models::Installed) => row(ui, T, &sub, |ui| {
                    ui.add_enabled_ui(busy.is_none(), |ui| {
                        if pill(ui, match (busy, st.state) { (Some(_), _) => "Starting…", (_, State::Done) => "Index again", _ => "Index all drives" }, true).clicked() { send = Some("start"); }
                    });
                }),
            }
        }
    }
    if let Some(c) = send { app.index_send(c); }
}

/// Cosmos Index's own settings file (it re-reads it before every indexing pass).
fn index(ui: &mut Ui, app: &mut App) {
    use serde_json::{Value, json};
    const F: &str = "Index";
    let Some(a) = suite::app("GalaxyIndex").filter(|a| suite::installed(a)) else { return };
    section(ui, app, "Cosmos Index", |ui, app| {
        let Some(Some(_)) = app.cfgs.get(F) else { ui.label(muted("Cosmos Index's settings file can't be read right now.")); return };
        index_all(ui, app);
        sep(ui);
        let v = cfg(app, F);
        let backends = [("auto", "Automatic (fastest measured)"), ("candle-cpu", "Processor"), ("ort-cpu", "Processor (ONNX)"), ("ort-cpu-int8", "Processor, int8 (ONNX)"),
            ("ort-dml", "Graphics (DirectML)"), ("ort-qnn", "NPU (QNN)"), ("snpe-dsp", "DSP (SNPE)"), ("snpe-gpu", "Graphics (SNPE)"), ("snpe-cpu", "Processor (SNPE)")];
        let cur = crate::sys::appcfg::get_str(&v, "backend", "auto").to_string();
        let cur_name = backends.iter().find(|b| b.0 == cur).map(|b| b.1.to_string()).unwrap_or(cur.clone());
        row(ui, "Search engine", "Where photos are understood. Automatic uses what was measured fastest on this PC.", |ui| {
            undo_chip(ui, app, "cfg:Index:backend");
            egui::ComboBox::from_id_salt("index-backend").width(230.0).selected_text(cur_name.clone()).show_ui(ui, |ui| {
                for (id, name) in backends {
                    // the Snapdragon engines only exist in the ARM64 Cosmos Index
                    if !cfg!(target_arch = "aarch64") && (id == "ort-qnn" || id.starts_with("snpe")) { continue; }
                    if ui.selectable_label(cur == id, name).clicked() && cur != id {
                        app.cfg_set(F, "backend", format!("Cosmos Index engine: {cur_name} → {name}"), &[("backend", Some(json!(id)))]);
                    }
                }
            });
        });
        sep(ui);
        cfg_choice(ui, app, F, "ocr", "Text in photos", "Read text in screenshots and photos so search finds it.", &[(json!("auto"), "Automatic"), (json!("all"), "All photos"), (json!("off"), "Off")], json!("auto"));
        sep(ui);
        cfg_choice(ui, app, F, "llm", "PDF summaries", "On-device language model for short summaries.", &[(json!("auto"), "Automatic"), (json!("small"), "Small"), (json!("base"), "Better"), (json!("off"), "Off")], json!("auto"));
        sep(ui);
        cfg_switch(ui, app, F, "index_text_files", "Also text documents", ".txt, .md and .docx files in the folders below.", true);
        sep(ui);
        cfg_switch(ui, app, F, "allow_metered", "Download models on phone data", "Off: models only download on Wi-Fi that isn't your phone's hotspot.", false);
        sep(ui);
        let folders = crate::sys::appcfg::get_strings(&v, "doc_folders");
        let mut remove = None;
        row(ui, "Folders", if folders.is_empty() { "Documents, Downloads and Desktop (the default)." } else { "Searched for PDFs and documents." }, |ui| {
            undo_chip(ui, app, "cfg:Index:doc_folders");
            if pill(ui, "Add folder…", false).clicked() { app.pick("index_folder", true, galaxy_picker::Filter::All); }
        });
        for (i, f) in folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::FOLDER).color(MUTED));
                ui.add(egui::Label::new(RichText::new(f).size(14.0)).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.small_button("Remove").clicked() { remove = Some(i); } });
            });
        }
        if let Some(i) = remove {
            let mut l = folders.clone();
            let gone = l.remove(i);
            let val: Value = if l.is_empty() { json!([]) } else { json!(l) };
            app.cfg_set(F, "doc_folders", format!("Cosmos Index folder removed: {gone}"), &[("doc_folders", Some(val))]);
        }
        sep(ui);
        row(ui, "Index the folders above now", "Normally it indexes only when plugged in and idle. This starts right away (stops if you unplug).", |ui| {
            if pill(ui, "Index now", true).clicked() {
                match crate::sys::shell::launch(&suite::exe(a), &["--index-now"]) { Ok(()) => app.say("Cosmos Index started indexing in the background."), Err(e) => app.say(e) }
            }
        });
    });
}
