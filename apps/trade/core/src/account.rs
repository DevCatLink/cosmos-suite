//! A play-money account: cash, positions, orders and everything that happened. Only this file changes them.
//!
//! How orders are filled: a market order at the ask (buying) or bid (selling); a limit order at its limit or
//! better; a stop order becomes a market order once the price touches it. While the app was closed, the
//! minute bars of that time decide, so an order works as if the app had been open.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::money::Fx;
use crate::time::{Hours, MIN, ny_time};
use crate::{Bar, Class, Quote};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Side { Buy, Sell }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind { Market, Limit(Fx), Stop(Fx) }

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum State { Open, Filled { at: i64, price: Fx }, Cancelled, Expired, /** Why it couldn't be carried out. */ Failed(String) }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Order {
    pub id: u64,
    pub sym: String,
    pub class: Class,
    pub side: Side,
    pub kind: Kind,
    pub qty: Fx,
    pub created: i64,
    /// Prices up to this moment have been looked at.
    pub checked: i64,
    /// End of the trading day, for orders that are valid for one day only.
    pub until: Option<i64>,
    /// Cash set aside for a purchase.
    pub reserved: Fx,
    pub state: State,
    pub ended: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Position { pub class: Class, pub qty: Fx, /** Paid for the shares still held, fees included. */ pub cost: Fx }

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum What { Buy, Sell, Split, Dividend }

/// One line of the account's history. `qty`: shares moved (a split: shares that came or went).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry { pub at: i64, pub what: What, pub sym: String, pub class: Class, pub qty: Fx, pub price: Fx, pub fee: Fx, /** Gain or loss made final by a sale. */ pub gain: Fx }

/// A split (new shares for each old one) or a cash dividend (dollars a share). `day`: the first trading day without it.
#[derive(Clone, PartialEq, Debug)]
pub struct Action { pub id: String, pub sym: String, pub day: i64, pub what: ActionKind }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ActionKind { Split { new: f64, old: f64 }, Cash(f64) }

/// What the person fills in.
#[derive(Clone, Debug)]
pub struct Ticket { pub sym: String, pub class: Class, pub side: Side, pub kind: Kind, pub qty: Fx, pub day_only: bool }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub started: i64,
    pub start_cash: Fx,
    pub cash: Fx,
    /// Play fee for every trade.
    pub fee: Fx,
    pub positions: BTreeMap<String, Position>,
    pub orders: Vec<Order>,
    pub ledger: Vec<Entry>,
    /// Value of the account over time.
    pub values: Vec<(i64, f64)>,
    next_id: u64,
    /// Splits and dividends already booked.
    booked: Vec<String>,
    /// The New York day up to which splits and dividends are known.
    pub actions_day: i64,
}

/// An order the account has just finished with, to tell the person.
#[derive(Clone, Debug)]
pub struct Done { pub order: Order }

const KEEP_VALUES: usize = 4000;

impl Account {
    pub fn new(cash: Fx, fee: Fx, now: i64) -> Account {
        Account { started: now, start_cash: cash, cash, fee, positions: BTreeMap::new(), orders: Vec::new(), ledger: Vec::new(), values: vec![(now, cash.f64())], next_id: 1, booked: Vec::new(), actions_day: 0 }
    }

    pub fn open_orders(&self) -> impl Iterator<Item = &Order> { self.orders.iter().filter(|o| o.state == State::Open) }
    pub fn buying_power(&self) -> Fx { self.cash - self.open_orders().map(|o| o.reserved).sum() }
    /// Shares not already promised to an open sell order.
    pub fn free_shares(&self, sym: &str) -> Fx {
        self.positions.get(sym).map_or(Fx::ZERO, |p| p.qty) - self.open_orders().filter(|o| o.sym == sym && o.side == Side::Sell).map(|o| o.qty).sum()
    }
    /// Every symbol whose price the account needs.
    pub fn symbols(&self) -> Vec<(String, Class)> {
        let mut v: Vec<_> = self.positions.iter().map(|(s, p)| (s.clone(), p.class)).chain(self.open_orders().map(|o| (o.sym.clone(), o.class))).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.dedup_by(|a, b| a.0 == b.0);
        v
    }

