//! Settings window: Appearance, Writing, Shortcuts, About (updates, default app).

use cosmos_notes_core::{Paper, Template};
use egui::{Color32, RichText, Ui, vec2};

use super::*;
use crate::app::{App, Backdrop};

const PAGES: [&str; 4] = ["Appearance", "Writing", "Shortcuts", "About"];
/// Width of the page column (One UI forms: ~640–720 px).
const PAGE_W: f32 = 600.0;

pub fn window(ctx: &egui::Context, app: &mut App) {
    if !app.settings_open { return; }
    let mut open = !(app.ask.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)));
    ctx.global_style_mut(|s| s.visuals.widgets.open.weak_bg_fill = bg(2));
    egui::Window::new(bold("Settings", 20.0))
        .id(egui::Id::unique("settings_window"))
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
                ui.vertical(|ui| {
                    ui.set_width(168.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (i, p) in PAGES.iter().enumerate() {
                        let on = app.settings_page as usize == i;
                        let b = egui::Button::new(RichText::new(*p).size(14.5).color(if on { accent_text() } else { TEXT }))
                            .fill(if on { pal().accent_bg } else { Color32::TRANSPARENT }).stroke(egui::Stroke::NONE).corner_radius(255).min_size(vec2(168.0, 44.0));
                        if ui.add(b).clicked() { app.settings_page = i as u8; app.settings_msg.clear(); }
                    }
                });
                ui.vertical(|ui| {
                    ui.set_width(PAGE_W);
                    egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).max_height(h).show(ui, |ui| {
                        ui.set_width(PAGE_W - 12.0);
                        match app.settings_page {
                            0 => appearance(ui, app),
                            1 => writing(ui, app),
                            2 => shortcuts(ui),
                            _ => about(ui, app),
                        }
                    });
                });
            });
        });
    if !open { app.settings_open = false; }
}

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

fn writing(ui: &mut Ui, app: &mut App) {
    heading(ui, "Writing", "");
    let was = serde_json::to_string(&app.set).ok();
    section(ui, "New notes");
    ui.horizontal(|ui| for p in Paper::ALL { if chip(ui, p.name(), app.set.paper == p).clicked() { app.set.paper = p; } });
    ui.horizontal(|ui| for t in [Template::Lines, Template::Grid, Template::Dots] { let on = app.set.template == t || (t == Template::Lines && app.set.template == Template::Blank); if chip(ui, t.name(), on).clicked() { app.set.template = t; } });
    section(ui, "Pen and finger");
    switch(ui, &mut app.set.finger, "One finger draws, two fingers move the page");
    switch(ui, &mut app.set.shapes, "Holding still at the end of a line makes a clean shape");
    switch(ui, &mut app.set.whole, "The eraser takes away whole lines");
    ui.label(RichText::new("A pen always draws. Its eraser end erases, its button selects.").color(MUTED).size(12.5));
    section(ui, "Text");
    switch(ui, &mut app.set.spelling, "Mark spelling and grammar mistakes in the text (German and English)");
    switch(ui, &mut app.set.tile, "Show the tile with all mistakes next to the page");
    if serde_json::to_string(&app.set).ok() != was { app.set.save(); }
}

const KEYS: &[(&str, &[(&str, &str)])] = &[
    ("Files", &[("New handwritten note", "Ctrl+N"), ("New text document", "Ctrl+Shift+N"), ("Open", "Ctrl+O"), ("Save (Word, Markdown and text files)", "Ctrl+S"), ("Save as Word document", "Ctrl+Shift+S"), ("Print", "Ctrl+P"), ("Close", "Ctrl+W"), ("Next document", "Ctrl+Tab")]),
    ("Text", &[("Bold, italic, underline", "Ctrl+B, I, U"), ("Strikethrough", "Ctrl+Shift+X"), ("Heading 1 to 3, normal", "Ctrl+Alt+1 to 3, 0"), ("Left, centred, right, justified", "Ctrl+L, E, R, J"), ("Bullets, numbers, checklist", "Ctrl+Shift+L, 7, 9"), ("Larger, smaller", "Ctrl+Shift+. and ,"), ("Remove formatting", "Ctrl+Space"), ("Link", "Ctrl+K"), ("New page", "Ctrl+Enter"), ("New line in the same paragraph", "Shift+Enter"), ("Paste without formatting", "Ctrl+Shift+V")]),
    ("At the start of a line", &[("Heading", "# and a space, ## for smaller ones"), ("Bullets, numbers", "- or 1. and a space"), ("Checklist", "[] and a space"), ("Quote", "> and a space")]),
    ("Page", &[("Find and replace", "Ctrl+F"), ("Next, previous hit", "F3, Shift+F3"), ("Next spelling or grammar mistake", "F7"), ("Zoom", "Ctrl+wheel, Ctrl+plus, minus"), ("Fit to the window", "Ctrl+0"), ("Undo, redo", "Ctrl+Z, Ctrl+Y"), ("Straight line with a pen", "Shift")]),
];

