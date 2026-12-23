//! Settings window: shortcuts, appearance, storage, content packs and updates.

use egui::{Color32, RichText, Ui, vec2};

use super::*;
use crate::app::{App, Backdrop, Quality, UserSettings};
use crate::keymap::{ACTIONS, Binding, Keymap};

const PAGES: [&str; 6] = ["Shortcuts", "Appearance", "Playback", "Storage", "Content packs", "Updates"];

pub fn window(ctx: &egui::Context, app: &mut App) {
    if !app.settings_open { app.key_listen = None; return; }
    let mut open = true;
    egui::Window::new(RichText::new(format!("{}  Settings", ic::SETTINGS)).size(16.0))
        .id(egui::Id::NULL.with("settings_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size(vec2(760.0, 560.0))
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(bg(2)).corner_radius(R_CARD).inner_margin(sp::XL))
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                // page list
                ui.vertical(|ui| {
                    ui.set_width(160.0);
                    ui.spacing_mut().item_spacing.y = sp::XS;
                    for (i, p) in PAGES.iter().enumerate() {
                        let on = app.settings_page as usize == i;
                        let b = egui::Button::new(RichText::new(*p).size(14.0).color(if on { accent_text() } else { TEXT }))
                            .fill(if on { accent_bg() } else { Color32::TRANSPARENT }).corner_radius(255).min_size(vec2(160.0, 40.0));
                        if ui.add(b).clicked() { app.settings_page = i as u8; app.key_listen = None; }
                    }
                });
                ui.add_space(sp::L);
                ui.vertical(|ui| {
                    ui.set_max_width(560.0); // settings content stays a readable column
                    egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).max_height(500.0).show(ui, |ui| {
                        match app.settings_page {
                            0 => shortcuts(ui, app),
                            1 => appearance(ui, app),
                            2 => playback(ui, app),
                            3 => storage(ui, app),
                            4 => packs(ui, app),
                            _ => if app.upd.settings_card(ui) { close_for_update(app); },
                        }
                    });
                });
            });
        });
    // Esc closes the window (unless a shortcut is being recorded, where Esc cancels that)
    if app.key_listen.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) { open = false; }
    if !open { app.settings_open = false; app.key_listen = None; }
}

fn save(app: &App) { UserSettings::from_app(app).save(); }

fn heading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(bold(t, 20.0));
    if !sub.is_empty() { ui.label(RichText::new(sub).color(MUTED).size(13.0)); }
    ui.add_space(sp::L);
}

