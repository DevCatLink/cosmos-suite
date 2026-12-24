//! Settings window, four pages (SUITE.md simplicity rule): Look, Folders (+ storage), Default apps,
//! More (updates, keyboard shortcuts).

use egui::{RichText, Ui, vec2};

use super::*;
use crate::app::{App, Backdrop};
use crate::keymap::{ACTIONS, Binding, Keymap};
use galaxy_picker::index;

const PAGES: [(&str, &str); 4] = [("\u{E790}", "Look"), (ic::FOLDER, "Folders"), ("\u{E7AC}", "Default apps"), (ic::MORE, "More")];

pub fn window(ctx: &egui::Context, app: &mut App) {
    if !app.settings_open { app.key_listen = None; return; }
    let mut open = true;
    egui::Window::new(bold("Settings", 22.0))
        .id(egui::Id::unique("settings_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size(vec2(860.0, 600.0))
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(bg(1)).corner_radius(26).inner_margin(24).stroke(egui::Stroke::new(1.0, FROST_EDGE)))
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                // Windows 11 navigation pane
                ui.vertical(|ui| {
                    ui.set_width(200.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for (i, (icon, name)) in PAGES.iter().enumerate() {
                        let on = app.settings_page as usize == i;
                        let (r, resp) = ui.allocate_exact_size(vec2(200.0, 44.0), egui::Sense::click());
                        let pill = r.shrink2(vec2(0.0, 2.0));
                        if on { ui.painter().rect_filled(pill, PILL, accent_bg()); } else if resp.hovered() { ui.painter().rect_filled(pill, PILL, bg(3)); }
                        ui.painter().text(r.left_center() + vec2(18.0, 0.0), egui::Align2::LEFT_CENTER, *icon, egui::FontId::proportional(16.0), if on { accent() } else { MUTED });
                        ui.painter().text(r.left_center() + vec2(48.0, 0.0), egui::Align2::LEFT_CENTER, *name, egui::FontId::proportional(15.0), if on { accent_text() } else { TEXT });
                        if resp.clicked() { app.settings_page = i as u8; app.key_listen = None; app.settings_msg.clear(); }
                    }
                });
                ui.add_space(16.0);
                ui.vertical(|ui| {
                    // content column capped (SUITE.md layout width rule)
                    ui.set_max_width(720.0);
                    egui::ScrollArea::vertical().id_salt(("settings", app.settings_page)).auto_shrink([false, false]).max_height(540.0).show(ui, |ui| {
                        match app.settings_page {
                            0 => appearance(ui, app),
                            1 => { folders(ui, app); ui.add_space(16.0); storage(ui, app); }
                            2 => default_apps(ui, app),
                            _ => {
                                heading(ui, "More", "");
                                if app.upd.settings_card(ui) { app.quit = true; }
                                ui.add_space(24.0);
                                shortcuts(ui, app);
                            }
                        }
                    });
                });
            });
        });
    if !open { app.settings_open = false; app.key_listen = None; }
}

fn heading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(bold(t, 28.0));
    if !sub.is_empty() { ui.label(RichText::new(sub).color(MUTED).size(13.0)); }
    ui.add_space(16.0);
}

/// A sub-heading inside a page ("Keyboard shortcuts", "Storage").
fn subheading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(bold(t, 20.0));
    if !sub.is_empty() { ui.label(RichText::new(sub).color(MUTED).size(13.0)); }
    ui.add_space(8.0);
}

/// One UI list group: #171717, radius 20, 16 px inside.
fn group<R>(ui: &mut Ui, fill: egui::Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = egui::Frame::new().fill(fill).corner_radius(20).inner_margin(16).show(ui, |ui| { ui.set_width(ui.available_width()); add(ui) }).inner;
    ui.add_space(16.0);
    r
}

/// A row: title + one-line description on the left, a switch on the right. True when flipped.
fn switch_row(ui: &mut Ui, title: &str, sub: &str, on: &mut bool) -> bool {
    let mut flipped = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 72.0).max(120.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { ui.label(RichText::new(sub).size(13.0).color(MUTED)); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { flipped = switch(ui, on); });
    });
    flipped
}

