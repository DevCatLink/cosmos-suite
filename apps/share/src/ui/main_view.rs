//! The main window: Share (receive state, transfers, nearby devices), Phone (Cosmos Link),
//! History and Settings.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use egui::{Color32, RichText, Ui, vec2};
use galaxy_link_proto::pair::PairInfo;
use galaxy_link_proto::MediaCmd;
use serde::{Deserialize, Serialize};

use super::*;
use crate::embed::{choose, later, Pick};
use crate::hub::{self, QsDevice, Status, TId, Transfer, Via};
use crate::qs::DeviceKind;
use crate::sys::{firewall, reg, shell};

/// Three sections only (SUITE.md simplicity rule): Home, Phone, More.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Page { Share, Phone, More(More) }

/// What's behind "More".
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum More { Menu, History, Settings, About }

/// What Cosmos Share reopens with (view.json).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedView { pub page: Page }

impl Default for SavedView { fn default() -> Self { SavedView { page: Page::Share } } }

/// A send target on screen (for drops onto a device).
#[derive(Clone)]
pub enum Target { Phone, Qs(QsDevice) }

pub struct View {
    pub page: Page,
    pub text: String,
    pub link_text: String,
    pub pair: Option<PairInfo>,
    pub ctx_menu: bool,
    pub autostart: bool,
    pub name_edit: String,
    pub auto_add: String,
    pub info: String,
    pub icons: HashMap<String, egui::TextureHandle>,
    /// Avatar hit boxes from the last frame (window coordinates, points).
    pub targets: Vec<(egui::Rect, Target)>,
    pub translucent: bool,
    pub backdrop: crate::settings::Backdrop,
    pub hwnd: Option<windows::Win32::Foundation::HWND>,
    /// Drawn in a host's panel (embed.rs): no window colour, a back arrow instead of the app icon.
    pub embedded: bool,
    /// The back arrow was tapped.
    pub back: bool,
}

impl View {
    pub fn new() -> View {
        let name = hub::lock().settings.device_name.clone();
        View {
            page: Page::Share, text: String::new(), link_text: String::new(), pair: None,
            ctx_menu: reg::context_menu_installed(), autostart: reg::autostart(), name_edit: name, auto_add: String::new(),
            info: String::new(), icons: HashMap::new(), targets: vec![], translucent: false,
            backdrop: crate::settings::Backdrop::Solid, hwnd: None, embedded: false, back: false,
        }
    }


    /// Files dropped at a window position: onto a device = send now, elsewhere = queue.
    pub fn drop_files(&mut self, files: Vec<PathBuf>, at: Option<egui::Pos2>) {
        let hit = at.and_then(|p| self.targets.iter().find(|(r, _)| r.expand(8.0).contains(p)).map(|(_, t)| t.clone()));
        match hit {
            Some(t) => send_to(&t, files),
            None => { hub::with(|s| { s.pending_send.extend(files); s.pending_send.dedup(); }); self.page = Page::Share; }
        }
    }
}

fn send_to(t: &Target, files: Vec<PathBuf>) {
    if files.is_empty() { return; }
    let t = t.clone();
    later(move || match t {
        Target::Phone => crate::relay_hook::send_files(files), // GALAXY RELAY HOOK
        Target::Qs(d) => crate::qs::outbound::send(d, crate::qs::outbound::Payload::Files(files)),
    });
}

fn send_text_to(t: &Target, text: &str) {
    let text = text.trim();
    if text.is_empty() { return; }
    let url = text.starts_with("http://") || text.starts_with("https://");
    let (t, text) = (t.clone(), text.to_string());
    later(move || match t {
        Target::Phone => {
            if url { crate::link::send_url(&text); } else { crate::link::send(galaxy_link_proto::Msg::Clip { text }); }
        }
        Target::Qs(d) => crate::qs::outbound::send(d, crate::qs::outbound::Payload::Text { text, url }),
    });
}

pub fn draw(ui: &mut Ui, v: &mut View) {
    v.targets.clear();
    let bg = glass(WINDOW, v.backdrop, v.translucent);
    if !v.embedded { ui.painter().rect_filled(ui.max_rect(), 0.0, bg); }
    let cardc = if v.embedded { PANEL_CARD } else { glass(CARD, v.backdrop, v.translucent) };
    let margin = if v.embedded { egui::Margin::ZERO } else { egui::Margin { left: 16, right: 16, top: 16, bottom: 8 } };
    egui::Frame::new().inner_margin(margin).show(ui, |ui| {
      // content column capped at MAX_W and centred (no stretched cards on a maximized window)
      let w = ui.available_width().min(MAX_W);
      let pad = (ui.available_width() - w) * 0.5;
      ui.horizontal_top(|ui| {
        ui.add_space(pad);
        ui.vertical(|ui| {
        ui.set_width(w);
        header(ui, v);
        ui.add_space(12.0);
        tabs(ui, v);
        ui.add_space(16.0);
        // cloned in its own statement: in the `if let` head the hub lock would live through the
        // body, and closing the banner locks the hub again (the window would freeze)
        let banner = hub::lock().banner.clone();
        if let Some((msg, err)) = banner {
            let r = card(ui, if err { DANGER_BG } else { ACCENT_BG }, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(if err { ic::WARN } else { ic::CHECK }).color(if err { DANGER } else { ACCENT_TEXT }));
                    ui.add(egui::Label::new(RichText::new(&msg).size(13.0)).wrap());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.small_button(ic::CLOSE).clicked()).inner
                }).inner
            });
            if r { hub::with(|s| s.banner = None); }
            ui.add_space(8.0);
        }
        egui::ScrollArea::vertical().id_salt("share-page").auto_shrink([false, false]).show(ui, |ui| {
            match v.page {
                Page::Share => share_page(ui, v, cardc),
                Page::Phone => phone_page(ui, v, cardc),
                Page::More(m) => more_page(ui, v, cardc, m),
            }
            ui.add_space(12.0);
        });
        });
      });
    });
}

