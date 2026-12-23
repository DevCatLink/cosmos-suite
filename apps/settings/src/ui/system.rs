//! System: storage at a glance (the Storage page does the work), clipboard history, about this PC
//! (name, model, Windows, processor, memory, serial) and renaming it (admin, after a restart).

use egui::{RichText, Ui};

use super::*;
use crate::actions::Plan;
use crate::reg::{self, Hive, Val};
use crate::sys::{about, shell};

const PAGE: &str = "System";
const CLIP: &str = r"Software\Microsoft\Clipboard";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Storage", |ui, app| {
        for (i, d) in app.drives.clone().iter().enumerate() {
            if i > 0 { sep(ui); }
            let title = if d.label.is_empty() { d.root.clone() } else { format!("{} ({})", d.label, d.root.trim_end_matches('\\')) };
            row(ui, &title, &format!("{} free of {}", shell::bytes(d.free), shell::bytes(d.total)), |ui| {
                bar(ui, 1.0 - d.free as f32 / d.total.max(1) as f32, accent(), 160.0);
            });
        }
        sep(ui);
        row(ui, "Free up space", "Biggest folders and a safe cleanup.", |ui| { if pill(ui, "Open Storage", false).clicked() { app.open(Page::Storage); } });
        sep(ui);
        row(ui, "Storage Sense", "Windows cleans temporary files on its own.", |ui| link(ui, "Open in Windows Settings", "ms-settings:storagesense"));
    });
    section(ui, app, "Clipboard", |ui, app| {
        let on = reg::dword(Hive::Hkcu, CLIP, "EnableClipboardHistory") == Some(1);
        row(ui, "Clipboard history", "Win+V shows what you copied before.", |ui| {
            if switch(ui, on) { app.change(Plan::reg("clipboard", PAGE, format!("Clipboard history: {} → {}", onoff(on), onoff(!on)), &[(CLIP, "EnableClipboardHistory", Val::Dword(!on as u32))]), ""); }
            undo_chip(ui, app, "clipboard");
        });
        sep(ui);
        row(ui, "Share across devices", "", |ui| link(ui, "Open in Windows Settings", "ms-settings:clipboard"));
    });
    section(ui, app, "About", |ui, app| {
        let name = about::pc_name();
        let a = app.about.clone().unwrap_or_else(about::read);
        let items = [("Device name", name.clone()), ("Device", format!("{} {}", a.maker, a.model)), ("Windows", a.windows.clone()),
            ("Processor", a.soc.clone()), ("Memory", format!("{:.0} GB", a.ram_gb)), ("Serial number", if app.serial.is_empty() { "Reading…".into() } else { app.serial.clone() })];
        for (i, (k, v)) in items.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, k, v, |_| {});
        }
        sep(ui);
        let mut text = app.edit_text.get("pcname").cloned().unwrap_or_else(|| name.clone());
        row(ui, "Rename this PC", "Letters, digits and hyphens, up to 15. Takes effect after a restart.", |ui| {
            undo_chip(ui, app, "pc:rename");
            let t = text.trim().to_string();
            let ok = crate::pure::cmdline::valid_pc_name(&t) && !t.eq_ignore_ascii_case(&name);
            if ui.add_enabled(ok, egui::Button::new(RichText::new(format!("{}  Rename", ic::SHIELD)).size(14.5).color(pal().on_accent)).fill(accent()).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                let plan = Plan::admin_one("pc:rename", PAGE, format!("PC name: {name} → {t}"), "pc.rename".into(), t.clone(), name.clone());
                app.confirm = Some(Confirm { title: format!("Rename this PC to \"{t}\"?"),
                    body: vec![format!("\"{name}\" becomes \"{t}\" after the next restart. Your phone, Quick Share and the network will see the new name. Undo renames it back (also after a restart).")],
                    admin: true, danger: false, button: "Rename".into(), act: Act::Batch(vec![plan], false) });
            }
            ui.add(egui::TextEdit::singleline(&mut text).desired_width(180.0));
        });
        app.edit_text.insert("pcname", text);
        sep(ui);
        row(ui, "More about this PC", "", |ui| link(ui, "Open in Windows Settings", "ms-settings:about"));
    });
}
