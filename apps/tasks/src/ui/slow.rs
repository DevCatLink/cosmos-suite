//! "What's slowing me down?": one look at the last 60 seconds — the apps using the most CPU, GPU
//! and disk, plus heat throttling, memory pressure (hard faults/s) and disk queue — each with the
//! fix that fits (efficiency mode, end it, or Cosmos Settings' Process diet).

use egui::{Color32, RichText, Ui, vec2};

use crate::app::App;
use crate::monitor::Snapshot;
use crate::sys::{actions, shell};
use crate::sys::procs::Proc;
use super::*;

pub struct Finding { pub severity: u8, pub title: String, pub detail: String }

/// System-level problems over the last minute, worst first.
pub fn findings(s: &Snapshot) -> Vec<Finding> {
    let mut f: Vec<Finding> = vec![];
    let thr = s.hist.throttle.avg();
    if thr > 0.2 {
        f.push(Finding { severity: 3, title: format!("{} Hot: the chip is being slowed down", ic::HOT),
            detail: format!("Throttled {:.0} % of the last minute. {} {}", thr * 100.0, s.cpu.why, if s.battery.is_some() {
                "Put the laptop on a hard surface so that air gets around it, unplug the charger for a while, and use efficiency mode on busy background apps."
            } else { "Check that the case fans and the CPU cooler aren't blocked or dusty, and use efficiency mode on busy background apps." }) });
    }
    let cpu = s.hist.cpu.avg();
    if cpu > 70.0 { f.push(Finding { severity: 3, title: "The CPU is busy".into(), detail: if galaxy_device_info::device().mixed_cores() {
        format!("{cpu:.0} % on average over the last minute (performance cores {:.0} %).", s.hist.big.avg()) } else { format!("{cpu:.0} % on average over the last minute.") } }); }
    else if cpu > 40.0 { f.push(Finding { severity: 1, title: "The CPU is fairly busy".into(), detail: format!("{cpu:.0} % on average over the last minute.") }); }
    let faults = s.hist.faults.avg();
    let avail = s.mem.total.saturating_sub(s.mem.used) as f32 / s.mem.total.max(1) as f32;
    let commit = s.mem.commit as f32 / s.mem.commit_limit.max(1) as f32;
    if faults > 150.0 || avail < 0.08 || commit > 0.9 {
        f.push(Finding { severity: if faults > 400.0 || avail < 0.05 { 3 } else { 2 }, title: "Memory is short".into(),
            detail: format!("{} available, {:.0} hard faults/s (Windows reading memory back from disk), {:.0} % of the commit limit used. Close apps you don't need, or end the biggest background ones below.", shell::bytes(s.mem.total.saturating_sub(s.mem.used)), faults, commit * 100.0) });
    }
    let q = s.hist.disk_queue.avg();
    if q > 2.0 || s.hist.disk_busy.avg() > 80.0 {
        f.push(Finding { severity: 2, title: "The disk is busy".into(), detail: format!("Average queue {q:.1}, active {:.0} % of the time. Apps wait for the disk.", s.hist.disk_busy.avg()) });
    }
    if s.hist.gpu_3d.avg() > 80.0 { f.push(Finding { severity: 2, title: "The GPU is busy".into(), detail: format!("3D engine {:.0} % on average.", s.hist.gpu_3d.avg()) }); }
    f.sort_by_key(|x| std::cmp::Reverse(x.severity));
    f
}

/// Apps (group indices) that used the most over the last minute, with a score (≈ CPU %), most first.
pub fn ranked(s: &Snapshot) -> Vec<(f32, usize)> {
    let mut ranked: Vec<(f32, usize)> = s.groups.iter().enumerate().map(|(i, g)| {
        let (c, gp, io) = g.members.iter().map(|&m| &s.procs[m]).fold((0.0, 0.0f32, 0.0), |a, p| (a.0 + p.avg_cpu, a.1.max(p.avg_gpu), a.2 + p.avg_io));
        (c + gp * 0.5 + io / 1048576.0 * 2.0, i)
    }).filter(|(score, i)| *score > 0.5 && s.procs[s.groups[*i].root].pid != std::process::id()).collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked
}

