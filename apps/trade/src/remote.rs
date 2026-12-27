//! For Cosmos AI: reading and switching the charts and trading with the play money, over a named pipe that only this
//! Windows user can open. One line of JSON in, one out. Orders go through the same checks as in the window; like
//! everything here they never leave this PC. The key is never part of an answer.
//!
//!   {"op":"read","market":"gold","period":"1M"}          the chart as numbers; nothing on the screen changes
//!   {"op":"show","market":"BTC","period":"1Y"}           open it (also "zoom":"in|out|all", "from"/"to":"2026-12-01",
//!                                                        "chart":"line|candles")
//!   {"op":"markets"}                                     the list on the Markets page
//!   {"op":"order","market":"gold","side":"buy","shares":2}   or "dollars":500 or "all":true; "type":"now|limit|stop"
//!                                                        with "price" for the last two
//!   {"op":"account","account":"real|practice"}           money, what is owned, waiting orders
//!   {"op":"race"}                                        the play-money race: what is to be decided today (state: off, loading,
//!                                                        due, done); with "round", "targets" by symbol (0, 50, 100) and
//!                                                        optionally "why" or "reasons", "model", "unreadable":true the decision;
//!                                                        with "waiting" only why there is none yet
//!   {"op":"cancel","id":7}                               take a waiting order back

use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use cosmos_trade_core::account::{Account, Kind, Side, State, Ticket};
use cosmos_trade_core::money::Fx;
use cosmos_trade_core::time::{DAY, parse_ymd};
use cosmos_trade_core::{Class, alpaca, gold, practice};
use serde_json::{Value, json};

use crate::app::{App, FIRST_NAMES, FIRST_WATCH, Mode, Page, slot};
use crate::charts::{Span, place};
use crate::feed::Range;
use crate::{log, notify, sys};

/// How long an answer waits for prices.
const WAIT: Duration = Duration::from_secs(8);
/// Bars in an answer: short enough for a small language model.
const BARS: usize = 40;

/// A question that waits for its prices.
pub struct Job { reply: Sender<String>, since: Instant, what: What }
enum What { New(Value), Chart { mode: Mode, sym: String, class: Class, span: Span, period: Option<Range> }, Order { mode: Mode, sym: String, class: Class, side: Side, kind: Kind, much: Much }, Money(Mode), Race, Decide { targets: [Option<u8>; 3], unreadable: bool, why: String, model: String } }
#[derive(Clone, Copy)]
enum Much { Shares(Fx), Dollars(Fx), All }
impl Job {
    pub fn races(&self) -> bool { matches!(self.what, What::Decide { .. }) }
    /// The symbol whose price is needed.
    pub fn symbol(&self) -> Option<(&str, Class)> { match &self.what { What::Chart { sym, class, .. } | What::Order { sym, class, .. } => Some((sym, *class)), _ => None } }
}
static NEW: Mutex<Vec<Job>> = Mutex::new(Vec::new());

fn no(error: impl Into<String>, similar: Vec<String>) -> Value { json!({"ok": false, "error": error.into(), "similar": similar}) }
const NEEDS_KEY: &str = "US shares need a free Alpaca key, which the user enters in the settings of Cosmos Trade.";

impl App {
    /// Answer what can be answered now.
    pub fn remote_tick(&mut self) {
        self.remote.append(&mut NEW.lock().unwrap());
        if self.remote.is_empty() { return; }
        for mut j in std::mem::take(&mut self.remote) {
            let mut answer = None;
            if let What::New(v) = &j.what { match self.begin(&v.clone()) { Ok(w) => j.what = w, Err(a) => answer = Some(a) } }
            if let What::Chart { mode, sym, class, span, period } = &j.what { answer = self.numbers(*mode, sym, *class, *span, *period, j.since.elapsed() > WAIT); }
            if let What::Order { mode, sym, class, side, kind, much } = &j.what { answer = self.trade(*mode, sym, *class, *side, *kind, *much, j.since); }
            if let What::Money(m) = j.what { let a = self.money(m); if !a["value"].is_null() || j.since.elapsed() > WAIT { answer = Some(a); } }
            let late = j.since.elapsed() > WAIT;
            if let What::Race = j.what { answer = self.race_state(late); }
            if let What::Decide { targets, unreadable, why, model } = &j.what { answer = self.race_round(targets, *unreadable, why, model, j.since, late).map(|r| r.unwrap_or_else(|e| no(format!("Nothing was traded for anyone: {e}"), vec![]))); }
            match answer { Some(a) => { let _ = j.reply.send(a.to_string()); } None => self.remote.push(j) }
        }
    }

