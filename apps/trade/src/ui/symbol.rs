//! One share or coin: price, chart, the form to buy and sell, and what is owned of it.

use super::*;
use crate::app::Mode;
use crate::charts::place;
use crate::feed::Range;
use cosmos_trade_core::account::{Account, Kind, Side};
use cosmos_trade_core::money::{Fx, cash, pct, shares, signed, usd};
use cosmos_trade_core::{Class, gold};

pub fn draw(ui: &mut Ui, app: &mut App, sym: &str, class: Class) {
    page(ui, "symbol", 1240.0, |ui| {
        head(ui, app, sym, class);
        ui.add_space(4.0);
        let w = ui.available_width();
        if w >= 860.0 {
            let form = 324.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                ui.vertical(|ui| { ui.set_width(w - form - 16.0); prices(ui, app, sym, class, 380.0); own(ui, app, sym); });
                ui.vertical(|ui| { ui.set_width(form); order(ui, app, sym, class); ui.add_space(8.0); alerts(ui, app, sym, class); });
            });
        } else {
            prices(ui, app, sym, class, 260.0);
            order(ui, app, sym, class);
            own(ui, app, sym);
            alerts(ui, app, sym, class);
        }
    });
}

fn head(ui: &mut Ui, app: &mut App, sym: &str, class: Class) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
    let back = Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(40.0, 40.0));
    if round(ui, back, "back", ic::BACK, 15.0, TEXT, "Back").clicked() { if app.history.is_empty() { app.go(Page::Markets); } else { app.go_back(); } }
    badge(ui.painter(), pos2(r.left() + 68.0, r.center().y), 20.0, sym);
    let mut right = r.right();
    if app.s.mode == Mode::Real {
        let on = app.watch().iter().any(|w| w.0 == sym);
        let s = Rect::from_center_size(pos2(r.right() - 20.0, r.center().y), vec2(40.0, 40.0));
        if round(ui, s, "watch", if on { ic::STAR_ON } else { ic::STAR }, 17.0, if on { accent_text() } else { MUTED }, if on { "Take off the list" } else { "Add to the list" }).clicked() { app.set_watched(sym, class, !on); }
        right -= 48.0;
    }
    line_text(ui.painter(), pos2(r.left() + 100.0, r.center().y - 10.0), right - r.left() - 100.0, &app.name(sym), bold_font(19.0), TEXT);
    let what = match class { Class::Stock => "US share, live price from the IEX exchange", Class::Crypto => "coin, price at Alpaca", Class::Practice => "made-up company", Class::Metal => "an ounce in dollars, middle price from xaus.com" };
    line_text(ui.painter(), pos2(r.left() + 100.0, r.center().y + 13.0), right - r.left() - 100.0, &format!("{sym} · {what}"), FontId::proportional(13.0), MUTED);
}

