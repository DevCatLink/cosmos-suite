//! Settings page (One UI style: big rounded cards, switches, chips): appearance (shared with the
//! whole suite), files & folders, startup, rebindable shortcuts, default folder app, about/speed.

use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::App;
use crate::settings::{Backdrop, Startup, ViewMode};

/// Three pages only (SUITE.md simplicity rule); advanced things live under "More settings".
const PAGES: [(&str, &str); 3] = [(ic::FOLDER, "General"), ("\u{E790}", "Look"), (ic::MORE, "More settings")];

pub fn page(ui: &mut Ui, app: &mut App) {
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 26, glass(bg(2), app));
    // centred column, never stretched across a maximized window
    let inner = rect.shrink2(vec2(24.0, 16.0));
    let w = inner.width().min(740.0);
    let col = Rect::from_min_size(pos2(inner.center().x - w / 2.0, inner.top()), vec2(w, inner.height()));
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(col).layout(egui::Layout::top_down(egui::Align::Min)));
    ui.horizontal(|ui| {
        if tool(ui, ic::BACK, "Back to files", true).clicked() { app.settings_open = false; }
        ui.label(bold("Settings", 28.0));
    });
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        for (i, (icon, name)) in PAGES.iter().enumerate() {
            if chip(ui, &format!("{icon}  {name}"), app.settings_page == i).clicked() { app.settings_page = i; }
        }
    });
    ui.add_space(16.0);
    egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(&mut ui, |ui| {
        ui.set_max_width(720.0);
        match app.settings_page {
            0 => { files(ui, app); startup(ui, app); default_app(ui, app); }
            1 => appearance(ui, app),
            _ => { if app.upd.settings_card(ui) { app.quit = true; } ui.add_space(16.0); about(ui, app); ui.add_space(4.0); ui.label(bold("Keyboard shortcuts", 16.0)); ui.add_space(8.0); shortcuts(ui, app); }
        }
        ui.add_space(24.0);
    });
}

fn section(ui: &mut Ui, title: &str, body: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| { ui.add_space(16.0); ui.label(bold(title, 13.0).color(MUTED)); });
    ui.add_space(8.0);
    egui::Frame::new().fill(bg(3)).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
    ui.add_space(24.0);
}

/// One UI switch. Returns true when flipped.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(48.0, 28.0), Sense::click());
    let t = ui.ctx().animate_bool(resp.id, *on);
    let track = if *on { accent() } else { bg(4) };
    ui.painter().rect_filled(r, PILL, track);
    let x = egui::lerp(r.left() + 14.0..=r.right() - 14.0, t);
    ui.painter().circle_filled(pos2(x, r.center().y), 10.0, Color32::WHITE);
    if resp.clicked() { *on = !*on; return true; }
    false
}