fn shortcuts(ui: &mut Ui, app: &mut App) {
    heading(ui, "Keyboard shortcuts", "Defaults follow DaVinci Resolve. Click a shortcut, then press the new keys. Esc cancels.");
    // capture a key press for the action being edited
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
                // one binding = one action: take it away from whoever had it
                let mut note = String::new();
                if let Some(owner) = app.keymap.owner(&b).filter(|o| *o != action) {
                    if let Some(v) = app.keymap.map.get_mut(owner) { v.retain(|x| *x != b); }
                    note = format!("{} was moved from “{}”.", b.label(), label_of(owner));
                }
                if let Some(v) = app.keymap.map.get_mut(action) { v.clear(); v.push(b); }
                app.settings_msg = note;
                app.key_listen = None;
                save(app);
            }
            ui.ctx().input_mut(|i| i.events.clear());
        }
    }
    ui.horizontal(|ui| {
        if ui.button("Reset all to Resolve defaults").clicked() { app.keymap = Keymap::defaults(); app.key_listen = None; save(app); app.settings_msg = "All shortcuts reset.".into(); }
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
    ui.add_space(6.0);
    let mut cat = "";
    for (id, label, category, _) in ACTIONS {
        if *category != cat {
            cat = category;
            ui.add_space(8.0);
            section_label(ui, category);
        }
        ui.horizontal(|ui| {
            // fixed-width, left-aligned name column
            ui.allocate_ui_with_layout(vec2(240.0, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(240.0);
                ui.add(egui::Label::new(RichText::new(*label).size(13.5)).truncate());
            });
            let listening = app.key_listen == Some(*id);
            let keys = app.keymap.map.get(id).cloned().unwrap_or_default();
            let text = if listening { "Press keys…".to_string() } else if keys.is_empty() { "—".into() } else { keys.iter().map(|b| b.label()).collect::<Vec<_>>().join("  ·  ") };
            let b = egui::Button::new(RichText::new(text).size(13.0).color(if listening { pal().on_accent } else { TEXT }))
                .fill(if listening { accent() } else { bg(3) }).corner_radius(255).min_size(vec2(180.0, 32.0));
            if ui.add(b).on_hover_text("Click, then press the new shortcut").clicked() { app.key_listen = Some(*id); app.settings_msg.clear(); }
            if !keys.is_empty() && ui.small_button(ic::CLOSE).on_hover_text("Remove shortcut").clicked() {
                if let Some(v) = app.keymap.map.get_mut(id) { v.clear(); }
                save(app);
            }
            let def = Keymap::defaults().map.get(id).cloned().unwrap_or_default();
            if keys != def && ui.small_button("Reset").clicked() {
                // give the default back, taking it from any action that grabbed it meanwhile
                for b in &def { if let Some(o) = app.keymap.owner(b) && let Some(v) = app.keymap.map.get_mut(o) { v.retain(|x| x != b); } }
                app.keymap.map.insert(id, def);
                save(app);
            }
        });
    }
}

fn label_of(id: &str) -> &'static str { ACTIONS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("?") }

fn appearance(ui: &mut Ui, app: &mut App) {
    heading(ui, "Appearance", "Window material and colours. Changes apply instantly.");
    section_label(ui, "Window material");
    ui.horizontal(|ui| {
        for b in Backdrop::ALL {
            let enabled = b == Backdrop::Solid || app.translucent_ok;
            if ui.add_enabled(enabled, egui::Button::selectable(app.backdrop == b, b.name())).clicked() { app.backdrop = b; save(app); UserSettings::from_app(app).save_theme(); }
        }
    });
    ui.label(RichText::new("Mica tints the panels with your wallpaper; Acrylic is frosted glass. Solid uses the least power.").color(MUTED).size(12.0));
    if !app.translucent_ok { ui.label(RichText::new("Mica/Acrylic need Windows 11 22H2 or newer.").color(MUTED).size(12.0)); }
    ui.add_space(sp::XL);
    section_label(ui, "Window");
    // suite-wide switch (also in Cosmos Settings); off forgets every app's saved placement
    let mut remember = galaxy_window_state::remember_enabled();
    if ui.checkbox(&mut remember, "Remember window size and position").changed() { let _ = galaxy_window_state::set_remember(remember); }
    ui.label(RichText::new("Cosmos Studio reopens where you left it: size, screen, maximized, panel sizes and timeline zoom.").color(MUTED).size(12.0));
    ui.add_space(sp::XL);
    section_label(ui, "Colours");
    ui.horizontal(|ui| {
        for (i, n) in PALETTE_NAMES.iter().enumerate() {
            let p = &PALETTES[i];
            let (r, resp) = ui.allocate_exact_size(vec2(172.0, 72.0), egui::Sense::click());
            let on = app.palette == i;
            ui.painter().rect_filled(r, R_GROUP as f32, p.bg[2]);
            ui.painter().rect_stroke(r, R_GROUP as f32, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.line }), egui::StrokeKind::Inside);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(16.0, 14.0), vec2(40.0, 16.0)), 8.0, p.accent);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(62.0, 14.0), vec2(40.0, 16.0)), 8.0, p.bg[4]);
            ui.painter().text(r.min + vec2(16.0, 42.0), egui::Align2::LEFT_TOP, *n, egui::FontId::proportional(12.5), TEXT);
            if resp.clicked() && !on {
                app.palette = i;
                set_palette(i);
                apply_visuals(ui.ctx());
                save(app);
                UserSettings::from_app(app).save_theme();
            }
        }
    });
}

