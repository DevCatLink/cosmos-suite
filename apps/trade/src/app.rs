//! Application state and what the user can do. There are two books that never mix: real prices (US shares and
//! coins from Alpaca, gold from xaus.com) and the made-up practice market. Both use play money; nothing here can reach a broker.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cosmos_trade_core::account::{Account, Done, Kind, Order, Side, State, Ticket};
use cosmos_trade_core::money::{Fx, shares, usd};
use cosmos_trade_core::time::{DAY, HOUR, Hours, MIN, ny_day};
use cosmos_trade_core::{Class, Quote, alpaca, gold, practice};
use serde::{Deserialize, Serialize};

use crate::charts::Chart;
use crate::feed::{Ev, Fault, Feed, Range, Req};
use crate::{key, log, notify, sys};

/// Window material, like Windows 11's own apps (suite-wide, in suite.json).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Backdrop { #[default] Solid, Mica, Acrylic }

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Solid, Backdrop::Mica, Backdrop::Acrylic];
    pub fn name(self) -> &'static str { match self { Backdrop::Solid => "Solid", Backdrop::Mica => "Mica", Backdrop::Acrylic => "Acrylic" } }
    pub fn panel_alpha(self) -> f32 { match self { Backdrop::Solid => 1.0, Backdrop::Mica => 0.62, Backdrop::Acrylic => 0.5 } }
}

fn suite_path() -> PathBuf { sys::suite_dir().join("suite.json") }

/// Suite-wide look: `%LOCALAPPDATA%\GalaxyStudio\suite.json` = {"backdrop", "palette"}.
pub fn load_look() -> (Backdrop, usize) {
    let v: serde_json::Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let backdrop = v.get("backdrop").cloned().and_then(|b| serde_json::from_value(b).ok()).unwrap_or_default();
    let palette = v.get("palette").and_then(|p| p.as_str()).and_then(|n| crate::ui::PALETTE_NAMES.iter().position(|x| *x == n)).unwrap_or(crate::ui::DEFAULT_PALETTE);
    (backdrop, palette)
}

