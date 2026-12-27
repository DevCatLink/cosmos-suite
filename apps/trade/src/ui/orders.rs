//! Orders: what is still waiting, and everything that happened.

use super::*;
use cosmos_trade_core::account::{State, What};
use cosmos_trade_core::money::{cash, shares, signed, usd};
use cosmos_trade_core::time::Session;

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "orders", 860.0, |ui| {
        ui.label(bold("Orders", 28.0));
        ui.add_space(4.0);
        ui.label(bold("Waiting", 20.0));
        let open: Vec<_> = app.book().acc.open_orders().cloned().collect();
        if open.is_empty() { note(ui, "No order is waiting."); }
        else {
            let mut cancel = None;
            group(ui, app, |ui, app| for o in open.iter().rev() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                badge(ui.painter(), pos2(r.left() + 30.0, r.center().y), 18.0, &o.sym);
                line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y - 10.0), r.width() - 170.0, &o.text(), FontId::proportional(15.0), TEXT);
                let next: Option<Session> = o.class.next(crate::sys::now(), &app.hours);
                let sub = if !app.is_open(o.class) && o.kind == cosmos_trade_core::account::Kind::Market { next.map_or("waits for the market to open".into(), |s| format!("waits for the market to open, {}", crate::sys::moment(s.open))) } else { match o.until { Some(u) => format!("placed {}, ends {}", crate::sys::moment(o.created), crate::sys::moment(u)), None => format!("placed {}, stays until you cancel it", crate::sys::moment(o.created)) } };
                line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y + 11.0), r.width() - 170.0, &sub, FontId::proportional(13.0), MUTED);
                let b = Rect::from_min_max(pos2(r.right() - 96.0, r.center().y - 18.0), pos2(r.right() - 8.0, r.center().y + 18.0));
                if small(ui, b, ("Cancel", o.id), "Cancel") { cancel = Some(o.id); }
            });
            if let Some(id) = cancel { app.cancel(id); }
        }
        alerts(ui, app);
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.label(bold("History", 20.0));
            if !app.book().acc.ledger.is_empty() { ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| if chip(ui, "Save as a table", false).on_hover_text("A CSV file in Documents, for Excel and others").clicked() { app.save_table(); }); }
        });
        history(ui, app);
    });
}

/// Price alerts of every market, in one place.
fn alerts(ui: &mut Ui, app: &mut App) {
    let list: Vec<_> = app.alerts.iter().filter(|a| a.mode == app.s.mode).cloned().collect();
    if list.is_empty() { return; }
    ui.add_space(16.0);
    ui.label(bold("Price alerts", 20.0));
    let (mut remove, mut open) = (None, None);
    group(ui, app, |ui, app| for a in list.iter().rev() {
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::click());
        if resp.hovered() { ui.painter().rect_filled(r, 14.0, bg(3)); }
        badge(ui.painter(), pos2(r.left() + 30.0, r.center().y), 18.0, &a.sym);
        line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y - 10.0), r.width() - 170.0, &app.name(&a.sym), FontId::proportional(15.0), TEXT);
        let sub = match a.reached { None => format!("{}, set {}", a.text(), crate::sys::moment(a.created)), Some((at, p)) => format!("{}: reached {}, the price was {}", usd(a.price), crate::sys::moment(at), usd(p)) };
        line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y + 11.0), r.width() - 170.0, &sub, FontId::proportional(13.0), MUTED);
        focus_ring(ui, &resp, r);
        let b = Rect::from_min_max(pos2(r.right() - 96.0, r.center().y - 18.0), pos2(r.right() - 8.0, r.center().y + 18.0));
        if small(ui, b, ("Remove", a.id), "Remove") { remove = Some(a.id); } else if resp.clicked() { open = Some(Page::Symbol(a.sym.clone(), a.class)); }
    });
    if let Some(id) = remove { app.remove_alert(id); }
    if let Some(p) = open { app.go(p); }
}

