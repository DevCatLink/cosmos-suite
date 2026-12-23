//! GALAXY RELAY HOOK: the only Cosmos Relay code inside Cosmos Share.
//! Everything else lives in apps/relay (crate `galaxy_relay`). See apps/relay/HOSTING-RELAY.md
//! for the five one-line call sites this module needs.
//!
//! What it does: starts the laptop relay service (relay-server store-and-forward), feeds it the
//! network state and the phone's relay messages, falls back to the relay server when the phone
//! doesn't connect within ~5 s, shows received files exactly like Cosmos Link ones (history +
//! pop-up), and draws the "Relay server" settings card plus one line per relay-server transfer.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use egui::{Color32, Ui};
use galaxy_link_proto::Msg;
use galaxy_relay::host::{Host, HostConfig, Phase};

use crate::hub::{self, FileItem, Status, Via};
use crate::link::Session;
use crate::ui::{card, muted, soft_button, switch_row};

static HOST: OnceLock<Host> = OnceLock::new();

/// Wait this long for the phone to connect directly before using the relay server.
const DIRECT_WAIT: Duration = Duration::from_secs(5);

pub fn host() -> Option<&'static Host> { HOST.get() }

/// Call once from `start_services()` (after `hub::init`).
pub fn start() {
    let (downloads, name) = { let s = hub::lock(); (s.settings.downloads(), s.settings.device_name.clone()) };
    let cfg = HostConfig {
        data_dir: crate::settings::data_dir().join("relay"),
        downloads,
        device_name: if name.is_empty() { crate::sys::reg::default_device_name() } else { name },
        // login, addresses and key name: Cosmos Update's settings file, nothing is built in
        ssh: Box::new(|| galaxy_relay::admin::SshTarget::from_settings(&crate::settings::data_dir().parent()?.join("update.json"))),
        on_change: Box::new(hub::wake),
        on_received: Box::new(|r| {
            // same history entry + "received" pop-up as a Cosmos Link transfer
            let (id, _) = hub::new_transfer(true, Via::Link, &format!("{} (relay server)", r.from),
                vec![FileItem { name: r.name.clone(), size: r.size, path: Some(r.path.clone()) }], None);
            hub::update(id, |t| t.bytes = r.size);
            hub::finish(id, Status::Done);
        }),
        send_link: Box::new(crate::link::send),
        log: Box::new(crate::log),
    };
    let h = Host::start(cfg);
    let _ = HOST.set(h);
    network_changed();
}

/// Call from `on_network_change()` (and it runs once at start).
pub fn network_changed() {
    let Some(h) = host() else { return };
    let (online, metered) = { let s = hub::lock(); (s.net.primary.is_some() || !s.net.gateways.is_empty(), s.net.metered) };
    h.network_changed(online, metered);
}

fn link_id(s: &Session) -> Option<(String, String)> {
    crate::link::trusted().into_iter().find(|p| p.fp.eq_ignore_ascii_case(&s.fp)).map(|p| (p.id, p.name))
}

/// Call at the end of the `Msg::Hello` arm in link::on_frame.
pub fn on_hello(s: &Session) {
    if let (Some(h), Some((id, _))) = (host(), link_id(s)) { h.on_link_hello(&id); }
}

/// Call for `Msg::RelayKeys` in link::on_frame.
pub fn on_frame(s: &Session, m: &Msg) {
    if let (Some(h), Some((id, name))) = (host(), link_id(s)) { h.on_link_msg(&id, &name, m); }
}

/// Call from link::revoke (phone unpaired on the laptop).
pub fn on_revoke(link_id: &str) { if let Some(h) = host() { h.on_unpaired(link_id); } }

/// Use instead of `crate::link::send_files` for "send to my phone": direct if the phone is
/// connected (or connects within ~5 s), otherwise through the relay server.
pub fn send_files(paths: Vec<PathBuf>) {
    let relay_ok = host().is_some_and(|h| h.ready());
    if crate::link::session().is_some() || !relay_ok { return crate::link::send_files(paths); }
    let paths = Arc::new(paths);
    let _ = std::thread::Builder::new().name("relay-wait".into()).spawn(move || {
        let t = Instant::now();
        while t.elapsed() < DIRECT_WAIT {
            if crate::link::session().is_some() { return crate::link::send_files((*paths).clone()); }
            std::thread::sleep(Duration::from_millis(250));
        }
        match host().map(|h| h.send_files((*paths).clone())) {
            Some(Ok(())) => hub::toast(hub::Toast::Info { title: "Sending via your relay server".into(),
                text: "Your phone isn't nearby. It gets the files the next time it's online.".into() }),
            _ => crate::link::send_files((*paths).clone()), // queue for the direct link as before
        }
    });
}

/// "Relay server" card for the settings page (one switch + one status line).
pub fn settings_card(ui: &mut Ui, cardc: Color32) {
    let Some(h) = host() else { return };
    let st = h.status();
    card(ui, cardc, |ui| {
        let mut on = st.enabled;
        if switch_row(ui, "Relay server", &st.line, &mut on) { crate::embed::later(move || h.set_enabled(on)); }
        if st.enabled && st.waiting_in > 0 && st.metered && soft_button(ui, "Download now").clicked() { crate::embed::later(|| h.download_now()); }
        if st.enabled && st.phase == Phase::Error && soft_button(ui, "Try again").clicked() { crate::embed::later(move || h.network_changed(true, st.metered)); }
    });
    ui.add_space(16.0); // same gap as the other settings cards (token scale)
}

/// One line per relay-server transfer (Share page, under the normal transfer cards).
pub fn transfer_lines(ui: &mut Ui, cardc: Color32) {
    let Some(h) = host() else { return };
    let items: Vec<_> = h.status().items.into_iter().filter(|i| !i.finished || i.failed).take(4).collect();
    for i in items {
        ui.add_space(8.0);
        card(ui, cardc, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(crate::ui::bold(&i.name, 15.0));
                    ui.label(muted(&i.line));
                });
                if !i.incoming && !i.finished {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if soft_button(ui, "Cancel").clicked() { let id = i.id.clone(); crate::embed::later(move || h.cancel(&id)); }
                    });
                }
            });
            if let Some(p) = i.progress { ui.add(egui::ProgressBar::new(p).desired_height(4.0)); }
        });
    }
}
