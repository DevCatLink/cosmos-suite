//! The play-money race: three curves, what each racer holds, and every decision with its reason.

use super::*;
use cosmos_trade_core::Class;
use cosmos_trade_core::money::{cash, pct, usd};
use cosmos_trade_core::race::{MARKETS, RACERS, START, worst};
use cosmos_trade_core::time::DAY;
use crate::race::Today;

/// Cosmos AI, rule, hold: checked for colour-blind people on #171717. The names are always with them.
const COLORS: [Color32; 3] = [Color32::from_rgb(0x19, 0x9F, 0xB0), Color32::from_rgb(0xC9, 0x85, 0x00), Color32::from_rgb(0x90, 0x85, 0xE9)];

pub fn draw(ui: &mut Ui, app: &mut App) {
    page(ui, "race", 860.0, |ui| {
        ui.label(bold("Race", 28.0));
        ui.add_space(4.0);
        if app.race.now.is_none() { invite(ui, app); return; }
        status(ui, app);
        curves(ui, app);
        ui.add_space(8.0);
        holdings(ui, app);
        ui.add_space(8.0);
        decisions(ui, app);
        ui.add_space(8.0);
        if grey_pill(ui, "End the race").clicked() { app.race.ask_stop = true; }
    });
}

fn invite(ui: &mut Ui, app: &mut App) {
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(bold("Can Cosmos AI beat a simple rule?", 20.0));
        ui.add(egui::Label::new("Three racers start with $10,000 of play money each. Once a day they trade Bitcoin, Ether and gold, with a third of the money for each. All trade in the same moment, at the same price, for a cost of 0.15 % a trade.").wrap());
        ui.add_space(8.0);
        for (i, text) in ["decides every day whether to be out, half in or fully in. It runs on this PC.", "is in while the price is above its 20-day average and rising strongly (RSI above 50), and out when it falls below the average.", "buys on the first day and never sells."].into_iter().enumerate() {
            ui.horizontal(|ui| { let (r, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover()); ui.painter().circle_filled(r.center(), 5.0, COLORS[i]); ui.add(egui::Label::new(RichText::new(format!("{} {text}", RACERS[i])).size(14.0)).wrap()); });
        }
        ui.add_space(8.0);
        note(ui, "The race has accounts of its own; yours stay as they are. It needs a Cosmos AI that knows the race (0.13.0 or newer). On a day when the PC is off or Cosmos AI can't decide, nobody trades.");
        note(ui, "A trial on past prices, March to December 2026, ended with the rule at \u{2212}1.6 %, the AI at \u{2212}22.3 % and holding at \u{2212}25.9 %. That was one run and says little about the future.");
        ui.add_space(8.0);
        if accent_pill(ui, "Start the race").clicked() { app.race_start(); }
    });
}

fn status(ui: &mut Ui, app: &mut App) {
    let now = crate::sys::now();
    let next = crate::sys::moment((now.div_euclid(DAY) + 1) * DAY);
    let text = match app.race_today(now) {
        Today::Off => return,
        Today::Done => format!("Today is decided. The next decision is due from {next}."),
        Today::Loading => "The daily prices are loading.".into(),
        Today::Trouble(f) => format!("The daily prices are missing. {}", f.text()),
        Today::Due(_) if !app.race.waiting.is_empty() => format!("Today's decision isn't in yet. Cosmos AI says: {}", app.race.waiting),
        Today::Due(_) => "Cosmos AI hasn't decided today yet. It does so by itself while it is running.".into(),
    };
    hint(ui, app, &text);
}