fn header(ui: &mut Ui, v: &mut View) {
    ui.horizontal(|ui| {
        if v.embedded {
            let b = egui::Button::new(RichText::new(ic::BACK).size(16.0)).fill(Color32::TRANSPARENT).corner_radius(255).min_size(vec2(40.0, 40.0));
            if ui.add(b).clicked() { v.back = true; }
        } else {
            let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
            avatar(ui, r.center(), 16.0, ic::SHARE, ACCENT);
        }
        ui.label(bold("Cosmos Share", 20.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (net, phone_hotspot) = { let s = hub::lock(); (s.net.clone(), s.phone.hotspot) };
            let (icon, text, warn) = if phone_hotspot { (ic::HOTSPOT, "On your phone's hotspot".to_string(), false) }
                else if let Some(ssid) = &net.ssid { (ic::WIFI, ssid.clone(), false) }
                else if net.ips.is_empty() { (ic::WARN, "No network".into(), true) }
                else { (ic::WIFI, "Network".into(), false) };
            if net.metered {
                let r = egui::Frame::new().fill(ACCENT_BG).corner_radius(255).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
                    ui.label(RichText::new("Using phone data").size(12.0).color(ACCENT_TEXT));
                }).response;
                tip(ui, r, "Metered connection: Cosmos apps don't download anything on their own. Phone ↔ laptop transfers stay local and use no mobile data.");
            }
            egui::Frame::new().fill(item(ui)).corner_radius(255).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
                ui.label(RichText::new(format!("{icon} {text}")).size(12.0).color(if warn { DANGER } else { MUTED }));
            });
        });
    });
}

fn tabs(ui: &mut Ui, v: &mut View) {
    egui::Frame::new().fill(if v.embedded { PANEL_CARD } else { CARD }).corner_radius(255).inner_margin(4).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let w = (ui.available_width() - 8.0) / 3.0;
            for (p, icon, label) in [(Page::Share, ic::SHARE, "Home"), (Page::Phone, ic::PHONE, "Phone"), (Page::More(More::Menu), ic::MORE, "More")] {
                let on = std::mem::discriminant(&v.page) == std::mem::discriminant(&p);
                // One UI: the selected tab is accent-tinted, not a solid block
                let b = egui::Button::new(RichText::new(format!("{icon}  {label}")).size(15.0).color(if on { ACCENT_TEXT } else { MUTED }))
                    .fill(if on { ACCENT_BG } else { Color32::TRANSPARENT }).corner_radius(255).min_size(vec2(w, 44.0));
                if ui.add(b).clicked() { v.page = p; }
            }
        });
    });
}

// ------------------------------------------------------------------ Share

/// Section title above cards (One UI: 13 semibold, secondary colour).
fn section(ui: &mut Ui, t: &str) {
    ui.label(bold(t, 13.0).color(MUTED));
}