fn appearance(ui: &mut Ui, app: &mut App) {
    heading(ui, "Look", "Shared by every Cosmos Suite app. Changes apply instantly.");
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Window material", 15.0));
        ui.horizontal(|ui| {
            for b in Backdrop::ALL {
                let enabled = b == Backdrop::Solid || app.translucent_ok;
                ui.add_enabled_ui(enabled, |ui| {
                    if chip(ui, b.name(), app.backdrop == b).clicked() { app.backdrop = b; crate::app::save_look(app.backdrop, app.palette); }
                });
            }
        });
        ui.label(RichText::new("Mica tints the panels with your wallpaper; Acrylic is frosted glass. Solid (true black) uses the least power.").color(MUTED).size(13.0));
        if !app.translucent_ok { ui.label(RichText::new("Mica/Acrylic need Windows 11 22H2 or newer.").color(MUTED).size(13.0)); }
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Colours", 15.0));
        ui.horizontal_wrapped(|ui| {
            for (i, n) in PALETTE_NAMES.iter().enumerate() {
                let p = &PALETTES[i];
                let (r, resp) = ui.allocate_exact_size(vec2(170.0, 74.0), egui::Sense::click());
                let on = app.palette == i;
                ui.painter().rect_filled(r, 16.0, p.bg[1]);
                ui.painter().rect_stroke(r, 16.0, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.line }), egui::StrokeKind::Inside);
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(44.0, 20.0)), PILL, p.accent);
                ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(62.0, 12.0), vec2(44.0, 20.0)), PILL, p.bg[3]);
                ui.painter().text(r.min + vec2(12.0, 44.0), egui::Align2::LEFT_TOP, *n, egui::FontId::proportional(12.5), TEXT);
                if resp.clicked() && !on {
                    app.palette = i;
                    set_palette(i);
                    apply_visuals(ui.ctx());
                    crate::app::save_look(app.backdrop, app.palette);
                }
            }
        });
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Slideshow", 15.0));
        ui.horizontal(|ui| {
            ui.label("Seconds per photo");
            let r = chunky_slider(ui, &mut app.settings.slide_secs, 2.0..=15.0, 200.0);
            ui.label(format!("{:.0} s", app.settings.slide_secs));
            if r.drag_stopped() || r.clicked() { app.save_settings(); }
        });
    });
}


fn folders(ui: &mut Ui, app: &mut App) {
    heading(ui, "Folders", "Cosmos Gallery finds photos and videos on this PC by itself and hides thumbnails, caches and app images.");
    let mut changed = false;
    group(ui, glass(bg(2), app), |ui| {
        if switch_row(ui, "Scan the whole PC", "All drives, SD cards and USB sticks. Off: Pictures, Videos, Camera Roll, Screenshots, Downloads, Desktop and the folders below.", &mut app.settings.whole_device) { changed = true; }
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Always included", 15.0));
        ui.label(RichText::new("Shown in the sidebar, always scanned, never treated as junk (e.g. your NX300M imports).").color(MUTED).size(13.0));
        ui.add_space(8.0);
        let mut remove = None;
        for (i, f) in app.settings.folders.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::FOLDER).color(accent()));
                ui.label(f.display().to_string());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.add(egui::Button::new(RichText::new("Remove").size(13.0)).fill(bg(3)).corner_radius(PILL)).clicked() { remove = Some(i); } });
            });
        }
        if let Some(i) = remove { app.settings.folders.remove(i); changed = true; }
        ui.add_space(4.0);
        if ui.add(egui::Button::new(format!("{}  Add folder…", ic::ADD)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 40.0))).clicked() {
            if let Some(d) = super::grid::pick_folder() { app.add_folder(d); }
        }
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Excluded", 15.0));
        ui.label(RichText::new("Never scanned. Add one with right-click → \"Never show this folder\" on any photo.").color(MUTED).size(13.0));
        ui.add_space(8.0);
        let mut remove = None;
        if app.settings.exclude.is_empty() { ui.label(RichText::new("None").color(MUTED)); }
        for (i, f) in app.settings.exclude.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::HIDDEN).color(MUTED));
                ui.label(f.display().to_string());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.add(egui::Button::new(RichText::new("Include again").size(13.0)).fill(bg(3)).corner_radius(PILL)).clicked() { remove = Some(i); } });
            });
        }
        if let Some(i) = remove { app.settings.exclude.remove(i); changed = true; }
    });
    if changed {
        app.save_settings();
        app.push_rules();
        app.view_dirty = true;
    }
    if ui.add(egui::Button::new(format!("{}  Scan now (Shift+F5)", ic::REFRESH)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 40.0))).clicked() { crate::shortcuts::run("rescan", app); }
}

