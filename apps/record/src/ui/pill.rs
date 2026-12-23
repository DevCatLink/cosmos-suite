//! The floating toolbar, like One UI's screen-recorder pill, kept simple: before recording it picks
//! what to record (screen, region, window) and sound/microphone, then one big record button; while
//! recording it shows the time with pause, stop, microphone and drawing (plus the webcam button
//! when the bubble is switched on in Settings). Everything else lives in Settings. Drag the grip to move it. It is excluded from capture,
//! so it never appears in the video.

use egui::{Align, Color32, Layout, RichText, Stroke, UiBuilder, vec2};

use super::{ic, item_fill, pal, record_button, round};
use crate::config::TargetMode;

pub const PENS: [Color32; 5] = [
    Color32::from_rgb(0xff, 0x45, 0x3a),
    Color32::from_rgb(0xff, 0xd6, 0x0a),
    Color32::from_rgb(0x3e, 0x91, 0xff),
    Color32::from_rgb(0x30, 0xd1, 0x58),
    Color32::WHITE,
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Idle, Countdown(u32), Recording }

pub struct PillState {
    pub mode: Mode,
    pub target: TargetMode,
    pub sound: bool,
    pub mic: bool,
    pub cam: bool,
    /// The webcam bubble is switched on in Settings (only then the toolbar shows its button).
    pub cam_available: bool,
    pub paused: bool,
    pub elapsed: f64,
    pub drawing: bool,
    pub pen: usize,
    /// The instant-replay buffer is running (offer "save replay").
    pub replay: bool,
    /// A short note next to the time ("30 fps", "Paused: screen locked").
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Record, Stop, Pause(bool), Mic(bool), Sound(bool), Cam(bool), Draw(bool), Pen(usize), UndoDrawing, ClearDrawing,
    Screenshot, Studio, Target(TargetMode), Settings, Close, DragStart, Drag, SaveReplay,
}

/// Transparent margin around the toolbar for its shadow (points).
pub const M: f32 = 12.0;

/// Window size in points for the current content (the window is resized to it).
pub fn size(st: &PillState) -> (f32, f32) {
    let (w, h) = inner_size(st);
    (w + 2.0 * M, h + 2.0 * M)
}

fn inner_size(st: &PillState) -> (f32, f32) {
    let h = 64.0;
    let w = match st.mode {
        Mode::Idle => 36.0 + 3.0 * 52.0 + 14.0 + 2.0 * 52.0 + 14.0 + 56.0 + 52.0 * (4.0 + st.replay as u8 as f32) + 16.0,
        Mode::Countdown(_) => 280.0,
        Mode::Recording => 36.0 + 120.0 + 4.0 * 52.0 + if st.cam_available { 52.0 } else { 0.0 } + if st.replay { 52.0 } else { 0.0 } + 16.0,
    };
    (w, if st.drawing && st.mode == Mode::Recording { h + 8.0 + 48.0 } else { h })
}

fn sep(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(6.0, 28.0), egui::Sense::hover());
    ui.painter().line_segment([r.center_top(), r.center_bottom()], Stroke::new(1.0, pal().line));
}

pub fn ui(ui: &mut egui::Ui, st: &PillState) -> Vec<Cmd> {
    let p = pal();
    let mut out = Vec::new();
    let full = ui.max_rect();
    // the window has a transparent margin for the shadow; the bar is a frosted pill inside it
    let bar = egui::Rect::from_min_size(full.min + vec2(M, M), vec2(full.width() - 2.0 * M, 64.0));
    super::surface(ui.painter(), bar, 32.0, true);
    ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        // grip: drag the toolbar
        let (g, resp) = ui.allocate_exact_size(vec2(22.0, 44.0), egui::Sense::drag());
        ui.painter().text(g.center(), egui::Align2::CENTER_CENTER, ic::GRIP, egui::FontId::proportional(16.0), p.muted);
        drag(&resp, &mut out);
        match st.mode {
            Mode::Idle => idle(ui, st, &mut out),
            Mode::Countdown(n) => {
                let (r, resp) = ui.allocate_exact_size(vec2(170.0, 44.0), egui::Sense::drag());
                ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, format!("Recording in {n}…"), egui::FontId::proportional(16.0), p.text);
                drag(&resp, &mut out);
                if round(ui, ic::CLOSE, false, "Cancel").clicked() { out.push(Cmd::Stop); }
            }
            Mode::Recording => recording(ui, st, &mut out),
        }
    });
    if st.drawing && st.mode == Mode::Recording {
        let row = egui::Rect::from_min_size(bar.left_bottom() + vec2(0.0, 8.0), vec2(bar.width(), 48.0));
        super::surface(ui.painter(), row, 24.0, true);
        ui.scope_builder(UiBuilder::new().max_rect(row.shrink2(vec2(16.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (i, c) in PENS.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::click());
                ui.painter().circle_filled(r.center(), 12.0, *c);
                if st.pen == i { ui.painter().circle_stroke(r.center(), 15.0, Stroke::new(2.0, p.text)); }
                if resp.clicked() { out.push(Cmd::Pen(i)); }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Done").color(p.on_accent)).fill(p.accent).corner_radius(255).min_size(vec2(64.0, 32.0))).clicked() {
                    out.push(Cmd::Draw(false));
                }
                for (glyph, tip, cmd) in [(ic::DELETE, "Clear", Cmd::ClearDrawing), (ic::UNDO, "Undo", Cmd::UndoDrawing)] {
                    if ui.add(egui::Button::new(glyph).fill(item_fill()).corner_radius(255).min_size(vec2(32.0, 32.0))).on_hover_text(tip).clicked() { out.push(cmd); }
                }
            });
        });
    }
    out
}

