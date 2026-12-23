//! Process diet page: inventory, presets (shown as checkable lists before anything is applied),
//! Explorer lite, and before/after measurements.

use egui::{RichText, Ui};

use super::*;
use crate::sys::diet::{self, Group, Preset};
use crate::sys::shell;

pub fn page(ui: &mut Ui, app: &mut App) {
    app.monitor.want_processes();
    if app.diet.measures.before.is_none() && !app.diet.measuring { app.measure(false); }
    one_tap(ui, app);
    summary(ui, app);
    if app.diet.show_presets || app.diet.preset.is_some() { presets(ui, app); }
    inventory(ui, app);
}

/// The recommended one-tap option; the full checklist sits behind Review changes / More options.
fn one_tap(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Make it faster", |ui, app| {
        let waiting = app.diet.one_tap;
        row(ui, "Recommended (Light)", "Turns off startup apps, background apps, Widgets, Game Bar and tips you don't need. Everything can be undone.", |ui| {
            if waiting { ui.spinner(); } else if pill(ui, "Make it faster", true).clicked() { app.make_faster(); }
        });
        ui.horizontal(|ui| {
            if ui.link("Review changes").clicked() { app.diet.show_presets = true; app.diet.tweaks = None; app.load_preset(Preset::Light); }
            ui.add_space(16.0);
            if ui.link("More options").on_hover_text("Strong, Max and Explorer lite").clicked() { app.diet.show_presets = true; }
        });
        if waiting { ui.ctx().request_repaint_after(std::time::Duration::from_millis(300)); }
    });
}

fn summary(ui: &mut Ui, app: &mut App) {
    let live = app.monitor.live();
    section(ui, app, "Right now", |ui, app| {
        let (used, total) = crate::sys::monitor::ram();
        ui.horizontal_wrapped(|ui| {
            stat(ui, "Processes", &live.procs.len().to_string(), 110.0);
            stat(ui, "Services running", &app.diet.services.len().to_string(), 130.0);
            stat(ui, "RAM in use", &format!("{} of {}", shell::bytes(used), shell::bytes(total)), 170.0);
            stat(ui, "explorer.exe", &format!("{:.0} MB", diet::explorer_mb(&live.procs)), 110.0);
        });
        sep(ui);
        let (before, after) = (app.diet.measures.before.clone(), app.diet.measures.after.clone());
        let fmt = |m: &Option<diet::Measure>| m.as_ref().map(|m| format!("{} · {} processes · {} MB RAM · idle CPU {:.1} % · explorer {:.0} MB · boot {}",
            m.when, m.processes, m.ram_used_mb, m.idle_cpu, m.explorer_mb, m.boot_ms.map(|b| format!("{:.1} s", b as f32 / 1000.0)).unwrap_or_else(|| "n/a (log needs admin)".into())));
        row(ui, "Before", &fmt(&before).unwrap_or_else(|| if app.diet.measuring { "measuring (5 s)…".into() } else { "not measured".into() }), |_| {});
        row(ui, "After", &fmt(&after).unwrap_or_else(|| "measure again after applying (best after a restart)".into()), |ui| {
            if app.diet.measuring { ui.spinner(); }
            else {
                if pill(ui, "Measure now", true).clicked() { app.measure(false); }
                if pill(ui, "New baseline", false).on_hover_text("Forget both and measure 'before' again").clicked() { app.measure(true); }
            }
        });
        if let (Some(b), Some(a)) = (&before, &after) {
            ui.label(RichText::new(format!("Change: {:+} processes · {:+} MB RAM · {:+.1} % idle CPU · explorer {:+.0} MB",
                a.processes as i64 - b.processes as i64, a.ram_used_mb as i64 - b.ram_used_mb as i64, a.idle_cpu - b.idle_cpu, a.explorer_mb - b.explorer_mb)).color(GOOD));
        }
        sep(ui);
        row(ui, "Restore everything", "Puts back every change Cosmos Settings made, newest first (from undo.json).", |ui| {
            if pill(ui, "Review and restore", false).clicked() { app.open(Page::Changes); }
        });
    });
}