    /// Price a purchase is counted with before it happens. While the market is closed the next price can be
    /// higher, so a little more is set aside.
    pub fn plan_price(kind: Kind, side: Side, q: &Quote, open: bool) -> Fx {
        let market = if side == Side::Buy { q.buy_price() } else { q.sell_price() };
        match kind {
            Kind::Limit(p) => if side == Side::Buy && open && market < p.f64() { Fx::from_f64(market) } else { p },
            Kind::Market if side == Side::Buy && !open => Fx::from_f64(market * 1.03),
            Kind::Market => Fx::from_f64(market),
            Kind::Stop(p) => if side == Side::Buy { Fx::from_f64(p.f64() * 1.01) } else { p },
        }
    }
    /// The most that can be bought with this order type. `whole`: only full shares.
    pub fn most(&self, kind: Kind, q: &Quote, open: bool, whole: bool) -> Fx {
        // a limit order may fill at its limit, even if the market is lower now
        let p = match kind { Kind::Limit(p) => p, _ => Self::plan_price(kind, Side::Buy, q, open) };
        let cash = self.buying_power() - self.fee;
        if !cash.positive() || !p.positive() { return Fx::ZERO; }
        // one part in a thousand stays, for the price moving while the button is pressed
        let n = Fx(cash.0 - cash.0 / 1000).over(p);
        if whole { n.floor() } else { Fx(n.0 / 10_000 * 10_000) }
    }

    pub fn check(&self, t: &Ticket, q: Option<&Quote>, now: i64, hours: &Hours) -> Result<(), String> {
        let Some(q) = q.filter(|q| q.last > 0.0) else { return Err("There is no price for it yet.".into()) };
        if !t.qty.positive() { return Err("Enter how much.".into()); }
        let open = t.class.is_open(now, hours);
        match t.kind {
            Kind::Limit(p) | Kind::Stop(p) if !p.positive() => return Err("Enter a price.".into()),
            Kind::Stop(p) if t.side == Side::Sell && p.f64() >= q.last => return Err("The stop has to be below the price now.".into()),
            Kind::Stop(p) if t.side == Side::Buy && p.f64() <= q.last => return Err("The stop has to be above the price now.".into()),
            _ => {}
        }
        if t.side == Side::Sell {
            let (free, have) = (self.free_shares(&t.sym), self.positions.get(&t.sym).map_or(Fx::ZERO, |p| p.qty));
            if !have.positive() { return Err("You don't own any.".into()); }
            if t.qty > free { return Err(if free < have { "Open sell orders already hold these.".into() } else { "You don't own that many.".into() }); }
        } else if self.reserve(t, q, open) > self.buying_power() { return Err("Not enough play money.".into()); }
        Ok(())
    }
    fn reserve(&self, t: &Ticket, q: &Quote, open: bool) -> Fx {
        let p = match t.kind { Kind::Limit(p) => p, k => Self::plan_price(k, Side::Buy, q, open) };
        // the market may be cheaper than a high limit: then that price counts
        let p = if matches!(t.kind, Kind::Limit(_)) && open { Fx(p.0.min(Fx::from_f64(q.buy_price() * 1.001).0.max(1))) } else { p };
        t.qty.times(p) + self.fee
    }

    pub fn place(&mut self, t: &Ticket, q: Option<&Quote>, now: i64, hours: &Hours) -> Result<u64, String> {
        self.check(t, q, now, hours)?;
        let q = q.unwrap();
        let open = t.class.is_open(now, hours);
        let id = self.next_id;
        self.next_id += 1;
        let reserved = match (t.side, t.kind) {
            (Side::Sell, _) => Fx::ZERO,
            // waits at its limit, so the limit is what it can cost
            (_, Kind::Limit(p)) if q.buy_price() > p.f64() || !open => t.qty.times(p) + self.fee,
            _ => self.reserve(t, q, open),
        };
        let until = if t.day_only && t.class == Class::Stock { hours.next(now).map(|s| s.close) } else { None };
        self.orders.push(Order { id, sym: t.sym.clone(), class: t.class, side: t.side, kind: t.kind, qty: t.qty, created: now, checked: now, until, reserved, state: State::Open, ended: None });
        Ok(id)
    }