pub fn save_look(b: Backdrop) {
    let mut v: serde_json::Value = std::fs::read(suite_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::json!({}));
    if !v.is_object() { v = serde_json::json!({}); }
    v["backdrop"] = serde_json::json!(b.name());
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = galaxy_window_state::write_atomic(&suite_path(), &b); }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default, Hash)]
pub enum Mode { #[default] Practice, Real }

/// How the list on the Markets page is sorted.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum Sort { #[default] Own, Best, Worst }

/// %LOCALAPPDATA%\GalaxyStudio\Trade\settings.json. The key is not in here (key.rs).
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Settings { pub welcomed: bool, pub mode: Mode, pub candles: bool, /** Average lines and RSI in the chart. */ pub averages: bool, pub rsi: bool, pub sort: Sort, pub watch: Option<Vec<(String, Class)>>, /// Gold was put on a list from before 0.2.0.
    pub gold: bool }
impl Settings {
    fn path() -> PathBuf { sys::data_dir().join("settings.json") }
    fn load() -> Self { std::fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn save(&self) { if let Ok(b) = serde_json::to_vec(self) { let _ = galaxy_window_state::write_atomic(&Self::path(), &b); } }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Page { Portfolio, Markets, Symbol(String, Class), Orders, Race, Settings }

pub struct Toast { pub text: String, pub at: Instant }
pub const TOAST: Duration = Duration::from_secs(5);

/// One account with the prices it lives on.
pub struct Book {
    pub acc: Account,
    pub quotes: HashMap<String, Quote>,
    /// When each price was last confirmed by its source.
    pub seen: HashMap<String, i64>,
    pub sparks: HashMap<String, Vec<f64>>,
    pub sparks_at: Option<Instant>,
    file: &'static str,
    dirty: bool,
}

impl Book {
    /// The saved account, or a new one. An unreadable file is never overwritten: the copy before it is tried,
    /// and otherwise it is moved aside. The message says so.
    fn load(file: &'static str) -> (Book, Option<String>) {
        let p = sys::data_dir().join(file);
        let read = |p: &PathBuf| -> Option<Account> { serde_json::from_slice(&std::fs::read(p).ok()?).ok() };
        let (bak, mut note) = (p.with_extension("bak"), None);
        let acc = if !p.exists() { None } else {
            read(&p).or_else(|| {
                let aside = p.with_extension(format!("damaged-{}", sys::now()));
                let _ = std::fs::rename(&p, &aside);
                log::write(&format!("{file} couldn't be read; kept as {}", aside.display()));
                let old = read(&bak);
                note = Some(if old.is_some() { "Your account file was damaged. The copy saved before it is open now.".to_string() } else { "Your account file was damaged, so this is a new account. The damaged file was kept.".to_string() });
                old
            })
        };
        let acc = acc.unwrap_or_else(|| Account::new(Fx::whole(100_000), Fx::ZERO, sys::now()));
        (Book { acc, quotes: HashMap::new(), seen: HashMap::new(), sparks: HashMap::new(), sparks_at: None, file, dirty: false }, note)
    }
    pub fn save(&mut self) {
        if !std::mem::take(&mut self.dirty) { return; }
        let p = sys::data_dir().join(self.file);
        let Ok(b) = serde_json::to_vec(&self.acc) else { return };
        // the copy is only replaced by a file that was complete
        if std::fs::metadata(&p).is_ok_and(|m| m.len() > 2) { let _ = std::fs::copy(&p, p.with_extension("bak")); }
        if let Err(e) = galaxy_window_state::write_atomic(&p, &b) { log::write(&format!("{}: couldn't be saved: {e}", self.file)); self.dirty = true; }
    }
    pub fn changed(&mut self) { self.dirty = true; }
    pub fn price(&mut self, sym: String, q: Quote, now: i64) { self.seen.insert(sym.clone(), now); self.quotes.insert(sym, q); }
    /// Whether a price was looked up in the last `secs` seconds. It can be old after the PC slept, or because nobody needed it.
    pub fn fresh(&self, sym: &str, now: i64, secs: i64) -> bool { self.seen.get(sym).is_some_and(|t| (0..=secs).contains(&(now - t))) }
}

/// What is typed into the order form.
pub struct Form { pub side: Side, /** 0 market, 1 limit, 2 stop */ pub kind: usize, pub amount: String, pub by_money: bool, pub price: String, pub day_only: bool }
impl Default for Form { fn default() -> Self { Form { side: Side::Buy, kind: 0, amount: String::new(), by_money: false, price: String::new(), day_only: false } } }

pub struct App {
    pub upd: galaxy_update::ui::Updater,
    pub s: Settings,
    pub backdrop: Backdrop,
    pub palette: usize,
    pub translucent_ok: bool,
    pub feed: Feed,
    pub has_key: bool,
    pub real: Book,
    pub practice: Book,
    pub hours: Hours,
    /// Symbol and name of every US share, for the search.
    pub shares: Vec<(String, String)>,
    shares_asked: bool,

    pub page: Page,
    pub history: Vec<Page>,
    pub query: String,
    pub focus_search: bool,
    pub form: Form,
    pub alerts: Vec<crate::alerts::Alert>,
    /// What is typed into the field for a new alert.
    pub alert_text: String,
    pub range: Range,
    pub charts: HashMap<(Mode, String, i64), Chart>,
    /// The stretch of time that was zoomed or moved to; None: the whole `range`.
    pub view: Option<crate::charts::Span>,
    /// Zoom by a button or key, done by the next frame.
    pub zoom: f64,
    pub remote: Vec<crate::remote::Job>,
    pub race: crate::race::Races,
    /// Problem with the prices of shares, of coins and of gold.
    pub trouble: [Option<Fault>; 3],
    asked: [Option<Instant>; 3],
    waiting: [bool; 3],
    /// When prices last came in.
    pub got: [Option<Instant>; 3],
    missed: HashSet<String>,
    missed_again: Option<Instant>,
    actions_asked: Option<Instant>,
    calendar_asked: Option<Instant>,
    pub key_id: String,
    pub key_secret: String,
    pub key_state: Option<Result<(), String>>,
    pub key_busy: bool,
    pub ask_reset: Option<(Fx, Fx)>,
    pub reset_text: (String, String),
    /// First start: play money to begin with.
    pub start_cash: i64,
    pub toast: Option<Toast>,
    pub active: bool,
    pub visible: bool,
    pub quit: bool,
    pub perf: Option<crate::perf::Perf>,
    pub metered: bool,
    tick: Option<Instant>,
}

/// Classes with real prices, each asked for on its own.
const CLASSES: [Class; 3] = [Class::Stock, Class::Crypto, Class::Metal];
pub fn slot(class: Class) -> usize { match class { Class::Crypto => 1, Class::Metal => 2, _ => 0 } }

pub const FIRST_WATCH: [&str; 8] = ["SPY", "AAPL", "MSFT", "NVDA", "GOOGL", "AMZN", "TSLA", "AMD"];
pub const FIRST_NAMES: [&str; 8] = ["S&P 500 (SPDR fund)", "Apple", "Microsoft", "NVIDIA", "Alphabet (Google)", "Amazon", "Tesla", "AMD"];

fn cache(name: &str) -> PathBuf { sys::data_dir().join(name) }
pub fn read_json<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> { serde_json::from_slice(&std::fs::read(cache(name)).ok()?).ok() }
pub fn write_json<T: Serialize>(name: &str, v: &T) { if let Ok(b) = serde_json::to_vec(v) { let _ = galaxy_window_state::write_atomic(&cache(name), &b); } }

impl App {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>, perf: Option<crate::perf::Perf>) -> App {
        let _ = std::fs::create_dir_all(sys::data_dir());
        let (mut s, k) = (Settings::load(), key::load());
        if !std::mem::replace(&mut s.gold, true) {
            if let Some(w) = &mut s.watch && !w.iter().any(|w| w.0 == gold::SYMBOL) { w.insert(0, (gold::SYMBOL.into(), Class::Metal)); }
            if s.welcomed { s.save(); }
        }
        let (backdrop, palette) = load_look();
        let ((real, n1), (practice, n2)) = (Book::load("account-real.json"), Book::load("account-practice.json"));
        let fresh = std::fs::metadata(cache("shares.json")).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(7 * 86400)));
        App {
            upd: galaxy_update::ui::Updater::new("Trade", env!("CARGO_PKG_VERSION")),
            s, backdrop, palette, translucent_ok: false, has_key: k.is_some(), feed: Feed::new(k, wake), real, practice,
            hours: read_json("calendar.json").unwrap_or_default(), shares: read_json("shares.json").unwrap_or_default(), shares_asked: fresh,
            page: Page::Portfolio, history: Vec::new(), query: String::new(), focus_search: false, form: Form::default(), alerts: crate::alerts::load(), alert_text: String::new(), range: Range::Day, charts: HashMap::new(), view: None, zoom: 1.0, remote: Vec::new(), race: crate::race::Races::load(),
            trouble: [None, None, None], asked: [None; 3], waiting: [false; 3], got: [None; 3], missed: HashSet::new(), missed_again: None, actions_asked: None, calendar_asked: None,
            key_id: String::new(), key_secret: String::new(), key_state: None, key_busy: false, ask_reset: None, reset_text: Default::default(), start_cash: 100_000,
            toast: n1.or(n2).map(|text| Toast { text, at: Instant::now() }), active: true, visible: true, quit: false, perf, metered: sys::metered(), tick: None,
        }
    }

