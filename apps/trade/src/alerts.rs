//! Price alerts: "tell me when gold gets to 4,500". Checked with every price that comes in, so only while the app
//! runs (minimized is enough). Kept in alerts.json next to the accounts.

use cosmos_trade_core::account::{Action, ActionKind};
use cosmos_trade_core::money::{Fx, usd};
use cosmos_trade_core::time::ny_time;
use cosmos_trade_core::{Class, Quote};
use serde::{Deserialize, Serialize};

use crate::app::{App, Mode, read_json, write_json};
use crate::{notify, sys};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Alert {
    pub id: u64,
    pub mode: Mode,
    pub sym: String,
    pub class: Class,
    /// Rises to the price; else falls to it.
    pub above: bool,
    pub price: f64,
    pub created: i64,
    /// When it went off, and the price then.
    pub reached: Option<(i64, f64)>,
}
impl Alert {
    pub fn text(&self) -> String { format!("{} to {}", if self.above { "Rises" } else { "Falls" }, usd(self.price)) }
    fn met(&self, last: f64) -> bool { if self.above { last >= self.price } else { last <= self.price } }
}

const FILE: &str = "alerts.json";
/// Waiting ones, and ones that went off and are still listed.
const MOST: usize = 100;
const KEEP: usize = 20;

pub fn load() -> Vec<Alert> { read_json(FILE).unwrap_or_default() }

impl App {
    pub fn alerts_waiting(&self, mode: Mode) -> impl Iterator<Item = &Alert> { self.alerts.iter().filter(move |a| a.mode == mode && a.reached.is_none()) }

    /// A new alert at a typed price; whether it has to rise or fall there follows from the price now.
    pub fn add_alert(&mut self, sym: &str, class: Class, typed: &str) -> Result<(), String> {
        let p = Fx::parse(typed).filter(|p| p.positive()).ok_or("The price isn't a number we can read. Write it like 1234.50.")?.f64();
        let last = self.quote(sym).ok_or("There is no price for it yet.")?.last;
        let mode = self.s.mode;
        if p == last { return Err("That is the price right now.".into()); }
        if self.alerts_waiting(mode).any(|a| a.sym == sym && a.price == p) { return Err("This alert is already set.".into()); }
        if self.alerts.iter().filter(|a| a.reached.is_none()).count() >= MOST { return Err(format!("There can be {MOST} alerts at most. Remove one first.")); }
        let id = self.alerts.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        self.alerts.push(Alert { id, mode, sym: sym.into(), class, above: p > last, price: p, created: sys::now(), reached: None });
        write_json(FILE, &self.alerts);
        Ok(())
    }
    pub fn remove_alert(&mut self, id: u64) { self.alerts.retain(|a| a.id != id); write_json(FILE, &self.alerts); }

    /// A price came in: tell about every alert that it meets.
    pub fn check_alerts(&mut self, mode: Mode, sym: &str, q: &Quote, now: i64) {
        let mut met = Vec::new();
        for a in self.alerts.iter_mut().filter(|a| a.mode == mode && a.sym == sym && a.reached.is_none() && a.met(q.last)) { a.reached = Some((now, q.last)); met.push(a.clone()); }
        if met.is_empty() { return; }
        let mut old: Vec<(i64, u64)> = self.alerts.iter().filter_map(|a| Some((a.reached?.0, a.id))).collect();
        old.sort();
        for (_, id) in old.iter().rev().skip(KEEP) { self.alerts.retain(|a| a.id != *id); }
        write_json(FILE, &self.alerts);
        let name = if mode == Mode::Real { self.real_name(sym) } else { cosmos_trade_core::practice::COMPANIES.iter().find(|c| c.0 == sym).map_or(sym, |c| c.1).to_string() };
        for a in met {
            let title = format!("{name} {} to {}", if a.above { "has risen" } else { "has fallen" }, usd(a.price));
            self.toast(format!("{title}. Now: {}", usd(q.last)));
            notify::show(&title, &format!("Price now: {}{}", usd(q.last), if mode == Mode::Practice { " (practice market)" } else { "" }), Some(sym));
        }
    }

    /// Prices from before a split no longer fit.
    pub fn split_alerts(&mut self, list: &[Action], today: i64) {
        let gone = |a: &Alert| a.mode == Mode::Real && a.reached.is_none() && list.iter().any(|s| s.sym == a.sym && s.day <= today && matches!(s.what, ActionKind::Split { .. }) && a.created < ny_time(s.day, 0));
        let Some(sym) = self.alerts.iter().find(|a| gone(a)).map(|a| a.sym.clone()) else { return };
        self.alerts.retain(|a| !gone(a));
        write_json(FILE, &self.alerts);
        self.toast(format!("{sym} was split, so its price alerts were removed. Set them again at the new prices."));
    }
}
