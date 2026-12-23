//! Pairing: a big 4-digit PIN to type into Sunshine (web UI → PIN) while Cosmos Play waits.

use egui::{RichText, Ui, vec2};

use super::*;
use crate::app::App;

pub fn page(ui: &mut Ui, app: &mut App, i: usize) {
    let name = app.hosts.get(i).map(|h| h.name.clone()).unwrap_or_default();
    let back = title_bar(ui, true, &format!("Connect to {name}"), "Only once: the PC remembers this device.", |_| {});
    if back { app.cancel_pairing(); return; }
    let device = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Cosmos Play".into());
    let Some(p) = &app.pair else { return };
    let (pin, busy, error) = (p.pin.clone(), p.busy, p.error.clone());
    egui::ScrollArea::vertical().id_salt("pair").auto_shrink([false, false]).show(ui, |ui| column(ui, 600.0, |ui| {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.label(muted("Enter this PIN on the PC"));
            ui.add_space(12.0);
            pin_tiles(ui, &pin);
        });
        ui.add_space(24.0);
        card(ui, |ui| {
            ui.label(bold("On the PC running Sunshine", 16.0));
            ui.add_space(4.0);
            for (n, t) in [
                "Open the Sunshine web UI (https://localhost:47990 on the PC, or the tray icon → Open Sunshine).",
                "Go to the PIN tab.",
                &format!("Type {pin}, give this device a name (e.g. {device}) and press Send."),
            ].iter().enumerate() {
                ui.add(egui::Label::new(RichText::new(format!("{}.  {t}", n + 1)).size(14.5)).wrap());
            }
            ui.add_space(8.0);
            ui.add(egui::Label::new(muted("GeForce Experience shows a PIN box on the PC by itself.")).wrap());
        });
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            if let Some(e) = &error {
                ui.add(egui::Label::new(RichText::new(format!("{}  {e}", ic::WARN)).color(DANGER).size(15.0)).wrap());
                ui.add_space(12.0);
                let mut again = false;
                let mut cancel = false;
                centred_row(ui, |ui| { again = pill(ui, "Try again", true).clicked(); cancel = pill(ui, "Cancel", false).clicked(); });
                if again { app.start_pairing(i); }
                if cancel { app.cancel_pairing(); }
            } else if busy {
                centred_row(ui, |ui| { ui.add(egui::Spinner::new().size(20.0)); ui.label(muted("Waiting for the PIN…")); });
                ui.add_space(12.0);
                if pill(ui, "Cancel", false).clicked() { app.cancel_pairing(); }
            }
        });
        ui.add_space(16.0);
    }));
}

/// The digits side by side, each on its own tile. Painted into one fixed rectangle: a label that fills
/// its tile would take the whole row and push the other digits out of the window.
fn pin_tiles(ui: &mut Ui, pin: &str) {
    const TILE: egui::Vec2 = vec2(104.0, 132.0);
    const GAP: f32 = 16.0;
    let n = pin.chars().count() as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(n * TILE.x + (n - 1.0).max(0.0) * GAP, TILE.y), Sense::hover());
    let font = egui::FontId::new(76.0, egui::FontFamily::Name("bold".into()));
    for (k, d) in pin.chars().enumerate() {
        let tile = egui::Rect::from_min_size(rect.min + vec2(k as f32 * (TILE.x + GAP), 0.0), TILE);
        ui.painter().rect_filled(tile, R_CARD, bg(2));
        ui.painter().text(tile.center(), egui::Align2::CENTER_CENTER, d, font.clone(), pal().accent_text);
    }
}

/// A horizontal row centred in the available width (its width is measured on the first frame).
fn centred_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let id = ui.scope_id().with("centred-row").with(ui.cursor().top() as i32);
    let w: f32 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(0.0);
    let r = ui.horizontal(|ui| {
        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
        let start = ui.cursor().left();
        add(ui);
        ui.min_rect().right() - start
    });
    let measured = r.inner;
    if (measured - w).abs() > 0.5 { ui.ctx().data_mut(|d| d.insert_temp(id, measured)); ui.ctx().request_repaint(); }
}