fn prices(ui: &mut Ui, app: &mut App, sym: &str, class: Class, h: f32) {
    let (q, now, range) = (app.quote(sym), crate::sys::now(), app.range);
    let span = app.span(class, now);
    let step = app.step_for(class, span, now);
    let (error, loaded) = app.charts.get(&(app.s.mode, sym.to_string(), step)).map_or((None, false), |c| (c.error.clone(), c.at.is_some()));
    let found = app.bars(app.s.mode, sym, class, span, now).map(|(step, c, b)| (step, c.begins, c.to >= now - 1800 - 2 * step, b));
    // the first and last price in the picture
    let seen = found.as_ref().and_then(|(step, _, _, b)| { let i = place(b, *step, span.a).max(0.0) as usize; let j = (place(b, *step, span.b.min(now as f64)).ceil().max(0.0) as usize).min(b.len()); (i < j).then(|| (b[i].o, b[j - 1].c)) });
    let day = range == Range::Day && app.view.is_none();
    let found_step = found.as_ref().map(|f| f.0);
    let futures = class == Class::Metal && found.as_ref().is_some_and(|f| gold::futures(f.0, &f.3));
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match q {
            Some(q) => {
                ui.label(bold(usd(q.last), 36.0));
                // for a day: since the last close, as everywhere; for longer: since the start of the chart
                let (from, to, words) = if day { (q.prev_close, q.last, if class.always_open() || app.is_open(class) { "today" } else { "on the last trading day" }) } else { let (a, b) = seen.unwrap_or_default(); (a, b, if app.view.is_some() { "in the part shown" } else { range.words() }) };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().interact_size.y = 22.0;
                    if from > 0.0 { let d = to - from; change_label(ui, d, &format!("{} ({})", if q.last >= 1.0 { signed(d) } else if d >= 0.0 { format!("+{}", usd(d)) } else { usd(d) }, pct(d / from * 100.0)), 15.0); ui.label(RichText::new(words).size(15.0).color(MUTED)); }
                });
                if class == Class::Stock { note(ui, &format!("Last trade {}. {}.", crate::sys::moment(q.at), exchange(app).1)); }
                if class == Class::Metal { note(ui, &format!("Price of {}. {}.", crate::sys::moment(q.at), trading(app, class).1)); }
            }
            None => { ui.label(bold("\u{2026}", 36.0)); note(ui, &match &app.trouble[crate::app::slot(class)] { Some(f) => f.text(), None => "Waiting for the price".into() }); }
        }
        ui.add_space(8.0);
        if let Some((step, begins, live, bars)) = found {
            let (first, last) = seen.unwrap_or_default();
            let up = last >= if day && let Some(q) = q { q.prev_close } else { first };
            let mark = q.filter(|q| day && q.prev_close > 0.0).map(|q| (q.prev_close, "Last close"));
            // what waits for a price
            let mut also: Vec<(f64, &str)> = app.alerts_waiting(app.s.mode).filter(|a| a.sym == sym).map(|a| (a.price, "Alert")).collect();
            also.extend(app.book().acc.open_orders().filter(|o| o.sym == sym).filter_map(|o| match o.kind { Kind::Limit(p) => Some((p.f64(), "Limit")), Kind::Stop(p) => Some((p.f64(), "Stop")), Kind::Market => None }));
            if ui.memory(|m| m.focused().is_none()) { ui.input(|i| for (k, by) in [(egui::Key::Plus, 0.7), (egui::Key::Equals, 0.7), (egui::Key::Minus, 1.0 / 0.7)] { if i.key_pressed(k) && i.modifiers.is_none() { app.zoom *= by; } }); }
            let zoom = chart::Zoom { step, span, begins, live, by: std::mem::replace(&mut app.zoom, 1.0), now };
            match chart::draw(ui, h, &bars, chart::Look { candles: app.s.candles, mark, also, averages: app.s.averages, rsi: app.s.rsi, color: if up { UP } else { DOWN }, value: chart::money, zoom: Some(zoom) }) {
                chart::Did::Nothing => {}
                chart::Did::Moved(v) => { app.view = Some(v); app.charts_tick(now); ui.ctx().request_repaint(); }
                chart::Did::Whole => { app.view = None; ui.ctx().request_repaint(); }
            }
        } else {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            let t = match (&error, loaded) { (Some(f), _) => f.text(), (None, true) => "There are no prices for this time".into(), _ => "Loading the chart".into() };
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t, FontId::proportional(14.0), MUTED);
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for r in Range::ALL { if chip(ui, r.name(), app.range == r && app.view.is_none()).clicked() { app.range = r; app.view = None; app.charts_tick(now); ui.ctx().request_repaint(); } }
            ui.add_space(8.0);
            for (label, by, tip) in [("\u{2212}", 1.0 / 0.6, "Zoom out. Also: wheel, two fingers or the key \u{2212}"), ("+", 0.6, "Zoom in. Also: wheel, two fingers or the key +. Drag to move, double-click for the whole period")] { if chip(ui, label, false).on_hover_text(tip).clicked() { app.zoom *= by; ui.ctx().request_repaint(); } }
            ui.add_space(8.0);
            for (label, on) in [("Line", false), ("Candles", true)] { if chip(ui, label, app.s.candles == on).clicked() { app.s.candles = on; app.s.save(); } }
            ui.add_space(8.0);
            let each = found_step.map_or(String::new(), |s| format!(" A bar covers {}.", bar_words(s)));
            if chip(ui, "Averages", app.s.averages).on_hover_text(format!("The average price of the last 20 and of the last 50 bars.{each}")).clicked() { app.s.averages = !app.s.averages; app.s.save(); }
            if chip(ui, "RSI", app.s.rsi).on_hover_text(format!("How strongly the price rose or fell in the last 14 bars, from 0 to 100. Above 70 many call it overbought, below 30 oversold.{each}")).clicked() { app.s.rsi = !app.s.rsi; app.s.save(); }
        });
        if futures { note(ui, "This chart follows gold futures, moved to the spot price."); }
    });
}

