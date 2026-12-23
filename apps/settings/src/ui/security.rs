//! Security: Microsoft Defender stays fully on; this page shows its status and makes scans cheaper.

use egui::{RichText, Ui};

use super::*;
use crate::actions::Plan;
use crate::sys::defender::{self, PrefKind};

const PAGE: &str = "Security";

pub fn page(ui: &mut Ui, app: &mut App) {
    let Some(s) = app.defender.clone() else {
        section(ui, app, "Microsoft Defender", |ui, _| { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Asking Defender…")); }); });
        return;
    };
    section(ui, app, "Microsoft Defender", |ui, app| {
        if let Some(e) = &s.error { ui.label(RichText::new(e).color(WARN)); }
        ui.horizontal_wrapped(|ui| {
            let rt = match s.realtime { Some(true) => "On", Some(false) => "OFF", None => "–" };
            stat(ui, "Real-time protection", rt, 150.0);
            stat(ui, "Signatures", &s.sig_age.map(|a| if a == 0 { "today".into() } else { format!("{a} days old") }).unwrap_or_else(|| "–".into()), 130.0);
            stat(ui, "Last quick scan", &s.last_quick, 160.0);
            stat(ui, "Threats found", &s.threats.to_string(), 120.0);
        });
        if s.realtime == Some(false) { ui.label(RichText::new("Real-time protection is off. Turn it back on in Windows Security.").color(DANGER)); }
        ui.label(muted(format!("Tamper Protection: {} · last full scan: {} · version {}", match s.tamper { Some(true) => "on", Some(false) => "off", None => "unknown" }, s.last_full, s.sig_version)));
        sep(ui);
        ui.horizontal_wrapped(|ui| {
            for (label, what) in [("Quick scan", "quick"), ("Full scan", "full"), ("Update signatures", "update")] {
                if shield(ui, label).clicked() {
                    let plan = Plan { key: format!("defender:scan:{what}"), page: PAGE, label: format!("Defender: {label}"), changes: vec![],
                        ops: vec![crate::actions::Op::Admin { action: "defender.scan".into(), value: what.into() }] };
                    app.change(plan, "Starts Defender's own command-line scanner (MpCmdRun) with admin rights. It runs in the background; results appear in Windows Security.");
                }
            }
            link(ui, "Open Windows Security", "windowsdefender:");
        });
    });
    section(ui, app, "Make scans cheaper", |ui, app| {
        ui.label(muted("Protection stays the same; only scheduled scans get gentler. If Tamper Protection blocks a change, use Windows Security."));
        for p in defender::PREFS {
            sep(ui);
            let cur = s.prefs.iter().find(|x| x.0 == p.id).map(|x| x.1.clone());
            let staged = app.defender_staged.get(p.id).cloned();
            let shown = staged.clone().or(cur.clone()).unwrap_or_default();
            let key = format!("defender:{}", p.id);
            let sub = format!("{} Now: {}{}", p.help, cur.clone().unwrap_or_else(|| "unknown".into()), if p.recommended { "" } else { " · optional" });
            row(ui, p.name, &sub, |ui| {
                let mut v = shown.clone();
                match p.kind {
                    PrefKind::Bool => { if switch(ui, v == "true") { v = if v == "true" { "false".into() } else { "true".into() }; } }
                    PrefKind::Percent => {
                        let mut f = v.parse::<f32>().unwrap_or(50.0);
                        if slider(ui, &mut f, 5.0..=100.0, SLIDER_W).changed() { v = (f.round() as u32).to_string(); }
                        ui.label(format!("{v} %"));
                    }
                    PrefKind::Time => {
                        egui::ComboBox::from_id_salt(p.id).width(100.0).selected_text(&v).show_ui(ui, |ui| {
                            for h in 0..24 { let t = format!("{h:02}:00"); ui.selectable_value(&mut v, t.clone(), t); }
                        });
                    }
                }
                if Some(&v) != cur.as_ref() && !v.is_empty() { app.defender_staged.insert(p.id, v); } else { app.defender_staged.remove(p.id); }
                undo_chip(ui, app, &key);
            });
        }
        sep(ui);
        ui.horizontal_wrapped(|ui| {
            if pill(ui, "Use the efficient set", false).on_hover_text("Fills in the recommended values; nothing changes until Apply.").clicked() {
                for p in defender::PREFS.iter().filter(|p| p.recommended) {
                    if s.prefs.iter().find(|x| x.0 == p.id).map(|x| x.1.as_str()) != Some(p.target) { app.defender_staged.insert(p.id, p.target.into()); }
                }
            }
            let n = app.defender_staged.len();
            if n > 0 && shield(ui, &format!("Apply {n} change{}", if n == 1 { "" } else { "s" })).clicked() {
                let plans: Vec<Plan> = app.defender_staged.iter().filter_map(|(id, v)| {
                    let p = defender::PREFS.iter().find(|p| p.id == *id)?;
                    let prev = s.prefs.iter().find(|x| x.0 == *id).map(|x| x.1.clone())?;
                    Some(Plan::admin_one(&format!("defender:{id}"), PAGE, format!("Defender: {} {prev} → {v}", p.name), format!("defender.{id}"), v.clone(), prev))
                }).collect();
                let body = plans.iter().map(|p| format!("• {}", p.label)).collect();
                app.confirm = Some(Confirm { title: "Change Defender scan settings".into(), body, admin: true, danger: false, button: "Apply".into(), act: Act::Batch(plans, false) });
            }
        });
    });
    section(ui, app, "Exclusions for Cosmos caches", |ui, app| {
        ui.label(RichText::new("Files in an excluded folder are not scanned. Only the Cosmos apps' own regenerated caches are offered here; never Downloads, your folders, programs or drives.").color(WARN).size(13.0));
        for (id, _, what) in defender::EXCLUSIONS {
            sep(ui);
            let key = format!("defender:exclude:{id}");
            let path = defender::exclusion_path(id).unwrap_or_default();
            row(ui, what, &path, |ui| {
                let added = app.journal.find(&key).is_some();
                if !added && shield(ui, "Exclude").clicked() {
                    let plan = Plan::admin_one(&key, PAGE, format!("Defender exclusion added: {path}"), "defender.exclude".into(), format!("add|{id}"), format!("remove|{id}"));
                    app.change(plan, &format!("Defender will stop scanning {path}. Only Cosmos Suite's own cache files live there; they are recreated by the apps."));
                }
                undo_chip(ui, app, &key);
            });
        }
    });
}