fn shortcuts(ui: &mut Ui, app: &mut App) {
    subheading(ui, "Keyboard shortcuts", "Click a shortcut, then press the new keys. Esc cancels.");
    if let Some(action) = app.key_listen {
        let got = ui.ctx().input(|i| i.events.iter().find_map(|e| match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        }));
        if let Some((key, mods)) = got {
            if key == egui::Key::Escape && mods.is_none() {
                app.key_listen = None;
            } else {
                let b = Binding::new(egui::Modifiers { command: mods.command || mods.ctrl, ctrl: mods.command || mods.ctrl, ..mods }, key);
                let mut note = String::new();
                if let Some(owner) = app.keymap.owner(&b).filter(|o| *o != action) {
                    if let Some(v) = app.keymap.map.get_mut(owner) { v.retain(|x| *x != b); }
                    note = format!("{} was moved from “{}”.", b.label(), label_of(owner));
                }
                if let Some(v) = app.keymap.map.get_mut(action) { v.clear(); v.push(b); }
                app.settings_msg = note;
                app.key_listen = None;
                app.save_settings();
            }
            ui.ctx().input_mut(|i| i.events.clear());
        }
    }
    ui.horizontal(|ui| {
        if ui.add(egui::Button::new("Reset all to defaults").fill(bg(3)).corner_radius(PILL)).clicked() { app.keymap = Keymap::defaults(); app.key_listen = None; app.save_settings(); app.settings_msg = "All shortcuts reset.".into(); }
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
    let mut cat = "";
    for (id, label, category, _) in ACTIONS {
        if *category != cat {
            cat = category;
            ui.add_space(16.0);
            ui.label(bold(*category, 13.0).color(MUTED));
        }
        ui.horizontal(|ui| {
            ui.add_sized(vec2(320.0, 30.0), egui::Label::new(RichText::new(*label).size(13.5)).truncate());
            let listening = app.key_listen == Some(*id);
            let keys = app.keymap.map.get(id).cloned().unwrap_or_default();
            let text = if listening { "Press keys…".to_string() } else if keys.is_empty() { "—".into() } else { keys.iter().map(|b| b.label()).collect::<Vec<_>>().join("  ·  ") };
            let b = egui::Button::new(RichText::new(text).size(13.0).color(if listening { pal().on_accent } else { TEXT }))
                .fill(if listening { accent() } else { bg(3) }).corner_radius(PILL).min_size(vec2(190.0, 32.0));
            if ui.add(b).clicked() { app.key_listen = Some(*id); app.settings_msg.clear(); }
            let def = Keymap::defaults().map.get(id).cloned().unwrap_or_default();
            if keys != def && ui.add(egui::Button::new(RichText::new("Reset").size(13.0)).fill(bg(3)).corner_radius(PILL)).clicked() {
                for b in &def { if let Some(o) = app.keymap.owner(b) { if let Some(v) = app.keymap.map.get_mut(o) { v.retain(|x| x != b); } } }
                app.keymap.map.insert(id, def);
                app.save_settings();
            }
        });
    }
}

fn label_of(id: &str) -> &'static str { ACTIONS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("?") }

fn storage(ui: &mut Ui, app: &mut App) {
    subheading(ui, "Storage", "Thumbnails are cached so the gallery opens instantly. Deleting them is safe: they're made again when needed.");
    // measured on demand on a background thread, refreshed at most every 2 s
    let id = egui::Id::unique("thumb_usage");
    let now = ui.ctx().input(|i| i.time);
    let (t, used): (f64, Option<(u64, usize)>) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or((-10.0, None));
    if now - t > 2.0 {
        ui.ctx().data_mut(|d| d.insert_temp(id, (now, used)));
        let ctx = ui.ctx().clone();
        std::thread::spawn(move || { let u = crate::cache::usage(); ctx.data_mut(|d| d.insert_temp(id, (now, Some(u)))); ctx.request_repaint(); });
    }
    group(ui, glass(bg(2), app), |ui| {
        ui.horizontal(|ui| {
            ui.label(bold("Thumbnail cache", 15.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(match used { Some((b, n)) => format!("{} · {} thumbnails", super::viewer::human_size(b), super::grid::thousands(n)), None => "measuring…".into() });
            });
        });
        ui.horizontal(|ui| {
            ui.label("Keep at most");
            let mut mb = app.settings.cache_mb as f32;
            let r = chunky_slider(ui, &mut mb, 128.0..=8192.0, 260.0);
            app.settings.cache_mb = ((mb / 64.0).round() * 64.0) as u32;
            ui.label(if app.settings.cache_mb >= 1024 { format!("{:.1} GB", app.settings.cache_mb as f32 / 1024.0) } else { format!("{} MB", app.settings.cache_mb) });
            if r.drag_stopped() || r.clicked() { app.save_settings(); }
        });
        ui.label(RichText::new("The oldest thumbnails are removed when the cache grows past this (checked at start-up).").color(MUTED).size(13.0));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add(egui::Button::new(format!("{}  Clear thumbnails", ic::DELETE)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 40.0))).clicked() {
                let n = crate::cache::clear();
                // grid textures stay valid; anything not on screen is made again on demand
                app.thumb_failed.clear();
                app.settings_msg = format!("Removed {} thumbnails.", super::grid::thousands(n));
                ui.ctx().data_mut(|d| d.remove::<(f64, Option<(u64, usize)>)>(id));
            }
            if ui.add(egui::Button::new(format!("{}  Open cache folder", ic::FOLDER)).fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 40.0))).clicked() {
                let _ = std::fs::create_dir_all(index::thumb_dir());
                let _ = std::process::Command::new("explorer").arg(index::thumb_dir()).spawn();
            }
        });
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Index", 15.0));
        ui.label(RichText::new(format!("{} files known ({} hidden as junk). Shared with the other Cosmos Suite apps' photo pickers.",
            super::grid::thousands(app.items.iter().filter(|i| !i.gone).count()), super::grid::thousands(app.hidden_count))).color(MUTED).size(12.5));
        ui.label(RichText::new(index::index_path().display().to_string()).size(13.0).color(MUTED));
    });
    group(ui, glass(bg(2), app), |ui| {
        switch_row(ui, "Performance overlay", "Frames per second and memory in the sidebar.", &mut app.perf_hud);
    });
}

