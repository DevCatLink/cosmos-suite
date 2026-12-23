//! Keyboard shortcuts (rebindable, see keymap.rs) and the actions behind toolbar buttons.

use crate::app::{App, ExportRequest, Tool};
use crate::render::Engine;

pub fn handle(ctx: &egui::Context, app: &mut App, engine: &mut Engine) {
    if ctx.egui_wants_keyboard_input() || app.key_listen.is_some() { return; }
    for action in app.keymap.triggered(ctx) {
        // in the middle of a stroke or slider drag, undo would take away what is being drawn on
        if app.interacting && matches!(action, "undo" | "redo") { continue; }
        run(action, app, engine);
    }
}

/// Actions that need to know where the photo is on screen.
pub fn run(action: &str, app: &mut App, engine: &mut Engine) {
    let geo = super::view_geo(app, engine);
    match (action, geo) {
        ("actual", Some(g)) => super::canvas::actual_size(app, &g),
        ("zoom_in", Some(g)) | ("zoom_out", Some(g)) => {
            let c = g.canvas.center();
            let p = egui::pos2(c.x / app.ppp, c.y / app.ppp);
            super::canvas::zoom_step(app, &g, p, if action == "zoom_in" { 1.25 } else { 0.8 });
        }
        _ => run_simple(action, app),
    }
}

pub fn run_simple(action: &str, app: &mut App) {
    if let Some(t) = Tool::ALL.iter().find(|t| t.action() == action) {
        app.tool = *t;
        if *t != Tool::Clone && *t != Tool::Heal { app.picking_source = false; }
        return;
    }
    match action {
        "brush_smaller" => { app.brush.size = (app.brush.size / 1.2).max(4.0); }
        "brush_bigger" => { app.brush.size = (app.brush.size * 1.2).min(600.0); }
        "undo" => app.undo(),
        "redo" => app.redo(),
        "deselect" => app.selection = None,
        "invert_selection" => if let Some(s) = &mut app.selection { s.invert = !s.invert; },
        "delete" => app.clear_selection_area(),
        "copy_settings" => if app.path.is_some() { app.copied = Some(app.doc.develop.clone()); app.status = "Develop settings copied. Open another photo and paste (Ctrl+Shift+V).".into(); },
        "paste_settings" => app.paste_settings(),
        "reset_develop" => app.reset_develop(),
        "new_adjustment" => if app.path.is_some() { app.add_adjustment(false); },
        "new_pixel" => if app.path.is_some() { app.add_pixel_layer(); },
        "fit" => app.view.fit = true,
        "before_after" => app.before_after = !app.before_after,
        "clip_warn" => { app.clip_warn = !app.clip_warn; app.save_settings(); }
        "prev_photo" => app.step_photo(-1),
        "next_photo" => app.step_photo(1),
        "perf_hud" => app.perf_hud = !app.perf_hud,
        "settings" => app.settings_open = !app.settings_open,
        "open" => app.picker = Some((crate::picker::Picker::open(crate::picker::Filter::Photos, true), crate::app::PickFor::Open)),
        "save" => { app.flush_save_now(); }
        "export" => if app.path.is_some() { app.export.open = true; },
        "place_image" => app.picker = Some((crate::picker::Picker::open(crate::picker::Filter::Photos, false), crate::app::PickFor::Place)),
        "export_now" => if app.path.is_some() { app.export_request = Some(ExportRequest::Current(app.export.settings.clone())); },
        _ => {}
    }
}