fn drag(resp: &egui::Response, out: &mut Vec<Cmd>) {
    if resp.drag_started() { out.push(Cmd::DragStart); }
    if resp.dragged() { out.push(Cmd::Drag); }
}

fn idle(ui: &mut egui::Ui, st: &PillState, out: &mut Vec<Cmd>) {
    for (t, glyph, tip) in [(TargetMode::Screen, ic::FULLSCREEN, "Full screen"), (TargetMode::Region, ic::REGION, "Region"), (TargetMode::Window, ic::WINDOW, "Window")] {
        if round(ui, glyph, st.target == t, tip).clicked() { out.push(Cmd::Target(t)); }
    }
    sep(ui);
    if round(ui, if st.sound { ic::VOLUME } else { ic::MUTE }, st.sound, "Sound from this PC").clicked() { out.push(Cmd::Sound(!st.sound)); }
    if round(ui, ic::MIC, st.mic, "Microphone").clicked() { out.push(Cmd::Mic(!st.mic)); }
    sep(ui);
    if record_button(ui, false).on_hover_text("Start recording").clicked() { out.push(Cmd::Record); }
    if round(ui, ic::CAMERA, false, "Screenshot").clicked() { out.push(Cmd::Screenshot); }
    if st.replay && round(ui, ic::REPLAY, false, "Save the instant replay").clicked() { out.push(Cmd::SaveReplay); }
    if round(ui, ic::BIG, false, "Big picture: scenes and live streaming").clicked() { out.push(Cmd::Studio); }
    if round(ui, ic::SETTINGS, false, "More options").clicked() { out.push(Cmd::Settings); }
    if round(ui, ic::CLOSE, false, "Close").clicked() { out.push(Cmd::Close); }
}

fn recording(ui: &mut egui::Ui, st: &PillState, out: &mut Vec<Cmd>) {
    let p = pal();
    // time (also a drag handle)
    let (r, resp) = ui.allocate_exact_size(vec2(112.0, 44.0), egui::Sense::drag());
    let blink = st.paused || (ui.input(|i| i.time) % 1.0) < 0.6;
    let dot = if st.paused { p.muted } else { p.accent };
    if blink { ui.painter().circle_filled(r.left_center() + vec2(7.0, 0.0), 6.0, dot); }
    let time = super::clock(st.elapsed);
    let y = if st.note.is_some() { -7.0 } else { 0.0 };
    ui.painter().text(r.left_center() + vec2(20.0, y), egui::Align2::LEFT_CENTER, time, egui::FontId::new(18.0, egui::FontFamily::Name("bold".into())), p.text);
    if let Some(n) = &st.note {
        ui.painter().text(r.left_center() + vec2(20.0, 11.0), egui::Align2::LEFT_CENTER, n, egui::FontId::proportional(11.0), p.muted);
    }
    drag(&resp, out);
    if round(ui, if st.paused { ic::PLAY } else { ic::PAUSE }, false, if st.paused { "Resume" } else { "Pause" }).clicked() { out.push(Cmd::Pause(!st.paused)); }
    if super::round_colored(ui, ic::STOP, p.accent, p.on_accent, "Stop and save").clicked() { out.push(Cmd::Stop); }
    if round(ui, ic::MIC, st.mic, "Microphone").clicked() { out.push(Cmd::Mic(!st.mic)); }
    if st.cam_available && round(ui, ic::WEBCAM, st.cam, "Webcam bubble").clicked() { out.push(Cmd::Cam(!st.cam)); }
    if round(ui, ic::PEN, st.drawing, "Draw on the screen").clicked() { out.push(Cmd::Draw(!st.drawing)); }
    if st.replay && round(ui, ic::REPLAY, false, "Save the instant replay").clicked() { out.push(Cmd::SaveReplay); }
    // the blinking dot and the clock
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(if st.paused { 1000 } else { 400 }));
}