fn curves(ui: &mut Ui, app: &mut App) {
    let now = crate::sys::now();
    let Some(race) = &app.race.now else { return };
    let closes = std::array::from_fn(|m| app.daily(MARKETS[m].0).to_vec());
    let c = race.curve(&closes, (now, std::array::from_fn(|m| app.race_price(m, now))));
    let (books, days) = (race.books(), race.rounds.len());
    let last = c.last().map_or([START; 3], |c| c.1);
    card(app).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if days > 0 && c.len() > 1 { lines(ui, 260.0, &c); ui.add_space(8.0); }
        ui.spacing_mut().item_spacing.y = 0.0;
        let wide = ui.available_width() > 560.0;
        for i in 0..3 {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
            let p = ui.painter();
            if i > 0 { p.hline(r.x_range(), r.top(), Stroke::new(1.0, line())); }
            p.circle_filled(pos2(r.left() + 8.0, r.center().y - 10.0), 5.0, COLORS[i]);
            line_text(p, pos2(r.left() + 24.0, r.center().y - 10.0), r.width() * 0.5, RACERS[i], FontId::proportional(15.0), TEXT);
            let n = books[i].trades;
            line_text(p, pos2(r.left() + 24.0, r.center().y + 11.0), r.width() - 24.0 - if wide { 160.0 } else { 90.0 }, &format!("{n} trade{} for {} · deepest fall {}", if n == 1 { "" } else { "s" }, cash(books[i].cost), pct(worst(&c, i))), FontId::proportional(13.0), MUTED);
            p.text(pos2(r.right(), r.center().y - 10.0), egui::Align2::RIGHT_CENTER, cash(last[i]), FontId::proportional(15.0), TEXT);
            let by = (last[i] / START - 1.0) * 100.0;
            change(p, pos2(r.right(), r.center().y + 11.0), egui::Align::Max, by, &pct(by), 13.0);
        }
        ui.add_space(8.0);
        note(ui, &format!("Since {}, {days} day{} decided. A few weeks can be luck; only a much longer race would show skill.", crate::sys::day(race.started), if days == 1 { "" } else { "s" }));
    });
}