fn own(ui: &mut Ui, app: &mut App, sym: &str) {
    let b = app.book();
    let (Some(p), Some(q)) = (b.acc.positions.get(sym), b.quotes.get(sym)) else { return };
    let (worth, today) = (p.qty.f64() * q.last, b.acc.today(sym, q));
    let gain = worth - p.cost.f64();
    let rows = [("You own", shares(p.qty), None), ("Worth", cash(worth), None), ("Paid for each, on average", usd(p.cost.over(p.qty).f64()), None), ("Gain or loss", format!("{} ({})", signed(gain), pct(gain / p.cost.f64().max(1e-9) * 100.0)), Some(gain)), ("Today", signed(today), Some(today))];
    ui.add_space(8.0);
    card(app).show(ui, |ui| { ui.set_width(ui.available_width()); for (a, v, t) in rows { row(ui, a, &v, t); } });
}

fn bar_words(step: i64) -> String {
    match step { 60 => "one minute".into(), s if s < 3600 => format!("{} minutes", s / 60), 3600 => "one hour".into(), s if s < 86400 => format!("{} hours", s / 3600), 86400 => "one day".into(), _ => "one week".into() }
}

/// "Tell me when it gets to": a field, and what is set for this symbol.
fn alerts(ui: &mut Ui, app: &mut App, sym: &str, class: Class) {
    let mode = app.s.mode;
    let list: Vec<_> = app.alerts.iter().filter(|a| a.mode == mode && a.sym == sym).cloned().collect();
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold("Price alerts", 16.0));
        let mut set = false;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 76.0).max(80.0);
            let e = ui.add(egui::TextEdit::singleline(&mut app.alert_text).id(egui::Id::unique("alert")).hint_text("Price in dollars").char_limit(20).desired_width(w).font(FontId::proportional(16.0)).margin(vec2(14.0, 9.0)));
            set = e.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            set |= accent_pill(ui, "Set").clicked();
        });
        if set && !app.alert_text.trim().is_empty() {
            let typed = app.alert_text.clone();
            match app.add_alert(sym, class, &typed) { Ok(()) => app.alert_text.clear(), Err(e) => app.toast(e) }
        }
        for a in list.iter().rev() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            let text = match a.reached { None => a.text(), Some((at, _)) => format!("{}: reached {}", usd(a.price), crate::sys::moment(at)) };
            line_text(ui.painter(), r.left_center(), r.width() - 40.0, &text, FontId::proportional(14.0), if a.reached.is_some() { MUTED } else { TEXT });
            if round(ui, Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(32.0, 32.0)), ("alert", a.id), ic::CLOSE, 11.0, MUTED, "Remove").clicked() { app.remove_alert(a.id); }
        }
        note(ui, "Windows tells you when the price gets there, as long as Cosmos Trade is open or minimized.");
    });
}