fn playback(ui: &mut Ui, app: &mut App) {
    heading(ui, "Playback & preview", "");
    ui.horizontal(|ui| {
        ui.label("Preview quality at startup");
        let mut q = app.quality;
        egui::ComboBox::from_id_salt("defq").selected_text(match q { Quality::Auto => "Auto (half while playing)", Quality::Full => "Full", Quality::Half => "Half", Quality::Quarter => "Quarter" })
            .show_ui(ui, |ui| {
                for (v, n) in [(Quality::Auto, "Auto (half while playing)"), (Quality::Full, "Full"), (Quality::Half, "Half"), (Quality::Quarter, "Quarter")] { ui.selectable_value(&mut q, v, n); }
            });
        if q != app.quality { app.quality = q; app.frame_dirty = true; save(app); }
    });
    ui.add_space(sp::M);
    // these were session-only before; now they're remembered (also set from the viewer's View menu)
    let mut c = ui.checkbox(&mut app.viewer_snap, "Snap in the preview (centre, edges, 100%, 0/90°)").changed();
    c |= ui.checkbox(&mut app.guides[0], "Show centre cross").changed();
    c |= ui.checkbox(&mut app.guides[1], "Show rule-of-thirds grid").changed();
    c |= ui.checkbox(&mut app.guides[2], "Show safe areas").changed();
    if c { save(app); }
    ui.checkbox(&mut app.perf_hud, "Performance overlay in the status bar (fps, render time, RAM)");
    ui.add_space(sp::M);
    section_label(ui, "Timeline");
    let mut on = app.skim_on;
    if ui.checkbox(&mut on, "Hover skimming (P): the viewer shows the frame under the mouse").changed() { app.toggle_skim(); }
    ui.add_enabled_ui(app.skim_on, |ui| {
        if ui.checkbox(&mut app.skim_audio, "Play audio while skimming").changed() { save(app); }
    });
    ui.label(RichText::new("S splits at the mouse while it's over the tracks (else at the playhead). ← → step one frame, Shift+← → one second, ↑ ↓ jump to edit points.").color(MUTED).size(12.0));
}

fn mb(b: u64) -> String { if b >= 1 << 30 { format!("{:.2} GB", b as f64 / (1u64 << 30) as f64) } else { format!("{:.0} MB", b as f64 / (1u64 << 20) as f64) } }

/// Autosave: the switch and the older copies of the open project.
fn copies(ui: &mut Ui, app: &mut App) {
    use crate::autosave::{Copy, when};
    let mut on = app.autosave.on;
    if ui.checkbox(&mut on, "Keep a copy of unsaved changes every minute").on_hover_text("Your project file is only written when you save. The copies are offered after a crash and kept for up to 30 days.").changed() {
        app.autosave.on = on;
        save(app);
    }
    // read from the folder every two seconds while this page is open and drawn
    let id = egui::Id::NULL.with("autosave_copies");
    let now = ui.input(|i| i.time);
    type Lists = (f64, Option<std::path::PathBuf>, Vec<Copy>, Vec<Copy>);
    let seen: Option<Lists> = ui.data(|d| d.get_temp(id));
    let (_, _, own, others) = seen.filter(|s| now - s.0 < 2.0 && s.1 == app.project_path).unwrap_or_else(|| {
        let (a, b) = app.autosave.list(app.project_path.as_deref());
        let v = (now, app.project_path.clone(), a, b);
        ui.data_mut(|d| d.insert_temp(id, v.clone()));
        v
    });
    let mut open = None;
    for (title, list) in [("Older copies of this project", own), ("Projects that were never saved", others)] {
        if list.is_empty() { continue; }
        egui::CollapsingHeader::new(RichText::new(format!("{title} ({})", list.len())).size(13.5)).id_salt(title).show(ui, |ui| {
            for c in &list {
                ui.horizontal(|ui| {
                    if ui.small_button("Open").on_hover_text("Opens the copy. Your project file stays as it is").clicked() { open = Some(c.path.clone()); }
                    ui.label(when(c.time));
                    ui.add(egui::Label::new(RichText::new(&c.name).color(MUTED)).truncate());
                });
            }
        });
    }
    if let Some(path) = open { app.settings_open = false; app.leave(crate::app::Leave::Open { path, same_view: false }); }
}