    pub fn cancel(&mut self, id: u64, now: i64) -> bool {
        let Some(o) = self.orders.iter_mut().find(|o| o.id == id && o.state == State::Open) else { return false };
        o.end(State::Cancelled, now);
        true
    }

    /// The price moved on while nobody looked: the bars since then have to be read first.
    pub fn behind(o: &Order, now: i64, hours: &Hours) -> bool {
        let to = o.until.map_or(now, |u| u.min(now));
        o.state == State::Open && now - o.checked > 2 * MIN && o.class.traded_between(o.checked, to, hours)
    }

    /// A new price has come in: carry out what it allows.
    pub fn on_quote(&mut self, sym: &str, q: &Quote, now: i64, hours: &Hours) -> Vec<Done> {
        let mut done = Vec::new();
        for i in 0..self.orders.len() {
            let o = &self.orders[i];
            if o.sym != sym || o.state != State::Open || Self::behind(o, now, hours) { continue; }
            if o.until.is_some_and(|u| now >= u) { self.orders[i].end(State::Expired, now); done.push(Done { order: self.orders[i].clone() }); continue; }
            if !o.class.always_open() {
                let Some(s) = o.class.next(now, hours).filter(|s| s.open <= now) else { self.orders[i].checked = now; continue };
                // the last trade is from before the opening bell: not a price to trade at
                if q.at < s.open { continue; }
                // gold is priced twice a minute: an old price means that the source stands still
                if o.class == Class::Metal && now - q.at > 10 * MIN { continue; }
            }
            // the price has to be newer than the order, except for a trade that happens at once
            let at = match (o.side, o.kind) {
                (Side::Buy, Kind::Market) => Some(q.buy_price()),
                (Side::Sell, Kind::Market) => Some(q.sell_price()),
                (Side::Buy, Kind::Limit(p)) => Some(q.buy_price()).filter(|v| *v <= p.f64()),
                (Side::Sell, Kind::Limit(p)) => Some(q.sell_price()).filter(|v| *v >= p.f64()),
                (Side::Buy, Kind::Stop(p)) => (q.last >= p.f64()).then(|| q.buy_price()),
                (Side::Sell, Kind::Stop(p)) => (q.last <= p.f64()).then(|| q.sell_price()),
            };
            self.orders[i].checked = now;
            if let Some(p) = at { self.fill(i, p, now); done.push(Done { order: self.orders[i].clone() }); }
        }
        done
    }

    /// Bars of the time nobody looked, oldest first; everything up to `to` is known after this.
    pub fn on_bars(&mut self, sym: &str, bars: &[Bar], to: i64, now: i64, hours: &Hours) -> Vec<Done> {
        let mut done = Vec::new();
        for b in bars.iter().filter(|b| b.t < to && b.l > 0.0) {
            for i in 0..self.orders.len() {
                let o = &self.orders[i];
                // a bar that began before the order holds prices from before it
                if o.sym != sym || o.state != State::Open || b.t < o.checked || o.until.is_some_and(|u| b.t >= u) { continue; }
                if !o.class.is_open(b.t, hours) { continue; }
                let at = match (o.side, o.kind) {
                    (_, Kind::Market) => Some(b.o),
                    (Side::Buy, Kind::Limit(p)) => (b.l <= p.f64()).then(|| b.o.min(p.f64())),
                    (Side::Sell, Kind::Limit(p)) => (b.h >= p.f64()).then(|| b.o.max(p.f64())),
                    (Side::Buy, Kind::Stop(p)) => (b.h >= p.f64()).then(|| b.o.max(p.f64())),
                    (Side::Sell, Kind::Stop(p)) => (b.l <= p.f64()).then(|| b.o.min(p.f64())),
                };
                if let Some(p) = at { self.fill(i, p, b.t); done.push(Done { order: self.orders[i].clone() }); }
            }
        }
        for o in self.orders.iter_mut().filter(|o| o.sym == sym && o.state == State::Open) {
            o.checked = o.checked.max(to);
            if let Some(u) = o.until.filter(|u| now >= *u && o.checked >= *u) { o.end(State::Expired, u); done.push(Done { order: o.clone() }); }
        }
        done
    }

