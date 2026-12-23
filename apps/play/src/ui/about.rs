//! About: version, what the app is built from, licence (GPL-3.0) and where the source is.

use egui::{RichText, Ui};

use super::*;
use crate::app::{App, Screen};

pub fn page(ui: &mut Ui, app: &mut App) {
    let back = title_bar(ui, true, "About Cosmos Play", &format!("Version {}", app.version), |_| {});
    if back { app.open(Screen::Hosts); return; }
    egui::ScrollArea::vertical().id_salt("about").auto_shrink([false, false]).show(ui, |ui| column(ui, 760.0, |ui| {
        card(ui, |ui| {
            ui.label(bold("Cosmos Play", 20.0));
            ui.add(egui::Label::new(RichText::new("Game streaming from your PC (Sunshine or NVIDIA GameStream) to this device, in the Cosmos Suite style. A Moonlight-compatible client.").size(14.5)).wrap());
            ui.add_space(8.0);
            ui.label(muted(format!("Graphics: {}", app.adapter)));
            let hevc = match app.hevc_ok { Some(true) => "HEVC + H.264 (hardware)", Some(false) => "H.264 only (no hardware HEVC decoder found)", None => "checking…" };
            ui.label(muted(format!("Video decoding: {hevc}")));
        });
        header(ui, "Licence");
        card(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(
                "Cosmos Play is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License, \
                 version 3 or later (GPL-3.0). It comes with ABSOLUTELY NO WARRANTY. The full licence text is in LICENSE.txt next to GalaxyPlay.exe.").size(14.0)).wrap());
        });
        header(ui, "Source");
        card(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(
                "The complete corresponding source code (Cosmos Play's Rust code plus the exact moonlight-common-c, ENet, nanors and libopus \
                 sources it was built from, and the build instructions) is the archive GalaxyPlay-source.tar.gz in the Cosmos Play folder. \
                 SOURCE.txt there explains how to build it.").size(14.0)).wrap());
            ui.add_space(8.0);
            if pill(ui, "Open the Cosmos Play folder", false).clicked() {
                if let Some(dir) = crate::sys::shell::exe_path().parent() { crate::sys::shell::open(&dir.to_string_lossy()); }
            }
        });
        header(ui, "Built on");
        card(ui, |ui| {
            for (n, l, d) in [
                ("moonlight-common-c", "GPL-3.0", "The Moonlight streaming protocol: RTSP, control stream, video/audio RTP with FEC, input. © Moonlight Game Streaming Project."),
                ("moonlight-qt", "GPL-3.0", "Reference for the pairing and launch flow, which Cosmos Play re-implements in Rust."),
                ("ENet", "MIT", "Reliable UDP for the control stream. © Lee Salzman."),
                ("nanors", "MIT", "Reed-Solomon forward error correction."),
                ("libopus", "BSD-3-Clause", "Audio decoding. © Xiph.Org Foundation and contributors."),
                ("Rust crates", "MIT / Apache-2.0 / ISC", "egui, winit, windows-rs, rustls, ring, rsa, rcgen, aes-gcm, mdns-sd, png, serde, ed25519-dalek (updates)."),
            ] {
                ui.horizontal_wrapped(|ui| { ui.label(bold(n, 14.5)); chip(ui, l, pal().accent_text, pal().accent_bg); });
                ui.add(egui::Label::new(muted(d)).wrap());
                ui.add_space(8.0);
            }
            ui.label(muted("Cosmos Play is not affiliated with NVIDIA or the Moonlight project. GameStream is a trademark of NVIDIA."));
        });
        ui.add_space(24.0);
    }));
}