fn share_page(ui: &mut Ui, v: &mut View, cardc: Color32) {
    // first and prominent: nothing works until Windows lets the phone in
    let fw = hub::lock().firewall;
    if let Some(st @ (firewall::Status::Missing { .. } | firewall::Status::Blocked)) = fw {
        card(ui, WARNING_BG, |ui| {
            ui.label(RichText::new(format!("{}  {}", ic::SHIELD, if st == firewall::Status::Blocked { "Windows is blocking your phone" } else { "Windows may block your phone" })).size(15.0).color(WARNING));
            ui.label(muted(match st {
                firewall::Status::Missing { public: true } => "This Wi-Fi is marked Public. Allow Cosmos Share once (Windows asks for permission).",
                _ => "Allow Cosmos Share once (Windows asks for permission).",
            }));
            if accent_button(ui, "Allow").clicked() { fw_add(v); }
        });
        ui.add_space(12.0);
    }

    let (visible, name) = { let s = hub::lock(); (s.settings.visible, s.settings.device_name.clone()) };
    // ---- receive state
    card(ui, cardc, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(4.0);
            let (r, _) = ui.allocate_exact_size(vec2(84.0, 84.0), egui::Sense::hover());
            if visible {
                // a static ring, no animation: an idle window costs no frames
                ui.painter().circle_stroke(r.center(), 40.0, egui::Stroke::new(2.0, ACCENT.gamma_multiply(0.35)));
            }
            avatar(ui, r.center(), 32.0, ic::LAPTOP, if visible { ACCENT } else { hover(ui) });
            ui.add_space(4.0);
            ui.label(bold(if visible { "Ready to receive" } else { "Hidden from phones" }, 22.0));
            ui.label(muted(if visible { format!("Phones on your Wi-Fi see \"{name}\" in Quick Share.") } else { "Phones can't see this laptop.".to_string() }));
        });
        ui.add_space(6.0);
        let mut vis = visible;
        if switch_row(ui, "Visible to nearby phones", "", &mut vis) { later(move || crate::set_visible(vis)); }
    });
    // ---- transfers
    let ids: Vec<TId> = hub::lock().transfers.iter().rev().map(|t| t.id).collect();
    if !ids.is_empty() {
        ui.add_space(24.0);
        section(ui, "Transfers");
        for id in ids.into_iter().take(6) { transfer_card(ui, id, cardc, true); }
    }
    crate::relay_hook::transfer_lines(ui, cardc); // GALAXY RELAY HOOK

    // ---- send
    ui.add_space(12.0);
    card(ui, cardc, |ui| {
        let pending = hub::lock().pending_send.clone();
        ui.horizontal(|ui| {
            ui.label(bold("Send to", 16.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // secondary actions live in the ⋯ menu
                more_menu(ui, |ui| {
                    if ui.button(format!("{}  Choose files…", ic::ADD)).clicked() {
                        choose(v, Pick::Files, |f| hub::with(|s| s.pending_send.extend(f)));
                        ui.close();
                    }
                    ui.label(muted("Text or link"));
                    ui.add(egui::TextEdit::singleline(&mut v.text).hint_text("Type, then tap a phone").desired_width(220.0));
                    if !pending.is_empty() && ui.button("Clear chosen files").clicked() { hub::with(|s| s.pending_send.clear()); ui.close(); }
                });
            });
        });
        let hint = match pending.len() {
            0 if v.text.trim().is_empty() => "Tap a phone, or drop files on it.".to_string(),
            0 => "Tap a phone to send your text.".to_string(),
            1 => format!("{} — tap a phone.", pending[0].file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
            n => format!("{n} files — tap a phone."),
        };
        ui.label(muted(hint));
        ui.add_space(6.0);
        devices(ui, v);
    });
}

fn devices(ui: &mut Ui, v: &mut View) {
    let (qs, phone) = {
        let s = hub::lock();
        let paired = !crate::link::trusted().is_empty();
        (s.qs_devices.clone(), paired.then(|| (s.phone.name.clone(), s.phone.connected, s.phone.battery)))
    };
    let mut targets: Vec<(Target, String, &str, String)> = vec![];
    if let Some((name, connected, bat)) = phone {
        let sub = if connected { bat.map(|b| format!("Cosmos Link · {b} %")).unwrap_or("Cosmos Link".into()) } else { "Offline · queued".into() };
        targets.push((Target::Phone, if name.is_empty() { "My phone".into() } else { name }, ic::LINK, sub));
    }
    for d in qs {
        let icon = match d.kind { DeviceKind::Laptop => ic::LAPTOP, DeviceKind::Tablet => ic::TABLET, _ => ic::PHONE };
        targets.push((Target::Qs(d.clone()), d.name.clone(), icon, "Quick Share".into()));
    }
    if targets.is_empty() {
        ui.label(muted("Looking for phones… On the phone, open Quick Share (Everyone)."));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for (t, name, icon, sub) in targets {
            let (rect, resp) = ui.allocate_exact_size(vec2(96.0, 112.0), egui::Sense::click());
            let c = egui::pos2(rect.center().x, rect.top() + 36.0);
            let fill = if resp.hovered() { ACCENT_HOVER } else { ACCENT };
            avatar(ui, c, 32.0, icon, fill);
            ui.painter().text(egui::pos2(c.x, rect.top() + 80.0), egui::Align2::CENTER_CENTER, &name, egui::FontId::proportional(13.0), TEXT);
            ui.painter().text(egui::pos2(c.x, rect.top() + 98.0), egui::Align2::CENTER_CENTER, &sub, egui::FontId::proportional(11.0), MUTED);
            v.targets.push((rect, t.clone()));
            if resp.clicked() {
                let files = std::mem::take(&mut hub::lock().pending_send);
                if !files.is_empty() { send_to(&t, files); }
                else if !v.text.trim().is_empty() { send_text_to(&t, &v.text); v.text.clear(); }
                else {
                    let t = t.clone();
                    choose(v, Pick::Files, move |f| send_to(&t, f));
                }
            }
        }
    });
}

