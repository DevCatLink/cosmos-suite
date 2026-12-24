//! Bluetooth & devices: the Bluetooth radio, paired devices with Remove (asks first), mouse and
//! keyboard settings (SystemParametersInfo, sys/input.rs) and links for touchpad, typing, pen and
//! printers (Windows has no documented API for the touchpad settings).

use egui::Ui;

use super::*;
use crate::actions::{Op, Plan};
use crate::sys::{input, pointers};
use crate::undo::Change;

const PAGE: &str = "Bluetooth & devices";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Bluetooth", |ui, app| {
        super::network::radio_rows(ui, app, &["bluetooth"], PAGE);
        sep(ui);
        row(ui, "Add a device", "Pair headphones, a mouse, a keyboard or a pen.", |ui| link(ui, "Open in Windows Settings", "ms-settings:bluetooth"));
    });
    section(ui, app, "Paired devices", |ui, app| {
        let Some(list) = app.bt.clone() else { skeleton(ui, 2); return };
        if list.is_empty() { ui.label(muted("Nothing is paired yet.")); }
        for (i, d) in list.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, &d.name, if d.le { "Bluetooth LE" } else { "Bluetooth" }, |ui| {
                if ui.add(egui::Button::new(egui::RichText::new("Remove").size(14.0).color(DANGER)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                    app.confirm = Some(Confirm { title: format!("Remove \"{}\"?", d.name),
                        body: vec![format!("\"{}\" is unpaired from this PC. To use it again, put it in pairing mode and add it. This can't be undone.", d.name)],
                        admin: false, danger: true, button: "Remove".into(), act: Act::Unpair(d.id.clone(), d.name.clone()) });
                }
            });
        }
    });
    section(ui, app, "Mouse", |ui, app| {
        slider_row(ui, app, "mouse_speed", "Pointer speed");
        sep(ui);
        pointers_row(ui, app);
        sep(ui);
        choice_row(ui, app, "swap_buttons", "Primary mouse button", &[(0, "Left"), (1, "Right")]);
        sep(ui);
        choice_row(ui, app, "wheel_lines", "Lines to scroll at a time", &[(1, "1"), (3, "3"), (5, "5"), (8, "8"), (12, "12")]);
        sep(ui);
        row(ui, "Touchpad", "Taps, scrolling and gestures (no documented API: Windows Settings).", |ui| link(ui, "Open in Windows Settings", "ms-settings:devices-touchpad"));
    });
    section(ui, app, "Keyboard", |ui, app| {
        choice_row(ui, app, "key_delay", "Repeat delay", &[(0, "Short"), (1, "Medium"), (2, "Long"), (3, "Longest")]);
        sep(ui);
        slider_row(ui, app, "key_speed", "Repeat rate");
    });
    section(ui, app, "More", |ui, _app| {
        let links = [("Typing", "Touch keyboard, suggestions, autocorrect.", "ms-settings:typing"),
            ("Pen & Windows Ink", "Pen buttons and handwriting.", "ms-settings:pen"),
            ("Printers & scanners", "", "ms-settings:printers")];
        for (i, (t, s, uri)) in links.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, t, s, |ui| link(ui, "Open in Windows Settings", uri));
        }
    });
}

fn plan(id: &str, title: &str, cur: i64, v: i64, show: impl Fn(i64) -> String) -> Plan {
    Plan { key: format!("input:{id}"), page: PAGE, label: format!("{title}: {} → {}", show(cur), show(v)),
        changes: vec![Change::Input { id: id.into(), prev: cur }], ops: vec![Op::Input { id: id.into(), value: v }] }
}

/// The Cosmos mouse pointers. Off means back to the pointers from before.
fn pointers_row(ui: &mut Ui, app: &mut App) {
    const KEY: &str = "pointers";
    let on = pointers::on();
    row(ui, "Cosmos pointers", "Black, rounded mouse pointers with a white edge, in Windows and all apps. Off brings your earlier pointers back.", |ui| {
        if switch(ui, on) {
            if on && app.journal.find(KEY).is_some() {
                app.undo_key(KEY);
            } else {
                app.change(Plan { key: KEY.into(), page: PAGE, label: format!("Cosmos pointers: {} → {}", onoff(on), onoff(!on)),
                    changes: vec![Change::Pointers { prev: pointers::current() }], ops: vec![Op::Pointers(!on)] }, "");
            }
        }
    });
}

/// A slider that applies when it's let go (one undo entry).
fn slider_row(ui: &mut Ui, app: &mut App, id: &'static str, title: &str) {
    let (Some(s), Some(cur)) = (input::setting(id), input::get(id)) else { return };
    row(ui, title, s.help, |ui| {
        undo_chip(ui, app, &format!("input:{id}"));
        let tid = egui::Id::unique(("input", id));
        let mut f = ui.ctx().data(|d| d.get_temp::<f32>(tid)).unwrap_or(cur as f32);
        ui.label(format!("{}", f.round() as i64));
        let r = slider(ui, &mut f, s.min as f32..=s.max as f32, SLIDER_W);
        if r.changed() { ui.ctx().data_mut(|d| d.insert_temp(tid, f)); }
        if r.drag_stopped() || (r.clicked() && !r.dragged()) {
            ui.ctx().data_mut(|d| d.remove::<f32>(tid));
            let v = f.round() as i64;
            if v != cur { app.change(plan(id, title, cur, v, |x| x.to_string()), ""); }
        }
    });
}

fn choice_row(ui: &mut Ui, app: &mut App, id: &'static str, title: &str, opts: &[(i64, &str)]) {
    let (Some(s), Some(cur)) = (input::setting(id), input::get(id)) else { return };
    let sel = opts.iter().position(|o| o.0 == cur);
    row(ui, title, s.help, |ui| {
        undo_chip(ui, app, &format!("input:{id}"));
        let labels: Vec<&str> = opts.iter().map(|o| o.1).collect();
        if let Some(i) = segmented(ui, &labels, sel) {
            if Some(i) != sel {
                let names: Vec<(i64, String)> = opts.iter().map(|o| (o.0, o.1.to_string())).collect();
                app.change(plan(id, title, cur, opts[i].0, move |x| names.iter().find(|n| n.0 == x).map(|n| n.1.clone()).unwrap_or_else(|| x.to_string())), "");
            }
        }
    });
}