    fn begin(&mut self, v: &Value) -> Result<What, Value> {
        if !self.s.welcomed { return Err(no("Cosmos Trade hasn't been set up yet. The user has to open it once and choose where to begin.", vec![])); }
        let now = sys::now();
        let text = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        let op = text("op").unwrap_or("");
        if op == "markets" { return Err(self.list()); }
        if self.race.alone.is_some() { self.race.alone = Some(Instant::now()); }
        if op == "race" { return self.race_op(v, now); }
        if text("account").is_some_and(|a| a.starts_with("race")) {
            if op != "account" { return Err(no("The accounts of the race only take the one decision a day, with the op race.", vec![])); }
            return Err(json!({"ok": true, "account": "race", "on": self.race.now.is_some(), "racers": self.standings(now)}));
        }
        let account = match text("account") { None => self.s.mode, Some("real") => Mode::Real, Some("practice") => Mode::Practice, Some(_) => return Err(no("The account has to be real or practice.", vec![])) };
        match op {
            "account" => { for c in [Class::Stock, Class::Crypto, Class::Metal] { self.ask_quotes(c); } return Ok(What::Money(account)); }
            "cancel" => {
                let Some(id) = v["id"].as_u64() else { return Err(no("Name the id of the order. The request account lists them.", vec![])) };
                let b = if account == Mode::Real { &self.real } else { &self.practice };
                let Some(what) = b.acc.open_orders().find(|o| o.id == id).map(|o| o.text()) else { return Err(no("No waiting order has this id.", b.acc.open_orders().map(|o| format!("{} ({})", o.id, o.text())).collect())) };
                self.cancel_in(account, id);
                return Err(json!({"ok": true, "id": id, "text": format!("Cancelled: {what}")}));
            }
            "order" => return self.order(v),
            "read" | "show" => {}
            _ => return Err(no("There are only read, show, markets, order, account, cancel and race.", vec![])),
        }
        let on_screen = if let Page::Symbol(s, c) = &self.page { Some((self.s.mode, s.clone(), *c)) } else { None };
        let (mode, sym, class) = match text("market") { Some(m) => self.find(m)?, None => on_screen.clone().ok_or_else(|| no("No chart is open. Name a market.", self.watch().into_iter().map(|w| self.name(&w.0)).collect()))? };
        let same = on_screen.as_ref().is_some_and(|o| o.0 == mode && o.1 == sym);
        let mut period = match text("period") {
            Some(p) => Some(Range::ALL.into_iter().find(|r| r.name().eq_ignore_ascii_case(p)).ok_or_else(|| no("The period has to be 1D, 1W, 1M, 1Y or 5Y.", vec![]))?),
            None => None,
        };
        let day = |k: &str| match text(k) { Some(d) => parse_ymd(d).map(Some).ok_or_else(|| no(format!("\"{k}\" has to be a date like 2026-12-01."), vec![])), None => Ok(None) };
        let (from, to) = (day("from")?, day("to")?);
        let mut span = match period { Some(r) => self.period(r, class, now), None if same => { period = self.view.is_none().then_some(self.range); self.span(class, now) } None => { period = Some(self.range); self.period(self.range, class, now) } };
        if from.is_some() || to.is_some() {
            let b = to.map_or(f64::INFINITY, |d| ((d + 1) * DAY) as f64);
            let b = if b >= now as f64 { f64::INFINITY } else { b };
            let a = from.map_or(b.min(now as f64) - 30.0 * DAY as f64, |d| (d * DAY) as f64);
            if a >= b.min(now as f64) { return Err(no("\"from\" has to be before \"to\" and not in the future.", vec![])); }
            (span, period) = (Span { a: a.max((now - crate::charts::OLDEST) as f64), b }, None);
        }
        match text("zoom") {
            None => {}
            Some("all") => (span, period) = (self.period(Range::Five, class, now), Some(Range::Five)),
            Some(z @ ("in" | "out")) => {
                let end = span.b.min(now as f64);
                let w = ((end - span.a) * if z == "in" { 0.5 } else { 2.0 }).clamp(1800.0, crate::charts::OLDEST as f64);
                // while it follows the newest price that end stays, else the middle does
                let a = if span.b.is_infinite() { end - w } else { (span.a + end - w) / 2.0 };
                (span, period) = (Span { a, b: if span.b.is_infinite() || a + w >= now as f64 { f64::INFINITY } else { a + w } }, None);
            }
            Some(_) => return Err(no("The zoom has to be in, out or all.", vec![])),
        }
        if op == "show" {
            match text("chart") { None => {} Some("line") => self.s.candles = false, Some("candles") => self.s.candles = true, Some(_) => return Err(no("The chart has to be line or candles.", vec![])) }
            self.set_mode(mode);
            self.go(Page::Symbol(sym.clone(), class));
            match period { Some(r) => { self.range = r; self.view = None; } None => self.view = Some(span) }
            self.s.save();
            notify::INCOMING.lock().unwrap().push(vec!["--show".into()]);
            notify::wake();
        }
        self.ask_quotes(class);
        Ok(What::Chart { mode, sym, class, span, period })
    }