/// Progress / consent / result card for one transfer.
pub fn transfer_card(ui: &mut Ui, id: TId, fill: Color32, full: bool) {
    let snap = {
        let s = hub::lock();
        s.transfers.iter().find(|t| t.id == id).map(|t: &Transfer| (t.incoming, t.via, t.peer.clone(), t.title(), t.pin.clone(), t.status.clone(),
            t.progress(), t.total, t.bytes, t.rate, t.attempt, t.files.iter().filter_map(|f| f.path.clone()).collect::<Vec<_>>(), t.text.clone(), t.files.len()))
    };
    let Some((incoming, via, peer, title, pin, status, prog, total, bytes, rate, attempt, paths, text, nfiles)) = snap else { return };
    ui.add_space(8.0);
    card(ui, fill, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), egui::Sense::hover());
            avatar(ui, r.center(), 20.0, if incoming { ic::DOWNLOAD } else { ic::UPLOAD }, if status == Status::Done { OK } else { ACCENT });
            ui.vertical(|ui| {
                ui.label(bold(&title, 15.0));
                let via_s = if via == Via::Link { "Cosmos Link" } else { "Quick Share" };
                ui.label(muted(format!("{} {peer} · {via_s}{}", if incoming { "from" } else { "to" }, if total > 0 { format!(" · {}", size(total)) } else { String::new() })));
            });
            if !status.finished() && status != Status::Consent {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, ic::CLOSE, "Cancel").clicked() { cancel(id, via); }
                });
            }
        });
        match &status {
            Status::Consent => {
                if let Some(pin) = &pin { ui.label(RichText::new(format!("PIN {pin}  ·  check that the phone shows the same")).color(ACCENT_TEXT).size(13.0)); }
                ui.horizontal(|ui| {
                    if soft_button(ui, "Decline").clicked() { respond(id, false); }
                    if accent_button(ui, "Accept").clicked() { respond(id, true); }
                });
            }
            Status::Connecting => { ui.label(muted(if attempt > 1 { format!("Reconnecting (attempt {attempt})…") } else { "Connecting…".into() })); }
            Status::WaitingPeer => {
                ui.label(muted("Waiting for the phone to accept…"));
                if let Some(pin) = &pin { ui.label(RichText::new(format!("PIN {pin}")).color(ACCENT_TEXT)); }
            }
            Status::Transferring => {
                progress(ui, prog);
                let eta = if rate > 1.0 && total > bytes { format!(" · {} s left", ((total - bytes) as f64 / rate).ceil()) } else { String::new() };
                ui.label(muted(format!("{} of {} · {:.1} MB/s{eta}", size(bytes), size(total), rate / 1048576.0)));
            }
            Status::Done => {
                if let Some((kind, t)) = &text {
                    ui.add(egui::Label::new(RichText::new(t).size(13.0)).wrap());
                    ui.horizontal(|ui| {
                        if *kind == hub::TextKind::Url && soft_button(ui, "Open link").clicked() { shell::open(t); }
                        if soft_button(ui, "Copy").clicked() { ui.ctx().copy_text(t.clone()); }
                    });
                } else if incoming && full {
                    result_actions(ui, &paths, nfiles);
                } else {
                    ui.label(RichText::new(format!("{} Sent", ic::CHECK)).color(OK));
                }
            }
            Status::Failed(e) => { ui.add(egui::Label::new(RichText::new(e).color(DANGER).size(13.0)).wrap()); }
            Status::Declined => { ui.label(muted("Declined")); }
            Status::Cancelled => { ui.label(muted("Cancelled")); }
        }
    });
}

/// Received files: one main button (Open, or Show in Files for several), the rest in ⋯
/// (Show in Cosmos Files, Open in Cosmos Gallery).
pub fn result_actions(ui: &mut Ui, paths: &[PathBuf], nfiles: usize) {
    let Some(first) = paths.first() else { return };
    let media = paths.iter().find(|p| shell::is_media(p)).filter(|_| shell::has_gallery());
    ui.horizontal(|ui| {
        if paths.len() == 1 {
            if accent_button(ui, &format!("{}  Open", ic::OPEN)).clicked() { shell::open_path(first); }
        } else if accent_button(ui, &format!("{}  Show in Files", ic::FOLDER)).clicked() { shell::show_in_files(first); }
        more_menu(ui, |ui| {
            if ui.button(format!("{}  Show in Files", ic::FOLDER)).clicked() { shell::show_in_files(first); ui.close(); }
            if let Some(m) = media { if ui.button(format!("{}  Open in Gallery", ic::PHOTO)).clicked() { shell::open_in_gallery(m); ui.close(); } }
        });
        if nfiles > paths.len() { ui.label(muted(format!("{} of {nfiles} saved", paths.len()))); }
    });
}

pub fn respond(id: TId, yes: bool) {
    // take the callback, then call it without holding the hub lock (it locks the connection)
    let f = hub::lock().transfers.iter_mut().find(|t| t.id == id).and_then(|t| t.respond.take());
    if let Some(f) = f { std::thread::spawn(move || f(yes)); }
    hub::with(|s| s.toasts.retain(|t| !matches!(t.toast, hub::Toast::Consent(x) if x == id)));
}

pub fn cancel(id: TId, via: Via) {
    hub::update(id, |t| t.cancel.store(true, Ordering::Relaxed));
    match via {
        Via::Link => later(move || crate::link::cancel(id)),
        Via::QuickShare => {
            // waiting for our consent: decline; otherwise the transfer thread sees the flag
            let pending = hub::lock().transfers.iter().any(|t| t.id == id && t.respond.is_some());
            if pending { respond(id, false); }
        }
    }
}

// ------------------------------------------------------------------ Phone (Cosmos Link)