/// A setting row: title + explanation on the left, a control on the right.
fn row(ui: &mut Ui, title: &str, sub: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width() - 140.0);
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { ui.label(RichText::new(sub).size(13.0).color(MUTED)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(8.0);
}

fn appearance(ui: &mut Ui, app: &mut App) {
    let mut changed = false;
    let mut default_changed = false;
    section(ui, "Files", |ui| {
        ui.label(RichText::new("Show folders as").size(15.0));
        ui.label(RichText::new("Photo and video folders use Icons. A view you pick in a folder is kept for that folder.").size(13.0).color(MUTED));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (v, l) in [(ViewMode::Details, "Details"), (ViewMode::List, "List"), (ViewMode::Icons, "Icons")] {
                if chip(ui, l, app.settings.view == v).clicked() { app.settings.view = v; changed = true; default_changed = true; }
            }
        });
        ui.add_space(16.0);
        ui.label(RichText::new("Icon size").size(15.0));
        let mut t = app.settings.tile;
        let r = chunky_slider(ui, &mut t, 80.0..=300.0, 320.0);
        if r.changed() { app.settings.tile = t; }
        if r.drag_stopped() || r.clicked() { changed = true; }
    });
    if default_changed { for t in &mut app.tabs { for p in &mut t.panes { p.mode_for = None; } } }
    if changed { app.save_settings(); }
    section(ui, "Window", |ui| {
        ui.label(RichText::new("Material").size(15.0));
        ui.label(RichText::new("Applies to every Cosmos Suite app.").size(13.0).color(MUTED));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for b in Backdrop::ALL {
                let ok = b == Backdrop::Solid || app.translucent_ok;
                if ui.add_enabled_ui(ok, |ui| chip(ui, b.name(), app.settings.backdrop == b)).inner.clicked() {
                    app.settings.backdrop = b;
                    app.save_settings();
                    app.settings.save_suite();
                }
            }
        });
        ui.add_space(12.0);
        ui.label(RichText::new("Colours").size(15.0));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            for (i, name) in PALETTE_NAMES.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(200.0, 64.0), Sense::click());
                let p = &PALETTES[i];
                ui.painter().rect_filled(r, 16, p.bg[1]);
                ui.painter().rect_stroke(r, 16, Stroke::new(if app.settings.palette == i { 2.0 } else { 1.0 }, if app.settings.palette == i { p.accent } else { line() }), egui::StrokeKind::Inside);
                ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(40.0, 40.0)), 12, p.bg[2]);
                ui.painter().circle_filled(r.min + vec2(32.0, 32.0), 9.0, p.accent);
                ui.painter().text(r.left_center() + vec2(62.0, 0.0), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(12.5), TEXT);
                if resp.clicked() { app.settings.palette = i; app.save_settings(); app.settings.save_suite(); }
            }
        });
    });
}

fn files(ui: &mut Ui, app: &mut App) {
    let mut changed = false;
    let mut views = false;
    section(ui, "Show", |ui| {
        row(ui, "Hidden files", "Also show system files.", |ui| { if switch(ui, &mut app.settings.show_hidden) { changed = true; views = true; } });
        row(ui, "File extensions", "\"photo.jpg\" instead of \"photo\".", |ui| { if switch(ui, &mut app.settings.show_ext) { changed = true; } });
        row(ui, "Picture previews", "Photos, videos and PDFs show what's inside.", |ui| { if switch(ui, &mut app.settings.thumbnails) { changed = true; } });
        row(ui, "Preview pane", "A bigger look at the selected file.", |ui| { if switch(ui, &mut app.settings.preview) { changed = true; } });
    });
    if views { for t in &mut app.tabs { for p in &mut t.panes { p.view_dirty = true; } } }
    if changed { app.save_settings(); }
}

fn startup(ui: &mut Ui, app: &mut App) {
    let mut changed = false;
    section(ui, "Start on", |ui| {
        ui.horizontal(|ui| {
            for (v, l) in [(Startup::Home, "Home"), (Startup::LastFolder, "Last folder"), (Startup::Folder, "A folder I choose")] {
                if chip(ui, l, app.settings.startup == v).clicked() { app.settings.startup = v; changed = true; }
            }
        });
        if app.settings.startup == Startup::Folder {
            ui.add_space(16.0);
            let cur = app.settings.startup_folder.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "Not set".into());
            ui.label(RichText::new(cur).size(13.0).color(accent_text()));
            ui.add_space(4.0);
            let here = app.pane().folder().map(|p| p.to_path_buf());
            if ui.add_enabled(here.is_some(), egui::Button::new("Use the folder of the current tab").corner_radius(PILL)).clicked() {
                app.settings.startup_folder = here;
                changed = true;
            }
        }
    });
    if changed { app.save_settings(); }
}

