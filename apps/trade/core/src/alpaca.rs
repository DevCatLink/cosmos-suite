//! Alpaca's market data (https://docs.alpaca.markets): addresses to ask and reading the answers. Only prices,
//! the list of shares and the calendar are read. There is deliberately nothing here that places an order.

use serde_json::Value;

use crate::account::{Action, ActionKind};
use crate::time::{Hours, Session, ny_time, parse_rfc3339, parse_ymd, rfc3339, ymd};
use crate::{Bar, Class, Quote};

pub const DATA: &str = "data.alpaca.markets";
/// Practice accounts live here; the list of shares and the calendar are the same as for real ones.
pub const PAPER: &str = "paper-api.alpaca.markets";

pub fn esc(s: &str) -> String { s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect() }
fn list(s: &[String]) -> String { s.iter().map(|s| esc(s)).collect::<Vec<_>>().join(",") }

pub fn snapshots(class: Class, syms: &[String]) -> String {
    match class { Class::Crypto => format!("/v1beta3/crypto/us/snapshots?symbols={}", list(syms)), _ => format!("/v2/stocks/snapshots?feed=iex&symbols={}", list(syms)) }
}
/// `all`: from all exchanges (free only for prices older than 15 minutes) instead of IEX alone.
pub fn bars(class: Class, syms: &[String], step: &str, from: i64, to: i64, all: bool, adjust: bool, page: Option<&str>) -> String {
    let mut p = match class { Class::Crypto => format!("/v1beta3/crypto/us/bars?symbols={}", list(syms)), _ => format!("/v2/stocks/bars?symbols={}&feed={}&adjustment={}", list(syms), if all { "sip" } else { "iex" }, if adjust { "split" } else { "raw" }) };
    p += &format!("&timeframe={step}&start={}&end={}&limit=10000&sort=asc", esc(&rfc3339(from)), esc(&rfc3339(to)));
    if let Some(t) = page { p += &format!("&page_token={}", esc(t)); }
    p
}
pub fn actions(syms: &[String], from: i64, to: i64) -> String {
    format!("/v1/corporate-actions?symbols={}&types=forward_split,reverse_split,cash_dividend&start={}&end={}&limit=1000", list(syms), ymd(from), ymd(to))
}
pub const ASSETS: &str = "/v2/assets?status=active&asset_class=us_equity";
pub fn calendar(from: i64, to: i64) -> String { format!("/v2/calendar?start={}&end={}", ymd(from), ymd(to)) }

fn num(v: &Value) -> f64 { v.as_f64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0.0) }
fn when(v: &Value) -> i64 { v.as_str().and_then(parse_rfc3339).unwrap_or(0) }

/// Prices by symbol. A symbol without any trade is left out.
pub fn read_snapshots(class: Class, v: &Value) -> Vec<(String, Quote)> {
    let map = if class == Class::Crypto { &v["snapshots"] } else { v };
    map.as_object().into_iter().flatten().filter_map(|(s, x)| {
        let (tr, q, d, p, m) = (&x["latestTrade"], &x["latestQuote"], &x["dailyBar"], &x["prevDailyBar"], &x["minuteBar"]);
        let mut out = Quote { last: num(&tr["p"]), at: when(&tr["t"]), bid: num(&q["bp"]), ask: num(&q["ap"]), prev_close: num(&p["c"]), day_start: when(&d["t"]) };
        // coins trade so rarely here that the middle of bid and ask is the better price
        if class == Class::Crypto && out.bid > 0.0 && out.ask >= out.bid && when(&q["t"]) > out.at { out.last = (out.bid + out.ask) / 2.0; out.at = when(&q["t"]); }
        if out.last <= 0.0 { out.last = num(&m["c"]); out.at = when(&m["t"]); }
        (out.last > 0.0).then(|| (s.clone(), out))
    }).collect()
}

fn token(v: &Value) -> Option<String> { v["next_page_token"].as_str().filter(|s| !s.is_empty()).map(str::to_string) }