/// A button at a fixed place in a row. (`Ui::put` would move the rows below it up.)
fn small(ui: &mut Ui, r: Rect, id: impl std::hash::Hash + std::fmt::Debug, label: &str) -> bool {
    let resp = ui.interact(r, ui.scope_id().with(id), Sense::click());
    ui.painter().rect_filled(r, PILL, bg(if resp.hovered() { 4 } else { 3 }));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, label, FontId::proportional(13.0), TEXT);
    focus_ring(ui, &resp, r);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    resp.clicked()
}

fn group(ui: &mut Ui, app: &mut App, add: impl FnOnce(&mut Ui, &mut App)) {
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(8).show(ui, |ui| { ui.set_width(ui.available_width()); ui.spacing_mut().item_spacing.y = 0.0; add(ui, app); });
}

fn history(ui: &mut Ui, app: &mut App) {
    // trades and other events, and orders that came to nothing, newest first
    let acc = &app.book().acc;
    let mut rows: Vec<(i64, String, String, String, Option<f64>)> = acc.ledger.iter().rev().take(300).map(|e| match e.what {
        What::Buy => (e.at, e.sym.clone(), format!("Bought {} {}", shares(e.qty), e.sym), format!("at {}", usd(e.price.f64())), None),
        What::Sell => (e.at, e.sym.clone(), format!("Sold {} {}", shares(e.qty), e.sym), format!("at {}", usd(e.price.f64())), Some(e.gain.f64())),
        What::Split => (e.at, e.sym.clone(), format!("{} was split", e.sym), format!("{}{} shares", if e.qty.0 >= 0 { "+" } else { "" }, shares(e.qty)), None),
        What::Dividend => (e.at, e.sym.clone(), format!("Dividend from {}", e.sym), format!("{} for each of {}", usd(e.price.f64()), shares(e.qty)), Some(e.gain.f64())),
    }).collect();
    let sums: Vec<String> = acc.ledger.iter().rev().take(300).map(|e| match e.what { What::Buy => cash(-(e.qty.times(e.price).cents() + e.fee).f64()), What::Sell => cash((e.qty.times(e.price).cents() - e.fee).f64()), What::Dividend => cash(e.gain.f64()), What::Split => String::new() }).collect();
    let mut rows: Vec<_> = rows.drain(..).zip(sums).collect();
    for o in acc.orders.iter().rev().take(300) {
        let why = match &o.state { State::Cancelled => "cancelled".to_string(), State::Expired => "ended with the trading day".into(), State::Failed(w) => w.clone(), _ => continue };
        rows.push(((o.ended.unwrap_or(o.created), o.sym.clone(), o.text(), why, None), String::new()));
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0.0));
    rows.truncate(300);
    if rows.is_empty() { note(ui, "Your trades will be listed here."); return; }
    group(ui, app, |ui, _| for ((at, sym, title, sub, gain), sum) in rows {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
        if !ui.is_rect_visible(r) { continue; }
        badge(ui.painter(), pos2(r.left() + 30.0, r.center().y), 18.0, &sym);
        let w = r.width() - 60.0 - 150.0;
        line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y - 10.0), w, &title, FontId::proportional(15.0), TEXT);
        let (_, cut) = line_text(ui.painter(), pos2(r.left() + 60.0, r.center().y + 11.0), w, &format!("{} · {sub}", crate::sys::moment(at)), FontId::proportional(13.0), MUTED);
        if cut { ui.interact(r, ui.scope_id().with((at, &title)), Sense::hover()).on_hover_text(&sub); }
        let right = r.right() - 12.0;
        ui.painter().text(pos2(right, r.center().y - if gain.is_some() { 10.0 } else { 0.0 }), egui::Align2::RIGHT_CENTER, sum, FontId::proportional(15.0), TEXT);
        if let Some(g) = gain { change(ui.painter(), pos2(right, r.center().y + 11.0), egui::Align::Max, g, &signed(g), 13.0); }
    });
}