fn shortcuts(ui: &mut Ui, app: &mut App) {
    // capture a new binding
    if let Some(id) = app.binding {
        let pressed = ui.input(|i| i.events.iter().find_map(|e| match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        }));
        if let Some((key, mods)) = pressed {
            if key == egui::Key::Escape { app.binding = None; }
            else {
                let b = crate::keymap::Binding::new(mods, key);
                if let Some(owner) = app.keymap.owner(&b).filter(|o| *o != id) {
                    app.toast(format!("{} was used by \"{}\" — moved here.", b.label(), label_of(owner)));
                    if let Some(v) = app.keymap.map.get_mut(owner) { v.retain(|x| *x != b); }
                }
                app.keymap.map.insert(id, vec![b]);
                app.binding = None;
                app.save_settings();
            }
        }
    }
    let mut cat = "";
    for (id, label, category, _) in crate::keymap::ACTIONS {
        if *category != cat {
            if !cat.is_empty() { ui.add_space(12.0); }
            cat = category;
            ui.label(RichText::new(*category).size(12.5).color(MUTED));
            ui.add_space(4.0);
        }
        egui::Frame::new().fill(bg(3)).corner_radius(14).inner_margin(egui::Margin::symmetric(16, 6)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(*label).size(13.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let capturing = app.binding == Some(*id);
                    if ui.add(egui::Button::new(if capturing { "Press keys… (Esc cancels)" } else { "Change" }).corner_radius(PILL)).clicked() { app.binding = Some(*id); }
                    let keys = app.keymap.map.get(id).map(|v| v.iter().map(|b| b.label()).collect::<Vec<_>>().join("  ·  ")).unwrap_or_default();
                    ui.label(RichText::new(if keys.is_empty() { "—".into() } else { keys }).size(12.5).color(accent_text()));
                });
            });
        });
        ui.add_space(4.0);
    }
    ui.add_space(12.0);
    if ui.add(egui::Button::new("Reset all shortcuts to File Explorer's").corner_radius(PILL)).clicked() {
        app.keymap = crate::keymap::Keymap::defaults();
        app.save_settings();
    }
}

fn label_of(id: &str) -> &'static str { crate::keymap::ACTIONS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("?") }

thread_local! {
    /// (verb registered, default switch on, offered for archives), read from the registry when the page opens / changes.
    static ASSOC: std::cell::Cell<Option<(bool, bool, bool)>> = const { std::cell::Cell::new(None) };
}

fn default_app(ui: &mut Ui, app: &mut App) {
    use crate::shell::assoc;
    let (verb, mut def, archives) = ASSOC.with(|c| c.get()).unwrap_or_else(|| { let v = (assoc::verb_registered(), assoc::is_default(), assoc::archives_registered()); ASSOC.with(|c| c.set(Some(v))); v });
    section(ui, "Folder menus", |ui| {
        row(ui, "\"Open in Cosmos Files\" when you right-click a folder",
            "File Explorer stays the default.",
            |ui| {
                if verb {
                    if ui.add(egui::Button::new("Remove").corner_radius(PILL)).clicked() { assoc::unregister_verb(); ASSOC.with(|c| c.set(None)); app.toast("Removed from folder menus"); }
                } else if accent_pill(ui, "  Add  ").clicked() {
                    match assoc::register_verb() { Ok(()) => app.toast("Added \"Open in Cosmos Files\""), Err(e) => app.toast(e) }
                    ASSOC.with(|c| c.set(None));
                }
            });
    });
    section(ui, "Default app", |ui| {
        row(ui, "Open folders in Cosmos Files by default",
            "Off by default. When on, double-clicking a folder on the desktop, in File Explorer or in other apps opens it in Cosmos Files. \
             Win+E, This PC and some system windows still open File Explorer. If you move or delete GalaxyFiles.exe, turn this off first. \
             Turning it off puts back exactly what was there before.",
            |ui| {
                if switch(ui, &mut def) {
                    match assoc::set_default(def) {
                        Ok(()) => app.toast(if def { "Folders now open in Cosmos Files" } else { "Folders open in File Explorer again" }),
                        Err(e) => app.toast(e),
                    }
                    ASSOC.with(|c| c.set(None));
                }
            });
        ui.add_space(10.0);
        row(ui, "Open ZIP and RAR files in Cosmos Files",
            "They open like folders. Windows lets only you choose this.\nIts settings page opens: pick Cosmos Files for .zip and .rar.",
            |ui| {
                if accent_pill(ui, "  Choose…  ").clicked() {
                    match assoc::register_archives() { Ok(()) => assoc::choose_defaults(), Err(e) => app.toast(e) }
                    ASSOC.with(|c| c.set(None));
                }
                if archives && ui.add(egui::Button::new("Remove").corner_radius(PILL)).clicked() {
                    assoc::unregister_archives();
                    ASSOC.with(|c| c.set(None));
                    app.toast("Cosmos Files is no longer offered for ZIP and RAR files");
                }
            });
    });
}

