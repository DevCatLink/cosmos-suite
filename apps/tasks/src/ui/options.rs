//! Options: Task Manager replacement (opt-in), the open shortcut, look, always on top, admin.

use egui::{RichText, Ui};

use crate::app::{Act, App, Confirm};
use crate::sys::{hotkey, ifeo, shell};
use super::*;

fn row(ui: &mut Ui, title: &str, sub: &str, trailing: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(52.0);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 300.0).max(220.0));
            ui.label(RichText::new(title).size(15.0));
            if !sub.is_empty() { ui.add(egui::Label::new(muted(sub)).wrap()); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), trailing);
    });
}

pub fn page(ui: &mut Ui, app: &mut App) {
    page_head(ui, "Settings", |_| {});
    egui::ScrollArea::vertical().id_salt("options").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(900.0));
        header(ui, "Task Manager");
        card(ui, card_fill(app), |ui| {
            let on = app.ifeo_active;
            row(ui, "Replace Windows Task Manager",
                "Ctrl+Shift+Esc and Ctrl+Alt+Del → Task Manager open Cosmos Tasks. Uses the same Windows switch as Process Explorer; turn it off any time.",
                |ui| {
                    if switch(ui, on, true) {
                        let mut body = if on { vec!["Ctrl+Shift+Esc opens Windows Task Manager again.".to_string()] } else {
                            vec!["Windows will start Cosmos Tasks whenever something asks for Task Manager.".to_string(),
                                 "Safe: if Cosmos Tasks fails to start twice in a row it hands over to Windows Task Manager; Cosmos Settings removes the switch if Cosmos Tasks is deleted; and \"GalaxyTasks.exe --restore-taskmgr\" turns it off.".to_string()]
                        };
                        if let Some(o) = &app.ifeo_other { body.push(format!("Another tool is set now ({o}); it's remembered and put back when you turn this off.")); }
                        app.confirm = Some(Confirm { title: if on { "Give Task Manager back to Windows?".into() } else { "Replace Windows Task Manager?".into() },
                            body, button: if on { "Turn off".into() } else { "Replace".into() }, danger: false, admin: true, act: Act::Ifeo(!on) });
                    }
                });
            if let Some(o) = &app.ifeo_other { ui.label(muted(format!("Currently replaced by another tool: {o}"))); }
            let r = ui.available_rect_before_wrap(); ui.painter().hline(r.x_range(), r.top(), egui::Stroke::new(1.0, line())); ui.add_space(4.0);
            row(ui, "Open Windows Task Manager", if on { "Starts the real one past the replacement (asks for admin unless Cosmos Tasks already runs as admin)." } else { "" }, |ui| {
                if pill(ui, "Open", false).clicked() { app.windows_taskmgr(); }
            });
        });

        header(ui, "Open Cosmos Tasks");
        card(ui, card_fill(app), |ui| {
            let label = app.settings.hotkey_label();
            row(ui, &format!("Shortcut key: {label}"),
                "Ctrl+Shift+Esc only works with the replacement above. This key works through a Start menu shortcut (Cosmos Suite folder), so nothing runs in the background. Also in Cosmos Taskbar (right-click) and Cosmos Settings → Apps.",
                |ui| {
                    if switch(ui, app.settings.hotkey, true) { app.settings.hotkey = !app.settings.hotkey; app.apply_hotkey(false); }
                    if app.settings.hotkey {
                        let mut changed = false;
                        egui::ComboBox::from_id_salt("hkkey").width(56.0).selected_text(app.settings.hotkey_key.to_string()).show_ui(ui, |ui| {
                            for c in hotkey::KEYS.chars() { if ui.selectable_label(app.settings.hotkey_key == c, c.to_string()).clicked() { app.settings.hotkey_key = c; changed = true; } }
                        });
                        egui::ComboBox::from_id_salt("hkmods").selected_text(hotkey::MODS[app.settings.hotkey_mods.min(2)].0).show_ui(ui, |ui| {
                            for (i, (n, _)) in hotkey::MODS.iter().enumerate() { if ui.selectable_label(app.settings.hotkey_mods == i, *n).clicked() { app.settings.hotkey_mods = i; changed = true; } }
                        });
                        if changed { app.apply_hotkey(false); }
                    }
                });
            if app.settings.hotkey && !hotkey::shortcut_path().exists() {
                ui.horizontal(|ui| { ui.label(muted("The Start menu shortcut isn't there yet.")); if pill(ui, "Create it", false).clicked() { app.apply_hotkey(false); } });
            }
        });

        header(ui, "Window");
        card(ui, card_fill(app), |ui| {
            row(ui, "Look", "Background of every Cosmos app (shared with the whole suite).", |ui| {
                if let Some(i) = segmented(ui, &BACKDROPS, app.backdrop) { app.set_backdrop(i); }
            });
            row(ui, "Always on top", "Keep Cosmos Tasks above other windows.", |ui| {
                if switch(ui, app.settings.always_on_top, true) { app.settings.always_on_top = !app.settings.always_on_top; app.settings.save(); set_topmost(app.hwnd, app.settings.always_on_top); }
            });
            if !app.elevated {
                row(ui, "Run as administrator", "Needed to end or change processes of other users and services. Windows asks once; this window reopens elevated.", |ui| {
                    if shield(ui, "Restart as admin", true).clicked() { app.run_as_admin(); }
                });
            }
        });

        if app.upd.settings_card(ui) { app.quit = true; }
        ui.add_space(16.0);

        header(ui, "About");
        card(ui, card_fill(app), |ui| {
            ui.label(bold("Cosmos Tasks", 16.0));
            ui.label(muted(format!("Version {}  ·  part of Cosmos Suite  ·  data in {}", env!("CARGO_PKG_VERSION"), shell::data_dir().display())));
            ui.label(muted(format!("Task Manager switch: HKLM\\{}\\Debugger", ifeo::KEY)));
            if app.debugger_mode { ui.label(muted("Started by Windows in place of Task Manager.")); }
        });
    });
}

pub fn set_topmost(hwnd: isize, on: bool) {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let _ = SetWindowPos(windows::Win32::Foundation::HWND(hwnd as _), Some(if on { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}