fn phone_page(ui: &mut Ui, v: &mut View, cardc: Color32) {
    let peers = crate::link::trusted();
    let pairing_open = hub::lock().pairing.is_some();
    // taken first, so the request can't linger and reopen pairing after a phone was paired
    let want_pair = crate::sys::tray::WANT_PAIR.swap(false, Ordering::Relaxed);
    if pairing_open || peers.is_empty() || want_pair {
        if want_pair && !pairing_open { v.pair = Some(crate::link::start_pairing()); }
        pair_card(ui, v, cardc, peers.is_empty());
        if peers.is_empty() { return; }
        ui.add_space(10.0);
    }
    let (connected, name, bat, charging, hotspot, media, notifs, events) = {
        let s = hub::lock();
        let now = hub::now_ms();
        let ev: Vec<_> = s.calendar.events.iter().filter(|e| e.end_ms >= now).take(4).cloned().collect();
        (s.phone.connected, s.phone.name.clone(), s.phone.battery, s.phone.charging, s.phone.hotspot,
         s.phone.media.clone(), s.phone.notifs.clone(), ev)
    };
    let name = if name.is_empty() { peers.first().map(|p| p.name.clone()).unwrap_or_default() } else { name };
    card(ui, cardc, |ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(56.0, 56.0), egui::Sense::hover());
            avatar(ui, r.center(), 28.0, ic::PHONE, if connected { ACCENT } else { hover(ui) });
            ui.vertical(|ui| {
                ui.label(bold(&name, 18.0));
                ui.label(muted(if !connected { "Not connected" } else if hotspot { "Connected · phone hotspot" } else { "Connected" }));
            });
            if let Some(b) = bat {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(bold(format!("{} {b} %", if charging { ic::CHARGING } else { ic::BATTERY }), 16.0));
                });
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ringing = hub::lock().phone.ringing_until.is_some_and(|u| u > std::time::Instant::now());
            if connected && ringing {
                if accent_button(ui, &format!("{}  Stop ringing", ic::RING)).clicked() { later(crate::link::stop_find_phone); }
            } else if connected {
                if accent_button(ui, &format!("{}  Find my phone", ic::RING)).clicked() { later(|| { crate::link::find_phone(); }); }
            } else {
                ui.label(muted("Open Cosmos Link on the phone."));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                more_menu(ui, |ui| {
                    if ui.button(format!("{}  Send files…", ic::SEND)).clicked() {
                        choose(v, Pick::Files, crate::relay_hook::send_files); // GALAXY RELAY HOOK
                        ui.close();
                    }
                    ui.label(muted("Open a link on the phone"));
                    let r = ui.add(egui::TextEdit::singleline(&mut v.link_text).hint_text("https://…").desired_width(220.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && v.link_text.starts_with("http") {
                        let url = std::mem::take(&mut v.link_text);
                        later(move || { crate::link::send_url(&url); });
                        ui.close();
                    }
                });
            });
        });
    });

    if let Some(m) = media {
        ui.add_space(12.0);
        card(ui, cardc, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 140.0);
                    ui.label(bold(if m.title.is_empty() { "Playing on your phone" } else { &m.title }, 15.0));
                    ui.label(muted(&m.artist));
                });
                if icon_button(ui, ic::PREV, "Previous").clicked() { later(|| { crate::link::media(MediaCmd::Prev); }); }
                if icon_button(ui, if m.playing { ic::PAUSE } else { ic::PLAY }, "Play/Pause").clicked() {
                    let playing = m.playing;
                    later(move || { crate::link::media(if playing { MediaCmd::Pause } else { MediaCmd::Play }); });
                }
                if icon_button(ui, ic::NEXT, "Next").clicked() { later(|| { crate::link::media(MediaCmd::Next); }); }
            });
        });
    }

    if !events.is_empty() {
        ui.add_space(12.0);
        card(ui, cardc, |ui| {
            ui.label(bold(format!("{}  Coming up", ic::CALENDAR), 15.0));
            for e in events {
                ui.label(RichText::new(format!("{}  {}", fmt_time(e.start_ms, e.all_day), e.title)).size(13.0));
            }
        });
    }

    ui.add_space(24.0);
    ui.horizontal(|ui| {
        section(ui, "Notifications");
        if !notifs.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Clear all").clicked() { let keys: Vec<String> = notifs.iter().map(|n| n.key.clone()).collect(); later(move || for k in keys { crate::link::notif_dismiss(&k); }); }
            });
        }
    });
    if notifs.is_empty() { ui.label(muted("Phone notifications appear here when Cosmos Link is connected.")); }
    for n in notifs.iter().take(30) {
        ui.add_space(8.0);
        card(ui, cardc, |ui| notif_body(ui, n, &mut v.icons, None));
    }
}

/// Local wall-clock time for calendar entries.
fn fmt_time(ms: i64, all_day: bool) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft_val = (ms as u64 + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ft_val as u32, dwHighDateTime: (ft_val >> 32) as u32 };
    let (mut utc, mut loc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        if FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut loc).is_err() { return String::new(); }
    }
    if all_day { format!("{:02}.{:02}. all day", loc.wDay, loc.wMonth) } else { format!("{:02}.{:02}. {:02}:{:02}", loc.wDay, loc.wMonth, loc.wHour, loc.wMinute) }
}

