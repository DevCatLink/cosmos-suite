//! The price charts of Cosmos Trade, our app for trading with play money. It answers one question per connection on a named
//! pipe: a line of JSON there, a line back. Its orders are all with play money: it has no way to send a real one.
//! The model is bad at reading long rows of numbers, so what matters in them (highest, lowest, biggest moves) is worked out here.
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

use super::run::Waiter;
use crate::trade::{self, LOADING, PIPE};

const PERIODS: [(&str, &str, &[&str]); 5] = [
    ("1D", "one day", &["day", "today", "24h", "tag", "heute"]), ("1W", "one week", &["week", "7d", "woche"]), ("1M", "one month", &["month", "30d", "monat"]),
    ("1Y", "one year", &["year", "12m", "jahr"]), ("5Y", "five years", &["years", "jahre"]),
];
/// An order as Cosmos Trade wants it: side "buy" or "sell", amount "500 dollars", "2" or "all", kind "now", "limit 4300" or "stop 4200".
pub fn order(market: &str, side: &str, amount: &str, kind: &str) -> Result<Value, String> {
    let side = match side.trim().to_lowercase().as_str() { "buy" | "kaufen" => "buy", "sell" | "verkaufen" => "sell", _ => return Err("The side must be buy or sell.".into()) };
    let mut r = json!({ "op": "order", "side": side });
    if !["", "shown", "current", "this"].contains(&market.trim().to_lowercase().as_str()) { r["market"] = market.trim().into(); }
    let a = amount.trim().to_lowercase();
    let has = |w: &[&str]| a.split(|c: char| !c.is_alphabetic()).any(|x| w.contains(&x));
    if a.contains('€') || has(&["euro", "euros", "eur"]) { return Err("Cosmos Trade counts in US dollars. Give the amount in dollars.".into()); }
    if has(&["all", "everything", "alles", "alle"]) { r["all"] = true.into(); } else {
        let dollars = a.contains('$') || has(&["dollar", "dollars", "usd"]);
        let n = amount_of(&a, dollars).filter(|n| *n > 0.0).ok_or("The amount must be a number of shares, coins or ounces, an amount such as 500 dollars, or all.")?;
        r[if dollars { "dollars" } else { "shares" }] = n.into();
    }
    let k = kind.trim().to_lowercase();
    let of = ["limit", "stop"].into_iter().find(|w| k.contains(w));
    if let Some(of) = of {
        r["type"] = of.into();
        r["price"] = amount_of(&k, true).filter(|n| *n > 0.0).ok_or(format!("Give the price too, for example {of} 4300."))?.into();
    } else if !["", "now", "market", "jetzt", "sofort"].contains(&k.as_str()) { return Err("The kind must be now, or limit or stop with a price, for example limit 4300.".into()); }
    Ok(r)
}
/// The one number in a text: "$1,500.50", "0,5 btc". With `money` a point before three digits separates thousands.
fn amount_of(s: &str, money: bool) -> Option<f64> {
    let mut found = s.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).map(|w| w.trim_matches(['.', ','])).filter(|w| !w.is_empty());
    let (n, None) = (found.next()?, found.next()) else { return None };
    let thousands = |by: char| n.contains(by) && n.split(by).enumerate().all(|(i, p)| if i == 0 { (1..4).contains(&p.len()) && p != "0" } else { p.len() == 3 });
    let n = if n.contains(',') && n.contains('.') { let last = n.rfind([',', '.'])?; format!("{}.{}", n[..last].replace([',', '.'], ""), &n[last + 1..]) }
        else if thousands(',') || money && thousands('.') { n.replace([',', '.'], "") } else { n.replace(',', ".") };
    n.parse().ok()
}
/// An order in words, for the step in the chat.
pub fn order_words(r: &Value) -> String {
    let what = r["market"].as_str().map_or("the open market".into(), |m| m.chars().take(40).collect::<String>());
    let amount = if r["all"] == true { "all".into() } else if let Some(d) = r["dollars"].as_f64() { format!("{} dollars", price(d)) } else { price(r["shares"].as_f64().unwrap_or(0.0)) };
    let kind = match r["type"].as_str() { Some(t) => format!(", {t} {}", price(r["price"].as_f64().unwrap_or(0.0))), None => String::new() };
    format!("{} {amount} of {what}{kind}, with play money", if r["side"] == "buy" { "Buy" } else { "Sell" })
}

