//! Hosts: every PC found on the network (mDNS) or added by address, as One UI cards with live
//! status. Tap = pair / open apps / wake; long-press or right-click for more.

use egui::{Color32, RichText, Sense, Stroke, Ui, pos2, vec2};

use super::*;
use crate::app::{App, Dialog, Screen, Status};

/// Card grid: at most three cards of 240–300 pt, centred, so the page never stretches.
const CARD_MIN: f32 = 240.0;
const CARD_H: f32 = 184.0;
const GAP: f32 = 16.0;
const GRID_MAX: f32 = 3.0 * 300.0 + 2.0 * GAP;

pub fn page(ui: &mut Ui, app: &mut App) {
    let pads = app.pads.lock().unwrap().len();
    let sub = match (app.hosts.len(), pads) {
        (0, _) => "Looking for PCs on this network…".to_string(),
        (n, 0) => format!("{n} PC{}", if n == 1 { "" } else { "s" }),
        (n, p) => format!("{n} PC{}  ·  {} {} controller{}", if n == 1 { "" } else { "s" }, ic::GAME, p, if p == 1 { "" } else { "s" }),
    };
    title_bar(ui, false, "Cosmos Play", &sub, |ui| {
        if icon_button(ui, ic::SETTINGS, "Settings").clicked() { app.open(Screen::Settings); }
        if icon_button(ui, ic::ADD, "Add a PC by address").clicked() { app.dialog = Some(Dialog::AddHost(String::new())); }
        if app.upd.chip(ui) { app.quit = true; }
    });
    if let Some(e) = &app.id_error {
        column(ui, 780.0, |ui| card(ui, |ui| { ui.add(egui::Label::new(RichText::new(format!("{}  Cosmos Play couldn't create its certificate: {e}", ic::WARN)).color(DANGER)).wrap()); }));
        ui.add_space(8.0);
    }
    egui::ScrollArea::vertical().id_salt("pcs").auto_shrink([false, false]).show(ui, |ui| {
        if app.hosts.is_empty() { empty(ui, app); return; }
        let avail = ui.available_width();
        let w = avail.min(GRID_MAX);
        let n = app.hosts.len();
        let cols = (((w + GAP) / (CARD_MIN + GAP)).floor().max(1.0) as usize).min(n).min(3);
        let cw = ((w - GAP * (cols - 1) as f32) / cols as f32).min(300.0);
        let grid_w = cw * cols as f32 + GAP * (cols - 1) as f32;
        let rows = n.div_ceil(cols);
        let any_up = app.rt.iter().any(|r| matches!(r.status, Status::Online | Status::Busy));
        // the block (cards + hint) sits a little above the middle instead of hugging the top
        let block_h = rows as f32 * (CARD_H + GAP) + if any_up { 0.0 } else { 64.0 };
        let free = ui.available_height() - block_h;
        if free > 0.0 { ui.add_space(free * 0.38); }
        let pad = ((avail - grid_w) / 2.0).max(0.0);
        for r in 0..rows {
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.spacing_mut().item_spacing.x = GAP;
                for c in 0..cols {
                    let i = r * cols + c;
                    if i >= n { break; }
                    host_card(ui, app, i, cw);
                }
            });
            ui.add_space(GAP);
        }
        if !any_up {
            // nothing reachable: one calm line under the cards, centred with them
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                ui.label(muted(format!("{}  Turn on your gaming PC. It needs Sunshine (free) running.", ic::INFO)));
            });
        }
    });
}

fn empty(ui: &mut Ui, app: &mut App) {
    let free = ui.available_height() - 300.0;
    ui.add_space((free * 0.38).max(24.0));
    ui.vertical_centered(|ui| {
        ui.set_max_width(440.0);
        let (r, _) = ui.allocate_exact_size(vec2(112.0, 112.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 56.0, pal().accent_bg);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::PC, egui::FontId::proportional(48.0), pal().accent_text);
        ui.add_space(16.0);
        ui.label(bold("No PCs yet", 22.0));
        ui.add_space(4.0);
        ui.add(egui::Label::new(muted("Start Sunshine on your gaming PC. It shows up here when it's on the same network, or add it by its IP address.")).wrap());
        ui.add_space(16.0);
        if pill(ui, &format!("{}  Add a PC", ic::ADD), true).clicked() { app.dialog = Some(Dialog::AddHost(String::new())); }
    });
}