/// Icon, app, title, text, action buttons and (optionally) a reply box.
pub fn notif_body(ui: &mut Ui, n: &hub::PhoneNotif, icons: &mut HashMap<String, egui::TextureHandle>, reply: Option<&mut String>) {
    ui.horizontal(|ui| {
        let tex = n.icon.as_ref().and_then(|data| {
            if !icons.contains_key(&n.key) {
                if let Some(img) = png_image(data) { icons.insert(n.key.clone(), ui.ctx().load_texture(&n.key, img, egui::TextureOptions::LINEAR)); }
            }
            icons.get(&n.key).cloned()
        });
        match tex {
            Some(t) => { ui.add(egui::Image::new((t.id(), vec2(36.0, 36.0))).corner_radius(18)); }
            None => { let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover()); avatar(ui, r.center(), 18.0, ic::BELL, ACCENT_BG); }
        }
        ui.vertical(|ui| {
            ui.set_width(ui.available_width() - 40.0);
            let ago = n.when.elapsed().map(|d| d.as_secs()).unwrap_or(0);
            ui.label(muted(if ago < 60 { n.app.clone() } else { format!("{} · {}", n.app, when(hub::now_ms() - ago as i64 * 1000)) }));
            ui.label(bold(&n.title, 14.5));
            if !n.text.is_empty() { ui.add(egui::Label::new(RichText::new(&n.text).size(13.0)).wrap()); }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let x = ui.small_button(ic::CLOSE);
            if tip(ui, x, "Dismiss on the phone too").clicked() { let k = n.key.clone(); later(move || crate::link::notif_dismiss(&k)); }
        });
    });
    let has_reply = n.actions.iter().any(|a| a.reply);
    if has_reply {
        if let Some(r) = reply {
            ui.horizontal(|ui| {
                let resp = ui.add(egui::TextEdit::singleline(r).hint_text("Reply").desired_width(ui.available_width() - 50.0));
                let send = icon_button(ui, ic::SEND, "Send reply").clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if send && !r.trim().is_empty() {
                    if let Some(a) = n.actions.iter().find(|a| a.reply) { let (k, a, text) = (n.key.clone(), a.id.clone(), r.trim().to_string()); later(move || crate::link::notif_action(&k, &a, Some(text))); }
                    r.clear();
                }
            });
        }
    }
    let plain: Vec<_> = n.actions.iter().filter(|a| !a.reply).collect();
    if !plain.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for a in plain {
                if soft_button(ui, &a.title).clicked() { let (k, a) = (n.key.clone(), a.id.clone()); later(move || crate::link::notif_action(&k, &a, None)); }
            }
        });
    }
}

fn pair_card(ui: &mut Ui, v: &mut View, cardc: Color32, first: bool) {
    card(ui, cardc, |ui| {
        ui.label(bold(if first { "Link your phone" } else { "Pair another phone" }, 18.0));
        ui.label(muted("Cosmos Link on your phone gives you notifications, clipboard, battery, media controls, calendar and fast resumable transfers."));
        ui.add_space(6.0);
        match v.pair.clone() {
            Some(p) if hub::lock().pairing.as_ref().is_some_and(|(_, d)| std::time::Instant::now() < *d) => {
                ui.vertical_centered(|ui| {
                    qr::draw(ui, &p.to_url(), 220.0);
                    ui.add_space(6.0);
                    ui.label(muted("In Cosmos Link on the phone: Pair → scan this code, or type"));
                    let code = format!("{} {}", &p.code[..3], &p.code[3..]);
                    ui.label(bold(code, 30.0).color(ACCENT_TEXT));
                    ui.label(muted(format!("Laptop fingerprint {}", galaxy_link_proto::pair::short_fp(&p.fp))));
                    if soft_button(ui, "Stop pairing").clicked() { crate::link::stop_pairing(); v.pair = None; }
                });
            }
            _ => {
                if accent_button(ui, &format!("{}  Show pairing code", ic::QR)).clicked() { v.pair = Some(crate::link::start_pairing()); }
                ui.label(muted("Phone and laptop must be on the same Wi-Fi (or the laptop on the phone's hotspot)."));
            }
        }
    });
}

// ------------------------------------------------------------------ History

fn history_page(ui: &mut Ui, cardc: Color32) {
    let hist = hub::lock().history.clone();
    ui.horizontal(|ui| {
        section(ui, "History");
        if !hist.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.small_button("Clear").clicked() { hub::clear_history(); } });
        }
    });
    if hist.is_empty() { ui.label(muted("Nothing shared yet.")); return; }
    for h in hist.iter().take(200) {
        ui.add_space(8.0);
        card(ui, cardc, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), egui::Sense::hover());
                avatar(ui, r.center(), 17.0, if h.incoming { ic::DOWNLOAD } else { ic::UPLOAD }, if h.ok { ACCENT_BG } else { DANGER_BG });
                ui.vertical(|ui| {
                    let title = match h.files.len() { 0 => "—".to_string(), 1 => h.files[0].clone(), n => format!("{} and {} more", h.files[0], n - 1) };
                    ui.label(RichText::new(title).size(14.0));
                    let via = if h.via == Via::Link { "Cosmos Link" } else { "Quick Share" };
                    let status = if h.ok { format!("{} · {:.1} s", size(h.bytes), h.secs) } else { h.error.clone() };
                    ui.label(muted(format!("{} {} · {via} · {} · {status}", if h.incoming { "From" } else { "To" }, h.peer, when(h.time_ms))));
                });
            });
            if h.incoming && h.ok && !h.paths.is_empty() {
                let existing: Vec<PathBuf> = h.paths.iter().filter(|p| p.exists()).cloned().collect();
                if !existing.is_empty() { result_actions(ui, &existing, existing.len()); }
            }
        });
    }
}

