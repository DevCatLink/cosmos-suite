//! The play-money race in the running app: its prices, the day's decision by Cosmos AI, and the file that tells Cosmos
//! AI whether there is a race. All racers trade in the same moment or not at all.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use cosmos_trade_core::race::{self, Close, MARKETS, Race, Round};
use cosmos_trade_core::time::{DAY, MIN, ny_day, ymd};
use cosmos_trade_core::{Class, practice};
use serde_json::{Value, json};

use crate::app::{App, Page, slot};
use crate::feed::{Fault, Req};
use crate::{log, sys};

/// Without a window: how long it waits for a question.
pub const ALONE: Duration = Duration::from_secs(600);
/// A price older than this isn't traded at.
const OLD: i64 = 10 * MIN;

/// The finished days of one market.
#[derive(Default)]
pub struct Daily { pub closes: Vec<Close>, /** High and low of the same days. */ pub ranges: Vec<(f64, f64)>, asked: Option<Instant>, pub waiting: bool, pub error: Option<Fault> }

#[derive(Default)]
pub struct Races {
    pub now: Option<Race>,
    pub daily: HashMap<String, Daily>,
    /// Why Cosmos AI doesn't decide yet, in its words.
    pub waiting: String,
    pub ask_stop: bool,
    /// Started without a window for one decision: when it was last needed.
    pub alone: Option<Instant>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Today { Off, Loading, Trouble(Fault), Due([Option<i64>; 3]), Done }

fn path() -> std::path::PathBuf { sys::data_dir().join("race.json") }

impl Races {
    pub fn load() -> Races {
        let read = |p: &std::path::Path| -> Option<Race> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() };
        let p = path();
        let now = if !p.exists() { None } else { read(&p).or_else(|| {
            let aside = p.with_extension(format!("damaged-{}", sys::now()));
            let _ = std::fs::rename(&p, &aside);
            log::write(&format!("race.json couldn't be read; kept as {}", aside.display()));
            read(&p.with_extension("bak"))
        }) };
        Races { now, ..Races::default() }
    }
    fn save(&self) -> Result<(), String> {
        let Some(r) = &self.now else { return Ok(()) };
        let p = path();
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 2) { let _ = std::fs::copy(&p, p.with_extension("bak")); }
        serde_json::to_vec(r).map_err(|e| e.to_string()).and_then(|b| galaxy_window_state::write_atomic(&p, &b).map_err(|e| e.to_string()))
    }
    /// For Cosmos AI, which looks here instead of opening the app: is there a race, and which day is dealt with?
    fn tell(&self) {
        let round = self.now.as_ref().and_then(Race::decided).map(|d| ymd(d + 1)).unwrap_or_default();
        let v = json!({"on": self.now.is_some(), "round": round}).to_string();
        let p = sys::data_dir().join("race-on.json");
        if std::fs::read(&p).is_ok_and(|b| b == v.as_bytes()) || (self.now.is_none() && !p.exists()) { return; }
        if let Err(e) = galaxy_window_state::write_atomic(&p, v.as_bytes()) { log::write(&format!("race-on.json: {e}")); }
    }
}

/// Start and stop reach a running Cosmos AI at once.
fn call_ai() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};
    unsafe { if let Ok(h) = FindWindowW(windows::core::w!("GalaxyStudio.AI"), windows::core::PCWSTR::null()) { let _ = PostMessageW(Some(h), WM_APP + 27, WPARAM(0), LPARAM(0)); } }
}

fn round_to(v: f64, d: i32) -> f64 { let p = 10f64.powi(d); (v * p).round() / p }
fn nice(v: f64) -> f64 { round_to(v, if v.abs() >= 1.0 { 2 } else { 6 }) }

/// The numbers that are worked out from finished days. None: too few days; a part that needs more is null.
pub fn figures(d: &Daily) -> Option<Value> {
    let c = &d.closes;
    let v: Vec<f64> = c.iter().map(|c| c.1).collect();
    let last = c.last()?;
    let before = c.iter().rev().find(|x| x.0 <= last.0 - 30)?;
    let reach = race::reach(&d.ranges, 20);
    Some(json!({"bar": ymd(last.0), "sma20": nice(race::sma(&v, 20)?), "sma50": race::sma(&v, 50).map(nice), "rsi14": round_to(race::rsi(&v)?, 1), "macd": nice(race::macd(&v)?), "macd_before": race::macd(&v[..v.len() - 1]).map(nice),
        "high20": reach.map(|r| nice(r.0)), "low20": reach.map(|r| nice(r.1)), "swing14": race::swing(&d.ranges, &v, 14).map(|s| round_to(s, 2)), "change_30d": round_to((last.1 / before.1 - 1.0) * 100.0, 2)}))
}

