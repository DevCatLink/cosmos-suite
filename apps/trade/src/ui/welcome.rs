//! The first start: how much play money, and which market.

use super::*;
use crate::app::Mode;
use cosmos_trade_core::money::Fx;

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "welcome", 640.0, |ui| {
        ui.add_space(24.0);
        ui.label(bold("Cosmos Trade", 28.0));
        ui.label(RichText::new("Buy and sell shares, gold and coins with play money. You can't win or lose anything real.").size(15.0).color(MUTED));
        ui.add_space(20.0);
        ui.label(bold("Play money to start with", 16.0));
        ui.horizontal_wrapped(|ui| for v in [1_000, 10_000, 100_000, 1_000_000] {
            let t = cosmos_trade_core::money::usd(v as f64);
            if chip(ui, t.trim_end_matches(".00"), app.start_cash == v).clicked() { app.start_cash = v; }
        });
        ui.add_space(20.0);
        ui.label(bold("Where do you want to begin?", 16.0));
        let mut go = None;
        for (m, title, text) in [
            (Mode::Real, "Real prices", "Gold, Bitcoin and other coins right away. US shares such as Apple too, with a free key that you set up once."),
            (Mode::Practice, "Practice market", "Eight made-up companies. Always open, and it works without internet."),
        ] {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::click());
            ui.painter().rect_filled(r, 26.0, if resp.hovered() { bg(3) } else { glass(bg(2), app) });
            ui.painter().text(r.left_top() + vec2(20.0, 26.0), egui::Align2::LEFT_CENTER, title, bold_font(17.0), TEXT);
            let g = ui.painter().layout(text.into(), FontId::proportional(14.0), MUTED, r.width() - 40.0);
            ui.painter().galley(r.left_top() + vec2(20.0, 42.0), g, MUTED);
            focus_ring(ui, &resp, r);
            if resp.clicked() { go = Some(m); }
        }
        note(ui, "You can switch at any time. Each has its own account.");
        if let Some(m) = go {
            let (now, sum) = (crate::sys::now(), Fx::whole(app.start_cash));
            for b in [&mut app.real, &mut app.practice] { if b.acc.ledger.is_empty() && b.acc.open_orders().next().is_none() { b.acc = cosmos_trade_core::account::Account::new(sum, Fx::ZERO, now); b.changed(); } }
            app.s.welcomed = true;
            app.s.mode = m;
            app.page = Page::Markets;
            app.s.save();
            ui.ctx().request_repaint();
        }
    });
}