pub fn page(ui: &mut Ui, app: &mut App) {
    let s = app.snap.clone();
    let secs = s.hist.cpu.len();
    page_head(ui, "Speed up", |ui| { if pill(ui, &format!("{}  Speed up now", ic::SPEED), true).clicked() { app.speedup = true; } });
    ui.add_space(4.0);
    egui::ScrollArea::vertical().id_salt("slow").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(ui.available_width().min(980.0));
        if secs < 60 {
            ui.label(muted(format!("Watching for {secs} s of 60 — results get more accurate as Cosmos Tasks stays open.")));
        }

        let f = findings(&s);
        let cpu = s.hist.cpu.avg();
        card(ui, card_fill(app), |ui| {
            if f.is_empty() {
                ui.label(bold(format!("Nothing is holding your {} back right now", crate::device_name()), 18.0).color(GOOD));
                ui.label(muted(format!("CPU {cpu:.0} %, no throttling, enough memory ({} free), disk quiet.", shell::bytes(s.mem.total.saturating_sub(s.mem.used)))));
            } else {
                for x in &f {
                    let c = match x.severity { 3 => DANGER, 2 => WARN, _ => pal().accent_text };
                    ui.label(bold(&x.title, 16.0).color(c));
                    ui.add(egui::Label::new(RichText::new(&x.detail).size(13.5)).wrap());
                    ui.add_space(8.0);
                }
            }
        });

        // ---- top consumers (by app, last 60 s)
        header(ui, "Using the most over the last minute");
        let ranked = ranked(&s);
        if ranked.is_empty() { ui.label(muted("No app used a noticeable share in the last minute.")); }
        for (_, gi) in ranked.into_iter().take(6) {
            let g = &s.groups[gi];
            let members: Vec<Proc> = g.members.iter().map(|&m| s.procs[m].clone()).collect();
            let root = &members[0];
            let cpu: f32 = members.iter().map(|p| p.avg_cpu).sum();
            let gpu = members.iter().map(|p| p.avg_gpu).fold(0.0, f32::max);
            let io: f32 = members.iter().map(|p| p.avg_io).sum();
            ui.add_space(4.0);
            card(ui, card_fill(app), |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 380.0).max(200.0));
                        ui.label(bold(root.label(), 15.5));
                        let mut why = vec![format!("{cpu:.1} % CPU")];
                        if gpu >= 1.0 { why.push(format!("{gpu:.0} % GPU")); }
                        if io >= 100.0 * 1024.0 { why.push(shell::rate(io)); }
                        why.push(format!("{} memory", shell::bytes(g.ram)));
                        ui.label(muted(format!("{} on average  ·  {}", why.join("  ·  "), root.kind.name())));
                        if !root.what.is_empty() { ui.label(muted(root.what)); }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let prot = actions::protected(root);
                        if let Err(why) = &prot {
                            ui.label(muted(format!("{} Protected", ic::LOCK))).on_hover_text(why);
                        } else {
                            if ui.add(egui::Button::new(RichText::new("End").color(Color32::WHITE)).fill(DANGER).corner_radius(BTN_R).min_size(vec2(70.0, 36.0))).clicked() {
                                if members.len() > 1 { app.ask_end_group(&members) } else { app.ask_end(root) }
                            }
                            let all_eco = members.iter().all(|p| p.eco);
                            if pill(ui, &format!("{}  {}", ic::LEAF, if all_eco { "Efficiency on" } else { "Efficiency mode" }), !all_eco).clicked() {
                                app.efficiency_many(&members, !all_eco);
                            }
                        }
                        if root.kind != crate::sys::procs::Kind::App && root.group != galaxy_procinfo::Group::Essential && pill(ui, "Process diet", false)
                            .on_hover_text("Open Cosmos Settings → Process diet to stop it starting at all").clicked() {
                            open_diet(app);
                        }
                    });
                });
            });
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if pill(ui, "Open Process diet in Cosmos Settings", false).clicked() { open_diet(app); }
            ui.label(muted("Fewer things starting with Windows, every step reversible."));
        });
    });
}

pub fn open_diet(app: &mut App) {
    let exe = shell::sibling("GalaxySettings");
    if !exe.exists() { app.toast("Cosmos Settings isn't installed next to Cosmos Tasks."); return; }
    if let Err(e) = shell::launch(&exe, &["--page", "diet"]) { app.toast(e); }
}
