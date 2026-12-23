//! Notifications: the main switch and each app's banners (HKCU Notifications\Settings, the keys
//! Windows Settings uses), Do not disturb / Focus (links: no documented API), and Cosmos Taskbar's
//! notification panel options.

use egui::Ui;

use super::*;
use crate::actions::Plan;
use crate::reg::Val;
use crate::sys::notif;

const PAGE: &str = "Notifications";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Notifications", |ui, app| {
        let on = notif::all_enabled();
        // Cosmos Taskbar needs Windows' switch on while it shows the notifications itself: it turns
        // it on and puts the old value back when it quits, so changing it here would break its list
        let taskbar = app.taskbar_running && matches!(app.cfgs.get("Taskbar"), Some(Some(_))) && crate::sys::appcfg::get_bool(&cfg(app, "Taskbar"), "disable_windows_center", true);
        if taskbar {
            row(ui, "Notifications", "Cosmos Taskbar shows them and manages this switch while it runs. To change it, turn off \"Replace Windows' notifications\" below.", |ui| {
                ui.label(muted("Managed by Cosmos Taskbar"));
            });
        } else { row(ui, "Notifications", "Banners and sounds from apps and Windows.", |ui| {
            if switch(ui, on) {
                app.change(Plan::reg("notif:all", PAGE, format!("Notifications: {} → {}", onoff(on), onoff(!on)), &[(notif::PUSH, "ToastEnabled", Val::Dword(!on as u32))]), "");
            }
            undo_chip(ui, app, "notif:all");
        }); }
        sep(ui);
        row(ui, "Do not disturb", "Windows has no documented switch for apps, so this opens Windows Settings.", |ui| link(ui, "Open in Windows Settings", "ms-settings:notifications"));
        sep(ui);
        row(ui, "Focus", "Focus sessions with Clock.", |ui| link(ui, "Open in Windows Settings", "ms-settings:focus"));
    });
    if crate::sys::suite::app("GalaxyTaskbar").is_some_and(crate::sys::suite::installed) && matches!(app.cfgs.get("Taskbar"), Some(Some(_))) {
        section(ui, app, "Cosmos notification panel", |ui, app| {
            cfg_switch(ui, app, "Taskbar", "notification_panel", "Cosmos notifications", "The clock (and Win+N) opens Cosmos Taskbar's panel with your phone's notifications and calendar.", true);
            sep(ui);
            cfg_switch(ui, app, "Taskbar", "disable_windows_center", "Replace Windows' notifications", "Banners and list from every app show in Cosmos' notification center. Undone when Cosmos Taskbar quits.", true);
        });
    }
    section(ui, app, "Apps", |ui, app| {
        let Some(list) = app.notif_apps.clone() else { skeleton(ui, 4); return };
        if list.is_empty() { ui.label(muted("No app has asked to show notifications yet.")); }
        for (i, a) in list.iter().enumerate() {
            if i > 0 { sep(ui); }
            let on = notif::enabled(&a.aumid);
            let key = format!("notif:{}", a.aumid);
            row(ui, &a.name, "", |ui| {
                if switch(ui, on) {
                    let k = format!(r"{}\{}", notif::SETTINGS, a.aumid);
                    app.change(Plan::reg(&key, PAGE, format!("{} notifications: {} → {}", a.name, onoff(on), onoff(!on)), &[(&k, "Enabled", Val::Dword(!on as u32))]), "");
                }
                undo_chip(ui, app, &key);
            });
        }
    });
}
