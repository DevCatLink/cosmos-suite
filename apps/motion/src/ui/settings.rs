//! Settings window: Appearance, Shortcuts, Preview, About (updates, default app, suite).
//! Four pages (Simplicity rule); the page column is capped so nothing stretches.

use egui::{Color32, RichText, Ui, vec2};

use super::*;
use crate::app::{App, Backdrop};
use crate::keymap::{ACTIONS, Binding, Keymap};

const PAGES: [&str; 4] = ["Appearance", "Shortcuts", "Preview", "About"];
const PAGE_W: f32 = 600.0;

pub fn window(ctx: &egui::Context, app: &mut App) {
    if !app.settings_open { app.key_listen = None; return; }
    let mut open = true;
    egui::Window::new(bold("Settings", 20.0))
        .id(egui::Id::NULL.with("settings_window"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_size(vec2(PAGE_W + 200.0, 560.0))
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(egui::Frame::window(&ctx.global_style()).fill(bg(2)).corner_radius(CARD_R).inner_margin(24))
        .show(ctx, |ui| {
            let h = (ctx.content_rect().height() - 200.0).clamp(320.0, 560.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                // page list
                ui.vertical(|ui| {
                    ui.set_width(168.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (i, p) in PAGES.iter().enumerate() {
                        let on = app.settings_page as usize == i;
                        let b = egui::Button::new(RichText::new(*p).size(14.5).color(if on { accent_text() } else { TEXT }))
                            .fill(if on { accent_bg() } else { Color32::TRANSPARENT }).corner_radius(255).min_size(vec2(168.0, 44.0));
                        if ui.add(b).clicked() { app.settings_page = i as u8; app.key_listen = None; app.settings_msg.clear(); }
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(PAGE_W);
                    egui::ScrollArea::vertical().auto_shrink([false, false]).max_height(h).show(ui, |ui| {
                        ui.set_width(PAGE_W - 12.0);
                        match app.settings_page {
                            0 => appearance(ui, app),
                            1 => shortcuts(ui, app),
                            2 => preview(ui, app),
                            _ => about(ui, app),
                        }
                    });
                });
            });
        });
    if !open { app.settings_open = false; app.key_listen = None; }
}

fn save(app: &App) { app.save_settings(); }

fn heading(ui: &mut Ui, t: &str, sub: &str) {
    ui.label(bold(t, 22.0));
    if !sub.is_empty() { ui.label(RichText::new(sub).color(MUTED).size(13.0)); }
    ui.add_space(12.0);
}

/// Sub-section label (One UI: 13/600 secondary).
fn section(ui: &mut Ui, t: &str) {
    ui.add_space(8.0);
    ui.label(bold(t, 13.0).color(MUTED));
}

fn shortcuts(ui: &mut Ui, app: &mut App) {
    heading(ui, "Keyboard shortcuts", "Defaults follow After Effects. Click a shortcut, then press the new keys. Esc cancels.");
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
        if ui.button("Reset all to After Effects defaults").clicked() { app.keymap = Keymap::defaults(); app.key_listen = None; save(app); app.settings_msg = "All shortcuts reset.".into(); }
        if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    });
    ui.add_space(4.0);
    let defaults = Keymap::defaults();
    let mut cat = "";
    for (id, label, category, _) in ACTIONS {
        if *category != cat {
            cat = category;
            section(ui, category);
        }
        ui.horizontal(|ui| {
            // fixed-width, left-aligned name column
            ui.allocate_ui_with_layout(vec2(280.0, 32.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(280.0);
                ui.add(egui::Label::new(RichText::new(*label).size(14.0)).truncate());
            });
            let listening = app.key_listen == Some(*id);
            let keys = app.keymap.map.get(id).cloned().unwrap_or_default();
            let text = if listening { "Press keys…".to_string() } else if keys.is_empty() { "—".into() } else { keys.iter().map(|b| b.label()).collect::<Vec<_>>().join("  ·  ") };
            let b = egui::Button::new(RichText::new(text).size(13.0).color(if listening { pal().on_accent } else { TEXT }))
                .fill(if listening { accent() } else { bg(3) }).corner_radius(255).min_size(vec2(180.0, 32.0));
            if ui.add(b).on_hover_text("Click, then press the new shortcut").clicked() { app.key_listen = Some(*id); app.settings_msg.clear(); }
            if !keys.is_empty() && icon(ui, ic::CLOSE, "Remove shortcut").clicked() {
                if let Some(v) = app.keymap.map.get_mut(id) { v.clear(); }
                save(app);
            }
            let def = defaults.map.get(id).cloned().unwrap_or_default();
            if keys != def && cmd(ui, RichText::new("Reset").size(12.5)).clicked() {
                // give the default back, taking it from any action that grabbed it meanwhile
                for b in &def { if let Some(o) = app.keymap.owner(b) { if let Some(v) = app.keymap.map.get_mut(o) { v.retain(|x| x != b); } } }
                app.keymap.map.insert(id, def);
                save(app);
            }
        });
    }
}

fn label_of(id: &str) -> &'static str { ACTIONS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("?") }

fn appearance(ui: &mut Ui, app: &mut App) {
    heading(ui, "Appearance", "All Cosmos Suite apps share this choice.");
    section(ui, "Window material");
    ui.horizontal(|ui| {
        for b in Backdrop::ALL {
            let enabled = b == Backdrop::Solid || app.translucent_ok;
            let on = app.backdrop == b;
            if ui.add_enabled(enabled, egui::Button::new(RichText::new(b.name()).color(if on { accent_text() } else { TEXT })).fill(if on { accent_bg() } else { bg(3) }).corner_radius(255).min_size(vec2(96.0, 36.0))).clicked() { app.backdrop = b; save(app); }
        }
    });
    ui.label(RichText::new("Mica tints the panels with your wallpaper; Acrylic is frosted glass. Solid uses the least power.").color(MUTED).size(12.0));
    if !app.translucent_ok { ui.label(RichText::new("Mica/Acrylic need Windows 11 22H2 or newer.").color(MUTED).size(12.0)); }
    ui.add_space(8.0);
    section(ui, "Colours");
    ui.horizontal_wrapped(|ui| {
        for (i, n) in PALETTE_NAMES.iter().enumerate() {
            let p = &PALETTES[i];
            let (r, resp) = ui.allocate_exact_size(vec2(184.0, 72.0), egui::Sense::click());
            let on = app.palette == i;
            ui.painter().rect_filled(r, GROUP_R, p.bg[3]);
            ui.painter().rect_stroke(r, GROUP_R, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.line }), egui::StrokeKind::Inside);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(44.0, 18.0)), 9.0, p.accent);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(62.0, 12.0), vec2(44.0, 18.0)), 9.0, p.bg[4]);
            ui.painter().text(r.min + vec2(12.0, 42.0), egui::Align2::LEFT_TOP, *n, egui::FontId::proportional(12.5), TEXT);
            if resp.clicked() && !on {
                app.palette = i;
                set_palette(i);
                apply_visuals(ui.ctx());
                save(app);
            }
        }
    });
}

