//! Network & internet: the Wi-Fi radio (Windows.Devices.Radios), the connection in use, known
//! networks with Forget (asks first: the password is gone afterwards), the mobile hotspot, the proxy
//! (read only) and links. Airplane mode has no documented API, so it's a link.

use egui::Ui;

use super::*;

pub fn page(ui: &mut Ui, app: &mut App) {
    section(ui, app, "Wi-Fi and radios", |ui, app| {
        radio_rows(ui, app, &["wifi", "mobile"], "Network & internet");
        sep(ui);
        row(ui, "Airplane mode", "All radios at once. Windows has no documented switch for it.", |ui| link(ui, "Open in Windows Settings", "ms-settings:network-airplanemode"));
        sep(ui);
        row(ui, "Wi-Fi details in Cosmos Taskbar", "Network names and signal strength need location access for desktop apps.", |ui| {
            if pill(ui, "Location", false).clicked() { app.open(Page::Privacy); app.point_at("Location", "Let desktop apps access your location"); }
        });
    });
    let info = app.wifi.clone();
    section(ui, app, "Connection", |ui, app| {
        let Some(i) = &info else { skeleton(ui, 2); return };
        row(ui, "Connected to", &if i.connection.is_empty() { "Not connected".to_string() } else if i.metered { format!("{} · metered (uses mobile data)", i.connection) } else { i.connection.clone() }, |ui| {
            link(ui, "Properties", "ms-settings:network-status");
        });
        sep(ui);
        match &i.hotspot {
            Some((on, ssid, clients)) => {
                let sub = if *on { format!("Sharing as \"{ssid}\" · {clients} connected") } else { format!("Share this connection as \"{ssid}\"") };
                row(ui, "Mobile hotspot", &sub, |ui| {
                    if switch(ui, *on) {
                        app.change(crate::actions::Plan { key: "hotspot".into(), page: "Network & internet", label: format!("Mobile hotspot: {} → {}", onoff(*on), onoff(!on)),
                            changes: vec![crate::undo::Change::Hotspot { prev_on: *on }], ops: vec![crate::actions::Op::Hotspot(!on)] }, "");
                    }
                    undo_chip(ui, app, "hotspot");
                });
            }
            None => row(ui, "Mobile hotspot", &i.hotspot_why, |ui| link(ui, "Open in Windows Settings", "ms-settings:network-mobilehotspot")),
        }
        sep(ui);
        let (on, server, script) = &i.proxy;
        let p = if !script.is_empty() { format!("Setup script: {script}") } else if *on { format!("Proxy server: {server}") } else { "No proxy".to_string() };
        row(ui, "Proxy", &p, |ui| link(ui, "Open in Windows Settings", "ms-settings:network-proxy"));
    });
    section(ui, app, "Known networks", |ui, app| {
        let Some(i) = &info else { skeleton(ui, 3); return };
        if i.known.is_empty() { ui.label(muted("Windows doesn't remember any Wi-Fi network.")); }
        for (n, k) in i.known.iter().enumerate() {
            if n > 0 { sep(ui); }
            let current = k.name == i.connection;
            row(ui, &k.name, if current { "Connected" } else { "" }, |ui| {
                if ui.add(egui::Button::new(egui::RichText::new("Forget").size(14.0).color(DANGER)).fill(bg(3)).corner_radius(PILL).min_size(egui::vec2(0.0, CTRL_H))).clicked() {
                    app.confirm = Some(Confirm { title: format!("Forget \"{}\"?", k.name),
                        body: vec![format!("Windows stops connecting to \"{}\" and deletes its saved password. To use it again you'll have to type the password. This can't be undone.", k.name)],
                        admin: false, danger: true, button: "Forget".into(), act: Act::Forget(k.name.clone(), k.iface) });
                }
            });
        }
    });
    section(ui, app, "More", |ui, _app| {
        let links = [("Wi-Fi settings", "Hidden networks, random hardware addresses.", "ms-settings:network-wifi"),
            ("Data usage", "How much each app used, data limits.", "ms-settings:datausage"),
            ("Advanced network settings", "Adapters, reset.", "ms-settings:network-advancedsettings")];
        for (i, (t, s, uri)) in links.iter().enumerate() {
            if i > 0 { sep(ui); }
            row(ui, t, s, |ui| link(ui, "Open in Windows Settings", uri));
        }
    });
}

/// Switches for the radios of these kinds (read on page open).
pub(super) fn radio_rows(ui: &mut Ui, app: &mut App, kinds: &[&str], page: &'static str) {
    use crate::actions::{Op, Plan};
    use crate::undo::Change;
    let Some(list) = app.radios.clone() else { skeleton(ui, 1); return };
    let mut n = 0;
    for r in list.iter().filter(|r| kinds.contains(&r.kind.as_str())) {
        if n > 0 { sep(ui); }
        n += 1;
        let title = match r.kind.as_str() { "wifi" => "Wi-Fi", "bluetooth" => "Bluetooth", "mobile" => "Mobile data", _ => "Radio" };
        let key = format!("radio:{}", r.kind);
        let warn = match r.kind.as_str() { "wifi" => "Cosmos Share needs Wi-Fi to reach your phone.", "bluetooth" => "Quick Share finds phones over Bluetooth.", _ => "" };
        row(ui, title, if warn.is_empty() { &r.name } else { warn }, |ui| {
            if switch(ui, r.on) {
                app.change(Plan { key: key.clone(), page, label: format!("{title} {}", if r.on { "off" } else { "on" }),
                    changes: vec![Change::Radio { kind: r.kind.clone(), prev_on: r.on }], ops: vec![Op::Radio { kind: r.kind.clone(), on: !r.on }] }, "");
            }
            undo_chip(ui, app, &key);
        });
    }
    if n == 0 { ui.label(muted("Windows didn't list this radio.")); }
}
