//! Windows Update: status and the link, plus active hours (HKLM UX\Settings, one UAC prompt,
//! reversible). Cosmos Settings never pauses or turns off updates.

use egui::Ui;

use super::*;
use crate::actions::Plan;
use crate::elevate::WU_UX;
use crate::reg::{self, Hive};

const PAGE: &str = "Windows Update";

fn hour(h: u32) -> String { format!("{h:02}:00") }

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Windows Update", |ui, app| {
        let reboot = !reg::values(Hive::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").is_empty()
            || !reg::subkeys(Hive::Hklm, r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired").is_empty();
        let win = app.about.as_ref().map(|a| a.windows.clone()).unwrap_or_else(|| crate::sys::about::read().windows);
        row(ui, if reboot { "Restart to finish updating" } else { "Status" }, &win, |ui| {
            if pill(ui, "Open Windows Update", true).clicked() { crate::sys::shell::open("ms-settings:windowsupdate"); }
        });
        sep(ui);
        row(ui, "Pause, history and Insider", "Stay in Windows Update: Cosmos Settings never pauses or turns off updates.", |ui| link(ui, "Update history", "ms-settings:windowsupdate-history"));
    });
    section(ui, app, "Active hours", |ui, app| {
        let s = reg::dword(Hive::Hklm, WU_UX, "ActiveHoursStart").unwrap_or(8).min(23);
        let e = reg::dword(Hive::Hklm, WU_UX, "ActiveHoursEnd").unwrap_or(17).min(23);
        let smart = reg::dword(Hive::Hklm, WU_UX, "SmartActiveHoursState") == Some(1);
        ui.label(muted("Windows doesn't restart for updates during these hours. A setting for the whole PC: Windows asks for permission."));
        row(ui, "Adjust automatically", "Windows learns when you use the laptop.", |ui| {
            if switch(ui, smart) {
                let v = if smart { "0" } else { "1" };
                let p = reg::dword(Hive::Hklm, WU_UX, "SmartActiveHoursState").map_or("-", |p| if p == 1 { "1" } else { "0" });
                app.change(Plan::admin_one("wu:smart", PAGE, format!("Active hours adjust automatically: {} → {}", onoff(smart), onoff(!smart)), "wu.smart".into(), v.into(), p.into()),
                    "Windows Update's active hours. Undo puts it back.");
            }
            undo_chip(ui, app, "wu:smart");
        });
        if smart { return; }
        sep(ui);
        let mut pick = None;
        row(ui, "From", "", |ui| {
            undo_chip(ui, app, "wu:active");
            egui::ComboBox::from_id_salt("wu-s").width(120.0).selected_text(hour(s)).show_ui(ui, |ui| { for h in 0..24 { if ui.selectable_label(h == s, hour(h)).clicked() { pick = Some((h, e)); } } });
        });
        sep(ui);
        row(ui, "To", "At most 18 hours after the start.", |ui| {
            egui::ComboBox::from_id_salt("wu-e").width(120.0).selected_text(hour(e)).show_ui(ui, |ui| { for h in 0..24 { if ui.selectable_label(h == e, hour(h)).clicked() { pick = Some((s, h)); } } });
        });
        if let Some((a, b)) = pick.filter(|p| *p != (s, e)) {
            if crate::pure::cmdline::parse_hours(&format!("{a}-{b}")).is_none() { app.say("Active hours can be at most 18 hours long."); }
            else {
                // not set yet = Windows' own default hours
                let set = reg::dword(Hive::Hklm, WU_UX, "ActiveHoursStart").is_some() && reg::dword(Hive::Hklm, WU_UX, "ActiveHoursEnd").is_some();
                app.change(Plan::admin_one("wu:active", PAGE, format!("Active hours: {}–{} → {}–{}", hour(s), hour(e), hour(a), hour(b)), "wu.active".into(), format!("{a}-{b}"), if set { format!("{s}-{e}") } else { "-".into() }),
                    "Windows Update's active hours. Undo puts the old hours back.");
            }
        }
    });
}
