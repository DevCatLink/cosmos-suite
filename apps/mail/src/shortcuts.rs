//! Keyboard shortcuts → app actions (also used by buttons, swipes and context menus).

use crate::app::App;
use crate::ui::compose::{self, Compose};

pub fn handle(ctx: &egui::Context, app: &mut App) {
    if app.key_listen.is_some() || app.confirm.is_some() || app.move_ids.is_some() { return; }
    // an open menu gets the keys first (Escape closes the menu, not the message behind it)
    if app.tray_menu || egui::Popup::is_any_open(ctx) { return; }
    for action in app.keymap.triggered(ctx, ctx.egui_wants_keyboard_input()) {
        // the settings cover the mails: nothing may happen to them unseen
        if app.settings.is_some() && !matches!(action, "close" | "settings" | "sync" | "perf_hud") { continue; }
        run(action, app);
    }
}

fn step(app: &mut App, d: i32) {
    if app.rows.is_empty() { return; }
    let cur = app.cursor.as_ref().and_then(|k| app.rows.iter().position(|r| &r.key == k));
    let i = match cur { Some(i) => (i as i32 + d).clamp(0, app.rows.len() as i32 - 1) as usize, None => 0 };
    let key = app.rows[i].key.clone();
    if app.open.is_some() && !app.narrow { app.open_row(&key); } else { app.cursor = Some(key); }
}

pub fn run(action: &str, app: &mut App) {
    let has_target = !app.selected.is_empty() || app.open.is_some();
    match action {
        "new" => crate::ui::list::nav_open_new(app),
        "reply" | "reply_all" if app.open.is_some() => {
            let last = app.open.as_ref().map(|o| o.msgs.len() - 1).unwrap_or(0);
            let c = Compose::reply(app, last, action == "reply_all");
            app.new_compose(c);
        }
        "forward" if app.open.is_some() => {
            let last = app.open.as_ref().map(|o| o.msgs.len() - 1).unwrap_or(0);
            Compose::start_forward(app, last);
        }
        "send" if app.compose.is_some() => compose::request_send(),
        "save_draft" if app.compose.is_some() => {
            let ok = app.compose.as_mut().is_some_and(|c| c.save_local(&app.db));
            app.toast(if ok { "Draft saved" } else { "Couldn't save the draft: is the disk full?" });
        }
        "delete" if has_target && app.compose.is_none() => app.delete(),
        "archive" if has_target && app.compose.is_none() => app.archive(),
        "spam" if has_target => app.spam(),
        "toggle_read" if has_target => app.toggle_read(),
        "flag" if has_target => app.toggle_flag(),
        "move" if has_target => app.move_ids = Some(app.targets()),
        "search" => { app.focus_search = true; if app.narrow && app.compose.is_none() { app.open = None; } }
        "next" => step(app, 1),
        "prev" => step(app, -1),
        "open" => { if let Some(k) = app.cursor.clone() { if app.open.as_ref().is_none_or(|o| o.key != k) { app.open_row(&k); } } }
        "close" => {
            if app.settings.is_some() { app.settings = None; }
            else if app.drawer { app.drawer = false; }
            else if !app.selected.is_empty() { app.selected.clear(); }
            else if app.open.is_some() { app.open = None; }
            else if app.search_on { app.search.clear(); app.search_changed(); }
        }
        "select_all" => app.selected = app.rows.iter().map(|r| r.key.clone()).collect(),
        "sync" => app.sync_now(),
        "settings" => app.settings = if app.settings.is_some() { None } else { Some(Default::default()) },
        "perf_hud" => app.perf_hud = !app.perf_hud,
        _ => {}
    }
}
