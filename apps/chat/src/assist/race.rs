//! The play-money race of Cosmos Trade: the local AI against a simple rule and against just holding Bitcoin, Ether and
//! gold. Once a day, after the daily bar is finished, the large model gets the numbers and says how much of each third is
//! invested. The user starts and stops the race in Cosmos Trade, which also has the accounts and fills all three at the
//! same moment. This can only name targets for the race's own account, and all of it is play money.
//!
//! Nobody waits for this, so it stays out of the way: only with the charger, enough free memory and no other local AI
//! running, on the processor (never the NPU) and behind the user's own programs. While the race is off, nothing here runs.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::engine::{Engine, Msg, Place};
use super::model;
use crate::trade::{self, PIPE};

/// How often it looks whether a new day is finished and everything is ready.
const EVERY: Duration = Duration::from_secs(300);
const ROOM: u64 = 5 << 30;
/// Loading, reading and answering take one to three minutes on the laptop.
const LONGEST: Duration = Duration::from_secs(900);

/// Ends the thread's sleep.
static BELL: Mutex<Option<Sender<()>>> = Mutex::new(None);
/// Somebody needs the memory, or the race was switched off: give the present try up.
static STOP: AtomicBool = AtomicBool::new(false);

/// The same words as in the second trial on past prices, research/trading-race/guided.py. Without its guidelines the
/// model lost 22 % in 300 days, with them 2 %.
const RULES: &str = r#"You trade with play money. Three markets: Bitcoin, Ether, Gold. Each market has its own third of the money. You can only buy and hold, never bet on falling prices.
Once a day, after the daily bar is finished, you set for each market how much of its third is invested: 0, 50 or 100 percent. The rest is cash and earns nothing. Your order is filled at the next day's opening price. Every change costs 0.15 percent of the traded amount.
Goal: the most money at the end, without large losses. Decide only from the numbers given.

What to look for:
1. Trend first. Be invested only when the price is above its 20-day average. A price above the 50-day average too is a stronger trend. Below the 20-day average, stay in cash.
2. Momentum confirms. RSI above 50 and a positive or rising MACD support buying. Do not buy only because a price fell a lot or RSI is low: falling prices often keep falling.
3. Breakouts. A close near the 20-day high supports staying in; a close near the 20-day low means out.
4. Cut losses. If a position is more than 5 percent below its buying price, or closes below the 20-day average, sell all of it.
5. Let winners run. Do not sell only because of a gain or because RSI is above 70, while the price stays above the 20-day average.
6. Size by certainty and risk. 100 when trend and momentum agree, 50 when they are mixed or daily swings are unusually large, 0 when the trend is down.
7. Trade rarely. One day's move is mostly noise. Keep yesterday's setting unless one of these rules clearly calls for a change.
8. Cash is a position. Holding nothing in all three markets is fine.
Judge each market on its own.

Answer with one JSON object and nothing else: {"why":"one short sentence","Bitcoin":0|50|100,"Ether":0|50|100,"Gold":0|50|100}"#;
const NAMES: [(&str, &str); 3] = [("BTC/USD", "Bitcoin"), ("ETH/USD", "Ether"), ("XAU/USD", "Gold")];

/// At the start, and when the race was switched on or off.
pub fn check() {
    let mut bell = BELL.lock().unwrap_or_else(|e| e.into_inner());
    if last_round().is_none() { STOP.store(true, Relaxed); }
    if let Some(b) = &*bell && b.send(()).is_ok() { return; }
    if last_round().is_none() { return; }
    let (tx, rx) = channel();
    *bell = Some(tx);
    drop(bell);
    std::thread::spawn(move || run(rx));
}

/// The user wants the local AI or the writing helper now.
pub fn make_room() { STOP.store(true, Relaxed); }

fn run(rx: Receiver<()>) {
    // (day, how often the model failed on it)
    let mut failed = (String::new(), 0);
    let mut said = String::new();
    // a new start of Windows has enough to do at first
    let mut wait = Duration::from_secs(if cfg!(test) { 0 } else { 60 });
    loop {
        match rx.recv_timeout(wait) { Err(RecvTimeoutError::Disconnected) => return, Ok(()) => while rx.try_recv().is_ok() {}, _ => {} }
        wait = EVERY;
        let Some(last) = last_round() else {
            // under the lock, so that a switch-on at this moment either finds this thread gone or is seen here
            let mut bell = BELL.lock().unwrap_or_else(|e| e.into_inner());
            if last_round().is_none() { *bell = None; return; }
            continue;
        };
        let day = today();
        if last >= day { say(&mut said, ""); continue; }
        if failed.0 != day { failed = (day.clone(), 0); }
        if failed.1 >= 3 { say(&mut said, "The local AI doesn't start today"); continue; }
        STOP.store(false, Relaxed);
        if let Err(why) = ready() { say(&mut said, why); continue; }
        say(&mut said, "");
        match decide() {
            Err(Trouble::Model) => failed.1 += 1,
            Err(Trouble::Old) => say(&mut said, "The race needs Cosmos Trade 0.4.1 or newer"),
            _ => {}
        }
    }
}

