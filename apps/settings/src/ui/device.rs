//! Galaxy Book: this PC at a glance, and the Fn-key health check.

use egui::{RichText, Ui};

use super::*;
use crate::sys::{about, shell};

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "About this PC", |ui, app| {
        let Some(a) = app.about.clone() else { return };
        let model = if a.model.is_empty() { "–".to_string() } else { format!("{} {}", a.maker, a.model) };
        // the product's name when it is known: some firmware only says "Galaxy Book Series"
        let family = galaxy_device_info::device().product_name().unwrap_or_else(|| a.family.clone());
        let mut items = vec![
            ("Device", format!("{model}{}", if family.is_empty() { String::new() } else { format!(" · {family}") })),
            ("Processor", format!("{} · {}", a.soc, a.cores)),
            ("Memory", format!("{:.0} GB", a.ram_gb)),
            ("Graphics", if app.gpu_name.is_empty() { "–".into() } else { app.gpu_name.clone() }),
            ("Windows", a.windows.clone()),
            ("Up for", shell::duration(a.uptime_s)),
            ("Firmware", a.bios.clone()),
        ];
        if about::has_battery() {
            items.push(("Battery", app.battery.as_ref().map(|b| format!("{:.0} % health · {:.1} of {:.1} Wh{}", b.health().unwrap_or(0.0), b.full as f32 / 1000.0, b.designed as f32 / 1000.0,
                if b.cycles > 0 { format!(" · {} cycles", b.cycles) } else { String::new() })).unwrap_or_else(|| "–".into())));
        }
        for (i, (k, v)) in items.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, k, v, |_| {});
        }
        ui.horizontal(|ui| { link(ui, "About in Windows Settings", "ms-settings:about"); });
    });
    // the Fn-key check only means something on the Galaxy Book's keyboard
    if !about::samsung_pc() { return; }
    section(ui, app, "Fn keys", |ui, app| {
        let known = about::fn_layout_known();
        ui.label(muted(if known { "Galaxy Book S layout: check the icons printed on your keys. Cosmos Settings never stops or removes anything these keys need." }
            else { "What the Fn keys need to work. Cosmos Settings never stops or removes any of it." }));
        let parts = app.fn_parts.clone();
        for k in about::FN_KEYS.iter().filter(|_| known) {
            sep(ui);
            let state = parts.as_ref().map(|p| k.needs.iter().all(|n| p.iter().find(|x| x.0 == *n).is_none_or(|x| x.1.ok)));
            row(ui, k.keys, k.action, |ui| match state {
                None => { ui.spinner(); }
                Some(true) => { ui.label(RichText::new(format!("{} Ready", ic::CHECK)).color(GOOD)); }
                Some(false) => { ui.label(RichText::new(format!("{} Check below", ic::WARN)).color(WARN)); }
            });
        }
        if let Some(p) = parts {
            sep(ui);
            subhead(ui, "Components");
            for (_, c) in p {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if c.ok { ic::CHECK } else { ic::WARN }).color(if c.ok { GOOD } else { WARN }));
                    ui.vertical(|ui| { ui.label(&c.name); ui.add(egui::Label::new(muted(&c.detail)).wrap()); });
                });
            }
        }
        sep(ui);
        row(ui, "Fn lock and Samsung keys", "Fn lock, touchpad and keyboard options live in Samsung Settings.", |ui| {
            match app.samsung_settings.clone() {
                Some(aumid) => { if pill(ui, "Open Samsung Settings", true).clicked() { shell::open(&format!("shell:AppsFolder\\{aumid}")); } }
                None => { ui.label(muted("Samsung Settings isn't installed")); }
            }
        });
    });
}