// ------------------------------------------------------------------ Settings

fn fw_add(v: &mut View) {
    v.info = "Waiting for Windows permission…".into();
    std::thread::spawn(move || {
        match firewall::add() { Ok(()) => hub::banner("Windows Firewall now allows Cosmos Share.", false), Err(e) => hub::banner(e, true) }
        crate::check_firewall();
    });
}

/// "More": History, Settings and About (everything that isn't the daily job).
fn more_page(ui: &mut Ui, v: &mut View, cardc: Color32, m: More) {
    if m != More::Menu {
        if ui.add(egui::Button::new(RichText::new(format!("{}  More", ic::BACK)).size(15.0)).fill(Color32::TRANSPARENT).min_size(vec2(0.0, 44.0))).clicked() {
            v.page = Page::More(More::Menu);
        }
    }
    match m {
        More::Menu => {
            // list rows with their subtitle visible (it used to hide in a tooltip)
            egui::Frame::new().fill(cardc).corner_radius(20).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                for (icon, label, sub, to) in [
                    (ic::HISTORY, "History", "What you sent and received", More::History),
                    (ic::SETTINGS, "Settings", "Name, start with Windows, phone", More::Settings),
                    (ic::INFO, "About", "Version and licence", More::About),
                ] {
                    if nav_row(ui, icon, label, sub).clicked() { v.page = Page::More(to); }
                }
            });
        }
        More::History => history_page(ui, cardc),
        More::Settings => settings_page(ui, v, cardc),
        More::About => about_page(ui, cardc),
    }
}

fn about_page(ui: &mut Ui, cardc: Color32) {
    card(ui, cardc, |ui| {
        ui.label(bold(format!("Cosmos Share {}", env!("CARGO_PKG_VERSION")), 18.0));
        ui.label(muted(if cfg!(target_arch = "x86_64") { "Part of Cosmos Suite · native x64" } else { "Part of Cosmos Suite · native ARM64" }));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new("Free software under the GNU GPL v3. Quick Share support is based on rquickshare by Martichou (GPL-3.0), which builds on NearDrop by grishka; protocol definitions © The Chromium Authors. Uses rustls, ring, RustCrypto, mdns-sd, egui and qrcode.").size(13.0)).wrap());
        ui.horizontal(|ui| {
            if soft_button(ui, "Licence").clicked() { shell::open_path(&crate::settings::exe_dir().join("LICENSE.txt")); }
            if soft_button(ui, "Notices").clicked() { shell::open_path(&crate::settings::exe_dir().join("THIRD-PARTY-NOTICES.txt")); }
        });
    });
}

/// Change and save the settings from a picker (which may answer after the page was drawn).
fn change_settings(f: impl FnOnce(&mut crate::settings::Settings)) {
    hub::with(|s| { f(&mut s.settings); s.settings.save(); });
}

fn settings_page(ui: &mut Ui, v: &mut View, cardc: Color32) {
    let mut s = hub::lock().settings.clone();
    let before = s.clone();
    // the short list: what most people ever change
    // ("Visible to nearby phones" lives on Home, next to the state it changes)
    card(ui, cardc, |ui| {
        if !crate::hosted() { // hosted by Cosmos Taskbar: it starts with Windows anyway
            let mut au = v.autostart;
            if switch_row(ui, "Start with Windows", "Ready to receive after sign-in", &mut au) { reg::set_autostart(au); v.autostart = reg::autostart(); }
        }
        let mut cm = v.ctx_menu;
        if switch_row(ui, "Send from Explorer", "Right-click a file → Send with Cosmos Share", &mut cm) {
            reg::install_context_menu(cm);
            v.ctx_menu = reg::context_menu_installed();
        }
        switch_row(ui, "Clipboard sync", "Copy on one, paste on the other", &mut s.clipboard_sync);
        switch_row(ui, "Phone notifications", "Show them on the laptop", &mut s.mirror_notifications);
    });
    ui.add_space(16.0);
    crate::relay_hook::settings_card(ui, cardc); // GALAXY RELAY HOOK
    egui::CollapsingHeader::new(bold("More settings", 15.0).color(MUTED)).default_open(false).show(ui, |ui| {
        more_settings(ui, v, cardc, &mut s);
    });
    if !v.info.is_empty() { ui.label(muted(&v.info)); }

    if s != before {
        let (renamed, vis, ble, perf) = (s.device_name != before.device_name, s.visible != before.visible, s.ble_listen != before.ble_listen, s.perf && !before.perf);
        s.save();
        hub::with(|st| st.settings = s.clone());
        if renamed || vis { later(crate::net::mdns::refresh); }
        if ble || vis { let on = s.ble_listen && s.visible; later(move || crate::net::ble::listen(on)); }
        if perf { crate::sys::perf::start(std::time::Instant::now()); }
        if !s.perf { crate::sys::perf::ON.store(false, Ordering::Relaxed); }
    }
}