/// Tells Cosmos Trade why nothing happens yet, if it is open.
fn say(said: &mut String, why: &str) {
    // again each time, because Cosmos Trade may have been opened since
    if said == why && why.is_empty() { return; }
    if let Ok(Some(_)) = trade::call(PIPE, &json!({ "op": "race", "waiting": why }), &AtomicBool::new(false)) { *said = why.into(); }
}

/// The last round that is done, if the race is on.
fn last_round() -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(crate::util::suite_dir().join("Trade").join("race-on.json")).ok()?).ok()?;
    (v["on"] == true).then(|| v["round"].as_str().unwrap_or("").to_string())
}
/// The day in world time, as 2026-12-27: with it the round begins, over the bar of the day before.
fn today() -> String { date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86400)) }
fn date(days: i64) -> String {
    let z = days + 719_468;
    let (era, n) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let y = (n - n / 1460 + n / 36_524 - n / 146_096) / 365;
    let d = n - (365 * y + y / 4 - y / 100);
    let m = (5 * d + 2) / 153;
    let (m, late) = if m < 10 { (m + 3, 0) } else { (m - 9, 1) };
    format!("{:04}-{m:02}-{:02}", y + era * 400 + late, d - (153 * ((m + 9) % 12) + 2) / 5 + 1)
}

/// The large model that is here. The uncensored one first: the trial with these rules ran with it.
fn large() -> Option<&'static model::Model> {
    #[cfg(test)]
    if std::env::var_os("COSMOS_RACE_LARGE").is_none() { return Some(&model::E4B); } // quicker
    [&model::B26_FREE, &model::B26].into_iter().find(|m| m.here())
}

fn ready() -> Result<(), &'static str> {
    if large().is_none() { return Err("The race needs the Large model of Cosmos AI, which isn't downloaded"); }
    let mut p = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.ACLineStatus == 0 { return Err("Waiting for the charger"); }
    if engine_runs() { return Err("Waiting until Cosmos AI has finished its other work"); }
    if full_screen() { return Err("Waiting until nothing fills the whole screen"); }
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() && m.ullAvailPhys < ROOM { return Err("Waiting for 5 GB of free memory"); }
    Ok(())
}
/// A game, a film or a presentation.
fn full_screen() -> bool {
    use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| [QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN].contains(&s))
}
/// One of our engines, for the chat, the writing helper or pictures.
fn engine_runs() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
    let (mut ids, mut used) = (vec![0u32; 4096], 0u32);
    if unsafe { EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut used) }.is_err() { return false; }
    ids[..used as usize / 4].iter().any(|id| unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *id) else { return false };
        let (mut name, mut n) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(name.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        ok && String::from_utf16_lossy(&name[..n as usize]).rsplit('\\').next().is_some_and(|f| f.starts_with("GalaxyAIEngine"))
    })
}

#[derive(Debug)]
enum Trouble { Later, Model,
    /// Cosmos Trade up to 0.4.0 doesn't send all the numbers.
    Old,
}

