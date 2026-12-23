//! Apps: every installed app (Store apps of this user + desktop programs) with search, size and
//! Uninstall (asks first, naming the app), default apps, startup apps and optional features.

use egui::{RichText, Ui};

use super::*;
use crate::actions::{Op, Plan};
use crate::sys::installed::Kind;
use crate::undo::Change;

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Installed apps", |ui, app| {
        let Some(list) = app.installed.clone() else { skeleton(ui, 4); return };
        let q = app.edit_text.entry("apps_filter").or_default();
        egui::Frame::new().fill(bg(3)).corner_radius(PILL).inner_margin(egui::Margin::symmetric(16, 2)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic::SEARCH).color(MUTED));
                ui.add(egui::TextEdit::singleline(q).hint_text(format!("Search {} apps", list.len())).frame(egui::Frame::NONE).desired_width(f32::INFINITY).min_size(egui::vec2(0.0, 36.0)));
            });
        });
        let q = q.to_lowercase();
        let shown: Vec<_> = list.iter().filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.publisher.to_lowercase().contains(&q)).take(200).collect();
        if shown.is_empty() { ui.label(muted("No app matches.")); }
        for (i, a) in shown.iter().enumerate() {
            if i > 0 { sep(ui); }
            let mut sub = vec![];
            if !a.publisher.is_empty() { sub.push(a.publisher.clone()); }
            if !a.version.is_empty() { sub.push(a.version.clone()); }
            if a.size > 0 { sub.push(crate::sys::shell::bytes(a.size)); }
            sub.push(match a.kind { Kind::Packaged(_) => "Store app".into(), Kind::Desktop(_) if a.all_users => "All users".into(), Kind::Desktop(_) => "This user".into() });
            let name = a.name.clone();
            row(ui, &a.name, &sub.join(" · "), |ui| {
                let key = match &a.kind { Kind::Packaged(f) => format!("appx:{f}"), Kind::Desktop(_) => String::new() };
                if !key.is_empty() { undo_chip(ui, app, &key); }
                if pill(ui, "Uninstall", false).clicked() {
                    app.confirm = Some(match &a.kind {
                        Kind::Packaged(f) => Confirm { title: format!("Uninstall {name}?"),
                            body: vec![format!("{name} is removed for your account. Undo puts it back if Windows still has it, otherwise it opens its Microsoft Store page.")],
                            admin: false, danger: true, button: "Uninstall".into(),
                            act: Act::Batch(vec![Plan { key: key.clone(), page: "Apps", label: format!("Uninstalled {name}"), changes: vec![Change::Appx { family: f.clone() }], ops: vec![Op::AppxRemove(f.clone())] }], false) },
                        Kind::Desktop(cmd) => Confirm { title: format!("Uninstall {name}?"),
                            body: vec![format!("Cosmos Settings starts {name}'s own uninstaller; it shows its own steps (and may ask for permission). Cosmos Settings can't undo this: to get it back, install it again.")],
                            admin: false, danger: true, button: "Open uninstaller".into(), act: Act::Uninstall(cmd.clone()) },
                    });
                }
            });
        }
        if list.len() > shown.len() && q.is_empty() { ui.label(muted("Type to find more.")); }
    });
    section(ui, app, "More", |ui, app| {
        row(ui, "Startup apps", "What starts when you sign in.", |ui| { if pill(ui, "Open", false).clicked() { app.open(Page::Background); } });
        sep(ui);
        row(ui, "Default apps", "Windows doesn't let apps set these themselves; Cosmos apps register and you confirm there.", |ui| link(ui, "Open in Windows Settings", "ms-settings:defaultapps"));
        sep(ui);
        row(ui, "Optional features", "Extra Windows parts (languages, tools).", |ui| link(ui, "Open in Windows Settings", "ms-settings:optionalfeatures"));
        sep(ui);
        row(ui, "Advanced app settings", "Where apps come from, archiving.", |ui| link(ui, "Open in Windows Settings", "ms-settings:advanced-apps"));
    });
}
