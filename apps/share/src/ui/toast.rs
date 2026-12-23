//! One UI-style toasts in their own small always-on-top window (bottom-right, above the taskbar):
//! incoming requests (Accept/Decline + PIN), finished transfers (Open / Show in Files / Open in
//! Gallery), phone notifications (actions + reply) and short info messages.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use egui::{Color32, RichText, Ui, vec2};

use super::main_view::{notif_body, respond, result_actions};
use super::*;
use crate::hub::{self, Status, Toast};

pub const WIDTH: f32 = 380.0;
const MAX_SHOWN: usize = 3;

#[derive(Default)]
pub struct ToastView {
    pub icons: HashMap<String, egui::TextureHandle>,
}

/// How long a toast stays (None = until answered).
fn lifetime(t: &Toast, ok_ids: &[u64]) -> Option<Duration> {
    match t {
        Toast::Consent(_) => None,
        Toast::Done(id) => Some(Duration::from_secs(if ok_ids.contains(id) { 8 } else { 15 })),
        Toast::Notif(_) => Some(Duration::from_secs(8)),
        Toast::Info { .. } => Some(Duration::from_secs(6)),
        Toast::FindLaptop => Some(Duration::from_secs(31)),
    }
}

/// Drop expired toasts. Returns the time of the next expiry (for repaint scheduling).
/// Only the visible ones age; queued ones start their clock when they appear.
pub fn expire() -> Option<Instant> {
    let mut s = hub::lock();
    let now = Instant::now();
    let ok_ids: Vec<u64> = s.transfers.iter().filter(|t| t.status == Status::Done).map(|t| t.id).collect();
    let waiting: Vec<u64> = s.transfers.iter().filter(|t| t.status == Status::Consent).map(|t| t.id).collect();
    // consent toasts for requests that were answered elsewhere or ended
    s.toasts.retain(|e| !matches!(e.toast, Toast::Consent(id) if !waiting.contains(&id)));
    let mut next: Option<Instant> = None;
    let mut i = 0;
    while i < s.toasts.len().min(MAX_SHOWN) {
        let e = &s.toasts[i];
        match lifetime(&e.toast, &ok_ids) {
            Some(life) if now >= e.shown + life => {
                s.toasts.remove(i);
                // the next one becomes visible now
                if let Some(n) = s.toasts.get_mut(MAX_SHOWN - 1) { n.shown = now; }
                continue;
            }
            Some(life) => { let end = e.shown + life; next = Some(next.map_or(end, |n: Instant| n.min(end))); }
            None => {}
        }
        i += 1;
    }
    next
}

/// Draw the stack; returns the content height (the window is resized to it).
pub fn draw(ui: &mut Ui, v: &mut ToastView) -> f32 {
    let top = ui.cursor().top();
    let n = hub::lock().toasts.len().min(MAX_SHOWN);
    let mut close = vec![];
    for i in 0..n {
        let snapshot = {
            let s = hub::lock();
            s.toasts.get(i).map(|e| (match &e.toast {
                Toast::Consent(x) => Toast::Consent(*x), Toast::Done(x) => Toast::Done(*x), Toast::Notif(k) => Toast::Notif(k.clone()),
                Toast::Info { title, text } => Toast::Info { title: title.clone(), text: text.clone() },
                Toast::FindLaptop => Toast::FindLaptop,
            }, e.reply.clone()))
        };
        let Some((t, mut reply)) = snapshot else { break };
        // frosted One UI card (SUITE.md: tint + 1 px white 8 % edge)
        let resp = egui::Frame::new().fill(CARD).corner_radius(R_CARD).stroke(egui::Stroke::new(1.0, Color32::from_white_alpha(20))).inner_margin(egui::Margin::same(16)).show(ui, |ui| {
            ui.set_width(WIDTH - 32.0 - 16.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{}  Cosmos Share", ic::SHARE)).size(12.0).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.small_button(ic::CLOSE).clicked() { close.push(i); if matches!(t, Toast::FindLaptop) { crate::sys::ring::stop(); } } });
            });
            match &t {
                Toast::Consent(id) => consent(ui, *id),
                Toast::Done(id) => done(ui, *id),
                Toast::Notif(key) => {
                    let n = hub::lock().phone.notifs.iter().find(|n| &n.key == key).cloned();
                    match n { Some(n) => notif_body(ui, &n, &mut v.icons, Some(&mut reply)), None => { close.push(i); } }
                }
                Toast::FindLaptop => {
                    ui.label(bold(format!("{}  Your phone is looking for this laptop", ic::RING), 15.0));
                    let w = ui.available_width();
                    if ui.add(egui::Button::new(bold("Stop", 15.0).color(ON_ACCENT)).fill(DANGER).corner_radius(255).min_size(vec2(w, 44.0))).clicked() {
                        crate::sys::ring::stop();
                        close.push(i);
                    }
                }
                Toast::Info { title, text } => {
                    ui.label(bold(title, 15.0));
                    ui.add(egui::Label::new(RichText::new(text).size(13.0)).wrap());
                }
            }
        }).response;
        // hovering or typing a reply keeps the toast up
        if resp.hovered() || !reply.is_empty() {
            let mut s = hub::lock();
            if let Some(e) = s.toasts.get_mut(i) { e.shown = Instant::now(); e.reply = reply; }
        }
        ui.add_space(8.0);
    }
    if !close.is_empty() {
        let mut s = hub::lock();
        close.sort_unstable();
        close.dedup();
        for i in close.into_iter().rev() { if i < s.toasts.len() { s.toasts.remove(i); } }
    }
    ui.cursor().top() - top
}