    pub fn toast(&mut self, t: impl Into<String>) { self.toast = Some(Toast { text: t.into(), at: Instant::now() }); }
    pub fn book(&self) -> &Book { if self.s.mode == Mode::Real { &self.real } else { &self.practice } }
    pub fn book_mut(&mut self) -> &mut Book { if self.s.mode == Mode::Real { &mut self.real } else { &mut self.practice } }
    pub fn quote(&self, sym: &str) -> Option<Quote> { self.book().quotes.get(sym).copied() }

    pub fn name(&self, sym: &str) -> String {
        if self.s.mode == Mode::Practice { return practice::COMPANIES.iter().find(|c| c.0 == sym).map_or(sym, |c| c.1).to_string(); }
        self.real_name(sym)
    }
    pub fn real_name(&self, sym: &str) -> String {
        if sym == gold::SYMBOL { return "Gold".into(); }
        if let Some(c) = alpaca::COINS.iter().find(|c| c.0 == sym) { return c.1.into(); }
        if let Some(i) = FIRST_WATCH.iter().position(|s| *s == sym) { return FIRST_NAMES[i].into(); }
        self.shares.binary_search_by(|a| a.0.as_str().cmp(sym)).ok().map(|i| short_name(&self.shares[i].1)).unwrap_or_else(|| sym.into())
    }

    pub fn is_open(&self, class: Class) -> bool { class.is_open(sys::now(), &self.hours) }

