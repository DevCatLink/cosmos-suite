//! Background & startup: startup apps (Task Manager's on/off state), Store apps' background
//! permission, and the heaviest processes with End task.

use egui::{RichText, Ui};

use super::*;
use crate::actions::Plan;
use crate::reg::Val;
use crate::sys::{shell, startup};

const PAGE: &str = "Background & startup";

pub fn page(ui: &mut Ui, app: &mut App) {
    app.monitor.want_processes();
    startup_apps(ui, app);
    background(ui, app);
    processes(ui, app);
}

fn startup_apps(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Startup apps", |ui, app| {
        let Some(items) = app.startup.clone() else { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Reading…")); }); return };
        if items.is_empty() { ui.label(muted("Nothing starts with Windows.")); }
        for (n, i) in items.iter().enumerate() {
            if n > 0 { sep(ui); }
            let sub = format!("{} · {}", i.scope(), i.detail);
            row(ui, &i.name, &sub, |ui| {
                ui.add_enabled_ui(!i.locked, |ui| {
                    if switch(ui, i.enabled) { toggle_startup(app, i); }
                });
                if i.admin() { ui.label(RichText::new(ic::SHIELD).color(accent())).on_hover_text("All-users item: needs admin"); }
                undo_chip(ui, app, &i.key());
            });
        }
        ui.horizontal(|ui| { link(ui, "Startup apps in Windows Settings", "ms-settings:startupapps"); });
    });
}

fn toggle_startup(app: &mut App, i: &startup::Item) {
    let on = !i.enabled;
    let label = format!("Startup: {} {}", i.name, if on { "on" } else { "off" });
    if let Some((k, n, v)) = startup::user_toggle(i, on) {
        app.change(Plan::reg(&i.key(), PAGE, label, &[(&k, &n, v)]), "");
    } else if let Some((list, name, cur)) = startup::machine_state(i) {
        let prev = match cur { Val::Bin(b) => format!("{name}|{}", crate::elevate::to_hex(&b)), _ => format!("{name}|-") };
        let plan = Plan::admin_one(&i.key(), PAGE, label, format!("startup.{}", list.id()),
            format!("{name}|{}", crate::elevate::to_hex(&startup::approved_bytes(on))), prev);
        app.change(plan, &format!("{} starts for all users of this PC, so its on/off state is stored for the whole machine.", i.name));
    }
}

fn background(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Background apps", |ui, app| {
        if let Some(p) = startup::background_policy() {
            ui.label(RichText::new(format!("A policy on this PC sets background access for all apps (value {p}); the switches below may have no effect.")).color(WARN));
        }
        ui.label(muted("Store apps allowed to run while closed (live updates, sync, notifications). Off = Never."));
        let apps = app.bg_apps.clone();
        for (n, a) in apps.iter().enumerate() {
            if n > 0 { sep(ui); }
            let key = format!("bg:{}", a.family);
            row(ui, &a.name, &a.family, |ui| {
                if switch(ui, a.allowed) {
                    let k = format!(r"{}\{}", startup::BACKGROUND, a.family);
                    let v = Val::Dword(if a.allowed { 1 } else { 0 });
                    app.change(Plan::reg(&key, PAGE, format!("Background: {} {}", a.name, if a.allowed { "never" } else { "allowed" }),
                        &[(&k, "Disabled", v.clone()), (&k, "DisabledByUser", v)]), "");
                }
                undo_chip(ui, app, &key);
            });
        }
        ui.horizontal(|ui| { link(ui, "Installed apps in Windows Settings", "ms-settings:appsfeatures"); });
    });
}

fn processes(ui: &mut Ui, app: &mut App) {
    let live = app.monitor.live();
    section(ui, app, "Heaviest processes", |ui, app| {
        if let Some(i) = segmented(ui, &["By memory", "By CPU"], Some(app.proc_sort_cpu as usize)) { app.proc_sort_cpu = i == 1; }
        let mut list = live.procs.clone();
        if app.proc_sort_cpu { list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu)); } else { list.sort_by_key(|p| std::cmp::Reverse(p.ram)); }
        for p in list.iter().take(15) {
            sep(ui);
            let (group, what) = crate::sys::diet::describe(&p.name);
            let can = crate::sys::procs::can_end(p, group == crate::sys::diet::Group::Essential);
            let sub = if what.is_empty() { format!("PID {}", p.pid) } else { format!("{what} · PID {}", p.pid) };
            row(ui, &format!("{}   {} · {:.1} %", p.name, shell::bytes(p.ram), p.cpu), &sub, |ui| {
                match can {
                    Ok(()) => if pill(ui, "End task", false).clicked() {
                        app.confirm = Some(Confirm { title: format!("End {}?", p.name), body: vec!["Unsaved work in it is lost. This can't be undone, but you can start the app again.".into()],
                            admin: false, danger: true, button: "End task".into(), act: Act::EndTask(p.pid) });
                    },
                    Err(why) => { ui.label(RichText::new(ic::LOCK).color(MUTED)).on_hover_text(why); }
                }
            });
        }
    });
}