    fn race_op(&mut self, v: &Value, now: i64) -> Result<What, Value> {
        if let Some(w) = v["waiting"].as_str() { self.race.waiting = w.trim().chars().take(120).collect(); return Err(json!({"ok": true})); }
        if v["targets"].is_null() && v["unreadable"] != true { return Ok(What::Race); }
        let today = cosmos_trade_core::time::ymd(now.div_euclid(DAY));
        if v["round"].as_str() != Some(&today) { return Err(no(format!("Nothing was traded for anyone: the round of today is {today}."), vec![])); }
        let markets = cosmos_trade_core::race::MARKETS;
        let mut targets = [None; 3];
        for (k, x) in v["targets"].as_object().into_iter().flatten() {
            let Some(m) = markets.iter().position(|m| m.0 == k || m.1.eq_ignore_ascii_case(k)) else { return Err(no(format!("Nothing was traded for anyone: \"{k}\" isn't part of the race."), markets.iter().map(|m| m.0.to_string()).collect())) };
            targets[m] = match x.as_f64() { Some(0.0) => Some(0), Some(50.0) => Some(50), Some(100.0) => Some(100), _ => return Err(no("Nothing was traded for anyone: a target has to be 0, 50 or 100.", vec![])) };
        }
        let why: Vec<String> = markets.iter().filter_map(|m| { let t = v["reasons"][m.0].as_str()?.trim(); (!t.is_empty()).then(|| format!("{}: {}", m.1, t.chars().take(300).collect::<String>())) }).collect();
        // one reason for all markets goes before one for each
        let why = v["why"].as_str().map(str::trim).filter(|w| !w.is_empty()).map_or(why.join("\n"), |w| w.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(600).collect());
        for c in [Class::Crypto, Class::Metal] { self.ask_quotes(c); }
        Ok(What::Decide { targets, unreadable: v["unreadable"] == true, why, model: v["model"].as_str().unwrap_or("").chars().take(120).collect() })
    }