    /// The list on the Markets page.
    pub fn watch(&self) -> Vec<(String, Class)> {
        if self.s.mode == Mode::Practice { return practice::COMPANIES.iter().map(|c| (c.0.to_string(), Class::Practice)).collect(); }
        let all = self.s.watch.clone().unwrap_or_else(|| std::iter::once((gold::SYMBOL.to_string(), Class::Metal)).chain(FIRST_WATCH.iter().map(|s| (s.to_string(), Class::Stock)).chain(alpaca::COINS[..4].iter().map(|c| (c.0.to_string(), Class::Crypto)))).collect());
        all.into_iter().filter(|w| self.has_key || w.1 != Class::Stock).collect()
    }
    pub fn set_watched(&mut self, sym: &str, class: Class, on: bool) {
        // while there is no key, the shares in the list aren't shown, but they stay in it
        let key = std::mem::replace(&mut self.has_key, true);
        let mut w = self.watch();
        self.has_key = key;
        w.retain(|x| x.0 != sym);
        if on { w.push((sym.into(), class)); }
        self.s.watch = Some(w);
        self.s.save();
        self.real.sparks_at = None;
        self.asked = [None; 3];
    }

    // ---------------------------------------------------------------- pages

    pub fn go(&mut self, p: Page) {
        if p == self.page { return; }
        if let Page::Symbol(..) = p { self.view = None; self.alert_text.clear(); self.form = Form { by_money: self.form.by_money, ..Form::default() }; }
        self.history.push(std::mem::replace(&mut self.page, p));
        if self.history.len() > 50 { self.history.remove(0); }
        self.asked = [None; 3];
    }
    pub fn go_back(&mut self) { if let Some(p) = self.history.pop() { self.page = p; self.view = None; self.alert_text.clear(); self.form = Form::default(); self.asked = [None; 3]; } }
    pub fn set_mode(&mut self, m: Mode) {
        if self.s.mode == m { return; }
        self.s.mode = m;
        self.s.save();
        self.history.clear();
        self.view = None;
        self.query.clear();
        if let Page::Symbol(..) = self.page { self.page = Page::Markets; }
        self.asked = [None; 3];
        self.pump();
    }

    // ---------------------------------------------------------------- orders

    /// The form as an order; Err says what is missing.
    pub fn ticket(&self, sym: &str, class: Class) -> Result<Ticket, String> {
        let f = &self.form;
        let price = if f.kind == 0 { None } else { Some(Fx::parse(&f.price).ok_or(if f.price.trim().is_empty() { "Enter a price." } else { "The price isn't a number we can read. Write it like 1234.50." })?) };
        let kind = match (f.kind, price) { (1, Some(p)) => Kind::Limit(p), (2, Some(p)) => Kind::Stop(p), _ => Kind::Market };
        if f.amount.trim().is_empty() { return Err("Enter how much.".into()); }
        let n = Fx::parse(&f.amount).ok_or("The amount isn't a number we can read. Write it like 1234.50.")?;
        let qty = if f.by_money {
            let q = self.quote(sym).ok_or("There is no price for it yet.")?;
            let p = Account::plan_price(kind, f.side, &q, self.is_open(class));
            // rounded down, so that it doesn't cost more than was typed
            let u = if class == Class::Crypto { 1 } else { 10_000 };
            let q = Fx(n.over(p).0 / u * u);
            if n.positive() && !q.positive() { return Err("That's too little for even a small part of one.".into()); }
            q
        } else { n };
        Ok(Ticket { sym: sym.into(), class, side: f.side, kind, qty, day_only: f.day_only })
    }

    pub fn submit(&mut self, t: Ticket) {
        match self.place_order(self.s.mode, t) {
            Err(e) => self.toast(e),
            Ok(_) => { self.form.amount.clear(); self.form.price.clear(); }
        }
    }
    /// Place an order and carry it out if it can be; says so in a toast. The answer is the order as it stands then.
    pub fn place_order(&mut self, mode: Mode, t: Ticket) -> Result<Order, String> {
        let (now, hours) = (sys::now(), self.hours.clone());
        // only with a price from right now, so that nobody trades at an old one
        let stale = t.class != Class::Practice && self.trouble[slot(t.class)].is_some() && t.class.is_open(now, &hours);
        // after the PC slept, the last price can be hours old and nothing has failed yet
        let old = t.class != Class::Practice && t.class.is_open(now, &hours) && !self.real.fresh(&t.sym, now, 120);
        if stale || old { self.ask_quotes(t.class); return Err("There are no fresh prices right now. Try again in a moment.".into()); }
        let b = if mode == Mode::Real { &mut self.real } else { &mut self.practice };
        let q = b.quotes.get(&t.sym).copied();
        let id = b.acc.place(&t, q.as_ref(), now, &hours)?;
        let done = q.map(|q| b.acc.on_quote(&t.sym, &q, now, &hours)).unwrap_or_default();
        b.changed();
        let o = b.acc.orders.iter().find(|o| o.id == id).cloned().ok_or("The order was lost.")?;
        // the account's value right after a trade belongs in its chart
        if let Some(v) = b.acc.value(&b.quotes) && b.acc.record(now, v, true) { b.changed(); }
        b.save();
        self.tell(done);
        if o.state == State::Open { self.toast(if o.kind == Kind::Market { format!("{}: carried out when the market opens", o.text()) } else { format!("Order placed: {}", o.text()) }); }
        self.asked = [None; 3];
        Ok(o)
    }
    pub fn cancel(&mut self, id: u64) { self.cancel_in(self.s.mode, id); }
    pub fn cancel_in(&mut self, mode: Mode, id: u64) {
        let b = if mode == Mode::Real { &mut self.real } else { &mut self.practice };
        if b.acc.cancel(id, sys::now()) { b.changed(); b.save(); self.toast("Order cancelled"); }
    }