fn shortcuts(ui: &mut Ui) {
    heading(ui, "Shortcuts", "The same as in Word where Word has one.");
    for (t, list) in KEYS {
        section(ui, t);
        for (n, k) in *list { ui.horizontal(|ui| { ui.label(RichText::new(*n).size(14.0)); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(*k).color(MUTED).size(13.0))); }); }
    }
}

fn appearance(ui: &mut Ui, app: &mut App) {
    heading(ui, "Appearance", "All Cosmos Suite apps share this choice.");
    section(ui, "Window material");
    ui.horizontal(|ui| {
        for b in Backdrop::ALL {
            let enabled = b == Backdrop::Solid || app.translucent_ok;
            if ui.add_enabled(enabled, egui::Button::new(RichText::new(b.name()).color(if app.set.backdrop == b { accent_text() } else { TEXT })).fill(if app.set.backdrop == b { pal().accent_bg } else { bg(3) }).corner_radius(255).min_size(vec2(96.0, 36.0))).clicked() {
                app.set.backdrop = b;
                app.set.save();
                crate::app::write_suite_theme(&app.set);
            }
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
            let on = app.set.palette == i;
            ui.painter().rect_filled(r, GROUP_R, p.bg[3]);
            ui.painter().rect_stroke(r, GROUP_R, egui::Stroke::new(if on { 2.0 } else { 1.0 }, if on { p.accent } else { p.line }), egui::StrokeKind::Inside);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(12.0, 12.0), vec2(44.0, 18.0)), 9.0, p.accent);
            ui.painter().rect_filled(egui::Rect::from_min_size(r.min + vec2(62.0, 12.0), vec2(44.0, 18.0)), 9.0, p.bg[4]);
            ui.painter().text(r.min + vec2(12.0, 42.0), egui::Align2::LEFT_TOP, *n, egui::FontId::proportional(12.5), TEXT);
            if resp.clicked() && !on {
                app.set.palette = i;
                set_palette(i);
                apply_visuals(ui.ctx());
                app.set.save();
                crate::app::write_suite_theme(&app.set);
            }
        }
    });
}

fn about(ui: &mut Ui, app: &mut App) {
    heading(ui, "Cosmos Notes", &format!("Version {} · part of Cosmos Suite", env!("CARGO_PKG_VERSION")));
    if app.upd.settings_card(ui) { app.request_quit(); }
    ui.add_space(16.0);

    section(ui, "Default app");
    let exts: Vec<&str> = crate::system::ASSOC.iter().map(|a| a.0).collect();
    ui.label(RichText::new(format!("Open {} with Cosmos Notes when you double-click them.", exts.join(" "))).size(13.5));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if accent_button(ui, "Set as default app", true).on_hover_text("Only your user account is changed (no administrator rights needed)").clicked() {
            app.settings_msg = match crate::system::register_default_app() {
                Ok(_) => "Registered. Windows Settings opened: pick Cosmos Notes for each file type there.".into(),
                Err(e) => format!("Couldn't register: {e}"),
            };
        }
        if crate::system::is_registered() && command(ui, "Remove").on_hover_text("Unregister Cosmos Notes for these file types").clicked() {
            crate::system::unregister_default_app();
            app.settings_msg = "Cosmos Notes is no longer registered for these file types.".into();
        }
    });
    if !app.settings_msg.is_empty() { ui.label(RichText::new(&app.settings_msg).color(accent_text()).size(12.5)); }
    ui.add_space(16.0);

    section(ui, "About");
    ui.label(RichText::new(format!("Notes are files in {}. Undo works until a note is closed.", app.lib.root.display())).size(13.0));
    ui.label(RichText::new(format!("Native {} · {}", if cfg!(target_arch = "x86_64") { "x64" } else { "ARM64" }, app.gpu_name)).color(MUTED).size(12.5));
    ui.label(RichText::new("PDF: krilla and hayro. Window: egui. Text: DirectWrite. Spelling and grammar: Cosmos Write, or Windows' dictionaries without it. All of it runs on this PC; nothing is sent anywhere.").color(MUTED).size(12.5));
}