/// Three lines over the same days, with their names at the end and a cross hair that reads all of them.
fn lines(ui: &mut Ui, h: f32, c: &[(i64, [f64; 3])]) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = ui.painter_at(r);
    let font = FontId::proportional(12.0);
    let (mut lo, mut hi) = c.iter().flat_map(|c| c.1).fold((START, START), |a, v| (a.0.min(v), a.1.max(v)));
    let pad = ((hi - lo) * 0.07).max(START * 0.002);
    (lo, hi) = (lo - pad, hi + pad);
    let ticks = chart::steps(lo, hi, (h as f64 / 64.0).clamp(2.0, 7.0));
    let labels: Vec<_> = ticks.iter().map(|t| p.layout_no_wrap(format!("${}", { let s = format!("{t:.0}"); if s.len() > 3 { format!("{},{}", &s[..s.len() - 3], &s[s.len() - 3..]) } else { s } }), font.clone(), MUTED)).collect();
    let names: Vec<_> = RACERS.iter().map(|n| p.layout_no_wrap(n.to_string(), font.clone(), TEXT)).collect();
    let axis = labels.iter().map(|g| g.size().x).fold(40.0, f32::max) + 12.0;
    let named = r.width() > 480.0;
    let gutter = if named { names.iter().map(|g| g.size().x).fold(0.0, f32::max) + 14.0 } else { 6.0 };
    let grid = Rect::from_min_max(r.min + vec2(0.0, 6.0), pos2(r.right() - axis, r.bottom() - 26.0));
    let plot = Rect::from_min_max(grid.min, pos2(grid.right() - gutter, grid.bottom()));
    let (t0, t1) = (c[0].0, c[c.len() - 1].0.max(c[0].0 + 1));
    let x = |t: i64| plot.left() + 3.0 + (plot.width() - 6.0) * ((t - t0) as f64 / (t1 - t0) as f64) as f32;
    let y = |v: f64| plot.bottom() - ((v - lo) / (hi - lo)) as f32 * plot.height();
    for (t, g) in ticks.iter().zip(labels) { p.hline(grid.x_range(), y(*t).round(), Stroke::new(1.0, line())); p.galley(pos2(grid.right() + 10.0, y(*t) - g.size().y / 2.0), g, MUTED); }
    let when = |t: i64| if t1 - t0 <= 2 * DAY { crate::sys::moment(t) } else { crate::sys::day(t) };
    let mut end = f32::MIN;
    let count = ((plot.width() / 118.0) as i64).clamp(2, 6);
    let mut before = String::new();
    for j in 0..count {
        let t = t0 + (t1 - t0) * (2 * j + 1) / (2 * count);
        let s = when(t);
        if s == before { continue; }
        let g = p.layout_no_wrap(s.clone(), font.clone(), MUTED);
        let left = (x(t) - g.size().x / 2.0).clamp(plot.left(), (plot.right() - g.size().x).max(plot.left()));
        if left < end + 16.0 { continue; }
        end = left + g.size().x;
        p.galley(pos2(left, plot.bottom() + 8.0), g, MUTED);
        before = s;
    }
    let last = c[c.len() - 1].1;
    // the AI is drawn last, on top
    for i in (0..3).rev() {
        p.add(egui::Shape::line(c.iter().map(|c| pos2(x(c.0), y(c.1[i]))).collect(), Stroke::new(2.0, COLORS[i])));
        p.circle_filled(pos2(x(t1), y(last[i])), 6.0, bg(2));
        p.circle_filled(pos2(x(t1), y(last[i])), 4.0, COLORS[i]);
    }
    if named {
        // names at the ends, moved apart where the lines meet
        let mut o = [0, 1, 2];
        o.sort_by(|a, b| last[*b].total_cmp(&last[*a]));
        let mut at = o.map(|i| y(last[i]));
        for _ in 0..3 { for k in 0..2 { let gap = 15.0 - (at[k + 1] - at[k]); if gap > 0.0 { at[k] -= gap / 2.0; at[k + 1] += gap / 2.0; } } }
        let shift = (plot.top() + 7.0 - at[0]).max(0.0) - (at[2] - plot.bottom() + 7.0).max(0.0);
        for (k, i) in o.into_iter().enumerate() { let g = names[i].clone(); p.galley(pos2(plot.right() + 8.0, at[k] + shift - g.size().y / 2.0), g, TEXT); }
    }
    let Some(at) = resp.hover_pos().filter(|a| a.x <= grid.right()) else { return };
    let i = (0..c.len()).min_by(|a, b| (x(c[*a].0) - at.x).abs().total_cmp(&(x(c[*b].0) - at.x).abs())).unwrap();
    let cx = x(c[i].0);
    p.vline(cx, plot.y_range(), Stroke::new(1.0, MUTED.gamma_multiply(0.6)));
    for k in 0..3 { p.circle_filled(pos2(cx, y(c[i].1[k])), 6.0, bg(2)); p.circle_filled(pos2(cx, y(c[i].1[k])), 4.0, COLORS[k]); }
    let head = p.layout_no_wrap(crate::sys::moment(c[i].0), font.clone(), MUTED);
    let vals: Vec<_> = (0..3).map(|k| p.layout_no_wrap(cash(c[i].1[k]), bold_font(13.0), TEXT)).collect();
    let wide = names.iter().map(|g| g.size().x).fold(0.0, f32::max) + vals.iter().map(|g| g.size().x).fold(0.0, f32::max) + 54.0;
    let size = vec2(wide.max(head.size().x + 24.0), 4.0 * 19.0 + 14.0);
    let tx = if cx + 14.0 + size.x < grid.right() { cx + 14.0 } else { (cx - 14.0 - size.x).max(plot.left()) };
    let card = Rect::from_min_size(pos2(tx, plot.top() + 6.0), size);
    p.rect_filled(card, 12.0, MENU_FILL);
    p.rect_stroke(card, 12.0, Stroke::new(1.0, MENU_EDGE), egui::StrokeKind::Inside);
    let row = |k: usize| card.top() + 7.0 + 19.0 * (k as f32 + 0.5);
    p.galley(pos2(card.left() + 12.0, row(0) - head.size().y / 2.0), head, MUTED);
    for (k, (n, v)) in names.into_iter().zip(vals).enumerate() {
        p.circle_filled(pos2(card.left() + 16.0, row(k + 1)), 4.0, COLORS[k]);
        p.galley(pos2(card.left() + 28.0, row(k + 1) - n.size().y / 2.0), n, MUTED);
        p.galley(pos2(card.right() - 12.0 - v.size().x, row(k + 1) - v.size().y / 2.0), v, TEXT);
    }
}