    fn tell(&mut self, done: Vec<Done>) {
        let n = done.len();
        let Some(d) = done.into_iter().next_back() else { return };
        let more = if n > 1 { format!(" (and {} more)", n - 1) } else { String::new() };
        let text = format!("{}{more}", outcome(&d.order));
        // in front of the app the line at the bottom is enough
        if !(self.active && self.visible) { notify::show(if matches!(d.order.state, State::Filled { .. }) { "Order carried out" } else { "Order ended" }, &format!("{text}. Play money."), Some(&d.order.sym)); }
        self.toast(text);
    }

    pub fn reset(&mut self, cash: Fx, fee: Fx) {
        let now = sys::now();
        let b = self.book_mut();
        // the old account stays on the disk
        let p = sys::data_dir().join(b.file);
        if !b.acc.ledger.is_empty() { b.save(); let _ = std::fs::copy(&p, p.with_extension(format!("before-{now}"))); }
        b.acc = Account::new(cash, fee, now);
        b.changed();
        b.save();
        self.toast("New account opened");
    }

    pub fn save_table(&mut self) {
        let name = format!("Cosmos Trade {} {}.csv", if self.s.mode == Mode::Real { "real prices" } else { "practice" }, cosmos_trade_core::time::ymd(sys::now().div_euclid(DAY)));
        let Some(p) = sys::documents().map(|d| d.join(name)) else { return self.toast("The Documents folder wasn't found") };
        match std::fs::write(&p, self.book().acc.csv()) { Ok(()) => self.toast(format!("Saved as {}", p.display())), Err(e) => self.toast(format!("Couldn't be saved: {e}")) }
    }

    // ---------------------------------------------------------------- key

    pub fn try_key(&mut self) {
        match key::Key::new(&self.key_id, &self.key_secret) {
            None => self.key_state = Some(Err("That doesn't look like a key and its secret. Copy both again.".into())),
            Some(k) if !k.is_paper() => self.key_state = Some(Err("This key belongs to an account with real money. Switch to the paper account at Alpaca and make the key there; it begins with PK.".into())),
            Some(k) => { self.key_busy = true; self.key_state = None; self.feed.ask(Req::Try(k)); }
        }
    }
    pub fn forget_key(&mut self) {
        key::forget();
        self.feed.set_key(None);
        self.has_key = false;
        self.key_state = None;
        self.trouble[0] = None;
    }

    // ---------------------------------------------------------------- prices

    pub fn network_changed(&mut self) { self.metered = sys::metered(); self.asked = [None; 3]; self.real.sparks_at = None; }

    fn wanted(&self, class: Class) -> Vec<String> {
        let mut v: Vec<String> = self.real.acc.symbols().into_iter().filter(|s| s.1 == class).map(|s| s.0).collect();
        if self.s.mode == Mode::Real && self.visible {
            v.extend(self.watch().into_iter().filter(|w| w.1 == class).map(|w| w.0));
            if let Page::Symbol(s, c) = &self.page && *c == class { v.push(s.clone()); }
        }
        v.extend(self.alerts_waiting(Mode::Real).filter(|a| a.class == class).map(|a| a.sym.clone()));
        v.extend(self.remote.iter().filter_map(|j| j.symbol()).filter(|s| s.1 == class).map(|s| s.0.to_string()));
        if self.race_watched() { v.extend(cosmos_trade_core::race::MARKETS.iter().filter(|m| m.2 == class).map(|m| m.0.to_string())); }
        v.sort();
        v.dedup();
        v
    }