    /// Day orders whose day is over and that nothing was traded for since.
    pub fn expire(&mut self, now: i64, hours: &Hours) -> Vec<Done> {
        let mut done = Vec::new();
        for o in &mut self.orders { if let Some(u) = o.until && now >= u && o.state == State::Open && !Self::behind(o, now, hours) { o.end(State::Expired, u); done.push(Done { order: o.clone() }); } }
        done
    }

    fn fill(&mut self, i: usize, price: f64, at: i64) {
        let (price, o) = (Fx::from_f64(price), self.orders[i].clone());
        let gross = o.qty.times(price).cents();
        let mut gain = Fx::ZERO;
        match o.side {
            Side::Buy => {
                let cost = gross + self.fee;
                // what other orders set aside stays theirs
                let others: Fx = self.open_orders().filter(|x| x.id != o.id).map(|x| x.reserved).sum();
                if cost > self.cash - others { return self.orders[i].end(State::Failed("The price rose, and the play money didn't cover it any more.".into()), at); }
                self.cash -= cost;
                let p = self.positions.entry(o.sym.clone()).or_insert(Position { class: o.class, qty: Fx::ZERO, cost: Fx::ZERO });
                p.qty += o.qty;
                p.cost += cost;
            }
            Side::Sell => {
                let Some(p) = self.positions.get_mut(&o.sym).filter(|p| p.qty >= o.qty) else { return self.orders[i].end(State::Failed("The shares aren't there any more.".into()), at) };
                let part = if p.qty == o.qty { p.cost } else { p.cost.part(o.qty, p.qty) };
                p.qty -= o.qty;
                p.cost -= part;
                gain = gross - self.fee - part;
                self.cash += gross - self.fee;
                if p.qty == Fx::ZERO { self.positions.remove(&o.sym); }
            }
        }
        self.orders[i].end(State::Filled { at, price }, at);
        let what = if o.side == Side::Buy { What::Buy } else { What::Sell };
        self.note(Entry { at, what, sym: o.sym, class: o.class, qty: o.qty, price, fee: self.fee, gain });
    }

    /// Orders filled from old bars may be older than what is already written down.
    fn note(&mut self, e: Entry) { let i = self.ledger.partition_point(|x| x.at <= e.at); self.ledger.insert(i, e); }

    /// Shares held just before a moment.
    pub fn held_before(&self, sym: &str, t: i64) -> Fx {
        self.ledger.iter().filter(|e| e.sym == sym && e.at < t).map(|e| match e.what { What::Buy | What::Split => e.qty, What::Sell => -e.qty, What::Dividend => Fx::ZERO }).sum()
    }

    /// Book splits and dividends that haven't been booked. Returns a line for each, to tell the person.
    pub fn on_actions(&mut self, list: &[Action], today: i64) -> Vec<String> {
        let mut said = Vec::new();
        let mut list: Vec<&Action> = list.iter().filter(|a| a.day <= today).collect();
        list.sort_by_key(|a| a.day);
        for a in list {
            if self.booked.contains(&a.id) { continue; }
            let t = ny_time(a.day, 0);
            let held = self.held_before(&a.sym, t);
            match a.what {
                ActionKind::Split { new, old } if new > 0.0 && old > 0.0 => {
                    let mut hit = false;
                    // prices in open orders are from before the split
                    for o in self.orders.iter_mut().filter(|o| o.sym == a.sym && o.state == State::Open && o.created < t) { hit = true; o.end(State::Failed("The shares were split, so its price no longer fits.".into()), t); }
                    // shares that were all sold before the split was known came and went at the old number
                    if held.positive() && self.positions.contains_key(&a.sym) {
                        let more = Fx((held.0 as f64 * (new / old - 1.0)).round() as i64);
                        if let Some(p) = self.positions.get_mut(&a.sym) { p.qty += more; }
                        self.note(Entry { at: t, what: What::Split, sym: a.sym.clone(), class: Class::Stock, qty: more, price: Fx::ZERO, fee: Fx::ZERO, gain: Fx::ZERO });
                        hit = true;
                    }
                    if hit { said.push(format!("{} was split: {new} new for {old} old", a.sym)); }
                }
                ActionKind::Cash(rate) if held.positive() && rate > 0.0 => {
                    let sum = held.times(Fx::from_f64(rate)).cents();
                    self.cash += sum;
                    self.note(Entry { at: t, what: What::Dividend, sym: a.sym.clone(), class: Class::Stock, qty: held, price: Fx::from_f64(rate), fee: Fx::ZERO, gain: sum });
                    said.push(format!("{} paid you a dividend of {}", a.sym, crate::money::cash(sum.f64())));
                }
                _ => {}
            }
            self.booked.push(a.id.clone());
        }
        self.actions_day = today;
        said
    }