fn host_card(ui: &mut Ui, app: &mut App, i: usize, w: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, CARD_H), Sense::click());
    let h = &app.hosts[i];
    let rt = &app.rt[i];
    let paired = h.paired();
    let status = rt.status;
    let has_mac = !h.mac.is_empty();
    let waking = rt.waking.is_some_and(|t| t.elapsed().as_secs() < 120);
    let p = ui.painter();
    let hovered = resp.hovered() || resp.has_focus();
    p.rect_filled(rect, R_CARD, if hovered { bg(3) } else { bg(2) });
    if resp.has_focus() { p.rect_stroke(rect, R_CARD, Stroke::new(2.0, accent()), egui::StrokeKind::Inside); }
    // monitor glyph with a status dot (24 px inset like the text below)
    let icon_c = pos2(rect.left() + 24.0 + 28.0, rect.top() + 24.0 + 28.0);
    let online = matches!(status, Status::Online | Status::Busy);
    p.circle_filled(icon_c, 28.0, if online { pal().accent_bg } else { bg(3) });
    p.text(icon_c, egui::Align2::CENTER_CENTER, ic::PC, egui::FontId::proportional(26.0), if online { pal().accent_text } else { MUTED });
    let dot = match status { Status::Online => GOOD, Status::Busy => WARN, Status::Offline => DISABLED, Status::Unknown => bg(4) };
    p.circle_filled(icon_c + vec2(20.0, 20.0), 7.0, dot);
    p.circle_stroke(icon_c + vec2(20.0, 20.0), 7.0, Stroke::new(2.5, if hovered { bg(3) } else { bg(2) }));
    let name = if h.name.is_empty() { h.address.clone() } else { h.name.clone() };
    let text_w = w - 48.0;
    let title = ui.painter().layout(name, egui::FontId::new(18.0, egui::FontFamily::Name("bold".into())), TEXT, text_w);
    let title = if title.rows.len() > 1 {
        // one line, ellipsised: the address underneath still identifies the PC
        let mut job = egui::text::LayoutJob::simple_singleline(title.text().to_string(), egui::FontId::new(18.0, egui::FontFamily::Name("bold".into())), TEXT);
        job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
        ui.painter().layout_job(job)
    } else { title };
    ui.painter().galley(pos2(rect.left() + 24.0, rect.top() + 92.0), title, TEXT);
    ui.painter().text(pos2(rect.left() + 24.0, rect.top() + 116.0), egui::Align2::LEFT_TOP, &h.address, egui::FontId::proportional(13.0), MUTED);
    let (label, fg, fill) = match (status, paired) {
        (Status::Unknown, _) => ("Checking…", MUTED, bg(3)),
        (Status::Offline, _) if waking => ("Waking up…", pal().accent_text, pal().accent_bg),
        (Status::Offline, _) => ("Offline", MUTED, bg(3)),
        (_, false) => ("Tap to connect", pal().on_accent, accent()),
        (Status::Busy, true) => ("Playing", Color32::from_rgb(0xFF, 0xD3, 0x8A), Color32::from_rgb(0x3A, 0x2C, 0x12)),
        _ => ("Ready", Color32::from_rgb(0xA6, 0xF0, 0xC6), Color32::from_rgb(0x12, 0x33, 0x22)),
    };
    // bottom row: status chip on the left, ⋯ on the right, both centred on the same line
    let row_y = rect.bottom() - 16.0 - 22.0;
    let chip_font = egui::FontId::proportional(13.0);
    let g = ui.painter().layout_no_wrap(label.to_string(), chip_font.clone(), fg);
    let chip_r = egui::Rect::from_center_size(pos2(rect.left() + 24.0 + (g.size().x + 24.0) / 2.0, row_y), vec2(g.size().x + 24.0, 28.0));
    let p = ui.painter();
    p.rect_filled(chip_r, PILL, fill);
    p.galley(chip_r.center() - g.size() / 2.0, g, fg);
    let resp = resp.on_hover_text(match (status, paired) {
        (Status::Offline, _) if has_mac => "Tap to wake this PC",
        (Status::Offline, _) => "Offline (no MAC address saved for wake-on-LAN yet)",
        (_, false) => "Pair with this PC",
        _ => "Show games",
    });
    if resp.clicked() {
        match (status, paired) {
            (Status::Offline, _) if has_mac => app.wake_host(i),
            (Status::Offline, _) | (Status::Unknown, _) => { app.refresh(i); app.toast("Checking the PC…"); }
            (_, false) => app.start_pairing(i),
            _ => app.open(Screen::Apps(i)),
        }
    }
    // ⋯ : the card's secondary actions (also long-press / right-click)
    let more = egui::Rect::from_center_size(pos2(rect.right() - 16.0 - 22.0, row_y), vec2(44.0, 44.0));
    let mresp = more_dots(ui, more, resp.id.with("more"));
    let offline = status == Status::Offline;
    let menu = |ui: &mut Ui, app: &mut App| {
        if offline && has_mac && menu_item(ui, ic::POWER, "Wake PC", false) { app.wake_host(i); ui.close(); }
        if paired && !offline && menu_item(ui, ic::GAME, "Games", false) { app.open(Screen::Apps(i)); ui.close(); }
        if !offline && menu_item(ui, ic::LOCK, if paired { "Pair again" } else { "Pair" }, false) { app.start_pairing(i); ui.close(); }
        if menu_item(ui, ic::SETTINGS, "Stream settings", false) { app.open(Screen::HostSettings(i)); ui.close(); }
        if menu_item(ui, ic::REFRESH, "Refresh", false) { app.refresh(i); ui.close(); }
        divider(ui);
        if menu_item(ui, ic::DELETE, "Remove", true) { app.dialog = Some(Dialog::RemoveHost(i)); ui.close(); }
    };
    egui::Popup::menu(&mresp).id(mresp.id.with("menu")).show(|ui| { ui.set_width(220.0); menu(ui, app) });
    resp.context_menu(|ui| { ui.set_width(220.0); menu(ui, app) });
}