/// What the model asked for, as Cosmos Trade wants it. An error is meant for the model.
pub fn request(show: bool, market: &str, period: &str, part: &str) -> Result<Value, String> { request_on(today(), show, market, period, part) }
fn request_on(today: i64, show: bool, market: &str, period: &str, part: &str) -> Result<Value, String> {
    // the model says "shown" for what the user has in front
    let given = |s: &str| { let s = s.trim(); (!s.is_empty() && !["shown", "same", "current", "this", "none"].contains(&s.to_lowercase().as_str())).then(|| s.to_string()) };
    let mut r = json!({ "op": if show { "show" } else { "read" } });
    if let Some(m) = given(market) { r["market"] = m.into(); }
    if let Some(p) = given(period) { r["period"] = span(&p).ok_or("The period must be 1D, 1W, 1M, 1Y or 5Y.")?.into(); }
    if !show { return Ok(r); }
    let Some(part) = given(part) else { return Ok(r) };
    let dates: Vec<String> = part.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|w| dated(w, today)).collect();
    match (part.to_lowercase().as_str(), dates.as_slice()) {
        // "all" is everything there is: not what is meant next to a period, or with another chart
        ("all" | "full" | "whole", _) => if r["period"].is_null() && r["market"].is_null() { r["zoom"] = "all".into(); },
        // from what is on the screen, not from the whole period again
        (z @ ("in" | "out"), _) => { r["zoom"] = z.into(); if let Some(o) = r.as_object_mut() { o.remove("period"); } }
        (_, [from]) => { r["from"] = from.as_str().into(); r["to"] = from.as_str().into(); }
        (_, [from, to]) if from <= to => { r["from"] = from.as_str().into(); r["to"] = to.as_str().into(); }
        _ => return Err("The part must be all, in, out, or two dates such as 12-01 to 12-10.".into()),
    }
    Ok(r)
}
fn span(s: &str) -> Option<&'static str> {
    let s = s.to_lowercase();
    PERIODS.iter().find(|p| p.0.eq_ignore_ascii_case(&s)).or_else(|| if s.contains('5') || s.contains("five") { PERIODS.last() } else {
        PERIODS.iter().find(|p| p.2.iter().any(|w| s.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w)))
    }).map(|p| p.0)
}
/// The model doesn't know which year it is, so it leaves it out: "12-01" is the last 1 December there was.
fn dated(s: &str, today: i64) -> Option<String> {
    let this = date(today).0;
    let full = if s.split('-').count() == 3 { s.to_string() } else { [this, this - 1].iter().map(|y| format!("{y}-{s}")).find(|d| day(d).is_some_and(|d| d <= today))? };
    let (y, m, d) = date(day(&full)?);
    Some(format!("{y}-{m:02}-{d:02}"))
}
fn today() -> i64 { let t = unsafe { GetLocalTime() }; day(&format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay)).unwrap_or(0) }
/// "2026-12-01" as days since 1970.
fn day(s: &str) -> Option<i64> {
    let mut p = s.split('-').map(|x| x.parse::<i64>().ok());
    let (Some(Some(y)), Some(Some(m)), Some(Some(d)), None) = (p.next(), p.next(), p.next(), p.next()) else { return None };
    if !(1970..2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    Some(y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468)
}

/// The account, and the race if there is one.
pub fn whole_account(wait: &Waiter) -> Result<String, String> {
    let s = ask(&json!({ "op": "account" }), wait)?;
    let r = trade::call(PIPE, &json!({ "op": "account", "account": "race-ai" }), &wait.0).ok().flatten();
    Ok(s + &r.map_or(String::new(), |r| race(&r)))
}

/// Asks Cosmos Trade, and starts it if it isn't open. The answer is text for the model.
pub fn ask(r: &Value, wait: &Waiter) -> Result<String, String> {
    let v = match trade::call(PIPE, r, &wait.0)? {
        Some(v) => v,
        None => {
            trade::start("")?;
            let t = Instant::now();
            loop {
                if !wait.sleep(300) { return Err("Stopped.".into()); }
                if let Some(v) = trade::call(PIPE, r, &wait.0)? { break v; }
                if t.elapsed() > Duration::from_secs(10) { return Err(LOADING.into()); }
            }
        }
    };
    let a = answer(r, &v, offset());
    // it waits for its prices itself, but not for long
    if a.as_ref().is_err_and(|e| e.contains("still loading")) && ["read", "show"].iter().any(|o| r["op"] == *o) && wait.sleep(1500) && let Some(v) = trade::call(PIPE, r, &wait.0)? { return answer(r, &v, offset()); }
    a
}
/// Seconds between the clock here and the world's.
fn offset() -> i64 {
    let (l, u) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let s = |t: windows::Win32::Foundation::SYSTEMTIME| day(&format!("{}-{}-{}", t.wYear, t.wMonth, t.wDay)).unwrap_or(0) * 86400 + t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64;
    ((s(l) - s(u)) as f64 / 900.0).round() as i64 * 900
}
fn date(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let n = z.rem_euclid(146_097);
    let y = (n - n / 1460 + n / 36_524 - n / 146_096) / 365;
    let d = n - (365 * y + y / 4 - y / 100);
    let m = (5 * d + 2) / 153;
    (y + era * 400 + i64::from(m >= 10), if m < 10 { m + 3 } else { m - 9 } as usize, d - (153 * m + 2) / 5 + 1)
}
#[derive(Clone, Copy)]
enum Fine { Minute, Day, Year }
fn when(t: i64, offset: i64, fine: Fine) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let l = t + offset;
    let (y, m, d) = date(l.div_euclid(86400));
    let s = l.rem_euclid(86400);
    match fine {
        Fine::Minute => format!("{d} {} {:02}:{:02}", MONTHS[m - 1], s / 3600, s / 60 % 60),
        Fine::Day => format!("{d} {}", MONTHS[m - 1]),
        Fine::Year => format!("{d} {} {y}", MONTHS[m - 1]),
    }
}
fn price(p: f64) -> String {
    if p.abs() >= 10.0 { return format!("{p:.2}"); }
    let s = format!("{p:.*}", if p.abs() >= 1.0 { 4 } else { 6 });
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
fn percent(p: f64) -> String { format!("{}{:.1} %", if p > 0.0 { "+" } else { "" }, if p.abs() < 0.05 { 0.0 } else { p }) }

/// A number, also when it was written as text.
fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|x| x.is_finite()) }
fn words(v: &Value, max: usize) -> String { v.as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect() }