fn unit_name(c: Class) -> &'static str { match c { Class::Crypto => "Coins", Class::Metal => "Ounces", _ => "Shares" } }

/// Name on the left, value on the right.
fn row(ui: &mut Ui, name: &str, value: &str, t: Option<f64>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, name, FontId::proportional(14.0), MUTED);
    match t { Some(v) => { change(ui.painter(), r.right_center(), egui::Align::Max, v, value, 14.0); } None => { ui.painter().text(r.right_center(), egui::Align2::RIGHT_CENTER, value, FontId::proportional(14.0), TEXT); } }
}

fn entry(ui: &mut Ui, text: &mut String, id: &str, hint: &str) -> egui::Response {
    ui.add(egui::TextEdit::singleline(text).id(egui::Id::unique(id)).hint_text(hint).char_limit(20).desired_width(f32::INFINITY).font(FontId::proportional(18.0)).margin(vec2(14.0, 10.0)))
}

/// Two or three choices next to each other that share the width.
fn choice(ui: &mut Ui, id: &str, now: usize, items: &[(&str, &str)], fill: Color32, on: Color32) -> Option<usize> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    ui.painter().rect_filled(r, PILL, bg(3));
    let w = r.width() / items.len() as f32;
    let mut picked = None;
    for (i, (label, tip)) in items.iter().enumerate() {
        let c = Rect::from_min_size(r.min + vec2(w * i as f32, 0.0), vec2(w, r.height())).shrink(3.0);
        let resp = ui.interact(c, ui.scope_id().with((id, i)), Sense::click());
        if i == now || resp.hovered() { ui.painter().rect_filled(c, PILL, if i == now { fill } else { bg(4) }); }
        ui.painter().text(c.center(), egui::Align2::CENTER_CENTER, *label, if i == now { bold_font(14.0) } else { FontId::proportional(14.0) }, if i == now { on } else { TEXT });
        focus_ring(ui, &resp, c);
        let resp = if tip.is_empty() { resp } else { resp.on_hover_text(*tip) };
        if resp.clicked() { picked = Some(i); }
    }
    picked
}