fn part(t: u8) -> &'static str { match t { 0 => "out", 50 => "half in", _ => "in" } }

fn holdings(ui: &mut Ui, app: &mut App) {
    ui.label(bold("Who is in", 20.0));
    let Some(race) = &app.race.now else { return };
    let books = race.books();
    let gold_next = !app.is_open(Class::Metal);
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let row = |ui: &mut Ui, name: &str, cells: [(&str, Color32); 3]| {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            let w = r.width() / 4.0;
            line_text(ui.painter(), pos2(r.left(), r.center().y), w - 6.0, name, FontId::proportional(14.0), TEXT);
            for (i, (t, c)) in cells.into_iter().enumerate() { line_text(ui.painter(), pos2(r.left() + w * (i + 1) as f32, r.center().y), w - 6.0, t, FontId::proportional(14.0), c); }
        };
        row(ui, "", std::array::from_fn(|i| (RACERS[i], MUTED)));
        for (m, (_, name, _)) in MARKETS.iter().enumerate() { row(ui, name, std::array::from_fn(|i| (part(books[i].target[m]), if books[i].target[m] == 0 { MUTED } else { TEXT }))); }
    });
    if gold_next { note(ui, &format!("{}. Until then nobody trades it.", trading(app, Class::Metal).1)); }
}

fn decisions(ui: &mut Ui, app: &mut App) {
    ui.label(bold("Decisions", 20.0));
    let Some(race) = &app.race.now else { return };
    if race.rounds.is_empty() { note(ui, "Every day's decision will be listed here, with the AI's reasons."); return; }
    let rounds: Vec<_> = race.rounds.iter().rev().take(100).cloned().collect();
    egui::Frame::new().fill(glass(bg(2), app)).corner_radius(20).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 4.0;
        for (i, r) in rounds.iter().enumerate() {
            if i > 0 { let (l, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover()); ui.painter().hline(l.x_range(), l.center().y, Stroke::new(1.0, line())); } else { ui.add_space(4.0); }
            let traded = |who: usize| (0..3).filter(|m| r.bars[*m].is_some()).map(|m| format!("{} {}", MARKETS[m].1, part(r.targets[who][m]))).collect::<Vec<_>>().join(", ");
            ui.label(RichText::new(crate::sys::moment(r.at)).size(15.0));
            ui.add(egui::Label::new(RichText::new(if r.unreadable { "Cosmos AI: the answer couldn't be read, nothing changed".to_string() } else { format!("Cosmos AI: {}", traded(0)) }).size(14.0)).wrap());
            for l in r.why.lines() { note(ui, l); }
            note(ui, &format!("Rule: {}", traded(1)));
            note(ui, &format!("Prices: {}", (0..3).filter(|m| r.bars[*m].is_some()).map(|m| format!("{} {}", MARKETS[m].1, usd(r.price[m]))).collect::<Vec<_>>().join(", ")));
        }
        ui.add_space(4.0);
    });
}

pub fn stop_dialog(ctx: &egui::Context, app: &mut App) {
    if !app.race.ask_stop { return; }
    let mut done = None;
    let m = egui::Modal::new(egui::Id::unique("race-end")).frame(modal_frame()).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(bold("End the race?", 20.0));
        note(ui, "All three racers stop. You can start a new race, but this one can't go on. Your own accounts stay as they are.");
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if accent_pill(ui, "End the race").clicked() { done = Some(true); }
            if grey_pill(ui, "Keep going").clicked() { done = Some(false); }
        });
    });
    if done == Some(true) { app.race_stop(); }
    if done.is_some() || m.should_close() { app.race.ask_stop = false; }
}
