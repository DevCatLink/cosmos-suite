//! "Battery & memory" page: the app's own rows plus what Android says about this process.

use std::time::{Duration, Instant};

use egui::{Id, RichText, Ui};
use serde_json::{json, Value};

use crate::jvm::ui_call;
use crate::theme::*;
use crate::widgets::*;

/// Measuring memory takes a while, so the numbers are kept this long (and only renewed on a redraw).
const KEEP: Duration = Duration::from_secs(5);

pub fn screen(ui: &mut Ui, rows: &[(String, String)], note: &str) {
    let id = Id::unique("kit_debug_mem");
    let old: Option<(Instant, Value)> = ui.ctx().data(|d| d.get_temp(id));
    let m = match old {
        Some((at, v)) if at.elapsed() < KEEP => v,
        _ => {
            let v = ui_call("mem", json!({}));
            ui.ctx().data_mut(|d| d.insert_temp(id, (Instant::now(), v.clone())));
            v
        }
    };
    let mb = |k: &str| format!("{:.1} MB", m[k].as_f64().unwrap_or(0.0) / 1024.0);
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        for (k, v) in rows { row(ui, k, v); }
    });
    ui.add_space(6.0);
    section(ui, "This screen");
    card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        row(ui, "Memory now (PSS)", &mb("pss_kb"));
        row(ui, "Graphics", &mb("graphics_kb"));
        row(ui, "Native heap", &mb("native_kb"));
        row(ui, "Java heap", &mb("java_kb"));
        row(ui, "Open for", &dur(m["uptime_ms"].as_u64().unwrap_or(0) / 1000));
    });
    if !note.is_empty() { ui.add_space(6.0); muted(ui, note); }
}

fn row(ui: &mut Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(k).color(MUTED).size(15.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(egui::Label::new(RichText::new(v).size(15.0)).wrap()));
    });
}