fn more_settings(ui: &mut Ui, v: &mut View, cardc: Color32, s: &mut crate::settings::Settings) {
    card(ui, cardc, |ui| {
        ui.label(RichText::new("Name phones see").size(15.0));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut v.name_edit).desired_width(ui.available_width() - 100.0));
            if soft_button(ui, "Rename").clicked() && !v.name_edit.trim().is_empty() { s.device_name = v.name_edit.trim().chars().take(40).collect(); }
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Save received files to").size(15.0));
        ui.label(muted(s.downloads().display().to_string()));
        ui.horizontal(|ui| {
            if soft_button(ui, "Change…").clicked() { choose(v, Pick::Folder("Save received files to"), |f| change_settings(|s| s.download_dir = f.into_iter().next())); }
            if s.download_dir.is_some() && soft_button(ui, "Reset").clicked() { s.download_dir = None; }
        });
    });

    ui.add_space(12.0);
    card(ui, cardc, |ui| {
        ui.label(RichText::new("Accept without asking").size(15.0));
        ui.label(muted("Only for your own devices (matched by name)."));
        let mut remove = None;
        for (i, n) in s.auto_accept.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(n);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if icon_button(ui, ic::DELETE, "Remove").clicked() { remove = Some(i); } });
            });
        }
        if let Some(i) = remove { s.auto_accept.remove(i); }
        let recent: Vec<String> = {
            let h = &hub::lock().history;
            let mut v: Vec<String> = h.iter().filter(|e| e.incoming && e.via == Via::QuickShare).map(|e| e.peer.clone()).collect();
            v.dedup();
            v.into_iter().filter(|p| !s.auto_accept.contains(p)).take(3).collect()
        };
        ui.horizontal_wrapped(|ui| {
            for p in recent { if soft_button(ui, &format!("{} {p}", ic::ADD)).clicked() { s.auto_accept.push(p); } }
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut v.auto_add).hint_text("Device name").desired_width(ui.available_width() - 80.0));
            if soft_button(ui, "Add").clicked() && !v.auto_add.trim().is_empty() { s.auto_accept.push(v.auto_add.trim().to_string()); v.auto_add.clear(); }
        });
    });

    ui.add_space(12.0);
    card(ui, cardc, |ui| {
        let fw = hub::lock().firewall;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 120.0);
                ui.label(RichText::new("Windows Firewall").size(15.0));
                ui.label(muted(match fw { Some(firewall::Status::Allowed) => "Allowed for Cosmos Share", Some(firewall::Status::Blocked) => "Blocked by a Windows rule", Some(firewall::Status::Missing { .. }) => "Not allowed on this network", _ => "Checking…" }));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if fw == Some(firewall::Status::Allowed) {
                    if soft_button(ui, "Remove").clicked() {
                        std::thread::spawn(|| { match firewall::remove() { Ok(()) => hub::banner("Firewall rule removed.", false), Err(e) => hub::banner(e, true) } crate::check_firewall(); });
                    }
                } else if accent_button(ui, "Allow").clicked() { fw_add(v); }
            });
        });
        switch_row(ui, "Bluetooth: notice phones", "Re-announce when a phone starts sharing", &mut s.ble_listen);
        switch_row(ui, "Bluetooth: wake phones", "When you send, for 2 minutes", &mut s.ble_wake);
        switch_row(ui, "Open links from the phone", "Web links only", &mut s.open_links);
        switch_row(ui, "Performance log", "Writes perf.jsonl", &mut s.perf);
    });

    ui.add_space(12.0);
    card(ui, cardc, |ui| {
        ui.label(RichText::new("Paired phones").size(15.0));
        let peers = crate::link::trusted();
        if peers.is_empty() { ui.label(muted("None yet.")); }
        for p in peers {
            ui.horizontal(|ui| {
                ui.label(format!("{}  {}", ic::PHONE, p.name));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if soft_button(ui, "Unpair").clicked() { let id = p.id.clone(); later(move || crate::link::revoke(&id)); }
                });
            });
        }
        if soft_button(ui, &format!("{}  Pair a phone", ic::QR)).clicked() { v.pair = Some(crate::link::start_pairing()); v.page = Page::Phone; }
        ui.add_space(4.0);
        ui.label(RichText::new("Folders your phone can open").size(15.0));
        ui.label(muted("Read-only. None by default."));
        let mut remove = None;
        for (i, f) in s.shared_folders.iter().enumerate() {
            ui.horizontal(|ui| {
                let r = ui.label(format!("{}  {}", ic::FOLDER, f.name));
                tip(ui, r, f.path.display().to_string());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if icon_button(ui, ic::DELETE, "Stop sharing").clicked() { remove = Some(i); } });
            });
        }
        if let Some(i) = remove { s.shared_folders.remove(i); }
        if soft_button(ui, &format!("{}  Share a folder…", ic::ADD)).clicked() {
            choose(v, Pick::Folder("Share a folder with your phone"), |f| for p in f {
                change_settings(|s| {
                    let mut name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Folder".into());
                    while s.shared_folders.iter().any(|f| f.name == name) { name.push_str(" 2"); }
                    s.shared_folders.push(crate::settings::SharedFolder { name, path: p });
                });
            });
        }
    });
}
