//! Per-host stream settings and app-wide settings.

use egui::{RichText, Ui};

use super::*;
use crate::app::{App, Dialog, Screen};
use crate::config::{Audio, Codec, MouseMode, PRESETS, TouchMode};

pub fn host_page(ui: &mut Ui, app: &mut App, i: usize) {
    if i >= app.hosts.len() { app.open(Screen::Hosts); return; }
    let name = app.hosts[i].name.clone();
    let back = title_bar(ui, true, "Stream settings", &name, |_| {});
    if back { app.open(Screen::Apps(i)); return; }
    let hevc_ok = app.hevc_ok;
    // what the gaming PC can encode, once it has answered (Sunshine reports AV1 there)
    let host_av1 = app.rt[i].info.as_ref().filter(|x| x.codec_support != 0).map(|x| x.codec_support & AV1_MODES != 0);
    let screen = app.screen_px;
    let before = app.hosts[i].stream.clone();
    let s = &mut app.hosts[i].stream;
    let mut act = None;
    egui::ScrollArea::vertical().id_salt("stream-settings").auto_shrink([false, false]).show(ui, |ui| column(ui, 760.0, |ui| {
        header(ui, "Picture");
        card(ui, |ui| {
            let mut names: Vec<&str> = PRESETS.iter().map(|p| p.name).collect();
            names.push("Custom");
            let cur = s.preset().unwrap_or(PRESETS.len());
            row_below(ui, "Quality", PRESETS.get(cur).map(|p| p.hint).unwrap_or("Your own mix (More settings)"), |ui| {
                if let Some(k) = segmented(ui, &names, Some(cur)) { if k < PRESETS.len() { s.apply_preset(k); } }
            });
            divider(ui);
            row(ui, "Full screen", "", |ui| { if switch(ui, s.fullscreen) { s.fullscreen = !s.fullscreen; } });
        });
        header(ui, "Controls");
        card(ui, |ui| {
            row_below(ui, "Mouse", "Games: mouse captured. Desktop: pointer goes where you point.", |ui| {
                if let Some(k) = segmented(ui, &["Games", "Desktop"], Some(if s.mouse == MouseMode::Relative { 0 } else { 1 })) {
                    s.mouse = if k == 0 { MouseMode::Relative } else { MouseMode::Absolute };
                }
            });
            divider(ui);
            row_below(ui, "Touchscreen", "Trackpad: drag to move, tap to click. Direct: tap where you click.", |ui| {
                let cur = match s.touch { TouchMode::Trackpad => 0, TouchMode::Direct => 1, TouchMode::Native => 2 };
                if let Some(k) = segmented(ui, &["Trackpad", "Direct", "Multi-touch"], Some(cur)) {
                    s.touch = [TouchMode::Trackpad, TouchMode::Direct, TouchMode::Native][k];
                }
            });
        });
        ui.add_space(16.0);
        egui::CollapsingHeader::new(RichText::new("More settings").size(15.0).color(pal().accent_text)).id_salt("more").show(ui, |ui| {
        card(ui, |ui| {
            let res = crate::config::resolutions(screen, (s.width, s.height));
            let cur = res.iter().position(|r| r.0 == s.width && r.1 == s.height);
            row_below(ui, "Resolution", &format!("Your screen is {}.", crate::sys::screen_label(screen)), |ui| {
                let labels: Vec<&str> = res.iter().map(|r| r.2.as_str()).collect();
                if let Some(k) = segmented(ui, &labels, cur) { s.width = res[k].0; s.height = res[k].1; }
            });
            row_below(ui, "Frame rate", &format!("Your screen runs at {} Hz.", (app.refresh_x100 + 50) / 100), |ui| {
                let f = crate::config::frame_rates(app.refresh_x100, s.fps);
                let names: Vec<String> = f.iter().map(|x| x.to_string()).collect();
                let names: Vec<&str> = names.iter().map(|x| x.as_str()).collect();
                if let Some(k) = segmented(ui, &names, f.iter().position(|x| *x == s.fps)) { s.fps = f[k]; }
            });
            let mut mbps = s.bitrate_kbps as f32 / 1000.0;
            row_below(ui, "Bitrate", &format!("About {:.1} GB per hour", s.gb_per_hour()), |ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 120.0).clamp(160.0, 420.0);
                if ui.add(egui::Slider::new(&mut mbps, 2.0..=150.0).step_by(1.0).clamping(egui::SliderClamping::Edits).suffix(" Mbit/s")).changed() { s.bitrate_kbps = (mbps * 1000.0) as u32; }
            });
            let hint = codec_hint(crate::stream::video::av1_ok(), s.codec, host_av1, hevc_ok != Some(false));
            row_below(ui, "Codec", hint, |ui| {
                // AV1 only where this device decodes it in hardware
                let av1 = crate::stream::video::av1_ok();
                let names: &[&str] = if av1 { &["AV1", "HEVC", "H.264"] } else { &["HEVC", "H.264"] };
                let codecs: &[Codec] = if av1 { &[Codec::Av1, Codec::Hevc, Codec::H264] } else { &[Codec::Hevc, Codec::H264] };
                let cur = codecs.iter().position(|c| *c == s.codec).unwrap_or(0);
                if let Some(k) = segmented(ui, names, Some(cur)) { s.codec = codecs[k]; }
            });
            row(ui, "HDR", "HDR games are shown in SDR colours.", |ui| { if switch(ui, s.hdr) { s.hdr = !s.hdr; } });
            row(ui, "V-Sync", "Off: lowest delay, may tear.", |ui| { if switch(ui, s.vsync) { s.vsync = !s.vsync; } });
            row(ui, "Frame pacing", "Smoother, slightly more delay.", |ui| { if switch(ui, s.frame_pacing) { s.frame_pacing = !s.frame_pacing; } });
            row_below(ui, "Sound", "5.1 is mixed down for stereo speakers.", |ui| {
                if let Some(k) = segmented(ui, &["Stereo", "5.1"], Some(if s.audio == Audio::Stereo { 0 } else { 1 })) { s.audio = if k == 0 { Audio::Stereo } else { Audio::Surround51 }; }
            });
            row(ui, "Also play sound on the PC", "", |ui| { if switch(ui, s.audio_on_host) { s.audio_on_host = !s.audio_on_host; } });
            row_below(ui, "Nintendo buttons", "By position: bottom button = A, like Xbox.", |ui| {
                if let Some(k) = segmented(ui, &["By position", "As labelled"], Some(s.nintendo_labels as usize)) { s.nintendo_labels = k == 1; }
            });
            row(ui, "Optimise game settings", "Let the PC adjust game settings.", |ui| { if switch(ui, s.sops) { s.sops = !s.sops; } });
        });
        });
        header(ui, "This PC");
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if pill(ui, &format!("{}  Pair again", ic::LOCK), false).clicked() { act = Some(Act::Pair); }
                if danger_pill(ui, &format!("{}  Remove PC", ic::DELETE), false).clicked() { act = Some(Act::Remove); }
            });
        });
        ui.add_space(24.0);
    }));
    if app.hosts.get(i).is_some_and(|h| h.stream != before) { app.save_hosts(); }
    match act {
        Some(Act::Pair) => app.start_pairing(i),
        Some(Act::Remove) => app.dialog = Some(Dialog::RemoveHost(i)),
        None => {}
    }
}