    /// Ask for prices at the next chance instead of when it's their turn.
    pub fn ask_quotes(&mut self, class: Class) { self.asked[slot(class)] = None; self.tick = None; }

    /// Time between two questions for prices.
    fn pace(&self, class: Class) -> Duration {
        let watching = self.active && self.visible && self.s.mode == Mode::Real;
        let open = self.is_open(class);
        // gold gets a new price only every 30 seconds
        if class == Class::Metal { return Duration::from_secs(match (watching, open) { (_, false) => 300, (true, _) => 15, _ => 30 }); }
        Duration::from_secs(match (watching, open) { _ if self.metered && open => 30, (true, true) => 5, (false, true) => 20, _ => 60 })
    }

    /// The same after a failure: longer, so that a source in trouble isn't pressed.
    fn rest(&self, class: Class) -> Duration { self.pace(class).max(Duration::from_secs(match self.trouble[slot(class)] { Some(Fault::Key | Fault::Plan) => 300, Some(_) => 15, None => 0 })) }

    /// Everything that happens by itself: answers from the internet, the practice market, orders, saving.
    pub fn pump(&mut self) {
        while let Some(e) = self.feed.next() { self.event(e); }
        self.remote_tick();
        let (now, t) = (sys::now(), Instant::now());
        if self.tick.is_some_and(|x| t < x) { return; }
        self.tick = Some(t + Duration::from_millis(900));
        if !self.s.welcomed { return; }
        self.practice_tick(now);
        self.real_tick(now, t);
        self.charts_tick(now);
        self.race_tick(now);
        for real in [false, true] {
            let b = if real { &mut self.real } else { &mut self.practice };
            // not before today's prices are there, and not while prices are old
            let fresh = b.acc.positions.iter().all(|(s, p)| b.fresh(s, now, if p.class == Class::Practice { 90 } else { 600 }));
            if fresh && let Some(v) = b.acc.value(&b.quotes) && !b.acc.ledger.is_empty() && b.acc.record(now, v, false) { b.changed(); }
            b.save();
        }
    }

    fn practice_tick(&mut self, now: i64) {
        let hours = Hours::default();
        if self.s.mode != Mode::Practice && !self.practice_waits() { return; }
        let b = &mut self.practice;
        let mut done = Vec::new();
        for c in practice::COMPANIES {
            let behind = b.acc.open_orders().filter(|o| o.sym == c.0 && Account::behind(o, now, &hours)).map(|o| o.checked).min();
            if let Some(from) = behind {
                // the market is arithmetic, so what happened meanwhile can be looked up
                let step = if now - from > 10 * DAY { HOUR } else { MIN };
                let to = now.div_euclid(MIN) * MIN;
                done.extend(b.acc.on_bars(c.0, &practice::bars(c.0, from + step - 1, to, step), to, now, &hours));
            }
            let Some(q) = practice::quote(c.0, now) else { continue };
            b.price(c.0.into(), q, now);
            done.extend(b.acc.on_quote(c.0, &q, now, &hours));
        }
        if b.sparks_at.is_none_or(|t| t.elapsed() > Duration::from_secs(300)) {
            b.sparks_at = Some(Instant::now());
            for c in practice::COMPANIES { b.sparks.insert(c.0.into(), practice::bars(c.0, now - DAY, now, 30 * MIN).iter().map(|b| b.c).collect()); }
        }
        if !done.is_empty() { b.changed(); self.tell(done); }
        for c in practice::COMPANIES { if let Some(q) = self.practice.quotes.get(c.0).copied() { self.check_alerts(Mode::Practice, c.0, &q, now); } }
    }
    /// Something in the practice market waits for a price.
    fn practice_waits(&self) -> bool { self.practice.acc.open_orders().next().is_some() || self.alerts_waiting(Mode::Practice).next().is_some() }
    fn real_waits(&self) -> bool { self.real.acc.open_orders().next().is_some() || self.alerts_waiting(Mode::Real).next().is_some() }