impl App {
    fn finished(&self, class: Class, now: i64) -> i64 {
        match class {
            Class::Metal => race::gold_done(now),
            Class::Stock => { let d = ny_day(now); (0..12).filter_map(|i| self.hours.session(d - i)).find(|s| s.close <= now - 16 * MIN).map_or(d - 1, |s| s.day) }
            _ => race::last_day(now),
        }
    }
    /// Fetch the finished days of a market if the newest is missing. True: nothing is on its way.
    pub fn need_daily(&mut self, sym: &str, class: Class, now: i64) -> bool {
        let until = self.finished(class, now);
        // the RSI depends on where it starts, for some months
        let from = (now - 200 * DAY).min(self.race.now.as_ref().map_or(now, |r| r.started - 40 * DAY));
        let d = self.race.daily.entry(sym.into()).or_default();
        if class == Class::Practice { (d.closes, d.ranges) = practice::bars(sym, from, (until + 1) * DAY - 1, DAY).iter().map(|b| ((b.t.div_euclid(DAY), b.c), (b.h, b.l))).unzip(); return true; }
        let there = d.closes.last().is_some_and(|c| c.0 >= until) && d.closes[0].0 <= from.div_euclid(DAY) + 7;
        let again = if d.error.is_some() { 20 } else { 120 };
        if there || d.asked.is_some_and(|a| a.elapsed() < Duration::from_secs(again)) { return !d.waiting; }
        d.asked = Some(Instant::now());
        d.waiting = true;
        self.feed.ask(Req::Daily { sym: sym.into(), class, from, until, now });
        false
    }
    pub fn got_daily(&mut self, sym: String, r: Result<Vec<(Close, (f64, f64))>, Fault>) {
        let d = self.race.daily.entry(sym).or_default();
        d.waiting = false;
        match r { Ok(c) => { d.error = None; if !c.is_empty() { (d.closes, d.ranges) = c.into_iter().unzip(); } } Err(f) => { log::write(&format!("daily prices: {f:?}")); d.error = Some(f); } }
    }
    pub fn figures(&self, sym: &str) -> Option<Value> { figures(self.race.daily.get(sym)?) }
    pub fn daily(&self, sym: &str) -> &[Close] { self.race.daily.get(sym).map_or(&[], |d| &d.closes) }

    /// Where the race stands today. A day is a UTC day: a new one begins when the coins' daily bar has ended.
    pub fn race_today(&mut self, now: i64) -> Today {
        let Some(r) = &self.race.now else { return Today::Off };
        if r.decided().is_some_and(|d| d >= race::last_day(now)) { return Today::Done; }
        let mut ready = true;
        for (sym, _, class) in MARKETS { ready &= self.need_daily(sym, class, now); }
        let due = self.race.now.as_ref().map(|r| std::array::from_fn(|m| r.due(m, self.daily(MARKETS[m].0), self.is_open(MARKETS[m].2), now))).unwrap_or_default();
        // the coins are always traded, so without their bar the prices aren't there yet
        if due[0].is_some() && due[1].is_some() && (ready || due[2].is_some()) { return Today::Due(due); }
        match MARKETS.iter().find_map(|m| self.race.daily.get(m.0)?.error.clone()) { Some(f) if ready => Today::Trouble(f), _ => Today::Loading }
    }

    pub fn race_start(&mut self) {
        self.race.now = Some(Race::new(sys::now()));
        self.race.waiting.clear();
        if let Err(e) = self.race.save() { self.race.now = None; return self.toast(format!("The race couldn't be saved: {e}")); }
        self.race.tell();
        call_ai();
        self.toast("The race is on");
    }
    /// The finished race stays on the disk.
    pub fn race_stop(&mut self) {
        let p = path();
        if let Err(e) = std::fs::rename(&p, p.with_extension(format!("until-{}", sys::now()))) { return self.toast(format!("The race couldn't be ended: {e}")); }
        let _ = std::fs::remove_file(p.with_extension("bak"));
        self.race.now = None;
        self.race.waiting.clear();
        self.race.tell();
        call_ai();
        self.toast("The race is over. Its file was kept.");
    }

    /// About once a second.
    pub fn race_tick(&mut self, now: i64) {
        self.race.tell();
        if self.page == Page::Race && self.visible && self.race.now.is_some() { for (sym, _, class) in MARKETS { self.need_daily(sym, class, now); } }
        if self.race.alone.is_some_and(|t| t.elapsed() > ALONE) && self.remote.is_empty() { self.quit = true; }
    }
    /// Prices for the race are needed now.
    pub fn race_watched(&self) -> bool { (self.page == Page::Race && self.visible && self.race.now.is_some()) || self.remote.iter().any(|j| j.races()) }

    /// Everybody's price of a market: the middle, because the cost of the race already has the spread in it.
    pub fn race_price(&self, m: usize, now: i64) -> Option<f64> {
        let q = self.real.quotes.get(MARKETS[m].0)?;
        (now - q.at < OLD || q.buy_price() != q.last).then(|| (q.buy_price() + q.sell_price()) / 2.0)
    }