fn decide() -> Result<(), Trouble> {
    let ask = |r: &Value| trade::call(PIPE, r, &STOP);
    let t = Instant::now();
    let mut started = false;
    let v = loop {
        match ask(&json!({ "op": "race" })) {
            Ok(Some(v)) if v["state"] == "due" => break v,
            Ok(Some(v)) if v["state"] == "loading" => {}
            Ok(None) if !started => { started = true; trade::start("--race").map_err(|_| Trouble::Later)?; }
            Ok(None) => {}
            _ => return Err(Trouble::Later), // off, done, no internet, an older version
        }
        if t.elapsed() > Duration::from_secs(40) || !pause(1000) { return Err(Trouble::Later); }
    };
    let markets = markets(&v).ok_or(Trouble::Old)?;
    if !markets.iter().any(|m| m.due) { return Err(Trouble::Later); }
    let model = large().ok_or(Trouble::Later)?;
    let text = answer(model, &question(&markets))?;
    // what the model said goes only to Cosmos Trade, and only as one of three numbers for each market
    #[cfg(test)]
    println!("{text}");
    let said = read(&text);
    let (mut targets, mut reasons) = (json!({}), json!({}));
    let said = said.filter(|s| markets.iter().zip(s.0).all(|(m, t)| !m.due || t.is_some()));
    let why = said.as_ref().map_or("The answer couldn't be read, so nothing changes.", |s| s.1.as_str());
    for (i, m) in markets.iter().enumerate().filter(|(_, m)| m.due) {
        targets[NAMES[i].0] = said.as_ref().and_then(|s| s.0[i]).unwrap_or(m.target).into();
        reasons[NAMES[i].0] = why.into(); // Cosmos Trade up to 0.3.2 wants it for each market
    }
    let r = json!({ "op": "race", "round": v["round"], "targets": targets, "why": why, "reasons": reasons, "model": model.path().file_name().map(|f| f.to_string_lossy().into_owned()), "unreadable": said.is_none() });
    // without a fresh price it fills nobody; the decision is worth some more tries
    for _ in 0..6 {
        match ask(&r) { Ok(Some(a)) if a["ok"] == true => return Ok(()), Err(_) => break, _ => {} }
        if !pause(5000) { break; }
    }
    Err(Trouble::Later)
}
/// False: give up.
fn pause(ms: u64) -> bool { for _ in 0..ms / 50 { if STOP.load(Relaxed) { return false; } std::thread::sleep(Duration::from_millis(50)); } true }

struct Market { due: bool, target: i64, numbers: Option<Numbers> }
/// From the finished days. `entry`: what was paid, if anything is held.
struct Numbers { closes: Vec<f64>, sma20: f64, sma50: f64, rsi: f64, macd: f64, macd_before: f64, high: f64, low: f64, swing: f64, entry: Option<f64> }

/// In the order of NAMES. None: something is missing. Gold may have no numbers while it isn't traded.
fn markets(v: &Value) -> Option<Vec<Market>> {
    NAMES.iter().map(|(symbol, _)| {
        let m = v["markets"].as_array()?.iter().find(|m| m["symbol"] == *symbol)?;
        let target = m["target"].as_i64().filter(|t| [0, 50, 100].contains(t))?;
        let numbers = || {
            let closes: Vec<f64> = m["closes"].as_array()?.iter().filter_map(Value::as_f64).collect();
            let n = |k: &str| m[k].as_f64();
            let entry = n("entry").filter(|e| *e > 0.0);
            if closes.is_empty() || target > 0 && entry.is_none() { return None; }
            Some(Numbers { closes, sma20: n("sma20")?, sma50: n("sma50")?, rsi: n("rsi14")?, macd: n("macd")?, macd_before: n("macd_before")?, high: n("high20")?, low: n("low20")?, swing: n("swing14")?, entry })
        };
        let m = Market { due: m["due"] == true, target, numbers: numbers() };
        (!m.due || m.numbers.is_some()).then_some(m)
    }).collect()
}

fn question(markets: &[Market]) -> String {
    let f = |x: f64| if x >= 1000.0 { format!("{x:.0}") } else { format!("{x:.1}") };
    let yesterday = date(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86400) - 1);
    let mut s = format!("Finished day: {yesterday}");
    for (m, (_, name)) in markets.iter().zip(NAMES) {
        s += &format!("\n\n{name}: invested now {} percent", m.target);
        let Some(n) = &m.numbers else { s += "\nNo new prices today"; continue };
        let last = n.closes[n.closes.len() - 1];
        let from = |x: f64| 100.0 * (last / x - 1.0);
        if let Some(e) = n.entry.filter(|_| m.target > 0) { s += &format!(", bought at {}, now {:+.1}%", f(e), from(e)); }
        s += &format!("\nLast 10 closes, oldest first: {}\n20-day average {} (price {:+.1}% from it), 50-day average {} (price {:+.1}%)\nRSI14 {:.0}, MACD {:+.1} (yesterday {:+.1}), 20-day high {}, low {}, average daily swing {:.1}%",
            n.closes[n.closes.len().saturating_sub(10)..].iter().map(|x| f(*x)).collect::<Vec<_>>().join(" "), f(n.sma20), from(n.sma20), f(n.sma50), from(n.sma50), n.rsi, n.macd, n.macd_before, f(n.high), f(n.low), n.swing);
    }
    s
}