    /// Worth of everything; None while a price is missing.
    pub fn value(&self, q: &HashMap<String, Quote>) -> Option<f64> {
        self.positions.iter().try_fold(self.cash.f64(), |v, (s, p)| Some(v + p.qty.f64() * q.get(s)?.last))
    }

    /// Won or lost since the last close, including what was sold today.
    pub fn today(&self, sym: &str, q: &Quote) -> f64 {
        let day = q.day_start;
        let mut v = self.held_before(sym, day).f64() * -q.prev_close;
        for e in self.ledger.iter().filter(|e| e.sym == sym && e.at >= day) {
            match e.what { What::Buy => v -= e.qty.f64() * e.price.f64() + e.fee.f64(), What::Sell => v += e.qty.f64() * e.price.f64() - e.fee.f64(), What::Dividend => v += e.gain.f64(), What::Split => {} }
        }
        v + self.positions.get(sym).map_or(0.0, |p| p.qty.f64()) * q.last
    }
    pub fn today_all(&self, q: &HashMap<String, Quote>) -> f64 {
        let mut syms: Vec<&str> = self.positions.keys().map(String::as_str).chain(self.ledger.iter().rev().take(500).map(|e| e.sym.as_str())).collect();
        syms.sort();
        syms.dedup();
        syms.iter().filter_map(|s| Some(self.today(s, q.get(*s)?))).sum()
    }
    /// Gains and losses made final by sales, and dividends.
    pub fn realized(&self) -> f64 { self.ledger.iter().map(|e| e.gain).sum::<Fx>().f64() }

    /// Remember the account's value for the chart: every five minutes, and one a day for what is long past.
    pub fn record(&mut self, now: i64, value: f64, at_once: bool) -> bool {
        if let Some(l) = self.values.last() && ((now - l.0 < 300 && !at_once) || now <= l.0) { return false; }
        self.values.push((now, value));
        if self.values.len() > KEEP_VALUES {
            let old = now - 7 * 86400;
            let v = std::mem::take(&mut self.values);
            for (i, p) in v.iter().enumerate() { if i == 0 || p.0 >= old || v.get(i + 1).is_none_or(|n| n.0 / 86400 != p.0 / 86400) { self.values.push(*p); } }
            // still too many points in one week: every second one
            if self.values.len() > KEEP_VALUES { let mut i = 0; self.values.retain(|_| { i += 1; i % 2 == 1 }); }
        }
        true
    }

    /// The history as a table for a spreadsheet.
    pub fn csv(&self) -> String {
        let mut s = String::from("Date (UTC),Action,Symbol,Shares,Price,Fee,Final gain or loss\r\n");
        for e in &self.ledger { s += &format!("{},{:?},{},{},{},{},{}\r\n", crate::time::rfc3339(e.at), e.what, e.sym, e.qty.plain(), e.price.plain(), e.fee.plain(), e.gain.plain()); }
        s
    }
}

