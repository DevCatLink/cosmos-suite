//! Prices from the internet, on three threads of their own. The window asks with `Req` and gets an `Ev` back.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use cosmos_trade_core::account::Action;
use cosmos_trade_core::race::Close;
use cosmos_trade_core::time::{DAY, HOUR, Hours, MIN, ny_day};
use cosmos_trade_core::{Bar, Class, Quote, alpaca, gold};
use serde_json::Value;

use crate::http;
use crate::key::Key;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, serde::Serialize, serde::Deserialize)]
pub enum Range { Day, Week, Month, Year, Five }
impl Range {
    pub const ALL: [Range; 5] = [Range::Day, Range::Week, Range::Month, Range::Year, Range::Five];
    pub fn name(self) -> &'static str { match self { Range::Day => "1D", Range::Week => "1W", Range::Month => "1M", Range::Year => "1Y", Range::Five => "5Y" } }
    pub fn words(self) -> &'static str { match self { Range::Day => "today", Range::Week => "in a week", Range::Month => "in a month", Range::Year => "in a year", Range::Five => "in five years" } }
    /// How far back it goes.
    pub fn span(self) -> i64 { match self { Range::Day => DAY, Range::Week => 7 * DAY, Range::Month => 30 * DAY, Range::Year => 365 * DAY, Range::Five => 5 * 365 * DAY } }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Fault {
    /// Alpaca doesn't accept the key.
    Key,
    /// The key is fine, but this isn't in the free plan.
    Plan,
    /// Too many questions a minute.
    Busy,
    Other(String),
}
impl Fault {
    pub fn text(&self) -> String {
        match self { Fault::Key => "Alpaca doesn't accept the key.".into(), Fault::Plan => "Alpaca's free plan doesn't include this.".into(), Fault::Busy => "The price source asks for a short break. It goes on by itself.".into(), Fault::Other(s) => { let mut c = s.chars(); let first = c.next().map(|f| f.to_uppercase().collect::<String>()).unwrap_or_default(); format!("{first}{}.", c.as_str()) } }
    }
}

pub enum Req {
    Quotes { class: Class, syms: Vec<String> },
    /// `step`: seconds a bar covers.
    Bars { sym: String, class: Class, step: i64, from: i64, to: i64, now: i64 },
    Sparks { class: Class, syms: Vec<String>, from: i64, now: i64 },
    /// Minute bars of the time the app was closed.
    Missed { sym: String, class: Class, from: i64, to: i64 },
    /// The last price of every finished day up to `until` (days since 1970).
    Daily { sym: String, class: Class, from: i64, until: i64, now: i64 },
    Actions { syms: Vec<String>, from: i64, to: i64 },
    Assets,
    Calendar { from: i64, to: i64 },
    /// Try a key before it is kept.
    Try(Key),
}

pub enum Ev {
    Quotes(Class, Result<Vec<(String, Quote)>, Fault>),
    Bars { sym: String, step: i64, from: i64, to: i64, bars: Result<Vec<Bar>, Fault> },
    Sparks(Vec<(String, Vec<Bar>)>),
    Missed { sym: String, to: i64, bars: Result<Vec<Bar>, Fault> },
    /// With the high and low of each day.
    Daily(String, Result<Vec<(Close, (f64, f64))>, Fault>),
    Actions { to: i64, list: Result<Vec<Action>, Fault> },
    Assets(Result<Vec<(String, String)>, Fault>),
    Calendar(Result<Hours, Fault>),
    Tried(Key, Result<(), Fault>),
}

pub struct Feed { tx: Sender<Req>, rx: Receiver<Ev>, key: Arc<RwLock<Option<Key>>> }

impl Feed {
    pub fn new(key: Option<Key>, wake: Arc<dyn Fn() + Send + Sync>) -> Feed {
        let (tx, jobs) = channel::<Req>();
        let (out, rx) = channel::<Ev>();
        let (jobs, key) = (Arc::new(Mutex::new(jobs)), Arc::new(RwLock::new(key)));
        for i in 0..3 {
            let (jobs, out, wake, key) = (jobs.clone(), out.clone(), wake.clone(), key.clone());
            galaxy_power::spawn(&format!("prices {i}"), move || loop {
                let job = match jobs.lock().unwrap().recv() { Ok(j) => j, Err(_) => return };
                let k = key.read().unwrap().clone();
                if out.send(run(job, k.as_ref())).is_err() { return; }
                wake();
            });
        }
        Feed { tx, rx, key }
    }
    pub fn ask(&self, r: Req) { let _ = self.tx.send(r); }
    pub fn next(&self) -> Option<Ev> { self.rx.try_recv().ok() }
    pub fn set_key(&self, k: Option<Key>) { *self.key.write().unwrap() = k; }
}

fn get(host: &str, path: &str, key: Option<&Key>) -> Result<Value, Fault> {
    let who = if host == gold::HOST { "The gold price service" } else { "Alpaca" };
    let head = key.map(Key::headers).unwrap_or_default();
    let mut tries = 0;
    loop {
        tries += 1;
        match http::request(host, path, &head, 64 << 20) {
            Ok(r) => match r.status {
                200 => return serde_json::from_slice(&r.body).map_err(|_| Fault::Other("the answer couldn't be read".into())),
                401 if host != gold::HOST => return Err(Fault::Key),
                403 if host != gold::HOST => return Err(if String::from_utf8_lossy(&r.body).contains("subscription") { Fault::Plan } else { Fault::Key }),
                429 => return Err(Fault::Busy),
                500.. if tries < 2 => {}
                s => return Err(Fault::Other(format!("{who} answered with error {s}"))),
            },
            // a connection that was kept open may have been closed by the other side meanwhile
            Err(_) if tries < 2 => {}
            Err(e) => return Err(Fault::Other(e)),
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// All pages of one question. `page` makes the address for a page token.
fn pages<T>(host: &str, key: Option<&Key>, page: impl Fn(Option<&str>) -> String, mut read: impl FnMut(&Value) -> (Vec<T>, Option<String>)) -> Result<Vec<T>, Fault> {
    let (mut all, mut token) = (Vec::new(), None::<String>);
    for _ in 0..12 {
        let v = get(host, &page(token.as_deref()), key)?;
        let (mut part, next) = read(&v);
        all.append(&mut part);
        token = next;
        if token.is_none() { return Ok(all); }
    }
    Err(Fault::Other("there is too much data for one answer".into()))
}

/// Coins need no key, and a wrong one would only get in the way.
fn for_class(class: Class, key: Option<&Key>) -> Option<&Key> { if class == Class::Crypto { None } else { key } }

fn bars(class: Class, sym: &str, step: &str, from: i64, to: i64, all: bool, adjust: bool, key: Option<&Key>) -> Result<Vec<Bar>, Fault> {
    let syms = [sym.to_string()];
    // Alpaca makes the steps below a day from minutes and puts at most 10,000 minutes into a page, whatever the step:
    // about a week. A long stretch would be dozens of pages one after the other, so its parts are fetched side by side.
    let part = if class == Class::Crypto { 6 * DAY } else { 12 * DAY };
    if !matches!(step, "1Day" | "1Week") && to - from > part {
        let edges: Vec<i64> = std::iter::once(from).chain((from.div_euclid(DAY) + 1..=to.div_euclid(DAY)).map(|d| d * DAY).step_by((part / DAY) as usize)).collect();
        let one = |i: usize| { let end = edges.get(i + 1).map_or(to, |e| e - 1); let base = |t: Option<&str>| alpaca::bars(class, &syms, step, edges[i], end, all, adjust, t); pages(alpaca::DATA, for_class(class, key), base, |v| alpaca::read_bars(sym, v)) };
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut parts: Vec<(usize, Result<Vec<Bar>, Fault>)> = std::thread::scope(|s| {
            let work = || { let mut got = Vec::new(); loop { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); if i >= edges.len() { return got; } let r = one(i); let stop = r.is_err(); got.push((i, r)); if stop { next.store(edges.len(), std::sync::atomic::Ordering::Relaxed); } } };
            let w: Vec<_> = (0..edges.len().min(6)).map(|_| s.spawn(work)).collect();
            w.into_iter().flat_map(|h| h.join().unwrap_or_else(|_| vec![(0, Err(Fault::Other("the prices couldn't be read".into())))])).collect()
        });
        parts.sort_by_key(|p| p.0);
        let mut out = Vec::new();
        for (_, r) in parts { out.append(&mut r?); }
        // a week-long hole can hide in the middle, but bars never go backwards
        out.dedup_by_key(|b| b.t);
        return Ok(out);
    }
    pages(alpaca::DATA, for_class(class, key), |t| alpaca::bars(class, &syms, step, from, to, all, adjust, t), |v| alpaca::read_bars(sym, v))
}

fn step_name(step: i64) -> &'static str {
    match step { MIN => "1Min", 300 => "5Min", 900 => "15Min", 1800 => "30Min", HOUR => "1Hour", 7200 => "2Hour", 14400 => "4Hour", DAY => "1Day", _ => "1Week" }
}

// ---------------------------------------------------------------- gold

type Kept<T> = Mutex<Option<(Instant, T)>>;
/// An answer that several questions need is asked for only once in a while.
fn kept<T: Clone>(k: &Kept<T>, secs: u64, ask: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
    let mut k = k.lock().unwrap();
    if let Some((at, v)) = k.as_ref() && at.elapsed() < Duration::from_secs(secs) { return Ok(v.clone()); }
    let v = ask()?;
    *k = Some((Instant::now(), v.clone()));
    Ok(v)
}
fn gold_points() -> Result<Vec<(i64, f64)>, Fault> {
    static K: Kept<Vec<(i64, f64)>> = Mutex::new(None);
    kept(&K, 50, || get(gold::HOST, &gold::points(96), None).map(|v| gold::read_points(&v)))
}
fn gold_history() -> Result<Vec<Bar>, Fault> {
    static K: Kept<Vec<Bar>> = Mutex::new(None);
    kept(&K, 1800, || {
        let h = gold::read_history(&get(gold::HOST, gold::HISTORY, None)?);
        if h.is_empty() { Err(Fault::Other("the gold price service has no past prices right now".into())) } else { Ok(h) }
    })
}
fn gold_quote() -> Result<Vec<(String, Quote)>, Fault> {
    let spot = gold::read_spot(&get(gold::HOST, gold::SPOT, None)?).ok_or(Fault::Other("the gold price service has no price right now".into()))?;
    let now = crate::sys::now();
    Ok(vec![(gold::SYMBOL.into(), gold::quote(spot, &gold_history().unwrap_or_default(), now))])
}
fn gold_bars(step: i64) -> Result<Vec<Bar>, Fault> {
    match (gold::chart(step), step) {
        (Some(path), _) => { let own = step.min(HOUR); let b = gold_chart(path, own)?; Ok(if own < step { gold::group(&b, step) } else { b }) }
        // the record of the spot price can be empty: on long weekends, or after a fault at the source
        (None, 300) => match gold_points()? { p if p.len() > 1 => Ok(gold::point_bars(&p)), _ => gold_chart(gold::POINTS_CHART, 300) },
        (None, DAY) => gold_history(),
        _ => Ok(gold::group(&gold_history()?, step)),
    }
}
/// A chart of gold futures, moved to the spot price.
fn gold_chart(path: &str, step: i64) -> Result<Vec<Bar>, Fault> {
    let mut b = gold::read_chart(&get(gold::HOST, path, None)?);
    if !gold::align(&mut b, step, &gold_points()?) && let (Some((now, _)), Some(l)) = (gold::read_spot(&get(gold::HOST, gold::SPOT, None)?), b.last().copied()) {
        gold::align(&mut b, step, &[(l.t + step, now)]);
    }
    Ok(b)
}
/// What the price did while nobody looked: the noted spot prices, before them hours, at the end the price now.
fn gold_missed(from: i64, to: i64) -> Result<Vec<Bar>, Fault> {
    let p = gold_points()?;
    // orders aren't worked out from futures alone: asked again later
    if p.is_empty() { return Err(Fault::Other("the gold price service has no prices of the last days right now".into())); }
    let mut b = gold::point_bars(&p);
    let first = p.first().map_or(to, |p| p.0);
    if from < first { let mut old = gold_bars(HOUR)?; old.retain(|b| b.t + HOUR <= first); old.append(&mut b); b = old; }
    if let (Some((now, _)), Some((t, v))) = (gold::read_spot(&get(gold::HOST, gold::SPOT, None)?), p.last().copied()) && t < to {
        let (t, o) = if to - t > 15 * MIN { (to - MIN, now) } else { (t, v) };
        b.push(Bar { t, o, h: o.max(now), l: o.min(now), c: now, v: 0.0 });
    }
    Ok(b)
}

/// The last price of finished days. Coins end theirs at midnight UTC, and so do Alpaca's daily bars of them.
fn daily(sym: &str, class: Class, from: i64, until: i64, now: i64, key: Option<&Key>) -> Result<Vec<(Close, (f64, f64))>, Fault> {
    let day = |d: i64, b: &Bar| ((d, b.c), (b.h.max(b.c), b.l.min(b.c)));
    let mut out: Vec<(Close, (f64, f64))> = match class {
        Class::Metal => {
            let mut h: Vec<_> = gold_history()?.iter().map(|b| day(b.t.div_euclid(DAY), b)).filter(|c| c.0.0 <= until).collect();
            // the newest day can take a while to get into the history
            if h.last().is_none_or(|c| c.0.0 < until) && let Some(s) = gold::session(until) {
                let all = gold_points()?;
                let seen = all.iter().filter(|p| p.0 >= s.open && p.0 <= s.close);
                if let Some(p) = seen.clone().next_back().filter(|p| p.0 > s.close - 6 * HOUR) { h.push(((until, p.1), seen.fold((p.1, p.1), |a, x| (a.0.max(x.1), a.1.min(x.1))))); }
            }
            h
        }
        Class::Stock => bars(class, sym, "1Day", from, now - 16 * MIN, true, true, key)?.iter().map(|b| day(ny_day(b.t), b)).collect(),
        _ => {
            let b = bars(class, sym, "1Day", from.div_euclid(DAY) * DAY, (until + 1) * DAY - 1, false, false, key)?;
            // right after midnight the last minutes may still be missing
            let whole = now > (until + 1) * DAY + 3 * MIN;
            b.iter().map(|b| day(b.t.div_euclid(DAY), b)).filter(|c| c.0.0 < until || whole).collect()
        }
    };
    out.retain(|c| c.0.0 >= from.div_euclid(DAY) && c.0.0 <= until && c.0.1 > 0.0);
    // the last price of each day stays
    out.reverse();
    out.dedup_by_key(|c| c.0.0);
    out.reverse();
    Ok(out)
}

fn run(r: Req, key: Option<&Key>) -> Ev {
    match r {
        Req::Quotes { class: Class::Metal, .. } => Ev::Quotes(Class::Metal, gold_quote()),
        Req::Quotes { class, syms } => Ev::Quotes(class, get(alpaca::DATA, &alpaca::snapshots(class, &syms), for_class(class, key)).map(|v| alpaca::read_snapshots(class, &v))),
        Req::Bars { sym, class: Class::Metal, step, now, .. } => Ev::Bars { sym, step, from: now - gold::reach(step), to: now, bars: gold_bars(step) },
        Req::Bars { sym, class, step, from, to, now } => {
            // the last days in small steps: live from IEX. Else from all exchanges, free for prices older than 15 minutes
            let live = step <= 5 * MIN && from >= now - 12 * DAY;
            let end = if class == Class::Stock && !live { to.min(now - 16 * MIN) } else { to };
            let bars = bars(class, &sym, step_name(step), from, end, !live, true, key);
            Ev::Bars { sym, step, from, to, bars }
        }
        Req::Sparks { class: Class::Metal, syms, from, .. } => Ev::Sparks(gold_points().map(|p| { let b = gold::point_bars(&p).into_iter().filter(|b| b.t >= from).collect::<Vec<_>>(); syms.into_iter().map(|s| (s, b.clone())).collect() }).unwrap_or_default()),
        Req::Sparks { class, syms, from, now } => {
            let step = "15Min";
            let r = pages(alpaca::DATA, for_class(class, key), |t| alpaca::bars(class, &syms, step, from, now, false, true, t), |v| {
                let mut next = None;
                let part = syms.iter().map(|s| { let (b, t) = alpaca::read_bars(s, v); next = t; (s.clone(), b) }).collect();
                (part, next)
            }).unwrap_or_default();
            let mut out: Vec<(String, Vec<Bar>)> = Vec::new();
            for (s, b) in r { match out.iter_mut().find(|o| o.0 == s) { Some(o) => o.1.extend(b), None => out.push((s, b)) } }
            Ev::Sparks(out)
        }
        Req::Missed { sym, class: Class::Metal, from, to } => Ev::Missed { sym, to, bars: gold_missed(from, to) },
        Req::Missed { sym, class, from, to } => {
            // to the minute for the first day, then by the quarter of an hour
            let edge = ((from + DAY).div_euclid(15 * MIN) + 1) * 15 * MIN;
            let mut r = bars(class, &sym, "1Min", from, to.min(edge - 1), false, false, key);
            if to > edge && let Ok(v) = &mut r { match bars(class, &sym, "15Min", edge, to, false, false, key) { Ok(mut b) => v.append(&mut b), Err(e) => r = Err(e) } }
            Ev::Missed { sym, to, bars: r }
        }
        Req::Daily { sym, class, from, until, now } => { let r = daily(&sym, class, from, until, now, key); Ev::Daily(sym, r) }
        Req::Actions { syms, from, to } => {
            let base = alpaca::actions(&syms, from, to);
            let list = pages(alpaca::DATA, key, |t| match t { Some(t) => format!("{base}&page_token={}", alpaca::esc(t)), None => base.clone() }, |v| (alpaca::read_actions(v), alpaca::read_token(v)));
            Ev::Actions { to, list }
        }
        Req::Assets => Ev::Assets(get(alpaca::PAPER, alpaca::ASSETS, key).map(|v| alpaca::read_assets(&v))),
        Req::Calendar { from, to } => Ev::Calendar(get(alpaca::PAPER, &alpaca::calendar(from, to), key).and_then(|v| alpaca::read_calendar(&v, from, to).ok_or(Fault::Other("the calendar couldn't be read".into())))),
        Req::Try(k) => { let r = get(alpaca::DATA, &alpaca::snapshots(Class::Stock, &["AAPL".into()]), Some(&k)).map(|_| ()); Ev::Tried(k, r) }
    }
}