fn storage(ui: &mut Ui, app: &mut App) {
    heading(ui, "Storage", "Caches live in %LOCALAPPDATA%\\GalaxyStudio\\Video\\cache. Deleting them is safe: they're rebuilt when needed.");
    // measured on demand (cheap directory listing), refreshed every second at most
    let id = egui::Id::NULL.with("cache_usage");
    let now = ui.ctx().input(|i| i.time);
    let (t, usage): (f64, (u64, u64, u64)) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or((-10.0, (0, 0, 0)));
    let usage = if now - t > 1.0 { let u = crate::media::cache_usage(); ui.ctx().data_mut(|d| d.insert_temp(id, (now, u))); u } else { usage };

    let mut auto = app.auto_optimize;
    if ui.checkbox(&mut auto, "Build optimized media automatically (files above 1080p or with few keyframes)").changed() {
        app.auto_optimize = auto;
        crate::media::AUTO_OPTIMIZE.store(auto, std::sync::atomic::Ordering::Relaxed);
        save(app);
    }
    copies(ui, app);
    ui.add_space(10.0);
    egui::Grid::new("cache_grid").num_columns(3).spacing(vec2(16.0, 10.0)).show(ui, |ui| {
        ui.label("Optimized media");
        ui.label(mb(usage.0));
        if ui.button("Delete").on_hover_text("Clips switch back to the original files; jumping in long-GOP clips gets slow again").clicked() {
            let (d, s) = crate::media::clear_cache(&[".proxy.mp4", ".part.mp4"]);
            for m in &mut app.lib.items { if m.proxy.as_ref().is_some_and(|p| !p.exists()) { m.proxy = None; } }
            app.dec_reset = true;
            app.settings_msg = format!("Deleted {d} optimized files{}.", if s > 0 { format!(" ({s} in use were kept)") } else { String::new() });
            ui.ctx().data_mut(|d| d.remove::<(f64, (u64, u64, u64))>(id));
        }
        ui.end_row();
        ui.label("Audio & waveforms");
        ui.label(mb(usage.1));
        if ui.button("Delete").on_hover_text("Files used by the open project are kept").clicked() {
            let (d, s) = crate::media::clear_cache(&[".pcm", ".peaks", ".part"]);
            app.settings_msg = format!("Deleted {d} audio cache files{}.", if s > 0 { format!(" ({s} in use were kept)") } else { String::new() });
            ui.ctx().data_mut(|d| d.remove::<(f64, (u64, u64, u64))>(id));
        }
        ui.end_row();
        ui.label("Other");
        ui.label(mb(usage.2));
        ui.label("");
        ui.end_row();
    });
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.button(format!("{}  Open cache folder", ic::FOLDER)).clicked() {
            let _ = std::fs::create_dir_all(crate::media::cache_dir());
            match sibling("GalaxyFiles") {
                Some(f) => { let _ = std::process::Command::new(f).arg(crate::media::cache_dir()).spawn(); }
                None => { let _ = std::process::Command::new("explorer").arg(crate::media::cache_dir()).spawn(); }
            }
        }
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
}

fn packs(ui: &mut Ui, app: &mut App) {
    heading(ui, "Content packs", "Free, openly licensed add-ons, downloaded on demand and converted for this PC's graphics.");
    crate::packs::ui(ui, app);
}
