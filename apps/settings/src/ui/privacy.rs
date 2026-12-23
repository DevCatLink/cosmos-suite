//! Privacy: app access to location, camera and microphone (the per-user CapabilityAccessManager
//! consent store, Allow/Deny), per-user privacy switches and the (read-only) diagnostic data level.

use egui::{RichText, Ui};

use super::*;
use crate::actions::Plan;
use crate::reg::Val;
use crate::sys::network;

const PAGE: &str = "Privacy";

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Location", |ui, app| {
        let machine = network::machine_consent("location");
        row(ui, "Location services", if machine { "On for this PC." } else { "Off for the whole PC: apps can't use your location. Turning it on needs Windows Settings (it's a machine setting)." }, |ui| {
            link(ui, "Open in Windows Settings", "ms-settings:privacy-location");
        });
        sep(ui);
        consent_row(ui, app, "location", false, "Let apps access your location", "Store apps such as Maps and Weather.");
        sep(ui);
        consent_row(ui, app, "location", true, "Let desktop apps access your location",
            "Desktop apps, including Cosmos Taskbar (it needs this to show Wi-Fi network names and signal strength) and Cosmos Desktop's weather.");
        if !network::consent("location", true) || !machine {
            ui.label(RichText::new(format!("{}  Cosmos Taskbar can't show Wi-Fi details while this is off.", ic::WARN)).size(13.0).color(WARN));
        }
    });
    section(ui, app, "Camera and microphone", |ui, app| {
        consent_row(ui, app, "webcam", false, "Let apps use your camera", "Store apps such as Camera and Teams.");
        sep(ui);
        consent_row(ui, app, "webcam", true, "Let desktop apps use your camera", "Browsers, Zoom and other desktop apps.");
        sep(ui);
        consent_row(ui, app, "microphone", false, "Let apps use your microphone", "Store apps.");
        sep(ui);
        consent_row(ui, app, "microphone", true, "Let desktop apps use your microphone", "Browsers, Discord and other desktop apps, also Cosmos Record's microphone.");
        sep(ui);
        row(ui, "Per-app access", "Choose single apps in Windows Settings.", |ui| link(ui, "Open in Windows Settings", "ms-settings:privacy-webcam"));
    });
    section(ui, app, "Windows privacy", |ui, app| {
        ui.label(muted("These are your own (per-user) Windows privacy switches; turning one off stops that data use for your account."));
        for (n, p) in network::PRIVACY.iter().enumerate() {
            if n > 0 { sep(ui); }
            let on = network::privacy_on(p);
            let key = format!("privacy:{}", p.id);
            row(ui, p.name, p.help, |ui| {
                if switch(ui, on) {
                    let vals: Vec<(&str, &str, Val)> = p.values.iter().map(|(k, nm, onv, offv)| (*k, *nm, Val::Dword(if on { *offv } else { *onv }))).collect();
                    app.change(Plan::reg(&key, PAGE, format!("{} {}", p.name, if on { "off" } else { "on" }), &vals), "");
                }
                undo_chip(ui, app, &key);
            });
        }
    });
    section(ui, app, "Diagnostic data", |ui, _app| {
        let lvl = network::telemetry_level();
        let text = match lvl { Some(0) => "Security only (policy)", Some(1) => "Required only (policy)", Some(2) => "Enhanced (policy)", Some(3) => "Optional (policy)", _ => "Set in Windows Settings (no policy)" };
        row(ui, "Diagnostic data sent to Microsoft", text, |ui| link(ui, "Open in Windows Settings", "ms-settings:privacy-feedback"));
        ui.label(RichText::new("The level itself is a machine-wide setting; Cosmos Settings only changes your per-user options above.").size(12.5).color(MUTED));
    });
}

/// "Allow"/"Deny" in the user's consent store for one capability ("location", "webcam", "microphone").
fn consent_row(ui: &mut Ui, app: &mut App, cap: &str, desktop: bool, title: &str, sub: &str) {
    let on = network::consent(cap, desktop);
    let key = format!("consent:{cap}:{}", if desktop { "desktop" } else { "apps" });
    row(ui, title, sub, |ui| {
        if switch(ui, on) {
            let k = network::consent_key(cap, desktop);
            app.change(Plan::reg(&key, PAGE, format!("{title}: {} → {}", onoff(on), onoff(!on)), &[(&k, "Value", Val::Sz(if on { "Deny" } else { "Allow" }.into()))]), "");
        }
        undo_chip(ui, app, &key);
    });
}