impl Order {
    fn end(&mut self, s: State, at: i64) { self.state = s; self.ended = Some(at); self.reserved = Fx::ZERO; }
    /// "Buy 5 AAPL at $190.00 or less"
    pub fn text(&self) -> String {
        let n = format!("{} {} {}", if self.side == Side::Buy { "Buy" } else { "Sell" }, crate::money::shares(self.qty), self.sym);
        match (self.kind, self.side) {
            (Kind::Market, _) => n,
            (Kind::Limit(p), Side::Buy) => format!("{n} at {} or less", crate::money::usd(p.f64())),
            (Kind::Limit(p), Side::Sell) => format!("{n} at {} or more", crate::money::usd(p.f64())),
            (Kind::Stop(p), Side::Buy) => format!("{n} if it rises to {}", crate::money::usd(p.f64())),
            (Kind::Stop(p), Side::Sell) => format!("{n} if it falls to {}", crate::money::usd(p.f64())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{DAY, days, parse_rfc3339};

    fn q(last: f64, at: i64) -> Quote { Quote { last, bid: last - 0.01, ask: last + 0.01, at, prev_close: 100.0, day_start: at.div_euclid(DAY) * DAY } }
    fn fx(s: &str) -> Fx { Fx::parse(s).unwrap() }
    fn t(side: Side, kind: Kind, n: &str) -> Ticket { Ticket { sym: "AAA".into(), class: Class::Stock, side, kind, qty: fx(n), day_only: false } }
    /// A Wednesday, 11:00 in New York.
    fn open() -> i64 { parse_rfc3339("2026-12-23T16:00:00Z").unwrap() }
    fn acc() -> Account { Account::new(Fx::whole(10_000), Fx::ZERO, open() - DAY) }
    fn trade(a: &mut Account, k: Ticket, price: f64, now: i64) -> State {
        let id = a.place(&k, Some(&q(price, now)), now, &Hours::default()).unwrap();
        a.on_quote("AAA", &q(price, now), now, &Hours::default());
        a.orders.iter().find(|o| o.id == id).unwrap().state.clone()
    }

    #[test]
    fn buy_and_sell() {
        let (mut a, n) = (acc(), open());
        a.fee = Fx::whole(1);
        assert_eq!(trade(&mut a, t(Side::Buy, Kind::Market, "10"), 100.0, n), State::Filled { at: n, price: fx("100.01") });
        assert_eq!(a.cash, fx("8998.90"));
        assert_eq!(a.positions["AAA"].cost, fx("1001.10"));
        trade(&mut a, t(Side::Sell, Kind::Market, "4"), 110.0, n + 60);
        assert_eq!(a.cash, fx("8998.90") + fx("439.96") - Fx::whole(1));
        assert_eq!(a.ledger[1].gain, fx("438.96") - fx("400.44"));
        trade(&mut a, t(Side::Sell, Kind::Market, "6"), 90.0, n + 120);
        assert!(a.positions.is_empty());
        // with nothing left, cash minus start is exactly the sum of the gains
        assert_eq!((a.cash - a.start_cash).f64(), a.realized());
    }

    #[test]
    fn refuses_what_isnt_there() {
        let (mut a, n, h) = (acc(), open(), Hours::default());
        let c = |a: &Account, k: Ticket| a.check(&k, Some(&q(100.0, n)), n, &h).unwrap_err();
        assert!(c(&a, t(Side::Buy, Kind::Market, "101")).contains("money"));
        assert!(c(&a, t(Side::Sell, Kind::Market, "1")).contains("own"));
        assert!(c(&a, t(Side::Buy, Kind::Market, "0")).contains("how much"));
        assert!(c(&a, t(Side::Buy, Kind::Stop(fx("90")), "1")).contains("above"));
        assert!(a.check(&t(Side::Buy, Kind::Market, "1"), None, n, &h).is_err());
        trade(&mut a, t(Side::Buy, Kind::Market, "10"), 100.0, n);
        a.place(&t(Side::Sell, Kind::Limit(fx("120")), "8"), Some(&q(100.0, n)), n, &h).unwrap();
        assert!(c(&a, t(Side::Sell, Kind::Market, "3")).contains("already"));
        assert!(c(&a, t(Side::Sell, Kind::Stop(fx("101")), "1")).contains("below"));
    }

    #[test]
    fn open_orders_hold_money() {
        let (mut a, n, h) = (acc(), open(), Hours::default());
        let id = a.place(&t(Side::Buy, Kind::Limit(fx("90")), "100"), Some(&q(100.0, n)), n, &h).unwrap();
        assert_eq!(a.buying_power(), Fx::whole(1000));
        assert!(a.check(&t(Side::Buy, Kind::Market, "11"), Some(&q(100.0, n)), n, &h).is_err());
        assert!(a.cancel(id, n) && !a.cancel(id, n));
        assert_eq!(a.buying_power(), Fx::whole(10_000));
        let most = a.most(Kind::Market, &q(100.0, n), true, false);
        a.check(&t(Side::Buy, Kind::Market, &most.plain()), Some(&q(100.05, n)), n, &h).unwrap();
        let most = a.most(Kind::Limit(fx("150")), &q(100.0, n), true, true);
        a.check(&t(Side::Buy, Kind::Limit(fx("150")), &most.plain()), Some(&q(100.0, n)), n, &h).unwrap();
    }

    #[test]
    fn limits_and_stops_live() {
        let (mut a, n, h) = (acc(), open(), Hours::default());
        assert_eq!(trade(&mut a, t(Side::Buy, Kind::Limit(fx("95")), "10"), 100.0, n), State::Open);
        a.on_quote("AAA", &q(94.0, n + 60), n + 60, &h);
        assert_eq!(a.orders[0].state, State::Filled { at: n + 60, price: fx("94.01") }); // better than the limit
        // a limit above the market is filled at the market
        assert_eq!(trade(&mut a, t(Side::Buy, Kind::Limit(fx("200")), "1"), 100.0, n + 70), State::Filled { at: n + 70, price: fx("100.01") });
        a.place(&t(Side::Sell, Kind::Stop(fx("90")), "10"), Some(&q(94.0, n + 80)), n + 80, &h).unwrap();
        a.on_quote("AAA", &q(90.5, n + 90), n + 90, &h);
        assert_eq!(a.orders[2].state, State::Open);
        a.on_quote("AAA", &q(80.0, n + 100), n + 100, &h);
        assert_eq!(a.orders[2].state, State::Filled { at: n + 100, price: fx("79.99") }); // a gap costs, as in real life
    }

    #[test]
    fn closed_market_waits() {
        let h = Hours::default();
        let sat = parse_rfc3339("2026-12-26T16:00:00Z").unwrap();
        let mut a = acc();
        assert_eq!(trade(&mut a, t(Side::Buy, Kind::Market, "10"), 100.0, sat), State::Open);
        let mon = parse_rfc3339("2026-12-28T14:30:05Z").unwrap();
        a.on_quote("AAA", &q(100.0, sat - DAY), mon - 30, &h);
        // the last trade is still Friday's
        assert!(a.on_quote("AAA", &q(100.0, sat - DAY), mon, &h).is_empty());
        a.on_quote("AAA", &q(102.0, mon + 5), mon + 5, &h);
        assert_eq!(a.orders[0].state, State::Filled { at: mon + 5, price: fx("102.01") });
    }

    #[test]
    fn while_the_app_was_closed() {
        let (mut a, n, h) = (acc(), open() + 30, Hours::default());
        a.place(&t(Side::Buy, Kind::Limit(fx("95")), "10"), Some(&q(100.0, n)), n, &h).unwrap();
        a.place(&Ticket { day_only: true, ..t(Side::Buy, Kind::Limit(fx("50")), "10") }, Some(&q(100.0, n)), n, &h).unwrap();
        let bar = |m: i64, o: f64, l: f64| Bar { t: open() + m * 60, o, h: o + 1.0, l, c: o, v: 1.0 };
        let later = n + 2 * DAY;
        // a price now must not decide what happened in between
        assert!(a.on_quote("AAA", &q(40.0, later), later, &h).is_empty());
        // bar 0 began before the order; the low in it doesn't count
        let done = a.on_bars("AAA", &[bar(0, 90.0, 80.0), bar(1, 99.0, 96.0), bar(2, 97.0, 94.0), bar(9 * 60, 40.0, 40.0)], later, later, &h);
        assert_eq!(a.orders[0].state, State::Filled { at: open() + 120, price: fx("95") });
        // the night doesn't count either, and the day order is over
        assert_eq!(a.orders[1].state, State::Expired);
        assert_eq!(done.len(), 2);
        assert_eq!(a.buying_power(), fx("9050"));
    }

    #[test]
    fn splits_and_dividends() {
        let (mut a, n) = (acc(), open());
        trade(&mut a, t(Side::Buy, Kind::Market, "10"), 100.0, n);
        a.place(&t(Side::Sell, Kind::Stop(fx("80")), "10"), Some(&q(100.0, n)), n, &Hours::default()).unwrap();
        let d = days(2026, 12, 24);
        let list = [Action { id: "s".into(), sym: "AAA".into(), day: d, what: ActionKind::Split { new: 4.0, old: 1.0 } }, Action { id: "c".into(), sym: "AAA".into(), day: d + 4, what: ActionKind::Cash(0.25) },
            Action { id: "old".into(), sym: "AAA".into(), day: d - 1, what: ActionKind::Cash(9.0) }, Action { id: "later".into(), sym: "AAA".into(), day: d + 30, what: ActionKind::Cash(9.0) }];
        let cash = a.cash;
        assert_eq!(a.on_actions(&list, d + 5).len(), 2);
        assert_eq!(a.positions["AAA"].qty, Fx::whole(40));
        assert_eq!(a.positions["AAA"].cost, fx("1000.10"));
        assert_eq!(a.cash, cash + Fx::whole(10));
        assert!(matches!(a.orders[1].state, State::Failed(_)));
        assert!(a.on_actions(&list, d + 6).is_empty());
        assert_eq!(a.free_shares("AAA"), Fx::whole(40));
    }

    #[test]
    fn day_result() {
        let (mut a, n) = (acc(), open());
        trade(&mut a, t(Side::Buy, Kind::Market, "10"), 95.0, n - DAY);
        // held over night: counted from yesterday's close (100)
        assert!((a.today("AAA", &q(105.0, n)) - 50.0).abs() < 1e-9);
        trade(&mut a, t(Side::Buy, Kind::Market, "10"), 105.0, n);
        assert!((a.today("AAA", &q(105.0, n)) - 49.9).abs() < 1e-9);
        trade(&mut a, t(Side::Sell, Kind::Market, "20"), 105.0, n + 9);
        assert!((a.today("AAA", &q(500.0, n + 10)) - 49.7).abs() < 1e-9);
        assert!(a.csv().lines().count() == 4);
    }

    #[test]
    fn value_line_stays_short() {
        let mut a = acc();
        let t0 = open();
        for i in 0..30_000 { a.record(t0 + i * 300, i as f64, false); }
        assert!(a.values.len() <= KEEP_VALUES && a.values.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(a.values.last().unwrap().1, 29_999.0);
        assert!(!a.record(t0 + 29_999 * 300 + 10, 1.0, false));
    }
    #[test]
    fn gold_waits_for_its_market() {
        let at = |s| crate::time::parse_rfc3339(s).unwrap();
        let h = Hours::default();
        let mut a = Account::new(fx("10000"), Fx::ZERO, 0);
        let t = Ticket { sym: "XAU/USD".into(), class: Class::Metal, side: Side::Buy, kind: Kind::Market, qty: fx("0.5"), day_only: false };
        let sat = at("2026-12-26T12:00:00Z");
        let old = Quote { last: 3637.0, at: sat, prev_close: 3625.0, ..Quote::default() };
        a.place(&t, Some(&old), sat, &h).unwrap();
        assert!(a.on_quote("XAU/USD", &old, sat, &h).is_empty());
        let mon = at("2026-12-27T23:00:30Z");
        a.on_quote("XAU/USD", &old, mon - 60, &h);
        assert!(a.on_quote("XAU/USD", &old, mon, &h).is_empty(), "a price from the weekend");
        assert_eq!(a.on_quote("XAU/USD", &Quote { last: 3650.0, at: mon, ..old }, mon, &h).len(), 1);
        assert_eq!(a.cash, fx("8175"));
    }
    #[test]
    fn split_learned_after_everything_was_sold() {
        let (mut a, n) = (acc(), open());
        trade(&mut a, t(Side::Buy, Kind::Market, "10"), 100.0, n - DAY);
        trade(&mut a, t(Side::Sell, Kind::Market, "10"), 100.0, n);
        let day = crate::time::ny_day(n);
        a.on_actions(&[Action { id: "s".into(), sym: "AAA".into(), day, what: ActionKind::Split { new: 2.0, old: 1.0 } }], day);
        assert_eq!(a.held_before("AAA", n + 1), Fx::ZERO);
    }
}