pub fn read_bars(sym: &str, v: &Value) -> (Vec<Bar>, Option<String>) {
    let b = v["bars"][sym].as_array().into_iter().flatten().filter_map(|b| {
        let x = Bar { t: when(&b["t"]), o: num(&b["o"]), h: num(&b["h"]), l: num(&b["l"]), c: num(&b["c"]), v: num(&b["v"]) };
        (x.t > 0 && x.l > 0.0 && x.h >= x.l).then_some(x)
    }).collect();
    (b, token(v))
}

pub fn read_actions(v: &Value) -> Vec<Action> {
    let mut out = Vec::new();
    let c = &v["corporate_actions"];
    for (key, split) in [("forward_splits", true), ("reverse_splits", true), ("cash_dividends", false)] {
        for a in c[key].as_array().into_iter().flatten() {
            // reverse splits may name the old and the new share separately
            let sym = a["symbol"].as_str().or(a["old_symbol"].as_str()).unwrap_or("");
            let Some(day) = a["ex_date"].as_str().and_then(parse_ymd) else { continue };
            if sym.is_empty() { continue; }
            let what = if split { ActionKind::Split { new: num(&a["new_rate"]), old: num(&a["old_rate"]) } } else { ActionKind::Cash(num(&a["rate"])) };
            let id = a["id"].as_str().map(str::to_string).unwrap_or_else(|| format!("{key}-{sym}-{day}"));
            out.push(Action { id, sym: sym.into(), day, what });
        }
    }
    out
}
pub fn read_token(v: &Value) -> Option<String> { token(v) }

/// Symbol and name of every share that can be traded.
pub fn read_assets(v: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = v.as_array().into_iter().flatten().filter(|a| a["tradable"].as_bool() == Some(true)).filter_map(|a| Some((a["symbol"].as_str()?.to_string(), a["name"].as_str().unwrap_or("").trim().to_string()))).collect();
    out.sort();
    out
}

pub fn read_calendar(v: &Value, from: i64, to: i64) -> Option<Hours> {
    let hm = |s: &str| { let (h, m) = s.split_once(':')?; Some(h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60) };
    let sessions: Vec<Session> = v.as_array()?.iter().filter_map(|d| { let day = parse_ymd(d["date"].as_str()?)?; Some(Session { day, open: ny_time(day, hm(d["open"].as_str()?)?), close: ny_time(day, hm(d["close"].as_str()?)?) }) }).collect();
    (!sessions.is_empty()).then_some(Hours { from, to, sessions })
}

/// Coins that can be looked at without an account.
pub const COINS: [(&str, &str); 12] = [("BTC/USD", "Bitcoin"), ("ETH/USD", "Ethereum"), ("SOL/USD", "Solana"), ("XRP/USD", "XRP"), ("DOGE/USD", "Dogecoin"), ("LTC/USD", "Litecoin"), ("LINK/USD", "Chainlink"), ("AVAX/USD", "Avalanche"), ("DOT/USD", "Polkadot"), ("UNI/USD", "Uniswap"), ("AAVE/USD", "Aave"), ("BCH/USD", "Bitcoin Cash")];

/// Best matches for what was typed: the exact symbol, symbols that begin like it, names that begin like it, names that hold it.
pub fn search<'a>(all: impl Iterator<Item = (&'a str, &'a str, Class)>, q: &str, max: usize) -> Vec<(&'a str, &'a str, Class)> {
    let (up, low) = (q.trim().to_uppercase(), q.trim().to_lowercase());
    if up.is_empty() { return Vec::new(); }
    let mut hits: Vec<(u8, usize, (&str, &str, Class))> = all.filter_map(|a| {
        let n = a.1.to_lowercase();
        let rank = if a.0 == up || a.0.strip_suffix("/USD") == Some(&up) { 0 } else if n.starts_with(&low) { 1 } else if a.0.starts_with(&up) { 2 } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&low)) { 3 } else if low.len() >= 3 && n.contains(&low) { 4 } else { return None };
        Some((rank, a.0.len() * 100 + a.1.len(), a))
    }).collect();
    hits.sort_by(|a, b| (a.0, a.1, a.2.0).cmp(&(b.0, b.1, b.2.0)));
    hits.into_iter().take(max).map(|h| h.2).collect()
}