    fn order(&mut self, v: &Value) -> Result<What, Value> {
        let text = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty());
        // a number, or one written as text
        let number = |k: &str| -> Result<Option<Fx>, Value> {
            let x = match &v[k] { Value::Null => return Ok(None), Value::Number(n) => n.as_f64().filter(|n| (0.0..1e10).contains(n)).map(Fx::from_f64), Value::String(s) => Fx::parse(s), _ => None };
            x.filter(|x| x.positive()).map(Some).ok_or_else(|| no(format!("\"{k}\" has to be a number above 0."), vec![]))
        };
        let (mode, sym, class) = self.find(text("market").ok_or_else(|| no("Name the market to trade.", vec![]))?)?;
        let side = match text("side") { Some("buy") => Side::Buy, Some("sell") => Side::Sell, _ => return Err(no("\"side\" has to be buy or sell.", vec![])) };
        let price = number("price")?;
        let kind = match (text("type").unwrap_or("now"), price) {
            ("now", None) => Kind::Market,
            ("now", Some(_)) => return Err(no("A price only goes with the types limit and stop.", vec![])),
            ("limit", Some(p)) => Kind::Limit(p),
            ("stop", Some(p)) => Kind::Stop(p),
            ("limit" | "stop", None) => return Err(no("This type of order needs a \"price\".", vec![])),
            _ => return Err(no("\"type\" has to be now, limit or stop.", vec![])),
        };
        let much = match (number("shares")?, number("dollars")?, v["all"] == true) {
            (Some(n), None, false) => Much::Shares(n),
            (None, Some(n), false) => Much::Dollars(n),
            (None, None, true) => Much::All,
            _ => return Err(no("Say how much with exactly one of \"shares\", \"dollars\" and \"all\":true.", vec![])),
        };
        self.ask_quotes(class);
        Ok(What::Order { mode, sym, class, side, kind, much })
    }

    /// Place the order once a price from after the question is there. None: not yet.
    fn trade(&mut self, mode: Mode, sym: &str, class: Class, side: Side, kind: Kind, much: Much, since: Instant) -> Option<Value> {
        let now = sys::now();
        if class == Class::Practice { if let Some(q) = practice::quote(sym, now) { self.practice.price(sym.into(), q, now); } }
        else {
            if let Some(f) = &self.trouble[slot(class)] { return Some(no(format!("Nothing was placed: there are no fresh prices. {}", f.text()), vec![])); }
            if self.got[slot(class)].is_none_or(|g| g < since) || !self.real.quotes.contains_key(sym) {
                return (since.elapsed() > WAIT).then(|| no("Nothing was placed: the price didn't come in time.", vec![]));
            }
        }
        let b = if mode == Mode::Real { &self.real } else { &self.practice };
        let q = *b.quotes.get(sym)?;
        let open = class.is_open(now, &self.hours);
        let qty = match much {
            Much::Shares(n) => n,
            Much::Dollars(d) => { let u = if class == Class::Crypto { 1 } else { 10_000 }; Fx(d.over(Account::plan_price(kind, side, &q, open)).0 / u * u) }
            Much::All => if side == Side::Buy { b.acc.most(kind, &q, open, false) } else { b.acc.free_shares(sym) },
        };
        let t = Ticket { sym: sym.into(), class, side, kind, qty, day_only: false };
        let o = match self.place_order(mode, t) { Ok(o) => o, Err(e) => return Some(no(format!("Nothing was placed: {e}"), vec![])) };
        log::write("order by Cosmos AI");
        let b = if mode == Mode::Real { &self.real } else { &self.practice };
        let (state, price) = match &o.state { State::Filled { price, .. } => ("filled", Some(r(price.f64()))), State::Open => ("waiting", None), s => { let why = if let State::Failed(w) = s { w.as_str() } else { "" }; return Some(no(format!("The order wasn't carried out. {why}"), vec![])); } };
        let note = if state == "waiting" { if kind == Kind::Market { format!("The market is closed. It is carried out at the first price{}.", class.next(now, &self.hours).map(|s| format!(" from {}", sys::moment(s.open))).unwrap_or_default()) } else { "It waits until the price gets there.".into() } } else { "Play money.".to_string() };
        Some(json!({"ok": true, "id": o.id, "state": state, "text": crate::app::outcome(&o), "symbol": sym, "account": account_name(mode), "side": if side == Side::Buy { "buy" } else { "sell" },
            "shares": o.qty.f64(), "price": price, "cash_left": round(b.acc.buying_power().f64(), 2), "note": note}))
    }

    fn money(&self, mode: Mode) -> Value {
        let b = if mode == Mode::Real { &self.real } else { &self.practice };
        let price = |s: &str| b.quotes.get(s).map(|q| q.last).or_else(|| practice::price(s, sys::now()).filter(|_| mode == Mode::Practice));
        let p: Vec<Value> = b.acc.positions.iter().map(|(s, p)| {
            let (n, now) = (p.qty.f64(), price(s));
            json!({"symbol": s, "name": if mode == Mode::Real { self.real_name(s) } else { practice::COMPANIES.iter().find(|c| c.0 == s).map_or(s.as_str(), |c| c.1).to_string() }, "shares": n, "paid_each": r(p.cost.f64() / n), "price": now.map(r), "worth": now.map(|v| round(v * n, 2)), "gain": now.map(|v| round(v * n - p.cost.f64(), 2))})
        }).collect();
        // without the price of everything that is owned there is no total
        let worth: Option<f64> = b.acc.positions.iter().map(|(s, p)| price(s).map(|v| v * p.qty.f64())).sum();
        let value = worth.map(|w| w + b.acc.cash.f64());
        json!({"ok": true, "account": account_name(mode), "currency": "USD", "value": value.map(|v| round(v, 2)), "cash": round(b.acc.cash.f64(), 2), "free_cash": round(b.acc.buying_power().f64(), 2),
            "gain_since_start": value.map(|v| round(v - b.acc.start_cash.f64(), 2)), "positions": p, "open_orders": b.acc.open_orders().map(|o| json!({"id": o.id, "text": o.text()})).collect::<Vec<_>>()})
    }

    /// A market by its symbol or name.
    fn find(&self, m: &str) -> Result<(Mode, String, Class), Value> {
        let up: String = m.to_uppercase().chars().filter(|c| !matches!(c, ' ' | '-' | '_')).collect();
        if matches!(up.as_str(), "GOLD" | "XAU" | "XAUUSD" | "XAU/USD") { return Ok((Mode::Real, gold::SYMBOL.into(), Class::Metal)); }
        // BTC, ETH and SOL are also the short names of funds: here the coin is meant
        let coin = alpaca::COINS.iter().find(|c| c.0.split('/').next() == Some(&up) || c.1.eq_ignore_ascii_case(m) || (up == "ETHER" && c.0 == "ETH/USD"));
        if let Some(c) = coin { return Ok((Mode::Real, c.0.into(), Class::Crypto)); }
        let mut all: Vec<(&str, &str, Class)> = alpaca::COINS.iter().map(|c| (c.0, c.1, Class::Crypto)).collect();
        let made_up = practice::COMPANIES.iter().map(|c| (c.0, c.1, Class::Practice));
        let known = FIRST_WATCH.iter().zip(FIRST_NAMES).map(|(s, n)| (*s, n, Class::Stock));
        if self.s.mode == Mode::Practice { all = made_up.chain(all).collect(); } else { all.extend(made_up); }
        all.extend(known);
        all.extend(self.shares.iter().filter(|s| !FIRST_WATCH.contains(&s.0.as_str())).map(|s| (s.0.as_str(), s.1.as_str(), Class::Stock)));
        let q = if up.ends_with("USD") && !up.contains('/') && up.len() > 5 { format!("{}/USD", &up[..up.len() - 3]) } else { m.to_string() };
        let hits = alpaca::search(all.iter().copied(), &q, 5);
        let low = m.to_lowercase();
        let hit = hits.first().filter(|h| h.0.eq_ignore_ascii_case(&q) || h.0.strip_suffix("/USD").is_some_and(|s| s.eq_ignore_ascii_case(&q)) || h.1.to_lowercase().starts_with(&low) || h.1.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == low));
        match hit {
            Some((_, _, Class::Stock)) if !self.has_key => Err(no(NEEDS_KEY, vec!["XAU/USD".into(), "BTC/USD".into(), "ETH/USD".into()])),
            Some((s, _, c)) => Ok((if *c == Class::Practice { Mode::Practice } else { Mode::Real }, s.to_string(), *c)),
            None => Err(no(if self.has_key { format!("There is no market called \"{m}\".") } else { format!("There is no market called \"{m}\". {NEEDS_KEY}") }, hits.iter().map(|h| format!("{} ({})", h.0, h.1)).collect())),
        }
    }

    fn list(&self) -> Value {
        let l: Vec<Value> = self.watch().into_iter().map(|(s, _)| { let q = self.quote(&s); json!({"symbol": s, "name": self.name(&s), "price": q.map(|q| q.last), "change_pct": q.map(|q| round(q.change_pct(), 2))}) }).collect();
        json!({"ok": true, "account": account_name(self.s.mode), "currency": "USD", "markets": l})
    }

    /// The chart as numbers. None: its prices are still on their way.
    fn numbers(&mut self, mode: Mode, sym: &str, class: Class, v: Span, period: Option<Range>, late: bool) -> Option<Value> {
        let now = sys::now();
        let step = self.need_bars(mode, sym, class, v, now);
        if mode == Mode::Practice && !self.practice.quotes.contains_key(sym) && let Some(q) = practice::quote(sym, now) { self.practice.quotes.insert(sym.into(), q); }
        let q = if mode == Mode::Real { self.real.quotes.get(sym) } else { self.practice.quotes.get(sym) }.copied();
        let c = self.charts.get(&(mode, sym.to_string(), step));
        let ready = c.is_some_and(|c| c.at.is_some() && !c.waiting && c.error.is_none());
        let why = c.and_then(|c| c.error.clone()).or(self.trouble[slot(class)].clone().filter(|_| mode == Mode::Real));
        if (!ready || q.is_none()) && !late && why.is_none() { return None; }
        if !self.need_daily(sym, class, now) && !late { return None; }
        let Some((step, _, bars)) = self.bars(mode, sym, class, v, now).filter(|_| ready) else { return Some(no(why.map_or("The prices are still loading. Try again in a moment.".into(), |f| f.text()), vec![])) };
        let (i, j) = (place(&bars, step, v.a).max(0.0), place(&bars, step, v.b.min(now as f64)));
        let seen = &bars[(i + 0.001) as usize..(j.ceil().max(0.0) as usize).min(bars.len()).max((i + 0.001) as usize)];
        let (Some(first), Some(last)) = (seen.first(), seen.last()) else { return Some(no("There are no prices for this time.", vec![])) };
        let high = seen.iter().fold(first, |a, b| if b.h > a.h { b } else { a });
        let low = seen.iter().fold(first, |a, b| if b.l < a.l { b } else { a });
        // a day is counted from the last close, as in the window
        let since = q.filter(|q| period == Some(Range::Day) && q.prev_close > 0.0).map_or(first.o, |q| q.prev_close);
        let each = seen.len().div_ceil(BARS);
        let merged: Vec<Value> = seen.chunks(each).map(|b| json!([b[0].t, r(b[0].o), r(b.iter().map(|b| b.h).fold(f64::MIN, f64::max)), r(b.iter().map(|b| b.l).fold(f64::MAX, f64::min)), r(b[b.len() - 1].c)])).collect();
        let open = class.is_open(now, &self.hours);
        let mut note = vec![match class {
            Class::Stock => "Live price from the IEX exchange; charts longer than a few days are 15 minutes late.",
            Class::Crypto => "Price at Alpaca.",
            Class::Metal => "Middle spot price for an ounce from xaus.com, new every 30 seconds.",
            Class::Practice => "A made-up company with invented prices.",
        }.to_string()];
        if class == Class::Metal && gold::futures(step, &bars) { note.push("These bars follow gold futures, moved to the spot price.".into()); }
        if !open && let Some(s) = class.next(now, &self.hours) { note.push(format!("The market is closed and opens {}.", sys::moment(s.open))); }
        let name = if mode == Mode::Practice { practice::COMPANIES.iter().find(|c| c.0 == sym).map_or(sym, |c| c.1).to_string() } else { self.real_name(sym) };
        Some(json!({
            "ok": true, "symbol": sym, "name": name, "account": account_name(mode), "currency": "USD",
            "price": q.map(|q| r(q.last)), "price_at": q.map(|q| q.at), "prev_close": q.map(|q| r(q.prev_close)), "market_open": open,
            "period": period.map_or("custom", Range::name), "from": first.t, "to": last.t + step.min((now - last.t).max(0)), "bar_seconds": step * each as i64,
            "open": r(first.o), "close": r(last.c), "high": r(high.h), "high_at": high.t, "low": r(low.l), "low_at": low.t, "change_pct": round((last.c / since - 1.0) * 100.0, 2),
            "bars": merged, "daily": self.figures(sym), "note": note.join(" "),
        }))
    }
}