    fn real_tick(&mut self, now: i64, t: Instant) {
        let today = ny_day(now);
        let every = |at: &Option<Instant>, s: u64| at.is_none_or(|a| t.duration_since(a) > Duration::from_secs(s));
        let on = self.s.mode == Mode::Real || self.real_waits() || !self.remote.is_empty() || self.race_watched();
        if !on { return; }
        if self.has_key {
            if !(self.hours.covers(today) && self.hours.covers(today + 7)) && every(&self.calendar_asked, 300) { self.calendar_asked = Some(t); self.feed.ask(Req::Calendar { from: today - 10, to: today + 90 }); }
            if !self.shares_asked && !self.metered && self.s.mode == Mode::Real { self.shares_asked = true; self.feed.ask(Req::Assets); }
            // splits first: with prices from after a split and shares from before it, stop orders would go off
            let mut mine: Vec<String> = self.real.acc.symbols().into_iter().chain(self.alerts_waiting(Mode::Real).map(|a| (a.sym.clone(), a.class))).filter(|s| s.1 == Class::Stock).map(|s| s.0).collect();
            mine.sort();
            mine.dedup();
            if mine.is_empty() { self.real.acc.actions_day = today; }
            else if self.real.acc.actions_day != today && every(&self.actions_asked, 60) { self.actions_asked = Some(t); self.feed.ask(Req::Actions { syms: mine, from: (self.real.acc.actions_day - 10).max(ny_day(self.real.acc.started)), to: today }); }
        }
        for (i, class) in CLASSES.into_iter().enumerate() {
            if class == Class::Stock && !self.has_key { continue; }
            if self.waiting[i] || !every(&self.asked[i], self.rest(class).as_secs()) { continue; }
            let syms = self.wanted(class);
            if syms.is_empty() { continue; }
            self.asked[i] = Some(t);
            self.waiting[i] = true;
            self.feed.ask(Req::Quotes { class, syms });
        }
        if self.s.mode == Mode::Real && self.visible && self.page == Page::Markets && self.real.sparks_at.is_none_or(|a| t.duration_since(a) > Duration::from_secs(if self.metered { 1800 } else { 300 })) {
            self.real.sparks_at = Some(t);
            for class in CLASSES {
                let syms: Vec<String> = self.watch().into_iter().filter(|w| w.1 == class).map(|w| w.0).collect();
                if !syms.is_empty() { self.feed.ask(Req::Sparks { class, syms, from: self.day_from(class, now), now }); }
            }
        }
        // orders from before a pause
        if self.missed_again.is_some_and(|a| t < a) { return; }
        let mut behind: HashMap<String, (Class, i64)> = HashMap::new();
        for o in self.real.acc.open_orders().filter(|o| Account::behind(o, now, &self.hours)) {
            if o.class == Class::Stock && (!self.has_key || self.real.acc.actions_day != today) { continue; }
            behind.entry(o.sym.clone()).and_modify(|e| e.1 = e.1.min(o.checked)).or_insert((o.class, o.checked));
        }
        for (sym, (class, from)) in behind { if self.missed.insert(sym.clone()) { self.feed.ask(Req::Missed { sym, class, from, to: now.div_euclid(MIN) * MIN }); } }
    }

    /// Start of what "1D" shows: the running or last trading day, or the last 24 hours.
    pub fn day_from(&self, class: Class, now: i64) -> i64 {
        if class == Class::Metal { return gold::day_back(now); }
        if class != Class::Stock { return now - DAY; }
        let d = ny_day(now);
        (0..10).filter_map(|i| self.hours.session(d - i)).find(|s| s.open <= now).map_or(now - DAY, |s| s.open)
    }

