//! Change history: everything recorded in undo.json, newest first, with Undo last change, Undo
//! per entry and Restore all.

use egui::{RichText, Ui};

use super::*;

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Undo", |ui, app| {
        let last = app.journal.last().map(|e| (e.label.clone(), e.admin()));
        row(ui, "Undo last change", last.as_ref().map(|l| l.0.as_str()).unwrap_or("Nothing changed yet."), |ui| {
            if let Some((_, admin)) = &last {
                let b = if *admin { shield(ui, "Undo") } else { pill(ui, "Undo", true) };
                if b.clicked() { app.undo_last(); }
            }
        });
        sep(ui);
        let n = app.journal.entries.len();
        let admin = app.journal.entries.iter().filter(|e| e.admin()).count();
        row(ui, "Restore all defaults I changed", &format!("{n} change{} recorded{}. Newest first; admin ones need one Windows prompt.", if n == 1 { "" } else { "s" },
            if admin > 0 { format!(", {admin} of them admin") } else { String::new() }), |ui| {
            if n > 0 && pill(ui, "Restore all", true).clicked() {
                let ids: Vec<u64> = app.journal.entries.iter().map(|e| e.id).collect();
                let body = app.journal.entries.iter().rev().map(|e| format!("• {}", e.label)).collect();
                app.confirm = Some(Confirm { title: format!("Put back {n} changes?"), body, admin: admin > 0, danger: false, button: "Restore all".into(), act: Act::Undo(ids) });
            }
        });
        ui.label(muted(format!("Journal: {}", crate::sys::shell::data_dir().join("undo.json").display())));
    });
    section(ui, app, "Change history", |ui, app| {
        if app.journal.entries.is_empty() { ui.label(muted("Nothing changed yet.")); return; }
        let list: Vec<_> = app.journal.entries.iter().rev().cloned().collect();
        for (i, e) in list.iter().enumerate() {
            if i > 0 { sep(ui); }
            let when = crate::sys::suite::date(std::time::UNIX_EPOCH + std::time::Duration::from_secs(e.when));
            row(ui, &e.label, &format!("{} · {} UTC{}{}", match e.page.as_str() { "Galaxy Studio" | "Galaxy Suite" => "Cosmos Suite", "Galaxy Taskbar" => "Cosmos Taskbar", "Galaxy Desktop" => "Cosmos Desktop", p => p } /* COSMOS-KEEP: entries saved under the older names */, when, if e.admin() { " · admin" } else { "" }, if e.pending { " · in progress" } else { "" }), |ui| {
                if e.admin() { ui.label(RichText::new(ic::SHIELD).color(accent())); }
                if !e.pending && pill(ui, "Undo", false).clicked() { app.undo(vec![e.id]); }
            });
        }
    });
}