fn presets(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Presets", |ui, app| {
        let names: Vec<&str> = Preset::ALL.iter().map(|p| p.name()).collect();
        let sel = app.diet.preset.and_then(|p| Preset::ALL.iter().position(|x| *x == p));
        if let Some(i) = segmented(ui, &names, sel) { app.diet.tweaks = None; app.load_preset(Preset::ALL[i]); }
        let Some(p) = app.diet.preset else { ui.label(muted("Pick a preset to see exactly what it would change. Nothing is applied until you confirm.")); return };
        ui.label(muted(p.help()));
        if app.diet.loading || app.diet.tweaks.is_none() { ui.horizontal(|ui| { ui.spinner(); ui.label(muted("Checking this PC…")); }); return; }
        if p == Preset::Explorer {
            let now = diet::explorer_mb(&app.monitor.live().procs);
            ui.label(RichText::new(format!("explorer.exe now: {now:.0} MB{}", app.diet.explorer_before.map(|b| format!(" · before: {b:.0} MB")).unwrap_or_default())).size(14.5));
        }
        let mut last_group = "";
        let tweaks = app.diet.tweaks.as_mut().unwrap();
        for t in tweaks.iter_mut() {
            if t.group != last_group {
                last_group = t.group;
                subhead(ui, t.group);
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(t.blocked.is_none() && !t.done, |ui| { ui.checkbox(&mut t.checked, ""); });
                ui.vertical(|ui| {
                    let mut title = RichText::new(&t.title).size(15.0);
                    if t.done || t.blocked.is_some() { title = title.color(MUTED); }
                    ui.horizontal(|ui| {
                        if t.plan.admin() { ui.label(RichText::new(ic::SHIELD).color(accent()).size(13.0)); }
                        ui.add(egui::Label::new(title).wrap());
                    });
                    let note = if t.done { "Already done.".to_string() } else if let Some(b) = &t.blocked { format!("Locked: {b}.") } else { t.tradeoff.clone() };
                    ui.add(egui::Label::new(muted(note)).wrap());
                });
            });
        }
        let chosen: Vec<_> = tweaks.iter().filter(|t| t.checked && t.blocked.is_none() && !t.done).map(|t| t.plan.clone()).collect();
        let admin = chosen.iter().any(|p| p.admin());
        sep(ui);
        ui.checkbox(&mut app.diet.restore_point, "Create a restore point first (one Windows permission prompt)");
        ui.horizontal(|ui| {
            let n = chosen.len();
            let label = format!("Apply {n} change{}", if n == 1 { "" } else { "s" });
            let r = if admin || app.diet.restore_point { shield(ui, &label) } else { pill(ui, &label, true) };
            if r.clicked() && n > 0 {
                let rp = app.diet.restore_point;
                let mut body: Vec<String> = chosen.iter().map(|p| format!("• {}{}", if p.admin() { "[admin] " } else { "" }, p.label)).collect();
                if rp { body.insert(0, "First: a System Restore point.".into()); }
                body.push(String::new());
                body.push("Each item becomes its own entry on the Changes page with Undo.".into());
                if p == Preset::Explorer { app.diet.explorer_before = Some(diet::explorer_mb(&app.monitor.live().procs)); }
                app.confirm = Some(Confirm { title: format!("{}: apply {n} changes?", p.name()), body, admin: admin || rp, danger: false, button: "Apply".into(), act: Act::Batch(chosen, rp) });
            }
            if p == Preset::Explorer && pill(ui, "Restart Explorer", false).on_hover_text("Uses Windows' Restart Manager: Explorer closes cleanly and starts again.").clicked() {
                app.confirm = Some(Confirm { title: "Restart Explorer?".into(), body: vec!["The taskbar and open File Explorer windows close for a moment and come back. Open folders are reopened by Windows.".into()],
                    admin: false, danger: false, button: "Restart Explorer".into(), act: Act::RestartExplorer });
            }
        });
    });
}

fn inventory(ui: &mut Ui, app: &mut App) {
    let live = app.monitor.live();
    let rows = diet::inventory(&live.procs, &app.diet.services);
    section(ui, app, "Running now", |ui, app| {
        let groups = [None, Some(Group::Essential), Some(Group::Optional), Some(Group::Bloat)];
        let names: Vec<String> = groups.iter().map(|g| match g {
            None => format!("All {}", rows.len()),
            Some(g) => { let n: Vec<&diet::Row> = rows.iter().filter(|r| r.group == *g).collect(); format!("{} {} · {}", g.name(), n.len(), shell::bytes(n.iter().map(|r| r.p.ram).sum())) }
        }).collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        if let Some(i) = segmented(ui, &refs, groups.iter().position(|g| *g == app.diet.filter)) { app.diet.filter = groups[i]; }
        ui.label(muted("Essential (lock) is never touched: Windows, security, input, sound, Wi-Fi, Fn keys and Cosmos apps."));
        for r in rows.iter().filter(|r| app.diet.filter.is_none_or(|g| g == r.group)).take(200) {
            sep(ui);
            let (icon, col) = match r.group { Group::Essential => (ic::LOCK, MUTED), Group::Optional => ("\u{E9E9}", accent()), Group::Bloat => (ic::WARN, WARN) };
            let mut d = if r.what.is_empty() { "Not in the list".to_string() } else { r.what.clone() };
            if !r.services.is_empty() { d += &format!(" · services: {}", r.services.join(", ")); }
            row(ui, &r.p.name, &d, |ui| {
                ui.label(RichText::new(icon).color(col));
                ui.label(format!("{:.1} % CPU", r.p.cpu));
                ui.label(shell::bytes(r.p.ram));
            });
        }
    });
}