fn default_apps(ui: &mut Ui, app: &mut App) {
    heading(ui, "Default apps", "Open photos and videos with Cosmos Gallery when you double-click them in Explorer.");
    let registered = crate::sys::is_registered();
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Photos", 15.0));
        ui.label(RichText::new(crate::sys::IMAGE_TYPES.join("  ")).color(MUTED).size(13.0));
        ui.add_space(8.0);
        ui.label(bold("Videos", 15.0));
        ui.label(RichText::new(crate::sys::VIDEO_TYPES.join("  ")).color(MUTED).size(13.0));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if accent_pill(ui, "Set as default app…").clicked() {
                app.settings_msg = match crate::sys::register_default_app() {
                    Ok(()) => "Windows Settings opened: choose Cosmos Gallery for each file type (or \"Set default\" at the top).".into(),
                    Err(e) => e,
                };
            }
            if registered && ui.add(egui::Button::new("Remove registration").fill(bg(3)).corner_radius(PILL).min_size(vec2(0.0, 38.0))).clicked() {
                crate::sys::unregister_default_app();
                app.settings_msg = "Cosmos Gallery was removed from the \"Open with\" lists.".into();
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Windows 11 asks you to confirm defaults in its own Settings page; Cosmos Gallery registers itself for your user only (no admin rights).").color(MUTED).size(13.0));
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
    group(ui, glass(bg(2), app), |ui| {
        ui.label(bold("Cosmos Suite", 15.0));
        for (exe, name, what) in [("GalaxyPhoto", "Cosmos Photo", "\"Edit\" for photos"), ("GalaxyVideo", "Cosmos Studio", "\"Edit\" for videos")] {
            let ok = crate::sys::sibling(exe).exists();
            ui.label(RichText::new(format!("{}  {name} — {what}: {}", if ok { ic::CHECK } else { ic::CLOSE }, if ok { "installed" } else { "not found next to Cosmos Gallery" }))
                .color(if ok { TEXT } else { MUTED }).size(13.0));
        }
    });
}