fn preview(ui: &mut Ui, app: &mut App) {
    heading(ui, "Preview", "RAM preview keeps rendered frames in memory so complex compositions play in real time.");
    section(ui, "RAM preview memory");
    ui.horizontal(|ui| {
        let mut mb = app.cache_mb;
        if ui.add(egui::Slider::new(&mut mb, 128..=3072).step_by(64.0).clamping(egui::SliderClamping::Edits).suffix(" MB")).changed() { app.cache_mb = mb; save(app); }
    });
    ui.label(RichText::new("1080p needs about 8 MB per frame (half resolution: 2 MB). A laptop shares its memory between processor and graphics.").color(MUTED).size(12.5));
    ui.add_space(8.0);
    section(ui, "Safety copies");
    if ui.checkbox(&mut app.autosave, "Keep copies of unsaved work").changed() { save(app); app.saves += 1; }
    ui.label(RichText::new("Once a minute while there are unsaved changes, apart from your own file. After a crash you can restore the last one; older ones are under More → Safety copies.").color(MUTED).size(12.5));
    ui.add_space(8.0);
    section(ui, "Viewer");
    if ui.checkbox(&mut app.view.show_paths, "Show motion paths in the viewer").changed() { save(app); }
    ui.checkbox(&mut app.perf_hud, "Performance overlay in the status bar (fps, render time, RAM)");
    ui.add_space(8.0);
    ui.label(RichText::new("On battery saver (or below 20 % on battery) the viewer drops to half resolution and RAM preview to 256 MB automatically.").color(MUTED).size(12.5));
}

fn about(ui: &mut Ui, app: &mut App) {
    heading(ui, "Cosmos Motion", &format!("Version {} · part of Cosmos Suite", env!("CARGO_PKG_VERSION")));
    if app.upd.settings_card(ui) { app.request_quit(); }
    ui.add_space(16.0);

    section(ui, "Default app");
    ui.label(RichText::new("Open .galaxymotion projects with Cosmos Motion when you double-click them.").size(13.5));
    if primary(ui, "Set as default app").on_hover_text("Windows asks you to confirm; nothing changes for other users and no admin rights are needed").clicked() {
        app.settings_msg = match crate::assoc::register_default() {
            Ok(()) => "Registered. Windows Settings opened: choose Cosmos Motion for .galaxymotion there.".into(),
            Err(e) => format!("Couldn't register: {e}"),
        };
    }
    if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    ui.add_space(16.0);

    section(ui, "Works with");
    use crate::assoc::*;
    ui.horizontal_wrapped(|ui| {
        for (stem, label) in [(VIDEO, "Cosmos Studio"), (GALLERY, "Cosmos Gallery"), (PHOTO, "Cosmos Photo"), (FILES, "Cosmos Files"), (SHARE, "Cosmos Share"), (MAIL, "Cosmos Mail")] {
            let found = has(stem);
            chip(ui, label, found).on_hover_text(if found { "Installed: its actions are shown" } else { "Not installed: its actions are hidden" });
        }
    });
    ui.add_space(16.0);
    section(ui, "About");
    ui.label(RichText::new(format!("{} · {} video decode", app.gpu_name, if app.hw_decode { "hardware" } else { "software" })).color(MUTED).size(12.5));
    ui.label(RichText::new("GL Transitions © their authors (MIT, gl-transitions.com). UI: egui (MIT/Apache-2.0).").color(MUTED).size(12.5));
}
