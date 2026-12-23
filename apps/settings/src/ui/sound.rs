//! Sound: output and input devices, master and microphone volume and mute, and every app's level
//! (Core Audio, sys/audio.rs). The default device is chosen in Windows' Sound page: Windows has no
//! documented API for that. On top, while Galaxy Buds3 Pro are connected: their own settings
//! (sys/buds.rs).

use egui::{RichText, Ui};

use super::*;
use crate::actions::{Op, Plan};
use crate::pure::buds::{self, Part, Place, Status};
use crate::sys::audio;
use crate::sys::buds::Link;
use crate::undo::Change;

const PAGE: &str = "Sound";

pub fn page(ui: &mut Ui, app: &mut App) {
    // levels change from the keyboard too: re-read every 2 s while this page is on screen
    let id = egui::Id::unique("sound-refresh");
    let now = ui.input(|i| i.time);
    if ui.ctx().data(|d| d.get_temp::<f64>(id)).is_none_or(|t| now - t > 2.0) {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        if app.vol_drag.is_none() { app.audio.refresh(); }
        app.buds.watch();
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
    buds_card(ui, app);
    let st = app.audio.get();
    section(ui, app, "Output", |ui, app| {
        if !st.loaded { skeleton(ui, 2); return; }
        devices(ui, &st.outputs, "No speakers or headphones found.");
        sep(ui);
        match st.out {
            None => { ui.label(muted("No output device.")); }
            Some((v, m)) => {
                level(ui, app, "Volume", "", false, v);
                sep(ui);
                mute(ui, app, "Mute", false, m);
            }
        }
    });
    section(ui, app, "Input", |ui, app| {
        if !st.loaded { skeleton(ui, 1); return; }
        devices(ui, &st.inputs, "No microphone found.");
        if let Some((v, m)) = st.inp {
            sep(ui);
            level(ui, app, "Microphone volume", "", true, v);
            sep(ui);
            mute(ui, app, "Mute the microphone", true, m);
        }
    });
    section(ui, app, "Volume mixer", |ui, app| {
        if !st.loaded { skeleton(ui, 2); return; }
        if st.apps.is_empty() { ui.label(muted("No app is playing sound right now.")); }
        for (i, a) in st.apps.iter().enumerate() {
            if i > 0 { sep(ui); }
            app_level(ui, app, a);
        }
        ui.horizontal(|ui| super::link(ui, "Volume mixer in Windows Settings", "ms-settings:apps-volume"));
    });
    // the app under the finger may have stopped playing: its slider is gone, so the drag ends here
    if !ui.input(|i| i.pointer.any_down()) { app.vol_drag = None; }
    section(ui, app, "More sound settings", |ui, app| {
        row(ui, "Default device", "Which speakers and microphone Windows uses.", |ui| super::link(ui, "Open in Windows Settings", "ms-settings:sound"));
        sep(ui);
        row(ui, "Sound scheme", "Windows' own sounds (notifications, errors, sign-in).", |ui| {
            if pill(ui, "Open sounds", false).clicked() {
                if let Err(e) = crate::sys::shell::launch(std::path::Path::new("control.exe"), &["mmsys.cpl,,2"]) { app.say(e); }
            }
        });
    });
}

/// The Galaxy Buds' own settings: battery, noise control, equalizer, detection, find. Nothing is
/// drawn while no Buds are connected.
fn buds_card(ui: &mut Ui, app: &mut App) {
    let b = app.buds.get();
    let Some(name) = b.name else { return };
    section(ui, app, buds::CARD, |ui, app| {
        ui.label(muted(name));
        let Some(st) = b.status else {
            if b.link == Link::Failed {
                ui.label(muted("The Buds are connected, but their settings can't be opened. Another app on this PC may be using them, such as Samsung's Galaxy Buds app. Trying again every few seconds."));
            } else if b.link == Link::Panel {
                ui.label(muted("In use by the taskbar's Sound panel right now. The controls come back here when you close it."));
            } else { skeleton(ui, 2); }
            return;
        };
        row(ui, "Battery", &wearing(&st), |ui| { ui.label(levels(&st)); });
        let none_worn = !st.worn();
        let noise = if none_worn { "Put the Buds in to use it." } else if st.both_worn() { "" } else { "Adaptive needs both earbuds in." };
        // in the order of Samsung's app; the numbers are the Buds'
        buds_choice(ui, app, &st, "noise", noise, &[0, 2, 3, 1]);
        buds_choice(ui, app, &st, "anc", "Used with ANC. 5 is the strongest.", &[0, 1, 2, 3, 4]);
        buds_choice(ui, app, &st, "ambient", "Used with Ambient. The highest is the loudest.", &[0, 1, 2, 3, 4][..st.ambient_steps()]);
        equalizer(ui, app, &st);
        buds_switch(ui, app, &st, "voice", "Turns on ambient sound and lowers the volume when you speak.");
        if st.get("voice") == Some(1) { buds_choice(ui, app, &st, "voice_end", "", &[0, 1, 2]); }
        buds_switch(ui, app, &st, "siren", "Turns on ambient sound when an emergency siren is heard.");
        buds_switch(ui, app, &st, "one_bud", "Noise control also works with only one earbud in.");
        buds_switch(ui, app, &st, "pause", "");
        sep(ui);
        let sub = if b.ringing { "The Buds are beeping. It gets louder." } else if none_worn { "The Buds beep until you stop it." } else { "Take both earbuds out first: the beep is loud." };
        row(ui, "Find my Buds", sub, |ui| ui.add_enabled_ui(b.ringing || none_worn, |ui| {
            if pill(ui, if b.ringing { "Stop" } else { "Start" }, b.ringing).clicked() { app.buds.ring(!b.ringing); }
        }));
    });
}

fn levels(st: &Status) -> String {
    let one = |n: &str, p: &Part| p.battery.map(|b| format!("{n} {b} %{}", if p.charging { " (charging)" } else { "" }));
    let v: Vec<String> = [one("Left", &st.left), one("Right", &st.right), one("Case", &st.case)].into_iter().flatten().collect();
    v.join("  ·  ")
}

fn wearing(st: &Status) -> String {
    let of = |p: &Part| match p.place { Place::Worn => "in your ear", Place::Out => "not worn", Place::Case => "in the case", Place::Away => "not connected" };
    let (l, r) = (of(&st.left), of(&st.right));
    if st.both_worn() { "Both in your ears".into() } else if l == r { format!("Both {l}") } else { format!("Left {l}, right {r}") }
}

/// Changes go through the journal like everything else, so each has its Undo.
fn buds_plan(s: &buds::Setting, cur: u8, v: u8) -> Plan {
    Plan { key: format!("buds:{}", s.id), page: PAGE, label: format!("Galaxy Buds, {}: {} → {}", s.title, s.name(cur), s.name(v)),
        changes: vec![Change::Buds { id: s.id.into(), prev: cur }], ops: vec![Op::Buds { id: s.id.into(), value: v }] }
}

fn buds_choice(ui: &mut Ui, app: &mut App, st: &Status, id: &str, sub: &str, order: &[u8]) {
    let (Some(s), Some(cur)) = (buds::setting(id), st.get(id)) else { return };
    sep(ui);
    row(ui, s.title, sub, |ui| {
        let labels: Vec<&str> = order.iter().map(|v| s.name(*v)).collect();
        if let Some(i) = segmented(ui, &labels, order.iter().position(|v| *v == cur)) {
            if order[i] != cur { app.change(buds_plan(s, cur, order[i]), ""); }
        }
        undo_chip(ui, app, &format!("buds:{id}"));
    });
}

fn buds_switch(ui: &mut Ui, app: &mut App, st: &Status, id: &str, sub: &str) {
    let (Some(s), Some(cur)) = (buds::setting(id), st.get(id)) else { return };
    sep(ui);
    row(ui, s.title, sub, |ui| {
        if switch(ui, cur == 1) { app.change(buds_plan(s, cur, 1 - cur), ""); }
        undo_chip(ui, app, &format!("buds:{id}"));
    });
}

fn equalizer(ui: &mut Ui, app: &mut App, st: &Status) {
    let (Some(s), Some(cur)) = (buds::setting("eq"), st.get("eq")) else { return };
    sep(ui);
    row(ui, s.title, if cur > 5 { "Your own curve from the phone." } else { "" }, |ui| {
        egui::ComboBox::from_id_salt("buds-eq").width(200.0).selected_text(s.name(cur)).show_ui(ui, |ui| {
            // the own curve is made on the phone: only shown while it is in use
            for v in (0..=5).chain((cur > 5).then_some(cur)) {
                if ui.selectable_label(v == cur, s.name(v)).clicked() && v != cur { app.change(buds_plan(s, cur, v), ""); }
            }
        });
        undo_chip(ui, app, "buds:eq");
    });
}

fn devices(ui: &mut Ui, list: &[audio::Device], empty: &str) {
    if list.is_empty() { ui.label(muted(empty)); return; }
    for (i, d) in list.iter().enumerate() {
        if i > 0 { sep(ui); }
        row(ui, &d.name, if d.default { "In use" } else { "" }, |ui| {
            if d.default { ui.label(RichText::new(format!("{}  Default", ic::CHECK)).color(pal().accent_text)); }
        });
    }
}

/// Master or microphone slider: applied live, one undo entry per drag (the level before it).
fn level(ui: &mut Ui, app: &mut App, title: &str, sub: &str, input: bool, cur: u8) {
    let key = if input { "volume:in" } else { "volume:out" };
    row(ui, title, sub, |ui| {
        undo_chip(ui, app, key);
        let (r, v) = live_slider(ui, key, cur);
        if (r.drag_started() || r.is_pointer_button_down_on()) && app.vol_drag.is_none() { app.vol_drag = Some((key.to_string(), cur)); }
        if r.changed() { app.audio.set_volume(input, v); }
        if r.drag_stopped() || r.clicked() {
            if let Some((k, prev)) = app.vol_drag.take() {
                if k == key && v != prev {
                    app.note_done(key, PAGE, format!("{title}: {prev} % → {v} %"), Change::Volume { input, prev });
                }
            }
        }
    });
}

fn mute(ui: &mut Ui, app: &mut App, title: &str, input: bool, on: bool) {
    let key = if input { "mute:in" } else { "mute:out" };
    row(ui, title, "", |ui| {
        if switch(ui, on) {
            app.change(Plan { key: key.into(), page: PAGE, label: format!("{title}: {} → {}", onoff(on), onoff(!on)),
                changes: vec![Change::Mute { input, prev: on }], ops: vec![Op::Mute { input, on: !on }] }, "");
        }
        undo_chip(ui, app, key);
    });
}

fn app_level(ui: &mut Ui, app: &mut App, a: &audio::AppVol) {
    let key = format!("appvol:{}", a.app);
    row(ui, &a.name, if a.mute { "Muted in Windows' mixer" } else { "" }, |ui| {
        undo_chip(ui, app, &key);
        let (r, v) = live_slider(ui, &key, a.vol);
        if (r.drag_started() || r.is_pointer_button_down_on()) && app.vol_drag.is_none() { app.vol_drag = Some((key.clone(), a.vol)); }
        if r.changed() { app.audio.set_app(&a.app, v); }
        if r.drag_stopped() || r.clicked() {
            if let Some((k, prev)) = app.vol_drag.take() {
                if k == key && v != prev {
                    app.note_done(&key, PAGE, format!("{} volume: {prev} % → {v} %", a.name), Change::AppVolume { app: a.app.clone(), prev });
                }
            }
        }
    });
}

/// A 0–100 % slider that keeps the finger's value while it's held (the device level catches up a
/// moment later, so drawing the device's value would make the thumb jump back).
fn live_slider(ui: &mut Ui, key: &str, cur: u8) -> (egui::Response, u8) {
    let id = egui::Id::unique(("live-slider", key));
    let mut f = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(cur as f32);
    ui.label(format!("{} %", f.round() as u8));
    let r = slider(ui, &mut f, 0.0..=100.0, SLIDER_W);
    if r.is_pointer_button_down_on() || r.dragged() { ui.ctx().data_mut(|d| d.insert_temp(id, f)); } else { ui.ctx().data_mut(|d| d.remove::<f32>(id)); }
    (r, f.round() as u8)
}
