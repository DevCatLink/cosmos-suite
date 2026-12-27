//! In-stream overlay (Ctrl+Alt+Shift+S or a three-finger tap): live stats on the left, big touch
//! buttons on the right. While it is open, mouse/touch go to the overlay, not the host.
//! Also the "connecting" card and the poor-connection chip.

use egui::{Color32, RichText, Ui, pos2, vec2};

use super::*;
use crate::app::App;
use crate::config::MouseMode;
use crate::stream::input;

/// Frosted card over the stream (suite tint + 1 px white 8 % edge).
fn glass_frame(radius: u8) -> egui::Frame { egui::Frame::new().fill(GLASS).stroke(egui::Stroke::new(1.0, GLASS_EDGE)).corner_radius(radius) }

pub fn draw(ui: &mut Ui, app: &mut App) {
    let ctx = ui.ctx().clone();
    let Some(s) = &app.stream else { return };
    let screen = ctx.content_rect();
    let started = s.session.started;
    let stopping = s.session.stopping;

    if !started || stopping {
        let stage = if s.stage.is_empty() { "Connecting".to_string() } else { s.stage.clone() };
        let (title, host) = (s.title.clone(), s.host_name.clone());
        let notes = s.notes.clone();
        let mut cancel = false;
        egui::Area::new(egui::Id::unique("connecting")).fixed_pos(screen.center()).pivot(egui::Align2::CENTER_CENTER).show(&ctx, |ui| {
            egui::Frame::new().fill(bg(2)).corner_radius(R_CARD).inner_margin(32).show(ui, |ui| {
                ui.set_width(420.0);
                ui.vertical_centered(|ui| {
                    ui.label(bold(&title, 22.0));
                    ui.label(muted(format!("on {host}")));
                    ui.add_space(24.0);
                    ui.add(egui::Spinner::new().size(28.0).color(accent()));
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("{stage}…")).size(15.0));
                    for n in &notes { ui.add_space(8.0); ui.add(egui::Label::new(RichText::new(n).size(13.0).color(WARN)).wrap()); }
                    ui.add_space(16.0);
                    if !stopping && pill(ui, "Cancel", false).clicked() { cancel = true; }
                });
            });
        });
        if cancel { app.stop_stream(false); }
        return;
    }

    if s.poor && !s.overlay {
        egui::Area::new(egui::Id::unique("poor")).fixed_pos(pos2(screen.right() - 16.0, screen.top() + 16.0)).pivot(egui::Align2::RIGHT_TOP)
            .interactable(false).show(&ctx, |ui| { chip(ui, &format!("{}  Poor connection", ic::WIFI), WARN, Color32::from_rgba_premultiplied(40, 29, 6, 230)); });
    }
    if !s.overlay { return; }

    // ---- stats card
    let st = s.stats.clone();
    let pw = s.power;
    let held = s.held;
    let decoder = s.session.decoder_name();
    let set = s.settings.clone();
    let (title, host) = (s.title.clone(), s.host_name.clone());
    let elapsed = s.started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0);
    egui::Area::new(egui::Id::unique("stats")).fixed_pos(pos2(screen.left() + 20.0, screen.top() + 20.0)).show(&ctx, |ui| {
        glass_frame(R_CARD).inner_margin(egui::Margin::symmetric(24, 16)).show(ui, |ui| {
            ui.set_width(420.0);
            ui.label(bold(&title, 18.0));
            ui.label(muted(format!("{host}  ·  {}:{:02} streamed", elapsed / 60, elapsed % 60)));
            ui.add_space(8.0);
            let line = |ui: &mut Ui, k: &str, v: String| { ui.horizontal(|ui| { ui.add_sized([120.0, 24.0], egui::Label::new(muted(k))); ui.label(RichText::new(v).size(15.0)); }); };
            // the plain-words summary; the raw numbers are under "Details"
            let delay = if st.e2e_ms > 0.0 { st.e2e_ms + st.rtt_ms as f32 / 2.0 + st.host_ms } else { st.rtt_ms as f32 };
            line(ui, "Picture", format!("{}p · {:.0} fps", set.height, st.fps_out));
            line(ui, "Speed", format!("{:.0} Mbit/s", st.mbps));
            line(ui, "Delay", format!("about {:.0} ms", delay));
            line(ui, "Lost", format!("{:.1} %", st.net_loss_pct));
            // (a desktop PC has no battery: no line)
            if let Some(p) = pw.percent {
                let draw = pw.draw_mw.map(|m| format!(" · using {:.1} W", m as f32 / 1000.0)).unwrap_or_default();
                line(ui, "Battery", if pw.on_battery { format!("{p} %{draw}") } else { format!("{p} % · plugged in") });
            }
            egui::CollapsingHeader::new(muted("Details")).id_salt("stats-details").show(ui, |ui| {
                let d = |ui: &mut Ui, k: &str, v: String| { ui.horizontal(|ui| { ui.add_sized([118.0, 18.0], egui::Label::new(muted(k))); ui.label(RichText::new(v).size(13.0).monospace()); }); };
                d(ui, "Decoder", decoder.clone());
                d(ui, "Frames", format!("{:.0} shown / {:.0} received", st.fps_out, st.fps_in));
                d(ui, "Round trip", format!("{} ms ±{}", st.rtt_ms, st.rtt_var_ms));
                d(ui, "Host encode", format!("{:.1} ms", st.host_ms));
                d(ui, "Decode", format!("{:.1} ms (p95 {:.1})", st.decode_p50, st.decode_p95));
                d(ui, "Render", format!("{:.1} ms · queue {}", st.render_ms, st.queue));
                d(ui, "Receive→screen", format!("{:.1} ms", st.e2e_ms));
                d(ui, "Lost frames", format!("{} now, {} fixed by FEC", st.net_dropped, st.fec_recovered));
                d(ui, "Dropped", format!("{} total ({} pacing)", st.dropped_total, st.pacing_dropped));
                d(ui, "Audio", format!("{} ms queued · {} gaps", st.audio_ms, st.audio_underruns));
                d(ui, "Notifications", if held { "held while you play".into() } else { "may appear".to_string() });
            });
            if pw.throttled { ui.label(RichText::new(format!("{}  This device is hot and slowing down. Choose Battery quality if it stutters.", ic::WARN)).color(WARN).size(13.0)); }
            if pw.on_battery && pw.percent.is_some_and(|p| p < 20) { ui.label(RichText::new(format!("{}  Battery below 20 %", ic::BATTERY)).color(WARN).size(13.0)); }
        });
    });

    // ---- action buttons
    let record = crate::sys::shell::sibling("GalaxyRecord").exists();
    let capture = input::capture_system();
    let rel = input::mouse_mode() == Some(MouseMode::Relative);
    let fs = s.fullscreen;
    let mut act: Option<u8> = None;
    egui::Area::new(egui::Id::unique("actions")).fixed_pos(pos2(screen.right() - 20.0, screen.top() + 20.0)).pivot(egui::Align2::RIGHT_TOP).show(&ctx, |ui| {
        glass_frame(R_CARD).inner_margin(12).show(ui, |ui| {
            ui.set_width(250.0);
            let b = |ui: &mut Ui, icon: &str, t: &str, primary: bool| {
                let (fill, col) = if primary { (accent(), pal().on_accent) } else { (bg(3), TEXT) };
                ui.add(egui::Button::new(RichText::new(format!("{icon}   {t}")).size(15.0).color(col)).fill(fill).corner_radius(PILL).min_size(vec2(226.0, 48.0)))
            };
            if b(ui, ic::PLAY, "Back to the game", true).clicked() { act = Some(0); }
            if b(ui, ic::KEYBOARD, "Keyboard", false).clicked() { act = Some(1); }
            if b(ui, ic::PASTE, "Type copied text", false).clicked() { act = Some(9); }
            if b(ui, ic::CLOSE, "Disconnect", false).clicked() { act = Some(7); }
            egui::CollapsingHeader::new(RichText::new("More").size(14.5).color(pal().accent_text)).id_salt("overlay-more").show(ui, |ui| {
                if b(ui, ic::MOUSE, if rel { "Mouse: games" } else { "Mouse: desktop" }, false).clicked() { act = Some(2); }
                if b(ui, ic::KEY, if capture { "Win key: to the PC" } else { "Win key: this device" }, false).clicked() { act = Some(3); }
                if b(ui, if fs { ic::WINDOW } else { ic::FULLSCREEN }, if fs { "Window" } else { "Full screen" }, false).clicked() { act = Some(4); }
                if record {
                    if b(ui, ic::RECORD, "Record", false).clicked() { act = Some(5); }
                    if b(ui, ic::CAMERA, "Screenshot", false).clicked() { act = Some(6); }
                }
                if ui.add(egui::Button::new(RichText::new(format!("{}   Quit game and disconnect", ic::STOP)).size(15.0).color(DANGER))
                    .fill(bg(3)).corner_radius(PILL).min_size(vec2(226.0, 48.0))).clicked() { act = Some(8); }
            });
        });
    });
    egui::Area::new(egui::Id::unique("hint")).fixed_pos(pos2(screen.center().x, screen.bottom() - 18.0)).pivot(egui::Align2::CENTER_BOTTOM)
        .interactable(false).show(&ctx, |ui| {
            glass_frame(255).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
                ui.label(muted("Three-finger tap or Ctrl+Alt+Shift+S closes this · Ctrl+Alt+Shift+Q disconnects"));
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) { act = Some(0); }
    match act {
        Some(0) => app.set_overlay(false),
        Some(1) => { app.set_overlay(false); crate::sys::osk::toggle(); }
        Some(2) => app.input_action(input::Action::ToggleMouseMode),
        Some(3) => {
            let on = !input::capture_system();
            input::set_capture_system(on);
            app.input_action(input::Action::CaptureChanged(on));
        }
        Some(4) => app.input_action(input::Action::ToggleFullscreen),
        Some(5) => { app.set_overlay(false); crate::sys::shell::launch_sibling("GalaxyRecord", &["--toggle"]); }
        Some(6) => { app.set_overlay(false); crate::sys::shell::launch_sibling("GalaxyRecord", &["--screenshot", "--window"]); }
        Some(9) => { app.set_overlay(false); app.input_action(input::Action::Paste); }
        Some(7) => app.stop_stream(false),
        Some(8) => app.stop_stream(true),
        _ => {}
    }
}