fn answer(r: &Value, v: &Value, offset: i64) -> Result<String, String> {
    if v["ok"] != true {
        let e = words(&v["error"], 300);
        let near: Vec<String> = v["similar"].as_array().into_iter().flatten().map(|x| words(x, 40)).filter(|x| !x.is_empty()).take(8).collect();
        return Err(format!("{}{}", if e.is_empty() { "Cosmos Trade couldn't do this." } else { &e }, if near.is_empty() { String::new() } else { format!(" Similar: {}.", near.join(", ")) }));
    }
    if r["op"] == "account" { return Ok(account(v)); }
    if r["op"] == "order" || r["op"] == "cancel" {
        let mut s = match words(&v["text"], 200) { t if t.is_empty() => "Done.".to_string(), t => format!("{}.", t.trim_end_matches('.')) };
        if v["state"] == "waiting" { s.push_str(&format!(" The order waits{}. It is not carried out yet.", v["id"].as_i64().map_or(String::new(), |i| format!(" as number {i}")))); }
        if let Some(c) = num(&v["cash_left"]) { s.push_str(&format!(" Money left: {} USD.", price(c))); }
        let note = words(&v["note"], 200);
        if !note.is_empty() { s.push_str(&format!(" {}.", note.trim_end_matches('.'))); }
        if !note.to_lowercase().contains("play money") { s.push_str(" All of this is play money."); }
        return Ok(s);
    }
    let (name, symbol) = (words(&v["name"], 60), words(&v["symbol"], 20));
    let coin = words(&v["currency"], 10);
    let mut s = String::new();
    if r["op"] == "show" { s.push_str("Cosmos Trade now shows this chart to the user. "); }
    s.push_str(&format!("{}: ", if name.is_empty() || name == symbol { symbol } else { format!("{name} ({symbol})") }));
    if v["account"] == "practice" { s.push_str("a made-up company with made-up prices, "); }
    if let Some(p) = num(&v["price"]) {
        s.push_str(&format!("now {} {}", price(p), if coin.is_empty() { "USD" } else { &coin }));
        if let Some(t) = v["price_at"].as_i64() { s.push_str(&format!(" ({})", when(t, offset, Fine::Minute))); }
        s.push_str(if v["market_open"] == false { ". The market is closed.\n" } else { ".\n" });
    }
    let bars: Vec<(i64, [f64; 4])> = v["bars"].as_array().into_iter().flatten().filter_map(|b| Some((num(&b[0])? as i64, [num(&b[1])?, num(&b[2])?, num(&b[3])?, num(&b[4])?]))).take(60).collect();
    let (from, to) = (v["from"].as_i64().or(bars.first().map(|b| b.0)), v["to"].as_i64().or(bars.last().map(|b| b.0)));
    if let (Some(from), Some(to)) = (from, to) {
        let step = if let Some(s) = v["bar_seconds"].as_i64() { s } else if bars.len() > 1 { (bars[bars.len() - 1].0 - bars[0].0) / (bars.len() as i64 - 1) } else { to - from };
        let fine = if step < 5 * 86400 && step % 86400 != 0 { Fine::Minute } else if to - from > 300 * 86400 { Fine::Year } else { Fine::Day };
        let at = |t: i64| when(t, offset, fine);
        let period = PERIODS.iter().find(|p| v["period"] == p.0).map_or("The part shown", |p| p.1);
        s.push_str(&format!("{}{}, {} to {}:", period[..1].to_uppercase(), &period[1..], at(from), at(to)));
        if let Some(o) = num(&v["open"]) { s.push_str(&format!(" began at {},", price(o))); }
        if let Some(c) = num(&v["change_pct"]) { s.push_str(&format!(" change {},", percent(c))); }
        for (word, value, time) in [("highest", "high", "high_at"), ("lowest", "low", "low_at")] {
            if let Some(p) = num(&v[value]) { s.push_str(&format!(" {word} {}{},", price(p), v[time].as_i64().map_or(String::new(), |t| format!(" on {}", at(t))))); }
        }
        s.truncate(s.trim_end_matches([',', ':']).len());
        s.push_str(".\n");
        // from one point to the next
        let moves: Vec<(i64, f64)> = bars.windows(2).filter(|w| w[0].1[3] > 0.0).map(|w| (w[1].0, (w[1].1[3] / w[0].1[3] - 1.0) * 100.0)).collect();
        let by = |a: &&(i64, f64), b: &&(i64, f64)| a.1.total_cmp(&b.1);
        if let (Some(up), Some(down)) = (moves.iter().max_by(by), moves.iter().min_by(by)) && moves.len() > 2 {
            let mut m = vec![];
            if up.1 > 0.05 { m.push(format!("biggest rise {} on {}", percent(up.1), at(up.0))); }
            if down.1 < -0.05 { m.push(format!("biggest fall {} on {}", percent(down.1), at(down.0))); }
            if !m.is_empty() { s.push_str(&format!("From one point to the next: {}.\n", m.join(", "))); }
        }
        if !bars.is_empty() { s.push_str(&format!("Points: {}.\n", bars.iter().map(|b| format!("{} {}", at(b.0), price(b.1[3]))).collect::<Vec<_>>().join("; "))); }
    }
    s.push_str(&figures(&v["daily"]));
    let note = words(&v["note"], 200);
    if !note.is_empty() { s.push_str(&format!("{}.\n", note.trim_end_matches('.'))); }
    s.push_str(PAST);
    Ok(s)
}
const PAST: &str = "These are prices of the past: nobody can foretell the next ones. Trading here is a game with play money; never advise on real money. If the user asks whether to buy or sell, name the figures (average, RSI, MACD, highest and lowest) that speak for and against it and say that nobody knows. Candle patterns and day-trading signals are no reliable reason to buy: in a test of 15 such strategies none earned its costs.";