fn order(ui: &mut Ui, app: &mut App, sym: &str, class: Class) {
    let (q, open) = (app.quote(sym), app.is_open(class));
    let short = sym.split('/').next().unwrap_or(sym).to_string();
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        let buying = app.form.side == Side::Buy;
        if let Some(i) = choice(ui, "side", !buying as usize, &[("Buy", ""), ("Sell", "")], accent(), pal().on_accent) { app.form.side = if i == 0 { Side::Buy } else { Side::Sell }; app.form.amount.clear(); }
        let buying = app.form.side == Side::Buy;
        let tips = if buying { [("Now", "At the price of the moment"), ("Limit", "Only at your price or a lower one"), ("Stop", "Once the price has risen to yours")] } else { [("Now", "At the price of the moment"), ("Limit", "Only at your price or a higher one"), ("Stop", "Once the price has fallen to yours, to keep a loss small")] };
        if let Some(i) = choice(ui, "kind", app.form.kind, &tips, bg(4), TEXT) {
            app.form.kind = i;
            if i > 0 && app.form.price.is_empty() && let Some(q) = q { app.form.price = Fx::from_f64(if q.last >= 1.0 { (q.last * 100.0).round() / 100.0 } else { q.last }).plain(); }
        }
        if app.form.kind > 0 {
            ui.label(RichText::new(match (app.form.kind, buying) { (1, true) => "Pay at most", (1, false) => "Get at least", (_, true) => "Buy when it rises to", _ => "Sell when it falls to" }).size(13.0).color(MUTED));
            entry(ui, &mut app.form.price, "price", "Price in dollars");
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("How much").size(13.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (label, m) in [("Dollars", true), (unit_name(class), false)] {
                    let on = app.form.by_money == m;
                    if ui.add(egui::Button::new(RichText::new(label).size(12.5).color(if on { accent_text() } else { MUTED })).fill(if on { pal().accent_bg } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(0.0, 28.0))).clicked() && !on { app.form.by_money = m; app.form.amount.clear(); }
                }
            });
        });
        entry(ui, &mut app.form.amount, "amount", if app.form.by_money { "Dollars" } else { unit_name(class) });
        let kind = match (app.form.kind, Fx::parse(&app.form.price)) { (1, Some(p)) => Kind::Limit(p), (2, Some(p)) => Kind::Stop(p), _ => Kind::Market };
        // shortcuts for the amount
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let w = (ui.available_width() - 18.0) / 4.0;
            for (label, part) in [("10%", 10), ("25%", 25), ("50%", 50), ("All", 100)] {
                let b = ui.add_enabled(q.is_some(), egui::Button::new(RichText::new(label).size(13.0)).fill(bg(3)).stroke(Stroke::NONE).corner_radius(PILL).min_size(vec2(w, 32.0)));
                if b.clicked() && let Some(q) = q {
                    let acc = &app.book().acc;
                    let most = if buying { acc.most(kind, &q, open, false) } else { acc.free_shares(sym) };
                    let unit = if class == Class::Crypto { 1 } else { 10_000 };
                    let n = if part == 100 { most } else { Fx(most.0 / 100 * part / unit * unit) };
                    let text = if app.form.by_money { Fx(n.times(Account::plan_price(kind, app.form.side, &q, open)).0 / 1_000_000 * 1_000_000).plain() } else { n.plain() };
                    // selling everything goes by shares, so that no crumb stays behind
                    if part == 100 && !buying { app.form.by_money = false; app.form.amount = n.plain(); } else { app.form.amount = text; }
                }
            }
        });
        if class == Class::Stock && (app.form.kind > 0 || !open) {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Only for one trading day").size(14.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| switch(ui, &mut app.form.day_only));
            });
        }
        ui.separator();
        let t = app.ticket(sym, class);
        let checked = t.and_then(|t| app.book().acc.check(&t, q.as_ref(), crate::sys::now(), &app.hours).map(|()| t));
        let acc = &app.book().acc;
        if let (Ok(t), Some(q)) = (&checked, q) {
            let p = Account::plan_price(t.kind, t.side, &q, open);
            let sum = t.qty.times(p).cents();
            row(ui, unit_name(class), &shares(t.qty), None);
            // for a stop, and while the market is closed, a little more than the price is set aside
            let expected = match t.kind { Kind::Stop(at) => at.f64(), Kind::Limit(_) => p.f64(), Kind::Market => if buying { q.buy_price() } else { q.sell_price() } };
            let padded = buying && p.f64() > expected * 1.0001;
            row(ui, "Price, about", &usd(expected), None);
            if acc.fee.positive() { row(ui, "Fee", &cash(acc.fee.f64()), None); }
            row(ui, if padded { "Set aside" } else if buying { "Costs about" } else { "Brings about" }, &cash(if buying { sum + acc.fee } else { sum - acc.fee }.f64()), None);
        } else if buying { row(ui, "Free to spend", &cash(acc.buying_power().f64()), None); } else { row(ui, "Free to sell", &shares(acc.free_shares(sym)), None); }
        let label = match &checked { Ok(t) => format!("{} {} {short}", if buying { "Buy" } else { "Sell" }, shares(t.qty)), Err(_) => format!("{} {short}", if buying { "Buy" } else { "Sell" }) };
        let b = wide_button(ui, &label, checked.is_ok());
        let typed = !app.form.amount.is_empty();
        match checked {
            Ok(t) => {
                if !open && t.kind == Kind::Market { note(ui, "The market is closed. The order is carried out at the first price when it opens."); }
                if b.clicked() { app.submit(t); }
            }
            Err(e) if typed => note(ui, &e),
            Err(_) => {}
        }
        note(ui, "Play money. No real order is ever sent.");
    });
}
