//! Cosmos apps: every Cosmos Suite app that's running (live RAM/CPU) with its last performance-test
//! numbers from perf.jsonl (start time, RAM, CPU), Restart, and Start for installed ones not running.

use egui::{RichText, Ui};

use crate::app::App;
use crate::sys::{galaxy, shell};
use super::*;

pub fn page(ui: &mut Ui, app: &mut App) {
    app.refresh_galaxy();
    let s = app.snap.clone();
    page_head(ui, "Cosmos apps", |_| {});
    ui.add_space(4.0);
    ui.label(muted("Perf numbers are the last line each app wrote in performance-test mode (start it with --perf or GALAXY_PERF=1)."));
    ui.add_space(4.0);
    egui::ScrollArea::vertical().id_salt("galaxy").auto_shrink([false, false]).show(ui, |ui| {
        let mut any_installed = false;
        for (i, (stem, short, name)) in galaxy::APPS.iter().enumerate() {
            let exe_name = format!("{stem}.exe");
            let procs: Vec<_> = s.procs.iter().filter(|p| p.name.eq_ignore_ascii_case(&exe_name)).collect();
            let galaxy::OnDisk { installed, has_log, perf } = app.galaxy.get(i).cloned().unwrap_or_default();
            if !installed && procs.is_empty() { continue; }
            any_installed = true;
            ui.add_space(4.0);
            card(ui, card_fill(app), |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 300.0).max(220.0));
                        ui.horizontal(|ui| {
                            ui.label(bold(*name, 16.0));
                            if procs.is_empty() { chip(ui, "Not running", MUTED, bg(3)); } else { chip(ui, "Running", GOOD, tint(GOOD)); }
                        });
                        if let Some(p) = procs.first() {
                            let ram: u64 = procs.iter().map(|p| p.private_ws).sum();
                            let cpu: f32 = procs.iter().map(|p| p.cpu).sum();
                            let up = ((shell::now_ticks() - p.create).max(0) / 10_000_000) as u64;
                            ui.label(RichText::new(format!("Now: {} RAM  ·  {cpu:.1} % CPU  ·  idle avg {:.2} %  ·  started {} ({} ago)",
                                shell::bytes(ram), procs.iter().map(|p| p.avg_cpu).sum::<f32>(), shell::local_time(p.create), shell::duration(up))).size(13.5));
                        }
                        match &perf {
                            Some(l) => {
                                let f = |v: Option<f32>, unit: &str| v.map(|x| format!("{x:.0}{unit}")).unwrap_or_else(|| "–".into());
                                ui.label(muted(format!("perf.jsonl: start {}  ·  RAM {}  ·  CPU {}  ·  frame p95 {}  ·  written {} ago",
                                    f(l.start_ms, " ms"), f(l.ws_mb, " MB"), l.cpu_pct.map(|x| format!("{x:.2} %")).unwrap_or_else(|| "–".into()),
                                    l.frame_p95_ms.map(|x| format!("{x:.1} ms")).unwrap_or_else(|| "–".into()), shell::duration(l.age_s))));
                            }
                            None => { ui.label(muted("No perf.jsonl yet")); }
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(p) = procs.iter().min_by_key(|p| p.create) {
                            if *stem != "GalaxyTasks" && pill(ui, &format!("{}  Restart", ic::REFRESH), true).clicked() { let p = (*p).clone(); app.restart(&p); }
                            if let Some(w) = procs.iter().find_map(|p| p.window.as_ref())
                                && pill(ui, "Switch to", false).clicked() { crate::sys::wins::activate(w.hwnd); }
                        } else if installed && pill(ui, "Start", true).clicked()
                            && let Err(e) = shell::launch(&galaxy::exe(stem), &[]) { app.toast(e); }
                        let pp = galaxy::perf_path(short);
                        if has_log && pill(ui, "Perf log", false).on_hover_text(pp.display().to_string()).clicked() { shell::reveal(&pp.display().to_string()); }
                    });
                });
            });
        }
        if !any_installed { ui.label(muted("No Cosmos Suite apps found next to Cosmos Tasks.")); }
    });
}