    /// The decision of the day, once prices from after it are there. None: not yet. `targets` by market.
    pub fn race_round(&mut self, targets: &[Option<u8>; 3], unreadable: bool, why: &str, model: &str, since: Instant, late: bool) -> Option<Result<Value, String>> {
        let now = sys::now();
        let due = match self.race_today(now) { Today::Due(d) => d, Today::Done => return Some(Err("Today is already decided.".into())), Today::Off => return Some(Err("The race is off.".into())), _ => return late.then(|| Err("The daily prices aren't there yet.".into())) };
        for m in 0..3 {
            if due[m].is_some() && targets[m].is_none() && !unreadable { return Some(Err(format!("A target for {} is missing.", MARKETS[m].0))); }
            if due[m].is_none() && targets[m].is_some() && !unreadable { return Some(Err(format!("{} can't be traded today.", MARKETS[m].0))); }
        }
        let mut price = [0.0; 3];
        for m in 0..3 {
            if due[m].is_none() { continue; }
            let s = slot(MARKETS[m].2);
            if let Some(f) = &self.trouble[s] && late { return Some(Err(f.text())); }
            match self.race_price(m, now).filter(|_| self.trouble[s].is_none() && self.got[s].is_some_and(|g| g >= since)) { Some(p) => price[m] = p, None => return late.then(|| Err(format!("There is no fresh price for {}.", MARKETS[m].1))) }
        }
        let closes: [Vec<f64>; 3] = std::array::from_fn(|m| self.daily(MARKETS[m].0).iter().map(|c| c.1).collect());
        let race = self.race.now.as_mut()?;
        let was = race.books().map(|b| b.target);
        let mut t = was;
        for m in (0..3).filter(|m| due[*m].is_some()) {
            if !unreadable && let Some(x) = targets[m] { t[0][m] = x; }
            let Some(x) = race::rule(&closes[m], was[1][m]) else { return Some(Err(format!("There are too few daily prices of {}.", MARKETS[m].1))) };
            t[1][m] = x;
            t[2][m] = 100;
        }
        race.rounds.push(Round { at: now, day: race::last_day(now), bars: due, price, targets: t, unreadable, why: why.into(), model: model.into() });
        if let Err(e) = self.race.save() { if let Some(r) = &mut self.race.now { r.rounds.pop(); } return Some(Err(format!("It couldn't be saved: {e}"))); }
        self.race.waiting.clear();
        self.race.tell();
        log::write("race: round done");
        // on its own it has done its work; a moment for the answer
        if self.race.alone.is_some() { self.race.alone = Instant::now().checked_sub(ALONE - Duration::from_secs(5)); }
        self.toast("The race: today's decision is in");
        Some(Ok(json!({"ok": true, "state": "done", "round": ymd(now.div_euclid(DAY)), "filled": (0..3).filter(|m| due[*m].is_some()).map(|m| json!({"symbol": MARKETS[m].0, "price": nice(price[m]), "ai": t[0][m], "rule": t[1][m], "hold": t[2][m]})).collect::<Vec<_>>(), "racers": self.standings(now)})))
    }

    pub fn standings(&self, now: i64) -> Value {
        let Some(r) = &self.race.now else { return Value::Null };
        let c = r.curve(&std::array::from_fn(|m| self.daily(MARKETS[m].0).to_vec()), (now, std::array::from_fn(|m| self.race_price(m, now))));
        let last = c.last().map(|c| c.1).unwrap_or([race::START; 3]);
        r.books().iter().enumerate().map(|(i, b)| json!({"name": race::RACERS[i], "value": round_to(last[i], 2), "change_pct": round_to((last[i] / race::START - 1.0) * 100.0, 2), "trades": b.trades, "cost": round_to(b.cost, 2)})).collect()
    }

    /// What Cosmos AI needs to decide. None: still loading.
    pub fn race_state(&mut self, late: bool) -> Option<Value> {
        let now = sys::now();
        let mut v = json!({"ok": true, "round": ymd(now.div_euclid(DAY))});
        let due = match self.race_today(now) {
            Today::Off => { v["state"] = "off".into(); return Some(v); }
            Today::Loading if !late => return None,
            Today::Loading => { v["state"] = "loading".into(); return Some(v); }
            Today::Trouble(f) => { v["state"] = "loading".into(); v["note"] = f.text().into(); return Some(v); }
            Today::Done => { v["state"] = "done".into(); v["racers"] = self.standings(now); return Some(v); }
            Today::Due(d) => d,
        };
        let books = self.race.now.as_ref()?.books();
        v["state"] = "due".into();
        v["markets"] = MARKETS.iter().enumerate().map(|(m, (sym, name, _))| {
            let c = self.daily(sym);
            let mut x = self.figures(sym).unwrap_or(json!({}));
            x["symbol"] = (*sym).into();
            x["name"] = (*name).into();
            x["due"] = due[m].is_some().into();
            x["closes"] = c[c.len().saturating_sub(20)..].iter().map(|c| nice(c.1)).collect();
            x["target"] = books[0].target[m].into();
            x["entry"] = self.race.now.as_ref().and_then(|r| r.entry(0, m)).map(nice).into();
            x
        }).collect();
        Some(v)
    }
}
