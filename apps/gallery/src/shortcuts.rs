//! Keyboard shortcuts: maps keymap actions to app actions, depending on what is on screen.

use crate::app::{App, Source};
use galaxy_picker::index::Kind;
use crate::scan;

pub fn handle(ctx: &egui::Context, app: &mut App) {
    if app.key_listen.is_some() || app.picker.is_some() || app.confirm_delete.is_some() || app.ask.is_some() || app.develop.dialog.is_some() { return; }
    let typing = ctx.egui_wants_keyboard_input();
    // while typing in a text box only global shortcuts apply
    for action in app.keymap.triggered(ctx, |a| !typing || matches!(a, "settings" | "open" | "perf_hud")) { run(action, app); }
}

fn video_open(app: &App) -> bool {
    app.viewer.as_ref().is_some_and(|v| app.items[v.current() as usize].e.kind == Kind::Video)
}

pub fn run(action: &str, app: &mut App) {
    let video = video_open(app);
    let in_viewer = app.viewer.is_some();
    match action {
        "settings" => app.settings_open = !app.settings_open,
        "perf_hud" => app.perf_hud = !app.perf_hud,
        "open" => app.picker = Some(galaxy_picker::Picker::open(galaxy_picker::Filter::All, true).styled(crate::ui::picker_look())),
        "fullscreen" => app.fullscreen = !app.fullscreen,
        "rescan" => { let _ = app.scanner.tx.send(scan::Cmd::Rescan { roots: None, urgent: true }); app.toast("Looking for new photos and videos…"); }
        "search" if !in_viewer => app.focus_search = true,
        "select_all" if !in_viewer => app.selected = app.view.ids.clone(),
        "close" => {
            if app.fullscreen && in_viewer {
                app.fullscreen = false;
                if let Some(v) = &mut app.viewer { v.slideshow = None; }
            }
            else if in_viewer { app.close_viewer(); }
            else if !app.selected.is_empty() { app.selected.clear(); }
            else if !app.search.is_empty() { app.search.clear(); app.view_dirty = true; }
            else if matches!(app.source, Source::Hidden | Source::Ai(_) | Source::Copies) { app.set_source(Source::All); }
        }
        "zoom_in" | "zoom_out" if !in_viewer => {
            let f = if action == "zoom_in" { 1.2 } else { 1.0 / 1.2 };
            app.settings.tile = (app.settings.tile * f).clamp(90.0, 280.0);
            app.save_settings();
        }
        "favourite" | "edit" | "develop" | "show_in_folder" | "copy" | "share" | "delete" => {
            let ids = app.targets();
            if ids.is_empty() { return; }
            match action {
                "favourite" => app.toggle_fav(&ids),
                "edit" => app.edit(&ids),
                "develop" => app.develop(&ids),
                "show_in_folder" => app.show_in_folder(&ids),
                "copy" => app.copy(&ids),
                "share" => app.share(&ids),
                _ => app.ask_delete(ids),
            }
        }
        _ if !in_viewer => {}
        // ---- viewer
        "prev_item" => app.step(-1),
        "next_item" => app.step(1),
        "prev" | "next" if !video => app.step(if action == "prev" { -1 } else { 1 }),
        "info" => if let Some(v) = &mut app.viewer { v.info = !v.info },
        "slideshow" if !video => if let Some(v) = &mut app.viewer {
            // paused: go on; running: stop; else start
            v.slideshow = if v.slideshow.is_some() && !v.slide_hold { None } else { Some(std::time::Instant::now()) };
            v.slide_hold = false;
            if v.slideshow.is_some() { app.fullscreen = true; }
        },
        "play_pause" if app.viewer.as_ref().is_some_and(|v| v.slideshow.is_some()) => {
            let hold = app.viewer.as_ref().is_some_and(|v| !v.slide_hold);
            app.hold_slideshow(hold);
        }
        "rotate" => app.rotate(1),
        "rotate_left" => app.rotate(-1),
        "zoom_fit" => if let Some(v) = &mut app.viewer { v.zoom = None; v.pan = egui::Vec2::ZERO },
        "zoom_100" => if let Some(v) = &mut app.viewer { v.zoom = Some(1.0); v.pan = egui::Vec2::ZERO },
        "zoom_in" | "zoom_out" => if let Some(v) = &mut app.viewer {
            let cur = v.zoom.unwrap_or(crate::ui::viewer::FIT_HINT.with(|f| f.get()));
            let f = if action == "zoom_in" { 1.25 } else { 0.8 };
            v.zoom = Some((cur * f).clamp(0.02, 16.0));
        },
        _ if !video => {}
        // ---- video
        _ => {
            let speed = app.viewer.as_ref().map(|v| v.speed).unwrap_or(1.0);
            let Some(p) = &mut app.player else { return };
            match action {
                "play_pause" => p.toggle(),
                "prev" => { let t = p.time(); p.seek(t - 5.0, false) }
                "next" => { let t = p.time(); p.seek(t + 5.0, false) }
                "back_10" => { let t = p.time(); p.seek(t - 10.0, false) }
                "fwd_10" => { let t = p.time(); p.seek(t + 10.0, false) }
                "frame_back" => p.step(false),
                "frame_fwd" => p.step(true),
                "vol_up" | "vol_down" => {
                    let d = if action == "vol_up" { 0.05 } else { -0.05 };
                    app.settings.volume = (app.settings.volume + d).clamp(0.0, 1.0);
                    app.settings.muted = false;
                    p.set_volume(app.settings.volume);
                    p.set_muted(false);
                }
                "mute" => { app.settings.muted = !app.settings.muted; p.set_muted(app.settings.muted); }
                "loop" => { app.settings.loop_video = !app.settings.loop_video; p.set_loop(app.settings.loop_video); }
                "slower" | "faster" => {
                    const SPEEDS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
                    let i = SPEEDS.iter().position(|s| (*s - speed).abs() < 0.01).unwrap_or(2) as i32;
                    let n = (i + if action == "faster" { 1 } else { -1 }).clamp(0, 6) as usize;
                    p.set_rate(SPEEDS[n] as f64);
                    if let Some(v) = &mut app.viewer { v.speed = SPEEDS[n]; }
                }
                _ => {}
            }
        }
    }
}
