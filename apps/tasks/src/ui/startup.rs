//! Startup apps: what starts when you sign in and its (estimated) impact, as a Task Manager table.

use egui::{Ui, pos2, vec2};

use crate::app::App;
use crate::sys::shell;
use crate::sys::startup::{self, Impact};
use super::table::{Column, col};
use super::*;

const COLS: [Column; 4] = [col("Name", 0.0, false), col("Applies to", 110.0, false), col("Status", 100.0, false), col("Startup impact", 130.0, false)];

pub fn page(ui: &mut Ui, app: &mut App) {
    let items = app.startup.clone();
    let sel = app.startup_sel.as_ref().and_then(|k| items.as_ref()?.iter().find(|i| i.key() == *k)).cloned();
    page_head(ui, "Startup apps", |ui| {
        if cmd(ui, ic::REFRESH, "Refresh", true).clicked() { app.refresh_startup(); }
        let file = sel.as_ref().and_then(|it| it.file());
        if cmd(ui, ic::FOLDER, "Open file location", file.is_some()).clicked() && let Some(f) = &file { shell::reveal(f); }
        let (on, locked, admin) = sel.as_ref().map(|it| (it.enabled, it.locked, it.admin())).unwrap_or((false, true, false));
        for (label, icon, to) in [("Disable", ic::STOP, false), ("Enable", ic::CHECK, true)] {
            let r = cmd(ui, if admin { ic::SHIELD } else { icon }, label, !locked && on != to);
            let r = if admin { r.on_hover_text("For all users: Windows asks for admin permission") } else { r };
            if r.clicked() && let Some(it) = &sel { app.toggle_startup(it, to); }
        }
    });
    ui.add_space(4.0);
    ui.add(egui::Label::new(muted("Disabled apps don't start with Windows. Nothing is deleted, so you can enable them again. Impact is estimated from this session.")).wrap());
    let Some(items) = items else { ui.spinner(); return };
    let s = app.snap.clone();
    let boot = app.boot_ticks;
    let q = app.search.trim().to_lowercase();
    ui.spacing_mut().item_spacing.y = 0.0;
    table::header(ui, &COLS, None, None);
    if items.is_empty() { ui.add_space(12.0); ui.label(muted("Nothing starts with Windows.")); }
    egui::ScrollArea::vertical().id_salt("startup").auto_shrink([false, false]).show(ui, |ui| {
        for it in items.iter().filter(|it| q.is_empty() || it.name.to_lowercase().contains(&q) || it.detail.to_lowercase().contains(&q)) {
            let (rect, resp) = table::row(ui, sel.as_ref().is_some_and(|s| s.key() == it.key()));
            let c = table::cells(rect, &COLS);
            let (imp, why) = startup::impact(it, &s.procs, boot);
            let p = ui.painter();
            p.text(pos2(rect.left() + 18.0, rect.center().y), egui::Align2::CENTER_CENTER, "\u{ECAA}", egui::FontId::proportional(14.0), MUTED);
            table::text(p, egui::Rect::from_min_max(c[0].min + vec2(24.0, 0.0), c[0].max), &it.name, 13.5, TEXT, false);
            table::text(p, c[1], it.scope(), 13.0, TEXT, false);
            table::text(p, c[2], if it.enabled { "Enabled" } else { "Disabled" }, 13.0, if it.enabled { TEXT } else { MUTED }, false);
            table::text(p, c[3], if it.enabled { imp.name() } else { "None" }, 13.0, if it.enabled && imp == Impact::High { WARN } else { TEXT }, false);
            let resp = resp.on_hover_ui(|ui| {
                ui.label(muted(&it.detail));
                if !why.is_empty() { ui.label(muted(&why)); }
                if it.locked { ui.label(muted("Set by policy: can't be changed here")); }
            });
            if resp.clicked() { app.startup_sel = Some(it.key()); }
            resp.context_menu(|ui| {
                app.startup_sel = Some(it.key());
                if ui.add_enabled(!it.locked, egui::Button::new(if it.enabled { "Disable" } else { "Enable" })).clicked() { app.toggle_startup(it, !it.enabled); ui.close(); }
                if let Some(f) = it.file() && ui.button("Open file location").clicked() { shell::reveal(&f); ui.close(); }
            });
        }
    });
}
