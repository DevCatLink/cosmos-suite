//! Settings window (Cosmos Studio simplicity rule): a short list of switches — quality, sound,
//! microphone, taps, webcam, countdown, instant replay — and everything else behind "More settings".

use egui::{Color32, RichText, vec2};

use super::{bold, pal, segmented, switch};
use crate::config::{Backdrop, CamSize, Config, Hotkey, Preset, SuiteLook, TargetMode};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyFor { Record, Shot, Replay, Draw }

pub struct SettingsState {
    /// Which shortcut is waiting for a key press.
    pub recording: Option<KeyFor>,
    pub notes: Vec<(KeyFor, String)>,
    pub mics: Vec<(String, String)>,
    pub cams: Vec<(String, String)>,
    pub autostart: bool,
    pub videos: std::path::PathBuf,
    pub shots: std::path::PathBuf,
    /// Last measured: was the yellow border hidden?
    pub border_note: Option<String>,
    /// "More settings" is open.
    pub more: bool,
    /// Inside Cosmos Taskbar (it starts with Windows; no separate switch).
    pub hosted: bool,
    /// This PC has a battery (a desktop PC hides the battery switches).
    pub battery: bool,
}

pub enum Cmd { RecordKey(Option<KeyFor>), Open(std::path::PathBuf), RestartToUpdate }

pub fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(16.0);
    // One UI section title: 13/600 in the secondary colour, aligned with the card's text
    ui.horizontal(|ui| { ui.add_space(20.0); ui.label(bold(title, 13.0).color(pal().muted)); });
    ui.add_space(4.0);
    super::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// A row (≥ 52 px): title (+ one muted line) on the left, the control on the right. The control
/// is laid out first, so a long detail wraps instead of pushing the control off the card.
pub fn row(ui: &mut egui::Ui, title: &str, detail: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 52.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_min_height(52.0);
        control(ui);
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
            // a title alone sits level with its control
            ui.add_space(if detail.is_empty() { 16.0 } else { 6.0 });
            ui.add(egui::Label::new(RichText::new(title).size(15.0)).wrap());
            if !detail.is_empty() { ui.add(egui::Label::new(RichText::new(detail).color(pal().muted).size(13.0)).wrap()); }
            ui.add_space(6.0);
        });
    });
}

pub fn toggle(ui: &mut egui::Ui, title: &str, detail: &str, v: &mut bool) {
    row(ui, title, detail, |ui| { switch(ui, v); });
}

pub fn device_combo(ui: &mut egui::Ui, id: &str, value: &mut Option<String>, list: &[(String, String)], default: &str) {
    let current = value.as_ref().and_then(|v| list.iter().find(|(i, _)| i == v)).map(|(_, n)| n.clone()).unwrap_or_else(|| default.to_string());
    egui::ComboBox::from_id_salt(id).width(230.0).selected_text(current).show_ui(ui, |ui| {
        ui.selectable_value(value, None, default);
        for (i, n) in list { ui.selectable_value(value, Some(i.clone()), n); }
    });
}