fn about(ui: &mut Ui, app: &mut App) {
    section(ui, "Cosmos Files", |ui| {
        ui.label(bold(format!("Version {}", env!("CARGO_PKG_VERSION")), 15.0));
        ui.label(RichText::new(if cfg!(target_arch = "x86_64") { "Part of Cosmos Suite · native x64" } else { "Part of Cosmos Suite · native ARM64" }).size(12.5).color(MUTED));
        ui.add_space(8.0);
        let f = &app.perf.frames;
        let avg = if f.is_empty() { 0.0 } else { f.iter().sum::<f32>() / f.len() as f32 };
        let facts = [
            ("Started in", format!("{:.0} ms (window ready, from process start)", app.perf.start_ms)),
            ("Frame time", format!("{avg:.2} ms average")),
            ("Memory", format!("{:.0} MB", crate::perf::memory_mb())),
            ("Graphics", app.perf.adapter.clone()),
        ];
        egui::Grid::new("about").num_columns(2).spacing(vec2(16.0, 6.0)).show(ui, |ui| {
            for (k, v) in facts { ui.label(RichText::new(k).size(12.5).color(MUTED)); ui.label(RichText::new(v).size(13.0)); ui.end_row(); }
        });
    });
    section(ui, "RAR files", |ui| {
        ui.label(RichText::new("Unpacking uses UnRAR by Alexander Roshal. Packing uses WinRAR if it is installed, otherwise the open-source packer rars (Apache License 2.0). 7z files are read with sevenz-rust2 (Apache License 2.0).").size(12.5).color(MUTED));
        ui.add_space(4.0);
        egui::CollapsingHeader::new(RichText::new("UnRAR licence").size(12.5)).show(ui, |ui| {
            // word for word, as the licence asks
            ui.label(RichText::new("UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from \"UnRAR source code\" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package.").size(12.0).color(MUTED));
        });
    });
    section(ui, "Speed test", |ui| {
        ui.label(RichText::new("Creates a folder with 10,000 empty files (once) in Cosmos Files' data folder and times listing + sorting it.").size(12.5).color(MUTED));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if accent_pill(ui, "  Run speed test  ").clicked() { crate::perf::run_bench(); }
            if let Some((ms, n)) = crate::perf::last_bench() { ui.label(RichText::new(format!("{n} items in {ms} ms")).size(14.0).color(accent_text())); }
        });
        ui.add_space(8.0);
        ui.label(RichText::new(if crate::perf::enabled() { "Performance log is ON: %LOCALAPPDATA%\\GalaxyStudio\\Files\\perf.jsonl (one line per second)." }
            else { "Start with --perf (or GALAXY_PERF=1) to write perf.jsonl once a second." }).size(12.0).color(MUTED));
        ui.add_space(4.0);
        if ui.add(egui::Button::new("Performance overlay (Ctrl+Shift+P)").corner_radius(PILL)).clicked() { app.perf_hud = !app.perf_hud; }
    });
    section(ui, "Cosmos Suite apps", |ui| {
        for stem in ["GalaxyGallery", "GalaxyPhoto", "GalaxyVideo", "GalaxyMotion", "GalaxyShare", "GalaxyMail", "GalaxySettings"] {
            ui.horizontal(|ui| {
                let ok = crate::shell::installed(stem);
                ui.label(RichText::new(if ok { ic::CHECK } else { "·" }).color(if ok { accent() } else { MUTED }));
                ui.label(RichText::new(crate::shell::nice(stem)).size(13.0));
                if !ok { ui.label(RichText::new("not installed next to Cosmos Files").size(12.0).color(MUTED)); }
            });
        }
    });
}