/// Sunshine's bits for "this PC encodes AV1" (SCM_AV1_MAIN8 and SCM_AV1_MAIN10).
const AV1_MODES: i32 = 0x3_0000;

/// One line under "Codec". AV1 is suggested when this device decodes it, but never chosen by itself.
/// `host_av1`: can the gaming PC send it (None = it hasn't said).
fn codec_hint(av1: bool, codec: Codec, host_av1: Option<bool>, hevc: bool) -> &'static str {
    match (av1, codec == Codec::Av1, host_av1) {
        (true, true, Some(false)) if hevc => "This gaming PC can't send AV1: HEVC is used.",
        (true, true, Some(false)) => "This gaming PC can't send AV1: H.264 is used.",
        (true, true, _) => "AV1 looks best at the same bitrate.",
        (true, false, Some(true)) => "Try AV1: it looks best at the same bitrate.",
        (true, false, None) => "Try AV1 if your gaming PC can send it.",
        _ if hevc => "HEVC looks better at the same bitrate.",
        _ => "No HEVC decoder here: H.264 is used.",
    }
}

/// Buttons that need the whole app (the stream settings are borrowed while the page is drawn).
#[derive(Clone, Copy)]
enum Act { Pair, Remove }

pub fn app_page(ui: &mut Ui, app: &mut App) {
    let back = title_bar(ui, true, "Settings", "Cosmos Play", |_| {});
    if back { app.open(Screen::Hosts); return; }
    let before = format!("{:?}", app.settings);
    let mut go_about = false;
    let mut quit = false;
    let st = &mut app.settings;
    let upd = &mut app.upd;
    egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| column(ui, 760.0, |ui| {
        header(ui, "Battery and data");
        card(ui, |ui| {
            row(ui, "Save battery", "Unplugged: stream at 720p to last longer.", |ui| {
                if switch(ui, st.battery_preset_on_battery) { st.battery_preset_on_battery = !st.battery_preset_on_battery; }
            });
            divider(ui);
            row(ui, "Ask on phone data", "On a hotspot, ask before streaming.", |ui| {
                if switch(ui, st.ask_on_metered) { st.ask_on_metered = !st.ask_on_metered; }
            });
        });
        header(ui, "While streaming");
        card(ui, |ui| {
            row(ui, "Show stats when a stream starts", "Three-finger tap shows them anytime.", |ui| {
                if switch(ui, st.stats_at_start) { st.stats_at_start = !st.stats_at_start; }
            });
            divider(ui);
            row(ui, "Win and Alt+Tab go to the PC", "While the stream is in front.", |ui| {
                if switch(ui, st.capture_system_keys) { st.capture_system_keys = !st.capture_system_keys; }
            });
        });
        header(ui, "This device");
        card(ui, |ui| {
            row(ui, "Name shown on the PC", "", |ui| {
                ui.add(egui::TextEdit::singleline(&mut st.device_name).desired_width(240.0).margin(egui::vec2(12.0, 8.0)));
            });
        });
        header(ui, "Updates");
        if upd.settings_card(ui) { quit = true; }
        ui.add_space(16.0);
        egui::CollapsingHeader::new(RichText::new("Keyboard shortcuts").size(15.0).color(pal().accent_text)).id_salt("keys").show(ui, |ui| {
            for (k, t) in [("Ctrl+Alt+Shift+Q", "Disconnect"), ("Ctrl+Alt+Shift+S", "Stats"), ("Ctrl+Alt+Shift+Z", "System keys to PC on/off"),
                ("Ctrl+Alt+Shift+X", "Full screen"), ("Ctrl+Alt+Shift+M", "Mouse: games / desktop"), ("Ctrl+Alt+Shift+D", "Minimise"),
                ("Ctrl+Alt+Shift+V", "Type the copied text on the PC"),
                ("Start+Select+L+R", "Disconnect (controller)"), ("Three-finger tap", "Stats (touch)")] {
                ui.horizontal(|ui| { ui.add_sized([200.0, 24.0], egui::Label::new(RichText::new(k).strong())); ui.label(muted(t)); });
            }
        });
        ui.add_space(16.0);
        if pill(ui, &format!("{}  About Cosmos Play", ic::INFO), false).clicked() { go_about = true; }
        ui.add_space(24.0);
    }));
    if format!("{:?}", app.settings) != before { app.settings.save(); }
    if quit { app.quit = true; }
    if go_about { app.open(Screen::About); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn av1_is_suggested_only_where_it_works() {
        assert!(codec_hint(true, Codec::Hevc, Some(true), true).starts_with("Try AV1"));
        assert!(codec_hint(true, Codec::H264, None, true).starts_with("Try AV1"));
        for (av1, host) in [(false, Some(true)), (false, None), (true, Some(false))] {
            assert!(!codec_hint(av1, Codec::Hevc, host, true).contains("AV1"));
        }
        assert!(codec_hint(true, Codec::Av1, Some(false), false).ends_with("H.264 is used."));
    }
}