/// The targets in the order of NAMES, and why. None in place of a target: it wasn't named, or isn't one of the three.
fn read(answer: &str) -> Option<([Option<i64>; 3], String)> {
    let v: Value = serde_json::from_str(answer.get(answer.find('{')?..=answer.rfind('}')?)?).ok()?;
    let t = NAMES.map(|(_, name)| v[name].as_i64().filter(|x| [0, 50, 100].contains(x)));
    Some((t, v["why"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(240).collect()))
}

fn answer(model: &model::Model, question: &str) -> Result<String, Trouble> {
    let (tx, rx) = channel();
    let experts = model.experts();
    // the second file with the experts only where the chat has made it already: it is 12.9 GB
    let experts = if experts.is_file() { experts.to_string_lossy().into_owned() } else { String::new() };
    let mut e = Engine::start(Place::Processor, &model.path(), &["--ctx", "2048", "--small-kv", "1", "--from-disk", "1", "--experts", &experts], move |id, m| { let _ = tx.send((id, m)); })
        .map_err(|_| Trouble::Model)?;
    e.step_back();
    // how its makers ask the large model not to think first; the small one starts thinking at it
    let no_thoughts = if model.path() == model::E4B.path() { "" } else { "<|channel>thought\n<channel|>" };
    let parts = [json!([format!("<|turn>system\n{RULES}<turn|>\n<|turn>user\n"), true]), json!([question, false]), json!([format!("<turn|>\n<|turn>model\n{no_thoughts}"), true])];
    if !e.ask_parts(1, &parts, "<turn|>", 160, 0.0) { return Err(Trouble::Model); }
    let (t, mut text) = (Instant::now(), String::new());
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((1, Msg::Text(s))) => text += &s,
            Ok((1, Msg::Done { why, .. })) => return if why == "error" { Err(Trouble::Model) } else { Ok(text) },
            Ok((_, Msg::Fatal(_) | Msg::Gone)) | Err(RecvTimeoutError::Disconnected) => return Err(Trouble::Model),
            _ => {}
        }
        // the engine ends with `e`, which gives its memory back at once
        if STOP.load(Relaxed) { return Err(Trouble::Later); }
        if t.elapsed() > LONGEST { return Err(Trouble::Model); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(due: bool) -> Value {
        let closes: Vec<f64> = (0..20).map(|i| 3400.0 + 9.0 * i as f64).collect();
        let m = |symbol: &str, due: bool, by: f64| json!({ "symbol": symbol, "due": due, "bar": "2026-12-27", "closes": closes.iter().map(|c| c * by).collect::<Vec<_>>(), "sma20": 3485.5 * by, "rsi14": 71.4, "macd": 30.25 * by, "change_30d": 8.25,
            "sma50": 3390.0 * by, "macd_before": 28.5 * by, "high20": 3600.0 * by, "low20": 3380.0 * by, "swing14": 2.34, "entry": 3500.0 * by, "target": 50 });
        json!({ "ok": true, "state": "due", "round": "2026-12-28", "markets": [m("BTC/USD", due, 25.0), m("ETH/USD", due, 1.0), m("XAU/USD", false, 0.1)] })
    }

    #[test]
    fn days_have_dates() {
        for (n, d) in [(0, "1970-01-01"), (11016, "2000-02-29"), (11017, "2000-03-01"), (20814, "2026-12-27"), (20818, "2026-12-31"), (20819, "2027-01-01")] { assert_eq!(date(n), d); }
    }

    #[test]
    fn an_answer_is_three_known_numbers() {
        assert_eq!(read("```json\n{\"why\": \"Rising.\", \"Bitcoin\": 100, \"Ether\": 50, \"Gold\": 0}\n```<turn|>"), Some(([Some(100), Some(50), Some(0)], "Rising.".into())));
        for bad in ["", "I would buy.", "}{", "{no}"] { assert_eq!(read(bad), None, "{bad}"); }
        for bad in [r#"{"Ether":50,"Gold":0}"#, r#"{"Bitcoin":75,"Ether":50,"Gold":0}"#, r#"{"Bitcoin":"100","Ether":50,"Gold":0}"#, r#"{"Bitcoin":-50,"Ether":50,"Gold":0}"#] { assert_eq!(read(bad).unwrap().0, [None, Some(50), Some(0)], "{bad}"); }
    }

    #[test]
    fn the_question_is_the_one_of_the_trial() {
        let q = question(&markets(&numbers(true)).unwrap());
        assert!(q.starts_with("Finished day: 20") && q.contains("\n\nEther: invested now 50 percent, bought at 3500, now +2.0%\nLast 10 closes, oldest first: 3490 3499 "), "{q}");
        assert!(q.contains(" 3571\n20-day average 3486 (price +2.5% from it), 50-day average 3390 (price +5.3%)\nRSI14 71, MACD +30.2 (yesterday +28.5), 20-day high 3600, low 3380, average daily swing 2.3%\n\nGold: "), "{q}");
        assert!(q.contains("Gold: invested now 50 percent, bought at 350.0, now +2.0%\nLast 10 closes, oldest first: 349.0 "), "{q}");
        let mut v = numbers(true);
        v["markets"][1]["target"] = 0.into();
        v["markets"][1]["entry"] = Value::Null;
        v["markets"][2]["rsi14"] = Value::Null;
        let q = question(&markets(&v).unwrap());
        assert!(q.contains("Ether: invested now 0 percent\nLast 10") && q.ends_with("Gold: invested now 50 percent\nNo new prices today"), "{q}");
        // an older Cosmos Trade, or a price that is missing for what is held
        for k in ["sma50", "entry"] { let mut v = numbers(true); v["markets"][0][k] = Value::Null; assert!(markets(&v).is_none(), "{k}"); }
    }

    /// A whole day with a stand-in for Cosmos Trade and the model E4B: `race-on.json` in the data folder is replaced.
    #[test]
    #[ignore = "needs the model"]
    fn a_day() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE};
        let file = crate::util::suite_dir().join("Trade").join("race-on.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"on":true,"round":""}"#).unwrap();
        let (tx, rx) = channel::<Value>();
        let done = file.clone();
        std::thread::spawn(move || {
            let name = crate::util::wide(PIPE);
            let mut asked = 0;
            loop {
                let h = unsafe { CreateNamedPipeW(windows::core::PCWSTR(name.as_ptr()), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 65536, 65536, 0, None) };
                unsafe { let _ = ConnectNamedPipe(h, None); }
                let mut f = unsafe { std::fs::File::from_raw_handle(h.0) };
                let mut line = String::new();
                if BufReader::new(&f).read_line(&mut line).is_err() { continue; }
                let v: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                let a = if v["targets"].is_object() { std::fs::write(&done, r#"{"on":true,"round":"9999"}"#).unwrap(); json!({ "ok": true }) }
                    else if v["waiting"].is_string() { json!({ "ok": true }) }
                    else { asked += 1; if asked == 1 { json!({ "ok": true, "state": "loading" }) } else { numbers(true) } };
                let _ = tx.send(v);
                let _ = f.write_all(format!("{a}\n").as_bytes());
                let _ = f.flush();
                std::thread::sleep(Duration::from_millis(200));
            }
        });
        std::thread::sleep(Duration::from_millis(300));
        check();
        let t = Instant::now();
        while let Ok(v) = rx.recv_timeout(Duration::from_secs(600)) {
            println!("{:6.1} {v}", t.elapsed().as_secs_f32());
            if v["targets"].is_object() {
                assert!(v["targets"]["BTC/USD"].is_i64() && v["targets"]["ETH/USD"].is_i64() && v["targets"]["XAU/USD"].is_null() && v["round"] == "2026-12-28");
                assert_eq!(v["unreadable"], false);
                std::fs::write(&file, r#"{"on":false,"round":"9999"}"#).unwrap();
                check();
                std::thread::sleep(Duration::from_secs(1));
                assert!(BELL.lock().unwrap().is_none() && !engine_runs());
                std::fs::remove_file(&file).unwrap();
                return;
            }
        }
        panic!("no decision");
    }

    /// The same with the real Cosmos Trade (its build for tests, with a race that is on) and `race-on.json` from it.
    #[test]
    #[ignore = "needs the model and Cosmos Trade"]
    fn with_cosmos_trade() {
        let give_way = std::env::var_os("COSMOS_RACE_STOP").is_some();
        let before = last_round().expect("no race");
        check();
        let t = Instant::now();
        while last_round().as_ref() == Some(&before) {
            assert!(t.elapsed() < Duration::from_secs(400));
            std::thread::sleep(Duration::from_millis(200));
            if give_way && engine_runs() {
                std::thread::sleep(Duration::from_secs(5));
                make_room();
                std::thread::sleep(Duration::from_secs(1));
                assert!(!engine_runs() && last_round().as_ref() == Some(&before));
                return println!("gave way");
            }
        }
        println!("{:.1} s, round {:?}", t.elapsed().as_secs_f32(), last_round());
    }
}