pub fn ui(ui: &mut egui::Ui, cfg: &mut Config, look: &mut SuiteLook, st: &mut SettingsState, active: [Option<Hotkey>; 4],
          upd: Option<&mut galaxy_update::ui::Updater>) -> Vec<Cmd> {
    let p = pal();
    let mut out = Vec::new();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
      egui::Frame::new().inner_margin(egui::Margin { left: 24, right: 24, top: 16, bottom: 24 }).show(ui, |ui| {
        // content width capped and centred (a maximised window never stretches the cards)
        let w = ui.available_width().min(720.0);
        let pad = ((ui.available_width() - w) / 2.0).max(0.0);
        ui.horizontal(|ui| { ui.add_space(pad); ui.vertical(|ui| { ui.set_width(w);
        ui.label(bold("Cosmos Record", 28.0));
        ui.label(RichText::new("Screen recorder").color(p.muted).size(13.0));

        // ---- the short list: what most people ever need ----
        section(ui, "Recording", |ui| {
            ui.add_space(4.0);
            ui.label(RichText::new("Quality").size(15.0));
            ui.add_space(4.0);
            for pr in Preset::ALL {
                let sel = cfg.preset == pr;
                let fill = if sel { p.accent_bg } else { super::RAISED };
                let resp = egui::Frame::new().fill(fill).corner_radius(16).inner_margin(egui::Margin::symmetric(16, 12))
                    .stroke(egui::Stroke::new(1.0, if sel { p.accent } else { Color32::TRANSPARENT })).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(pr.name()).size(15.0).color(if sel { p.accent_text } else { p.text }));
                            ui.label(RichText::new(pr.plain()).size(13.0).color(p.muted));
                        });
                    }).response.interact(egui::Sense::click());
                if resp.on_hover_text(pr.detail()).clicked() { cfg.preset = pr; }
            }
            ui.add_space(8.0);
            toggle(ui, "Sound from this PC", "Everything you hear", &mut cfg.system_audio);
            toggle(ui, "Microphone", "Your voice", &mut cfg.mic);
            toggle(ui, "Show taps", "A ripple where you tap or click", &mut cfg.taps);
            toggle(ui, "Webcam bubble", "You, in a round bubble you can drag", &mut cfg.webcam);
            row(ui, "Countdown", "", |ui| { segmented(ui, &mut cfg.countdown, &[(0, "Off"), (3, "3 s"), (5, "5 s")]); });
            toggle(ui, "Instant replay", "Save the last moments with Ctrl + Shift + B", &mut cfg.replay);
            row(ui, "Your videos", "", |ui| {
                if ui.add(egui::Button::new("Open folder").fill(super::RAISED).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked() { out.push(Cmd::Open(st.videos.clone())); }
            });
        });

        ui.add_space(8.0);
        let label = if st.more { "Hide more settings" } else { "More settings" };
        if ui.add(egui::Button::new(RichText::new(label).color(p.accent_text).size(15.0)).frame(false).min_size(vec2(0.0, 44.0))).clicked() { st.more = !st.more; }
        if !st.more { return; }

        // ---- More settings ----
        section(ui, "Recording", |ui| {
            if st.battery { toggle(ui, "Battery saver on battery", "30 fps while unplugged", &mut cfg.battery_saver_on_battery); }
            row(ui, "The shortcut records", "", |ui| {
                segmented(ui, &mut cfg.target, &[(TargetMode::Screen, "Full screen"), (TargetMode::Region, "Region"), (TargetMode::Window, "Window")]);
            });
            toggle(ui, "Show the mouse pointer", "", &mut cfg.cursor);
            let detail = st.border_note.clone().unwrap_or_else(|| "No coloured frame around what is recorded".into());
            toggle(ui, "Hide the capture border", &detail, &mut cfg.hide_border);
        });

        section(ui, "Sound", |ui| {
            toggle(ui, "Only the app's sound for windows", "No other apps' sounds when recording one window", &mut cfg.app_audio);
            row(ui, "Microphone", "", |ui| { device_combo(ui, "mic", &mut cfg.mic_device, &st.mics, "Windows default"); });
            row(ui, "Microphone volume", "", |ui| { ui.add(egui::Slider::new(&mut cfg.mic_gain, 0.5..=3.0).custom_formatter(|v, _| format!("{:.0} %", v * 100.0))); });
            toggle(ui, "Noise suppression", "Takes fans and other noise out of your voice", &mut cfg.denoise);
            toggle(ui, "Quiet between sentences", "Keeps keyboard and room noise out", &mut cfg.noise_gate);
            if cfg.noise_gate {
                row(ui, "Sensitivity", "", |ui| { ui.add(egui::Slider::new(&mut cfg.gate_db, -70.0..=-20.0).suffix(" dB")); });
            }
            toggle(ui, "Voice on its own track", "Edit your voice separately in Cosmos Studio", &mut cfg.mic_track);
        });

        section(ui, "On screen", |ui| {
            toggle(ui, "Show keys you press", "", &mut cfg.keys);
            ui.label(RichText::new(format!("{}  Everything you type appears in the video, including passwords. Turn it off before typing anything private.", super::ic::WARNING))
                .color(super::WARN).size(13.0));
            ui.add_space(6.0);
            row(ui, "Camera", "", |ui| { device_combo(ui, "cam", &mut cfg.cam_device, &st.cams, "First camera"); });
            row(ui, "Bubble size", "", |ui| { segmented(ui, &mut cfg.cam_size, &[(CamSize::Small, "S"), (CamSize::Medium, "M"), (CamSize::Large, "L")]); });
            toggle(ui, "Mirror the camera", "", &mut cfg.cam_mirror);
        });

        section(ui, "Instant replay", |ui| {
            row(ui, "Length", "", |ui| { segmented(ui, &mut cfg.replay_secs, &[(30, "30 s"), (60, "60 s"), (90, "90 s"), (120, "120 s")]); });
            // 8 Mbit/s video + 160 kbit/s audio, plus up to one extra keyframe interval
            let mb = (8_000.0 + 160.0) / 8.0 / 1024.0 * (cfg.replay_secs as f64 + 2.0);
            ui.label(RichText::new(format!("Uses about {mb:.0} MB of memory while on.")).color(p.muted).size(13.0));
            if st.battery { toggle(ui, "Keep it on when unplugged", "", &mut cfg.replay_on_battery); }
        });

        section(ui, "Screenshots", |ui| {
            toggle(ui, "Also copy to the clipboard", "", &mut cfg.shot_clipboard);
            row(ui, "Your screenshots", "", |ui| {
                if ui.add(egui::Button::new("Open folder").fill(super::RAISED).corner_radius(255).min_size(vec2(0.0, 36.0))).clicked() { out.push(Cmd::Open(st.shots.clone())); }
            });
        });

        section(ui, "Shortcuts", |ui| {
            for (k, title, hk, act) in [
                (KeyFor::Record, "Start / stop recording", cfg.hotkey_record, active[0]),
                (KeyFor::Shot, "Screenshot", cfg.hotkey_shot, active[1]),
                (KeyFor::Replay, "Save instant replay", cfg.hotkey_replay, active[2]),
                (KeyFor::Draw, "Draw while recording", cfg.hotkey_draw, active[3]),
            ] {
                let waiting = st.recording == Some(k);
                let detail = st.notes.iter().find(|(f, _)| *f == k).map(|(_, n)| n.clone())
                    .unwrap_or_else(|| if act.is_some() || (k == KeyFor::Replay && !cfg.replay) || k == KeyFor::Draw { String::new() } else { "Not active".into() });
                row(ui, title, &detail, |ui| {
                    let label = if waiting { "Press keys… (Esc cancels)".to_string() } else { hk.label() };
                    let b = egui::Button::new(RichText::new(label).color(if waiting { p.on_accent } else { p.text }))
                        .fill(if waiting { p.accent } else { super::RAISED }).corner_radius(255).min_size(vec2(150.0, 36.0));
                    if ui.add(b).clicked() { out.push(Cmd::RecordKey(if waiting { None } else { Some(k) })); }
                });
            }
        });

        section(ui, "General", |ui| {
            if !st.hosted { toggle(ui, "Start with Windows", "Waits quietly until you record", &mut st.autostart); }
            row(ui, "Window background", "All Cosmos Suite apps", |ui| {
                let mut b = look.backdrop;
                if segmented(ui, &mut b, &Backdrop::ALL.map(|b| (b, b.name()))) { look.backdrop = b; }
            });
        });

        if let Some(u) = upd {
            ui.add_space(16.0);
            if u.settings_card(ui) { out.push(Cmd::RestartToUpdate); }
        }
        }); });
      });
    });
    out
}