fn account_name(m: Mode) -> &'static str { if m == Mode::Real { "real" } else { "practice" } }
fn round(v: f64, digits: i32) -> f64 { let p = 10f64.powi(digits); (v * p).round() / p }
/// Cents for prices of a dollar and more, else enough digits to tell them apart.
fn r(v: f64) -> f64 { round(v, if v >= 1.0 { 2 } else { 6 }) }

// ---------------------------------------------------------------- the pipe

/// Listens for as long as the app runs.
pub fn listen() {
    galaxy_power::spawn("ai pipe", || if let Err(e) = serve() { log::write(&format!("pipe for Cosmos AI: {e}")); });
}

#[cfg(feature = "selftest")]
const NAME: &str = r"\\.\pipe\GalaxyStudio.Trade.Test";
#[cfg(not(feature = "selftest"))]
const NAME: &str = r"\\.\pipe\GalaxyStudio.Trade";
const LONGEST: usize = 16 << 10;

struct Pipe(windows::Win32::Foundation::HANDLE);
unsafe impl Send for Pipe {}
impl Drop for Pipe { fn drop(&mut self) { unsafe { let _ = windows::Win32::Foundation::CloseHandle(self.0); } } }

fn serve() -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
    use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, PIPE_ACCESS_DUPLEX};
    use windows::Win32::System::Pipes::*;
    use windows::core::HSTRING;
    let sid = user_sid().ok_or("the Windows user is unknown")?;
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(format!("D:P(A;;GA;;;{sid})")), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        // the first one also makes sure that no other program holds this name; it stays ours while one is open
        let mut first = FILE_FLAG_FIRST_PIPE_INSTANCE;
        loop {
            let p = {
                let h = CreateNamedPipeW(&HSTRING::from(NAME), PIPE_ACCESS_DUPLEX | first, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 4, 32 << 10, 4 << 10, 0, Some(&sa));
                if h == INVALID_HANDLE_VALUE {
                    if first.0 != 0 { return Err(windows::core::Error::from_thread().to_string()); }
                    // four clients at once: wait for one to leave
                    std::thread::sleep(Duration::from_millis(200));
                    continue;
                }
                first = FILE_FLAGS_AND_ATTRIBUTES(0);
                Pipe(h)
            };
            if let Err(e) = ConnectNamedPipe(p.0, None) && e.code() != ERROR_PIPE_CONNECTED.to_hresult() { std::thread::sleep(Duration::from_millis(200)); continue; }
            std::thread::spawn(move || talk(p));
        }
    }
}

