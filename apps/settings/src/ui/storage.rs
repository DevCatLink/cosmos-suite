//! Storage: drives, biggest folders (background scan, drill-down), cleanup with preview.

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use egui::{RichText, Ui};

use super::*;
use crate::sys::storage::{self, Junk, Scan};
use crate::sys::{shell, suite};

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Drives", |ui, app| {
        for (n, d) in app.drives.iter().enumerate() {
            if n > 0 { sep(ui); }
            let used = d.total - d.free;
            let name = format!("{} {}{}", d.root, d.label, if d.removable { " (microSD / removable)" } else { "" });
            row(ui, &name, &format!("{} free of {}", shell::bytes(d.free), shell::bytes(d.total)), |ui| {
                let f = used as f32 / d.total.max(1) as f32;
                bar(ui, f, if f > 0.9 { DANGER } else { accent() }, 220.0);
            });
        }
        ui.horizontal(|ui| { link(ui, "Storage in Windows Settings", "ms-settings:storagesense"); });
    });
    biggest(ui, app);
    cleanup(ui, app);
}

fn open_folder(p: &std::path::Path) {
    let files = suite::app("GalaxyFiles").map(suite::exe).filter(|e| e.exists());
    match files { Some(exe) => { let _ = shell::launch(&exe, &[&p.display().to_string()]); } None => shell::open(&p.display().to_string()) }
}

fn biggest(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Biggest folders", |ui, app| {
        ui.horizontal_wrapped(|ui| {
            let home = PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\Users".into()));
            let mut roots = vec![("Your folder".to_string(), home)];
            for d in &app.drives { roots.push((d.root.clone(), PathBuf::from(&d.root))); }
            for (name, p) in roots {
                if pill(ui, &format!("Scan {name}"), false).clicked() { app.scan = Some(Scan::start(p, app.ctx.clone())); }
            }
        });
        let Some(scan) = &mut app.scan else { ui.label(muted("Runs on the efficiency cores in the background; you can keep using the app.")); return };
        let done = scan.result.lock().unwrap().is_some();
        if !done {
            let p = &scan.progress;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("{} · {} files · {}", scan.root.display(), p.files.load(Ordering::Relaxed), shell::bytes(p.bytes.load(Ordering::Relaxed))));
            });
            if pill(ui, "Stop", false).clicked() { app.scan = None; }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            return;
        }
        if scan.took.is_none() { scan.took = Some(scan.started.elapsed().as_secs_f32()); }
        let took = scan.took.unwrap_or(0.0);
        let res = scan.result.lock().unwrap();
        let nodes = res.as_ref().unwrap();
        let view = scan.view;
        let here = &nodes[view as usize];
        let path = storage::node_path(nodes, view);
        let mut go = None;
        let info = format!("{} · scanned in {took:.1} s{}", shell::bytes(here.size),
            match scan.progress.skipped.load(Ordering::Relaxed) { 0 => String::new(), n => format!(" · {n} folders not readable") });
        row(ui, &path.display().to_string(), &info, |ui| {
            if pill(ui, &format!("{} Open", ic::FOLDER), false).clicked() { open_folder(&path); }
            if here.parent != u32::MAX && pill(ui, &format!("{} Up", ic::BACK), false).clicked() { go = Some(here.parent); }
        });
        for &c in here.children.iter().take(25) {
            let n = &nodes[c as usize];
            sep(ui);
            row(ui, &format!("{}  {}", ic::FOLDER, n.name), &shell::bytes(n.size), |ui| {
                if !n.children.is_empty() && pill(ui, "Open ›", false).clicked() { go = Some(c); }
                bar(ui, n.size as f32 / here.size.max(1) as f32, accent(), 160.0);
            });
        }
        drop(res);
        if let Some(g) = go { scan.view = g; }
    });
}

fn cleanup(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Cleanup", |ui, app| {
        ui.label(muted("Only cache and temp folders. You see every file first; your documents are never touched."));
        if app.junk.is_empty() && pill(ui, "Find what can be cleaned", true).clicked() { app.find_junk(); }
        for j in Junk::ALL {
            let Some(f) = app.junk.get(&j) else { continue };
            sep(ui);
            let (total, count) = (f.total, f.files.len());
            row(ui, j.name(), &format!("{} · {} files · {}", shell::bytes(total), count, j.help()), |ui| {
                if count > 0 {
                    if pill(ui, "Delete", true).clicked() {
                        let what = if j == Junk::RecycleBin { "Empty the Recycle Bin".to_string() } else { format!("Delete {count} files ({})", shell::bytes(total)) };
                        app.confirm = Some(Confirm { title: format!("{what}?"), body: vec![format!("{}: {}", j.name(), j.help()), "This can't be undone.".into()],
                            admin: false, danger: true, button: "Delete".into(), act: Act::Clean(j) });
                    }
                    let open = app.junk_open == Some(j);
                    if pill(ui, if open { "Hide list" } else { "Review files" }, false).clicked() { app.junk_open = if open { None } else { Some(j) }; }
                }
            });
            if app.junk_open == Some(j) {
                egui::ScrollArea::vertical().id_salt(j.name()).max_height(260.0).show(ui, |ui| {
                    for (p, s) in f.files.iter().take(500) {
                        ui.horizontal(|ui| { ui.label(muted(shell::bytes(*s))); ui.add(egui::Label::new(RichText::new(p.display().to_string()).size(12.5)).truncate()); });
                    }
                    if f.files.len() > 500 { ui.label(muted(format!("…and {} more", f.files.len() - 500))); }
                });
            }
        }
        sep(ui);
        row(ui, "Delivery Optimization files", "Windows Update's peer cache. It belongs to a system service, so Windows' own Temporary files page measures and removes it.", |ui| {
            link(ui, "Open Temporary files", "ms-settings:storagesense");
        });
    });
}