fn consent(ui: &mut Ui, id: u64) {
    let snap = hub::lock().transfers.iter().find(|t| t.id == id).map(|t| (t.peer.clone(), t.files.clone(), t.text.clone(), t.pin.clone(), t.total));
    let Some((peer, files, text, pin, total)) = snap else { return };
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
        avatar(ui, r.center(), 22.0, ic::PHONE, ACCENT);
        ui.vertical(|ui| {
            ui.label(bold(format!("{peer} wants to share"), 15.0));
            match &text {
                Some((hub::TextKind::Url, _)) => { ui.label(muted("a link")); }
                Some((hub::TextKind::Wifi, ssid)) => { ui.label(muted(format!("Wi-Fi network \"{ssid}\""))); }
                Some((_, t)) => { ui.label(muted(format!("text: {}", t.chars().take(60).collect::<String>()))); }
                None => {
                    let names: Vec<String> = files.iter().take(3).map(|f| format!("{} ({})", f.name, size(f.size))).collect();
                    for n in names { ui.label(RichText::new(n).size(13.0)); }
                    if files.len() > 3 { ui.label(muted(format!("and {} more · {} total", files.len() - 3, size(total)))); }
                }
            }
        });
    });
    if let Some(pin) = pin { ui.label(RichText::new(format!("PIN {pin}")).color(ACCENT_TEXT).size(13.0)); }
    let mut always = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 8.0) / 2.0;
        if ui.add(egui::Button::new(RichText::new("Decline").color(ACCENT_TEXT)).fill(ITEM).corner_radius(255).min_size(vec2(w, 44.0))).clicked() { respond(id, false); }
        if ui.add(egui::Button::new(bold("Accept", 14.0).color(ON_ACCENT)).fill(ACCENT).corner_radius(255).min_size(vec2(w, 44.0))).clicked() { respond(id, true); }
    });
    if ui.small_button(format!("Always accept from {peer}")).clicked() { always = true; }
    if always {
        hub::with(|s| { if !s.settings.auto_accept.contains(&peer) { s.settings.auto_accept.push(peer.clone()); s.settings.save(); } });
        respond(id, true);
    }
}

fn done(ui: &mut Ui, id: u64) {
    let snap = hub::lock().transfers.iter().find(|t| t.id == id).map(|t| (t.incoming, t.peer.clone(), t.status.clone(), t.files.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>(), t.files.len(), t.text.clone(), t.title()));
    let Some((incoming, peer, status, paths, n, text, title)) = snap else { return };
    match status {
        Status::Done if incoming => {
            if let Some((kind, t)) = text {
                ui.label(bold(format!("From {peer}"), 15.0));
                ui.add(egui::Label::new(RichText::new(&t).size(13.0)).wrap());
                ui.horizontal(|ui| {
                    if kind == hub::TextKind::Url && soft_button(ui, "Open link").clicked() { crate::sys::shell::open(&t); }
                    if soft_button(ui, "Copy").clicked() { ui.ctx().copy_text(t.clone()); }
                });
            } else {
                ui.label(bold(if n == 1 { format!("Received {title}") } else { format!("Received {n} files") }, 15.0));
                ui.label(muted(format!("from {peer}")));
                result_actions(ui, &paths, n);
            }
        }
        Status::Done => { ui.label(bold(format!("Sent to {peer}"), 15.0)); }
        Status::Failed(e) => {
            ui.label(bold(if incoming { "Receiving failed" } else { "Sending failed" }, 15.0).color(DANGER));
            ui.add(egui::Label::new(RichText::new(e).size(13.0)).wrap());
        }
        Status::Declined => { ui.label(bold(format!("{peer} declined"), 15.0)); }
        Status::Cancelled => { ui.label(bold("Cancelled", 15.0)); }
        _ => {}
    }
}