    fn event(&mut self, e: Ev) {
        let now = sys::now();
        match e {
            Ev::Quotes(class, r) => {
                let i = slot(class);
                self.waiting[i] = false;
                match r {
                    Ok(list) => {
                        self.trouble[i] = None;
                        self.got[i] = Some(Instant::now());
                        let ready = class != Class::Stock || self.real.acc.actions_day == ny_day(now);
                        let mut done = Vec::new();
                        for (s, q) in list {
                            if ready { done.extend(self.real.acc.on_quote(&s, &q, now, &self.hours)); }
                            if ready { self.check_alerts(Mode::Real, &s, &q, now); }
                            self.real.price(s, q, now);
                        }
                        done.extend(self.real.acc.expire(now, &self.hours));
                        if !done.is_empty() { self.real.changed(); self.tell(done); }
                    }
                    Err(f) => { if self.trouble[i].as_ref() != Some(&f) { log::write(&format!("prices: {f:?}")); } self.trouble[i] = Some(f); }
                }
            }
            Ev::Bars { sym, step, from, to, bars } => self.got_bars(sym, step, from, to, bars),
            Ev::Sparks(list) => for (s, b) in list { let v: Vec<f64> = b.iter().filter(|b| s.contains('/') || self.hours.is_open(b.t)).map(|b| b.c).collect(); self.real.sparks.insert(s, v); },
            Ev::Missed { sym, to, bars } => {
                self.missed.remove(&sym);
                match bars {
                    Ok(b) => { let done = self.real.acc.on_bars(&sym, &b, to, now, &self.hours); self.real.changed(); self.asked = [None; 3]; self.tell(done); }
                    Err(f) => { log::write(&format!("bars since the last start: {f:?}")); self.missed_again = Some(Instant::now() + Duration::from_secs(30)); }
                }
            }
            Ev::Daily(sym, r) => self.got_daily(sym, r),
            Ev::Actions { to, list } => match list {
                Ok(l) => { self.split_alerts(&l, to); let said = self.real.acc.on_actions(&l, to); self.real.changed(); self.asked = [None; 3]; if let Some(s) = said.last() { self.toast(s.clone()); } }
                // not part of the plan: go on without, instead of never trading again
                Err(Fault::Plan) => { log::write("splits and dividends aren't available"); self.real.acc.actions_day = to; }
                Err(f) => log::write(&format!("splits: {f:?}")),
            },
            Ev::Assets(r) => match r { Ok(l) if !l.is_empty() => { write_json("shares.json", &l); self.shares = l; } Ok(_) => {} Err(f) => { log::write(&format!("list of shares: {f:?}")); if f == Fault::Busy { self.shares_asked = false; } } },
            Ev::Calendar(r) => match r { Ok(h) => { write_json("calendar.json", &h); self.hours = h; } Err(f) => log::write(&format!("calendar: {f:?}")) },
            Ev::Tried(k, r) => {
                self.key_busy = false;
                match r {
                    Ok(()) => {
                        let kept = key::save(&k);
                        self.feed.set_key(Some(k));
                        self.has_key = true;
                        self.key_id.clear();
                        self.key_secret.clear();
                        self.key_state = Some(if kept { Ok(()) } else { Err("The key works, but Windows couldn't store it. It has to be entered again next time.".into()) });
                        self.trouble[0] = None;
                        self.shares_asked = !self.shares.is_empty();
                        self.calendar_asked = None;
                        self.real.sparks_at = None;
                        self.asked = [None; 3];
                        self.set_mode(Mode::Real);
                    }
                    Err(f) => self.key_state = Some(Err(f.text())),
                }
            }
        }
    }

    /// When to look again although nothing happened. None: there is nothing to wait for.
    pub fn next_timer(&self) -> Option<Instant> {
        if !self.s.welcomed { return None; }
        let t = Instant::now();
        let s = if self.s.mode == Mode::Practice { if self.visible && self.active { 2 } else if self.visible { 10 } else { 60 } } else if self.practice_waits() { 20 } else { 0 };
        let mut at = (s > 0).then(|| t + Duration::from_secs(s));
        if !self.remote.is_empty() { at = Some(t + Duration::from_millis(100)); }
        if self.race.alone.is_some() { at = Some(at.map_or(t + Duration::from_secs(2), |a| a.min(t + Duration::from_secs(2)))); }
        if self.s.mode == Mode::Real || self.real_waits() || self.race_watched() {
            for (i, class) in CLASSES.into_iter().enumerate() {
                if self.waiting[i] || (class == Class::Stock && !self.has_key) || self.wanted(class).is_empty() { continue; }
                let n = self.asked[i].map_or(t, |a| a + self.rest(class)).max(t + Duration::from_secs(1));
                at = Some(at.map_or(n, |a| a.min(n)));
            }
        }
        at
    }

    pub fn close(&mut self) { self.practice.save(); self.real.save(); self.s.save(); }
}

/// "Apple Inc. Common Stock" -> "Apple Inc."
fn short_name(n: &str) -> String {
    let cut = [" Common Stock", " Class A", " Class B", " Class C", " Common Shares", " Ordinary Shares", " American Depositary", ", Inc. Com"].iter().filter_map(|c| n.find(c)).min().unwrap_or(n.len());
    let s = n[..cut].trim_end_matches([',', '-', ' ']);
    if s.is_empty() { n.into() } else { s.into() }
}

pub fn outcome(o: &Order) -> String {
    match &o.state {
        State::Filled { price, .. } => format!("{} {} {} at {}", if o.side == Side::Buy { "Bought" } else { "Sold" }, shares(o.qty), o.sym, usd(price.f64())),
        State::Expired => format!("Order ended with the trading day: {}", o.text()),
        State::Failed(why) => format!("{} wasn't carried out. {why}", o.text()),
        State::Cancelled => format!("Cancelled: {}", o.text()),
        State::Open => format!("Order placed: {}", o.text()),
    }
}