/// What traders work out from the finished days. Cosmos Trade has done the arithmetic.
fn figures(d: &Value) -> String {
    let mut l = vec![];
    if let Some(n) = num(&d["sma20"]) { l.push(format!("20-day average {}", price(n))); }
    if let Some(n) = num(&d["rsi14"]) { l.push(format!("RSI {n:.0} ({})", if n >= 70.0 { "it rose fast lately" } else if n <= 30.0 { "it fell fast lately" } else { "in the middle, 0 to 100" })); }
    if let Some(n) = num(&d["macd"]) { l.push(format!("MACD {}{}", if n > 0.0 { "+" } else { "" }, price(n))); }
    if let Some(n) = num(&d["change_30d"]) { l.push(format!("change in 30 days {}", percent(n))); }
    if l.is_empty() { String::new() } else { format!("From the finished days: {}.\n", l.join(", ")) }
}

/// How the race stands. Empty: there is none, or Cosmos Trade doesn't know it yet.
fn race(v: &Value) -> String {
    if v["ok"] != true || v["on"] != true { return String::new(); }
    let l: Vec<String> = v["racers"].as_array().into_iter().flatten().filter_map(|r| Some(format!("{} {:.2} USD ({})", words(&r["name"], 30), num(&r["value"])?, percent(num(&r["change_pct"])?)))).collect();
    if l.is_empty() { String::new() } else { format!("\nA race with play money of its own runs beside it, each began with 10,000 USD: {}. Cosmos AI decides there once a day. If the user asks how the play money is doing, say in one sentence how the race stands too.", l.join(", ")) }
}