fn talk(p: Pipe) {
    use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile};
    use windows::Win32::System::Pipes::DisconnectNamedPipe;
    let (mut line, mut buf) = (Vec::new(), [0u8; 1024]);
    while !line.contains(&b'\n') {
        let mut n = 0u32;
        if unsafe { ReadFile(p.0, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 || line.len() > LONGEST { break; }
        line.extend_from_slice(&buf[..n as usize]);
    }
    let line = line.split(|b| *b == b'\n').next().unwrap_or_default();
    let mut out = match serde_json::from_slice::<Value>(line) {
        Ok(v) => {
            let (reply, answer) = channel();
            NEW.lock().unwrap().push(Job { reply, since: Instant::now(), what: What::New(v) });
            notify::wake();
            answer.recv_timeout(WAIT + Duration::from_secs(2)).unwrap_or_else(|_| no("Cosmos Trade didn't answer in time.", vec![]).to_string())
        }
        Err(_) => no("That isn't a line of JSON.", vec![]).to_string(),
    }.into_bytes();
    out.push(b'\n');
    unsafe {
        let mut rest = &out[..];
        while !rest.is_empty() { let mut n = 0u32; if WriteFile(p.0, Some(rest), Some(&mut n), None).is_err() || n == 0 { break; } rest = &rest[n as usize..]; }
        let _ = FlushFileBuffers(p.0);
        let _ = DisconnectNamedPipe(p.0);
    }
}

fn user_sid() -> Option<String> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let (mut buf, mut len) = ([0u64; 64], 0u32);
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), size_of_val(&buf) as u32, &mut len).is_ok();
        let _ = CloseHandle(tok);
        if !ok { return None; }
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        LocalFree(Some(HLOCAL(s.0 as _)));
        out
    }
}