#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::time::days;
    #[test]
    fn answers() {
        let day = json!({"t":"2026-12-24T05:00:00Z","o":1.0,"h":2.0,"l":1.0,"c":272.1,"v":10});
        let s = json!({"AAPL":{"latestTrade":{"t":"2026-12-24T17:59:59.9Z","p":273.4,"s":100},"latestQuote":{"t":"2026-12-24T17:59:59Z","ap":273.5,"bp":273.3},"minuteBar":null,"dailyBar":day,"prevDailyBar":{"t":"2026-12-23T05:00:00Z","c":270.0}},"NONE":null,"NEW":{"latestTrade":null,"latestQuote":null}});
        let q = read_snapshots(Class::Stock, &s);
        assert_eq!(q.len(), 1);
        assert_eq!((q[0].0.as_str(), q[0].1.last, q[0].1.prev_close, q[0].1.buy_price()), ("AAPL", 273.4, 270.0, 273.5));
        let s = json!({"snapshots":{"BTC/USD":{"latestTrade":{"t":"2026-12-25T21:25:30Z","p":49472.24},"latestQuote":{"t":"2026-12-25T21:29:14Z","bp":49660.7,"ap":49671.3},"dailyBar":day,"prevDailyBar":day}}});
        assert!((read_snapshots(Class::Crypto, &s)[0].1.last - 49666.0).abs() < 1e-6);
        let b = json!({"bars":{"AAPL":[{"t":"2026-12-24T14:30:00Z","o":1.0,"h":2.0,"l":0.5,"c":1.5,"v":10,"n":1,"vw":1.2},{"t":"bad"}]},"next_page_token":"abc"});
        let (v, t) = read_bars("AAPL", &b);
        assert_eq!((v.len(), t.as_deref()), (1, Some("abc")));
        assert_eq!(read_bars("MSFT", &json!({"bars":{},"next_page_token":null})), (vec![], None));
        let a = json!({"corporate_actions":{"forward_splits":[{"id":"1","symbol":"AAA","new_rate":4,"old_rate":1,"ex_date":"2026-12-24"}],"cash_dividends":[{"symbol":"BBB","rate":0.25,"ex_date":"2026-12-28"}]},"next_page_token":null});
        let a = read_actions(&a);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].what, ActionKind::Split { new: 4.0, old: 1.0 });
        let c = read_calendar(&json!([{"date":"2026-12-24","open":"09:30","close":"13:00"}]), days(2026, 12, 20), days(2026, 12, 27)).unwrap();
        assert!(c.is_open(parse_rfc3339("2026-12-24T17:59:00Z").unwrap()) && !c.is_open(parse_rfc3339("2026-12-24T18:00:00Z").unwrap()));
        assert!(!c.is_open(parse_rfc3339("2026-12-25T16:00:00Z").unwrap()));
        assert_eq!(read_assets(&json!([{"symbol":"X","name":"X Corp","tradable":true},{"symbol":"Y","name":"Y","tradable":false}])).len(), 1);
    }
    #[test]
    fn addresses() {
        assert_eq!(snapshots(Class::Crypto, &["BTC/USD".into(), "ETH/USD".into()]), "/v1beta3/crypto/us/snapshots?symbols=BTC%2FUSD,ETH%2FUSD");
        assert!(bars(Class::Stock, &["BRK.B".into()], "5Min", 0, 60, false, true, Some("a=")).ends_with("symbols=BRK.B&feed=iex&adjustment=split&timeframe=5Min&start=1970-01-01T00%3A00%3A00Z&end=1970-01-01T00%3A01%3A00Z&limit=10000&sort=asc&page_token=a%3D"));
    }
    #[test]
    fn finds() {
        let all = [("AAPL", "Apple Inc.", Class::Stock), ("APLE", "Apple Hospitality REIT", Class::Stock), ("A", "Agilent", Class::Stock), ("SAP", "SAP SE", Class::Stock), ("ETH/USD", "Ethereum", Class::Crypto)];
        let f = |q: &str| search(all.iter().copied(), q, 3).iter().map(|h| h.0).collect::<Vec<_>>();
        assert_eq!(f("apple"), ["AAPL", "APLE"]);
        assert_eq!(f("eth"), ["ETH/USD"]);
        assert_eq!(f("a")[0], "A");
        assert_eq!(f("  "), [""; 0]);
    }
}