fn account(v: &Value) -> String {
    let coin = match words(&v["currency"], 10) { c if c.is_empty() => "USD".to_string(), c => c };
    let sum = |k: &str| num(&v[k]).map(|n| format!("{n:.2}"));
    let mut s = format!("The play-money account{}:", if v["account"] == "practice" { " for the made-up companies" } else { " for real prices" });
    for (word, key) in [("worth", "value"), ("money", "cash"), ("of it free", "free_cash"), ("gain since the start", "gain_since_start")] { if let Some(n) = sum(key) { s.push_str(&format!(" {word} {n} {coin},")); } }
    s.truncate(s.trim_end_matches([',', ':']).len());
    s.push_str(".\n");
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let held = list("positions");
    if held.is_empty() { s.push_str("It holds nothing.\n"); }
    for p in held.iter().take(30) {
        let n = |k: &str| num(&p[k]).map_or("?".into(), price);
        s.push_str(&format!("Holds {} {} ({}), paid {} each, now {}, worth {}, gain {}.\n", n("shares"), words(&p["name"], 60), words(&p["symbol"], 20), n("paid_each"), n("price"), n("worth"), n("gain")));
    }
    for o in list("open_orders").iter().take(20) { s.push_str(&format!("Waiting order number {}: {}.\n", o["id"].as_i64().unwrap_or(0), words(&o["text"], 160).trim_end_matches('.'))); }
    s.trim_end().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, most: u32, out: u32, inn: u32, time: u32, security: *const c_void) -> *mut c_void;
        fn ConnectNamedPipe(pipe: *mut c_void, o: *const c_void) -> i32;
        fn FlushFileBuffers(f: *mut c_void) -> i32;
    }
    /// Stands in for Cosmos Trade: answers each request with what `f` makes of it.
    fn stand_in(name: &str, times: usize, f: impl Fn(Value) -> Value + Send + 'static) {
        use std::os::windows::io::{AsRawHandle, FromRawHandle};
        let name = crate::util::wide(name);
        let next = move || unsafe { CreateNamedPipeW(name.as_ptr(), 3, 0, 255, 65536, 65536, 0, std::ptr::null()) } as isize;
        let mut pipe = next();
        std::thread::spawn(move || for _ in 0..times {
            unsafe { ConnectNamedPipe(pipe as _, std::ptr::null()); }
            let mut file = unsafe { std::fs::File::from_raw_handle(pipe as _) };
            pipe = next();
            let mut line = String::new();
            if BufReader::new(&file).read_line(&mut line).is_err() { continue; }
            println!("asked: {}", line.trim());
            let _ = file.write_all(format!("{}\n", f(serde_json::from_str(&line).unwrap_or(Value::Null))).as_bytes());
            unsafe { FlushFileBuffers(file.as_raw_handle() as _); }
        });
    }
    /// A month of made-up gold prices, or what was asked for.
    fn gold(r: Value) -> Value {
        if r["account"] == "race-ai" { return json!({ "ok": true, "account": "race", "on": true, "racers": [{ "name": "Cosmos AI", "value": 9905.4, "change_pct": -0.95, "trades": 3, "cost": 9.1 }, { "name": "Simple rule", "value": 10040.0, "change_pct": 0.4 }, { "name": "Just holding", "value": 10011.2, "change_pct": 0.11 }] }); }
        if r["op"] == "account" { return json!({ "ok": true, "account": "real", "currency": "USD", "value": 100120.5, "cash": 91112.5, "free_cash": 90000.0, "gain_since_start": 120.5,
            "positions": [{ "symbol": "XAU/USD", "name": "Gold", "shares": 2, "paid_each": 4383.75, "price": 4444.0, "worth": 8888.0, "gain": 120.5 }], "open_orders": [{ "id": 7, "text": "Buy 0.01 BTC/USD at 85,000 or lower" }] }); }
        if r["op"] == "cancel" { return if r["id"] == 7 { json!({ "ok": true, "id": 7, "text": "Cancelled: Buy 0.01 BTC/USD at 85,000 or lower" }) } else { json!({ "ok": false, "error": "There is no waiting order with this number." }) }; }
        let market = r["market"].as_str().unwrap_or("gold").to_lowercase();
        let (name, symbol, base) = if market.contains("btc") || market.contains("bitcoin") { ("Bitcoin", "BTC/USD", 91_000.0) } else if market.contains("gold") || market.contains("xau") { ("Gold", "XAU/USD", 4_400.0) } else {
            return json!({ "ok": false, "error": format!("There is no market called {market}."), "similar": ["Gold", "Bitcoin"] });
        };
        if r["op"] == "order" {
            if r["dollars"].as_f64().unwrap_or(0.0) > 90_000.0 { return json!({ "ok": false, "error": "That costs more than the free money, 90,000.00 USD." }); }
            let now = r["price"].is_null();
            let n = r["shares"].as_f64().unwrap_or_else(|| r["dollars"].as_f64().map_or(2.0, |d| d / base));
            return json!({ "ok": true, "id": 8, "state": if now { "filled" } else { "waiting" }, "symbol": symbol, "account": "real", "side": r["side"], "shares": n, "price": base, "cash_left": 90_612.5,
                "text": if now { format!("{} {n:.4} {symbol} at ${base}", if r["side"] == "buy" { "Bought" } else { "Sold" }) } else { format!("{} {n:.4} {symbol} at {} {}", r["side"].as_str().unwrap(), r["type"].as_str().unwrap(), r["price"]) } });
        }
        let period = r["period"].as_str().unwrap_or("1M");
        let (n, step) = match period { "1D" => (24, 3600), "1W" => (28, 21600), "1Y" => (36, 864000), "5Y" => (40, 3_942_000), _ => (30, 86400) };
        let end = 1_798_243_200; // 26 Dec 2026, 00:00 in London
        let bars: Vec<Value> = (0..n).map(|i| { let p = |i: i64| base * (1.0 + 0.002 * i as f64 - if i >= 20 { 0.05 } else { 0.0 }); json!([end - (n - 1 - i) * step, p(i), p(i) * 1.004, p(i) * 0.996, p(i + 1)]) }).collect();
        let of = |i: usize| move |b: &Value| b[i].as_f64().unwrap();
        let high = bars.iter().max_by(|a, b| of(2)(a).total_cmp(&of(2)(b))).unwrap().clone();
        let low = bars.iter().min_by(|a, b| of(3)(a).total_cmp(&of(3)(b))).unwrap().clone();
        let (open, close) = (of(1)(&bars[0]), of(4)(bars.last().unwrap()));
        json!({ "ok": true, "symbol": symbol, "name": name, "account": "real", "currency": "USD", "price": close, "price_at": end + 79_200, "market_open": true, "period": if r["zoom"].is_string() || r["from"].is_string() { "custom" } else { period },
            "from": bars[0][0], "to": end, "open": open, "high": high[2], "high_at": high[0], "low": low[3], "low_at": low[0], "change_pct": (close / open - 1.0) * 100.0, "bars": bars, "note": "Prices come from a test",
            "daily": { "sma20": base * 0.99, "rsi14": 38.4, "macd": -12.5, "change_30d": -2.1 } })
    }

    #[test]
    fn what_the_model_asks_for() {
        let request = |a, b, c, d| request_on(20_813, a, b, c, d); // 26 Dec 2026
        assert_eq!(request(true, "gold", "1M", "12-28 to 01-05").unwrap(), json!({ "op": "show", "market": "gold", "period": "1M", "from": "2025-12-28", "to": "2026-01-05" }));
        assert_eq!(request(true, "gold", "same", "12-1 to 12-7").unwrap(), json!({ "op": "show", "market": "gold", "from": "2026-12-01", "to": "2026-12-07" }));
        assert_eq!(request(false, "gold", "shown", "").unwrap(), json!({ "op": "read", "market": "gold" }));
        assert_eq!(request(false, "shown", "1 month", "").unwrap(), json!({ "op": "read", "period": "1M" }));
        assert_eq!(request(true, "BTC", "5 years", "all").unwrap(), json!({ "op": "show", "market": "BTC", "period": "5Y" }));
        assert_eq!(request(true, "gold", "1M", "in").unwrap(), json!({ "op": "show", "market": "gold", "zoom": "in" }));
        assert_eq!(request(true, "shown", "shown", "all").unwrap(), json!({ "op": "show", "zoom": "all" }));
        assert_eq!(request(true, "shown", "same", "2026-12-01 to 2026-12-10").unwrap(), json!({ "op": "show", "from": "2026-12-01", "to": "2026-12-10" }));
        assert_eq!(request(true, "shown", "same", "2026-12-05").unwrap(), json!({ "op": "show", "from": "2026-12-05", "to": "2026-12-05" }));
        assert!(request(true, "gold", "1M", "2026-12-10 to 2026-12-01").is_err() && request(true, "gold", "decade", "all").is_err() && request(true, "gold", "1D", "the peak").is_err());
    }
    #[test]
    fn orders() {
        let o = |m, s, a, k| order(m, s, a, k);
        assert_eq!(o("gold", "buy", "500 dollars", "now").unwrap(), json!({ "op": "order", "market": "gold", "side": "buy", "dollars": 500.0 }));
        assert_eq!(o("BTC", "Sell", "0,5 BTC", "limit 95,000").unwrap(), json!({ "op": "order", "market": "BTC", "side": "sell", "shares": 0.5, "type": "limit", "price": 95000.0 }));
        assert_eq!(o("shown", "sell", "all", "stop $4200.50").unwrap(), json!({ "op": "order", "side": "sell", "all": true, "type": "stop", "price": 4200.5 }));
        for (s, money, n) in [("$1,500.50", true, 1500.5), ("1.500,50 dollar", true, 1500.5), ("1.500 dollar", true, 1500.0), ("0.125", false, 0.125), ("1,000,000", false, 1e6), ("2", false, 2.0), ("0,125", false, 0.125)] { assert_eq!(amount_of(s, money), Some(n), "{s}"); }
        for (m, s, a, k) in [("gold", "hold", "1", "now"), ("gold", "buy", "some", "now"), ("gold", "buy", "0", "now"), ("gold", "buy", "-", "now"), ("gold", "buy", "500 euros", "now"), ("gold", "buy", "2 or 3", "now"), ("gold", "buy", "1", "limit"), ("gold", "buy", "1", "tomorrow")] { assert!(o(m, s, a, k).is_err(), "{a} {k}"); }
        assert_eq!(order_words(&o("gold", "buy", "500 dollars", "limit 4300").unwrap()), "Buy 500.00 dollars of gold, limit 4300.00, with play money");
        let r = json!({ "op": "order", "market": "gold", "side": "buy", "shares": 2, "type": "limit", "price": 4300 });
        assert_eq!(answer(&r, &gold(r.clone()), 0).unwrap(), "buy 2.0000 XAU/USD at limit 4300. The order waits as number 8. It is not carried out yet. Money left: 90612.50 USD. All of this is play money.");
        let r = json!({ "op": "account" });
        assert_eq!(answer(&r, &gold(r.clone()), 0).unwrap(), "The play-money account for real prices: worth 100120.50 USD, money 91112.50 USD, of it free 90000.00 USD, gain since the start 120.50 USD.\nHolds 2 Gold (XAU/USD), paid 4383.75 each, now 4444.00, worth 8888.00, gain 120.50.\nWaiting order number 7: Buy 0.01 BTC/USD at 85,000 or lower.");
    }
    #[test]
    fn dates() {
        assert_eq!((day("2026-12-26"), day("1970-01-01"), day("2024-02-29"), day("2026-13-01"), day("12")), (Some(20_813), Some(0), Some(19_782), None, None));
        for d in (0..60_000).step_by(17) { let (y, m, x) = date(d); assert_eq!(day(&format!("{y}-{m}-{x}")), Some(d)); }
        assert_eq!(when(1_798_322_400, 3600, Fine::Minute), "26 Dec 23:00");
    }
    #[test]
    fn a_chart_in_words() {
        let r = json!({ "op": "read" });
        let t = answer(&r, &gold(r.clone()), 3600).unwrap();
        println!("{t}");
        assert!(t.starts_with("Gold (XAU/USD): now 4444.00 USD (26 Dec 23:00).\nOne month, 27 Nov to 26 Dec: began at 4400.00, change +1.0 %, highest 4585.47 on 16 Dec, lowest 4338.58 on 17 Dec."), "{t}");
        assert!(t.contains("biggest rise +0.2 % on ") && t.contains("biggest fall -4.6 % on 16 Dec") && t.contains("Points: 27 Nov 4408.80; 28 Nov 4417.60;"), "{t}");
        // what a broken answer leaves out isn't made up
        assert_eq!(answer(&r, &json!({ "ok": true, "symbol": "X", "bars": [[1, 2], "a"] }), 0).unwrap(), format!("X: {PAST}"));
        assert_eq!(answer(&r, &json!({ "ok": false, "error": "Not there.", "similar": ["Gold"] }), 0).unwrap_err(), "Not there. Similar: Gold.");
    }
    #[test]
    fn figures_and_the_race() {
        assert_eq!(figures(&json!({ "sma20": 4350.5, "rsi14": 71.2, "macd": -3.25, "change_30d": 4.04 })), "From the finished days: 20-day average 4350.50, RSI 71 (it rose fast lately), MACD -3.25, change in 30 days +4.0 %.\n");
        assert_eq!((figures(&json!(null)), figures(&json!({ "sma20": null, "rsi14": "x" }))), (String::new(), String::new()));
        let v = json!({ "ok": true, "on": true, "racers": [{ "name": "Cosmos AI", "value": 9905.4, "change_pct": -0.946 }, { "name": "Simple rule" }] });
        assert!(race(&v).contains("Cosmos AI 9905.40 USD (-0.9 %). Cosmos AI decides"), "{}", race(&v));
        assert_eq!((race(&json!({ "ok": true, "on": false })), race(&json!({ "ok": false, "error": "No such account." }))), (String::new(), String::new()));
    }
    #[test]
    fn asks_through_the_pipe() {
        const NAME: &str = r"\\.\pipe\GalaxyStudio.TradeUnitTest";
        let wait = Waiter::default();
        assert!(trade::call(NAME, &json!({}), &wait.0).unwrap().is_none());
        stand_in(NAME, 2, |r| json!({ "ok": true, "got": r }));
        for i in 0..2 { assert_eq!(trade::call(NAME, &json!({ "op": "read", "n": i }), &wait.0).unwrap().unwrap()["got"]["n"], i); }
    }
    /// Stands in for Cosmos Trade while another test program runs the agent (live.rs).
    #[test]
    #[ignore = "runs until it is ended"]
    fn stand_in_for_trade() { stand_in(PIPE, 10_000, gold); std::thread::sleep(Duration::from_secs(3600)); }
}
