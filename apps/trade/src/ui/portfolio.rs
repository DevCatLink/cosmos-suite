//! Portfolio: what the account is worth, how that changed, and what it holds.

use super::*;
use crate::app::Mode;
use cosmos_trade_core::Bar;
use cosmos_trade_core::money::{cash, pct, shares, signed, usd};

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "portfolio", 1000.0, |ui| {
        ui.label(bold("Portfolio", 28.0));
        ui.add_space(4.0);
        value(ui, app);
        ui.add_space(8.0);
        positions(ui, app);
    });
}

fn value(ui: &mut Ui, app: &mut App) {
    let b = app.book();
    let acc = &b.acc;
    let (worth, start) = (acc.value(&b.quotes), acc.start_cash.f64());
    let today = acc.today_all(&b.quotes);
    let power = acc.buying_power().f64();
    let since = acc.started;
    let mut line: Vec<Bar> = acc.values.iter().map(|v| Bar { t: v.0, o: v.1, h: v.1, l: v.1, c: v.1, v: 0.0 }).collect();
    if let Some(w) = worth { line.push(Bar { t: crate::sys::now(), o: w, h: w, l: w, c: w, v: 0.0 }); }
    let traded = !acc.ledger.is_empty();
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Play money").size(13.0).color(MUTED));
        match worth {
            Some(w) => {
                ui.label(bold(cash(w), 48.0));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().interact_size.y = 22.0;
                    change_label(ui, w - start, &format!("{} ({})", signed(w - start), pct(if start > 0.0 { (w / start - 1.0) * 100.0 } else { 0.0 })), 15.0);
                    ui.label(RichText::new(format!("since {}", crate::sys::day(since))).size(15.0).color(MUTED));
                });
            }
            None => { ui.label(bold("\u{2026}", 48.0)); ui.label(RichText::new(match app.trouble.iter().flatten().next() { Some(f) => format!("Waiting for prices. {}", f.text()), None => "Waiting for prices".into() }).size(15.0).color(MUTED)); }
        }
        if traded && line.len() > 2 {
            ui.add_space(8.0);
            chart::draw(ui, 220.0, &line, chart::Look { candles: false, mark: Some((start, "Start")), also: Vec::new(), averages: false, rsi: false, color: accent(), value: cash, zoom: None });
        }
        ui.add_space(12.0);
        let w = ui.available_width();
        let tile = |ui: &mut Ui, r: Rect, name: &str, text: &str, v: Option<f64>| {
            ui.painter().rect_filled(r, 16.0, bg(3));
            ui.painter().text(r.left_top() + vec2(16.0, 14.0), egui::Align2::LEFT_TOP, name, FontId::proportional(13.0), MUTED);
            let at = pos2(r.left() + 16.0, r.bottom() - 24.0);
            match v { Some(v) => { change(ui.painter(), at, egui::Align::Min, v, text, 18.0); } None => { ui.painter().text(at, egui::Align2::LEFT_CENTER, text, FontId::proportional(18.0), TEXT); } }
        };
        let (cols, gap) = (if w < 560.0 { 1 } else { 3 }, 8.0);
        let (all, _) = ui.allocate_exact_size(vec2(w, if cols == 1 { 3.0 * 72.0 + 2.0 * gap } else { 72.0 }), Sense::hover());
        let cell = |i: usize| if cols == 1 { Rect::from_min_size(all.min + vec2(0.0, i as f32 * (72.0 + gap)), vec2(w, 72.0)) } else { let cw = (w - 2.0 * gap) / 3.0; Rect::from_min_size(all.min + vec2(i as f32 * (cw + gap), 0.0), vec2(cw, 72.0)) };
        tile(ui, cell(0), "Free to spend", &cash(power), None);
        tile(ui, cell(1), "Today", &if worth.is_some() { signed(today) } else { "\u{2026}".into() }, worth.map(|_| today));
        let r = app.book().acc.realized();
        tile(ui, cell(2), "Won or lost by selling", &signed(r), Some(r));
    });
}

fn positions(ui: &mut Ui, app: &mut App) {
    ui.label(bold("What you own", 20.0));
    let b = app.book();
    let mut rows: Vec<_> = b.acc.positions.iter().map(|(s, p)| (s.clone(), p.clone(), b.quotes.get(s).copied())).collect();
    rows.sort_by(|a, b| { let v = |r: &(String, cosmos_trade_core::account::Position, Option<cosmos_trade_core::Quote>)| r.1.qty.f64() * r.2.map_or(0.0, |q| q.last); v(b).total_cmp(&v(a)) });
    if rows.is_empty() {
        card(app).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(16.0);
                ui.label(RichText::new("Nothing yet").size(16.0));
                note(ui, if app.s.mode == Mode::Practice { "Pick a company and buy your first share with play money." } else { "Pick gold, a share or a coin and buy it with play money." });
                ui.add_space(8.0);
                if accent_pill(ui, "Look at the markets").clicked() { app.go(Page::Markets); }
                ui.add_space(16.0);
            });
        });
        return;
    }
    let mut open = None;
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (sym, p, q) in rows {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
            if resp.hovered() { ui.painter().rect_filled(r, 14.0, bg(3)); }
            badge(ui.painter(), pos2(r.left() + 32.0, r.center().y), 20.0, &sym);
            let right = r.right() - 16.0;
            let wide = r.width() > 560.0;
            let text_w = if wide { r.width() * 0.42 } else { r.width() * 0.45 };
            line_text(ui.painter(), pos2(r.left() + 64.0, r.center().y - 10.0), text_w - 48.0, &app.name(&sym), FontId::proportional(15.0), TEXT);
            line_text(ui.painter(), pos2(r.left() + 64.0, r.center().y + 11.0), text_w - 48.0, &format!("{} {sym}", shares(p.qty)), FontId::proportional(13.0), MUTED);
            let avg = p.cost.over(p.qty).f64();
            if let Some(q) = q {
                let worth = p.qty.f64() * q.last;
                let gain = worth - p.cost.f64();
                ui.painter().text(pos2(right, r.center().y - 10.0), egui::Align2::RIGHT_CENTER, cash(worth), FontId::proportional(15.0), TEXT);
                change(ui.painter(), pos2(right, r.center().y + 11.0), egui::Align::Max, gain, &format!("{} ({})", signed(gain), pct(gain / p.cost.f64().max(1e-9) * 100.0)), 13.0);
                if wide {
                    let x = r.left() + r.width() * 0.66;
                    ui.painter().text(pos2(x, r.center().y - 10.0), egui::Align2::RIGHT_CENTER, usd(q.last), FontId::proportional(15.0), TEXT);
                    ui.painter().text(pos2(x, r.center().y + 11.0), egui::Align2::RIGHT_CENTER, format!("paid {}", usd(avg)), FontId::proportional(13.0), MUTED);
                }
            } else { ui.painter().text(pos2(right, r.center().y), egui::Align2::RIGHT_CENTER, "\u{2026}", FontId::proportional(15.0), MUTED); }
            focus_ring(ui, &resp, r);
            if resp.clicked() { open = Some(Page::Symbol(sym, p.class)); }
        }
    });
    if let Some(p) = open { app.go(p); }
}
