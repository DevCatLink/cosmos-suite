//! "Updates" card on top of GalaxyUpdate.java, which checks, downloads and installs. The signature and
//! version rules are in `galaxy_update` (same code and key as on the laptop).

use egui::{RichText, Ui};
use serde_json::json;

use crate::jvm::ui_call;
use crate::text::{self, Kind, Text};
use crate::theme::*;
use crate::widgets::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    /// idle, uptodate, available, ready, checking, downloading or error
    pub status: String,
    pub message: String,
    pub progress: f32,
    /// The new version, if there is one.
    pub version: String,
    pub notes: String,
    pub size: u64,
    pub last_check: i64,
    pub auto: bool,
    pub channel: String,
    pub base: String,
    /// The installed version.
    pub current: String,
}

impl Update {
    pub(crate) fn load() -> Update {
        let v = ui_call("update_state", json!({}));
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Update {
            status: s("status"), message: s("message"), progress: v["progress"].as_f64().unwrap_or(0.0) as f32, version: s("version"), notes: s("notes"),
            size: v["size"].as_u64().unwrap_or(0), last_check: v["last_check"].as_i64().unwrap_or(0), auto: v["auto"].as_bool().unwrap_or(true),
            channel: s("channel"), base: s("base"), current: s("current"),
        }
    }

    /// Downloaded and verified: only the install is left.
    pub fn ready(&self) -> bool { self.status == "ready" }

    fn status_line(&self) -> String {
        match self.status.as_str() {
            "checking" => "Checking…".into(),
            "downloading" => format!("Downloading version {} · {:.0} %", self.version, self.progress.clamp(0.0, 1.0) * 100.0),
            "ready" => format!("Version {} is ready to install", self.version),
            "available" => format!("Version {} is available · {}", self.version, size(self.size)),
            "error" => if self.message.is_empty() { "The update check failed".into() } else { self.message.clone() },
            _ if self.last_check > 0 => format!("Up to date · checked {}", ago(self.last_check, now_ms())),
            _ => "Not checked yet".into(),
        }
    }
}

/// The whole "Updates" card for a settings page.
pub fn card(ui: &mut Ui, u: &Update, t: &mut Text, server: &mut String) {
    crate::widgets::card().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Updates").size(17.0));
        muted(ui, &format!("Version {}", u.current));
        ui.add(egui::Label::new(RichText::new(u.status_line()).size(15.0).color(if u.status == "error" { WARN } else { ACCENT_TEXT })).wrap());
        if matches!(u.status.as_str(), "ready" | "available") && !u.notes.is_empty() { muted(ui, &u.notes); }
        ui.add_space(4.0);
        match u.status.as_str() {
            "checking" | "downloading" => { ui.spinner(); }
            "ready" | "available" => if primary(ui, "Install").clicked() { ui_call("update_install", json!({})); },
            _ => if flat_button(ui, "Check now").clicked() { ui_call("update_check", json!({})); },
        }
        ui.add_space(6.0);
        let mut auto = u.auto;
        if switch_row(ui, "Automatic updates", "Checks once a day on Wi-Fi while the app is open", &mut auto) { ui_call("update_set", json!({ "auto": auto })); }
        let mut beta = u.channel == "beta";
        if switch_row(ui, "Beta versions", "Get new versions earlier", &mut beta) { ui_call("update_set", json!({ "channel": if beta { "beta" } else { "stable" } })); }
        ui.add_space(4.0);
        const ID: &str = "update_server";
        if !t.editing(ID) { server.clone_from(&u.base); }
        if text::field(ui, t, ID, server, Kind::Url, "Update server", "done").action.is_some() {
            t.end();
            ui_call("update_set", json!({ "base": server.trim() }));
        }
    });
}

/// GalaxyUpdate.java calls two JNI functions of `galaxy_update` by name. Nothing in Rust does, so refer
/// to them once or the linker drops them.
pub(crate) fn keep_jni() {
    extern "C" {
        fn Java_com_galaxystudio_update_GalaxyUpdate_nativeCheck();
        fn Java_com_galaxystudio_update_GalaxyUpdate_nativeVerifyFile();
    }
    // makes rustc link the crate at all
    let _ = std::hint::black_box(galaxy_update::android::manifest_url as *const ());
    std::hint::black_box([Java_com_galaxystudio_update_GalaxyUpdate_nativeCheck as *const (), Java_com_galaxystudio_update_GalaxyUpdate_nativeVerifyFile as *const ()]);
}
