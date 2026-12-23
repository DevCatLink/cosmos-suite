//! Pairing QR code (pure-Rust `qrcode` crate), drawn as vector squares on a white card.

use egui::{Color32, Ui, vec2};
use qrcode::{Color, EcLevel, QrCode};

pub fn draw(ui: &mut Ui, data: &str, size: f32) {
    let Ok(code) = QrCode::with_error_correction_level(data.as_bytes(), EcLevel::M) else {
        ui.label("Couldn't make the QR code");
        return;
    };
    let n = code.width();
    let colors = code.to_colors();
    let quiet = 3.0;
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 18.0, Color32::WHITE);
    let cell = size / (n as f32 + quiet * 2.0);
    for y in 0..n {
        for x in 0..n {
            if colors[y * n + x] == Color::Dark {
                let min = rect.min + vec2((x as f32 + quiet) * cell, (y as f32 + quiet) * cell);
                // overlap by a hair so no seams show between modules
                p.rect_filled(egui::Rect::from_min_size(min, vec2(cell + 0.5, cell + 0.5)), 0.0, Color32::BLACK);
            }
        }
    }
}
