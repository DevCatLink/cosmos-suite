//! Markets: the watch list and the search.

use super::*;
use crate::app::{Mode, Sort};
use cosmos_trade_core::money::{pct, usd};
use cosmos_trade_core::{Class, alpaca, gold, practice};

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "markets", 1000.0, |ui| {
        ui.label(bold("Markets", 28.0));
        ui.add_space(4.0);
        field(ui, app);
        ui.add_space(4.0);
        let real = app.s.mode == Mode::Real;
        if real && !app.has_key { key_card(ui, app); }
        for f in app.trouble.iter().flatten().take(1).cloned().collect::<Vec<_>>() { if real { hint(ui, app, &format!("The prices may be old. {}", f.text())); } }
        if app.query.trim().is_empty() {
            let mut l = app.watch();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (label, s, tip) in [("My order", Sort::Own, "The order in which you added them"), ("Best first", Sort::Best, "The biggest gain of the day on top"), ("Worst first", Sort::Worst, "The biggest loss of the day on top")] { if chip(ui, label, app.s.sort == s).on_hover_text(tip).clicked() { app.s.sort = s; app.s.save(); } }
            });
            // without a price at the end, whichever way it goes
            if app.s.sort != Sort::Own { let k = |s: &str| app.quote(s).map_or(f64::INFINITY, |q| if app.s.sort == Sort::Best { -q.change_pct() } else { q.change_pct() }); l.sort_by(|a, b| k(&a.0).total_cmp(&k(&b.0))); }
            list(ui, app, l);
            ui.add_space(4.0);
            note(ui, if !real { "These companies don't exist. Their prices are made up on this PC." } else { "Shares: live prices from the IEX exchange, which can differ by some cents from the big exchanges. Coins: prices at Alpaca. Gold: spot price for an ounce from xaus.com. All in US dollars." });
        } else {
            let q = app.query.clone();
            let found: Vec<(String, Class)> = if real {
                let shares = app.shares.iter().filter(|_| app.has_key).map(|s| (s.0.as_str(), s.1.as_str(), Class::Stock));
                alpaca::search(std::iter::once((gold::SYMBOL, "Gold", Class::Metal)).chain(shares).chain(alpaca::COINS.iter().map(|c| (c.0, c.1, Class::Crypto))), &q, 20)
            } else { alpaca::search(practice::COMPANIES.iter().map(|c| (c.0, c.1, Class::Practice)), &q, 20) }.into_iter().map(|f| (f.0.to_string(), f.2)).collect();
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && let Some(f) = found.first() { app.query.clear(); return app.go(Page::Symbol(f.0.clone(), f.1)); }
            if found.is_empty() { center_note(ui, ic::SEARCH, "Nothing found", if real && !app.has_key { "Without an Alpaca key only gold and coins can be found." } else if real && app.shares.is_empty() { "The list of shares is still being loaded." } else { "Try the name or the symbol, such as Apple or AAPL." }); }
            else { list(ui, app, found); }
        }
    });
}

fn field(ui: &mut Ui, app: &mut App) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(3));
    ui.painter().text(pos2(r.left() + 24.0, r.center().y), egui::Align2::CENTER_CENTER, ic::SEARCH, FontId::proportional(16.0), MUTED);
    let field = Rect::from_min_max(pos2(r.left() + 46.0, r.top() + 4.0), pos2(r.right() - 48.0, r.bottom() - 4.0));
    let e = ui.put(field, egui::TextEdit::singleline(&mut app.query).id(egui::Id::unique("search box")).hint_text("Search by name or symbol").frame(egui::Frame::NONE).font(FontId::proportional(16.0)).align(egui::Align2::LEFT_CENTER));
    if std::mem::take(&mut app.focus_search) { e.request_focus(); }
    if !app.query.is_empty() && round(ui, Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), vec2(40.0, 40.0)), "clear", ic::CLOSE, 12.0, MUTED, "Clear").clicked() { app.query.clear(); app.focus_search = true; }
}

pub fn key_card(ui: &mut Ui, app: &mut App) {
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold("US shares need a free key", 16.0));
        note(ui, "Prices of Apple, Microsoft and about 10,000 other shares come from Alpaca. You make the key there once, with only an email address. Gold and coins work without it.");
        ui.add_space(4.0);
        if accent_pill(ui, "Set up US shares").clicked() { app.go(Page::Settings); }
    });
}

fn list(ui: &mut Ui, app: &mut App, l: Vec<(String, Class)>) {
    if l.is_empty() { return; }
    let mut open = None;
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (sym, class) in l {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::click());
            if !ui.is_rect_visible(r) { continue; }
            if resp.hovered() { ui.painter().rect_filled(r, 14.0, bg(3)); }
            badge(ui.painter(), pos2(r.left() + 32.0, r.center().y), 20.0, &sym);
            let wide = r.width() > 480.0;
            let w = r.width() * if wide { 0.5 } else { 0.55 } - 64.0;
            line_text(ui.painter(), pos2(r.left() + 64.0, r.center().y - 10.0), w, &app.name(&sym), FontId::proportional(15.0), TEXT);
            let sub = practice::COMPANIES.iter().find(|c| class == Class::Practice && c.0 == sym).map_or(sym.clone(), |c| format!("{sym} · {}", c.2));
            line_text(ui.painter(), pos2(r.left() + 64.0, r.center().y + 11.0), w, &sub, FontId::proportional(13.0), MUTED);
            if let Some(q) = app.quote(&sym) {
                let right = r.right() - 16.0;
                ui.painter().text(pos2(right, r.center().y - 10.0), egui::Align2::RIGHT_CENTER, usd(q.last), FontId::proportional(15.0), TEXT);
                change(ui.painter(), pos2(right, r.center().y + 11.0), egui::Align::Max, q.change(), &pct(q.change_pct()), 13.0);
                if wide && let Some(v) = app.book().sparks.get(&sym) { let c = pos2(r.left() + r.width() * 0.66, r.center().y); spark(ui.painter(), Rect::from_center_size(c, vec2((r.width() * 0.18).min(130.0), 28.0)), v, q.change() >= 0.0); }
            }
            focus_ring(ui, &resp, r);
            if resp.clicked() { open = Some(Page::Symbol(sym, class)); }
        }
    });
    if let Some(p) = open { app.go(p); }
}
