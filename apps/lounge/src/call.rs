//! A Discord call in Cosmos Taskbar's Now Bar: where it is, how long it has been going on, and Discord's own
//! mute, deafen, camera, screen share and disconnect.
//!
//! This is the one place where Lounge touches Discord's page (allowed for these five buttons and the line with
//! the channel's name, on 27 Dec 2026). `call.js` looks at them while the page plays sound or a call is on, and
//! presses one only for a click in the Now Bar. It reads nothing else and nothing it reads is sent anywhere.
//!
//! `%LOCALAPPDATA%\GalaxyStudio\live\Lounge.json` holds the status; its buttons come back as
//! `GalaxyLounge.exe --live-action lounge-call <action>`. The file goes with the call, and runs out by itself
//! after a crash.
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const FLAG: &str = "--live-action";
pub const ID: &str = "lounge-call";
/// Between two looks, and until the look after a press.
pub const LOOK_MS: u32 = 2000;
pub const SOON_MS: u32 = 300;

const JS: &str = include_str!("call.js");
/// How long to go on looking after the page has gone quiet and there is no call.
const QUIET: Duration = Duration::from_secs(10);
/// Looks in a row without the buttons until a call counts as ended (moving to another channel redraws them).
const SURE: u32 = 2;
const LASTS: Duration = Duration::from_secs(40);
const RENEW: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press { Mute(bool), Deafen(bool), Camera(bool), Screen(bool), HangUp }

impl Press {
    pub fn from_action(a: &str) -> Option<Press> {
        Some(match a {
            "mute" => Press::Mute(true),
            "unmute" => Press::Mute(false),
            "deafen" => Press::Deafen(true),
            "undeafen" => Press::Deafen(false),
            "camera_on" => Press::Camera(true),
            "camera_off" => Press::Camera(false),
            "screen_on" => Press::Screen(true),
            "screen_off" => Press::Screen(false),
            "hang_up" => Press::HangUp,
            _ => return None,
        })
    }
}

/// The script for one look, or for one press.
pub fn script(press: Option<Press>) -> String {
    let args = match press {
        None => "null, null".into(),
        Some(Press::Mute(on)) => format!("\"mute\", {on}"),
        Some(Press::Deafen(on)) => format!("\"deafen\", {on}"),
        Some(Press::Camera(on)) => format!("\"camera\", {on}"),
        Some(Press::Screen(on)) => format!("\"screen\", {on}"),
        Some(Press::HangUp) => "\"hang_up\", null".into(),
    };
    format!("({})({args})", JS[JS.find("(press").unwrap_or(0)..].trim_end())
}

/// The same as a browser command "with a click by the user": without one, the browser refuses to share the screen.
pub fn click_params(press: Press) -> String { json!({ "expression": script(Some(press)), "userGesture": true, "returnByValue": true }).to_string() }

/// What `call.js` saw. Camera and screen: None = the button isn't there or can't be used.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Seen { pub muted: bool, pub deafened: bool, pub pressed: bool, pub camera: Option<bool>, pub screen: Option<bool>, pub place: String }

/// WebView2 hands the script's answer over as JSON; "null" is no call.
pub fn seen(json: &str) -> Option<Seen> { serde_json::from_str(json).ok().flatten() }

/// The answer to the browser command.
pub fn clicked(json: &str) -> Option<Seen> { serde_json::from_str::<Value>(json).ok().and_then(|v| serde_json::from_value(v["result"]["value"].clone()).ok()).flatten() }

struct Call { began: SystemTime, clock: String, missed: u32, now: Seen }

/// The call as the App knows it.
pub struct Calls { call: Option<Call>, heard: Option<Instant>, said: Option<(Value, Instant)> }

impl Calls {
    pub fn new() -> Calls { Calls { call: None, heard: None, said: None } }
    pub fn on(&self) -> bool { self.call.is_some() }

    /// The page plays sound now (joining a call does).
    pub fn heard(&mut self) { self.heard = Some(Instant::now()); }

    /// Is another look worth it?
    pub fn watching(&self) -> bool { self.on() || self.heard.is_some_and(|t| t.elapsed() < QUIET) }

    /// Takes in a look and keeps the Now Bar up to date.
    pub fn look(&mut self, seen: Option<Seen>) {
        if self.step(seen) { self.say(); }
    }

    /// True while there is a call.
    fn step(&mut self, seen: Option<Seen>) -> bool {
        match (seen, &mut self.call) {
            (Some(s), Some(c)) => { c.now = s; c.missed = 0; }
            (Some(s), None) => self.call = Some(Call { began: SystemTime::now(), clock: local_time(), missed: 0, now: s }),
            (None, Some(c)) => {
                c.missed += 1;
                if c.missed >= SURE { self.end(); }
            }
            (None, None) => {}
        }
        self.on()
    }

    /// Discord's disconnect button was pressed: the next look without it ends the call.
    pub fn hung_up(&mut self) { if let Some(c) = &mut self.call { c.missed = SURE - 1; } }

    /// The call is over, or the page or Lounge is gone.
    pub fn end(&mut self) {
        self.call = None;
        // (if the taskbar is just reading it, it runs out by itself)
        if self.said.take().is_some() { remove(); }
    }

    fn say(&mut self) {
        let Some(c) = &self.call else { return };
        let v = describe(c.began, &c.clock, &c.now);
        if self.said.as_ref().is_some_and(|(old, at)| *old == v && at.elapsed() < RENEW) { return; }
        if write(&v).is_ok() { self.said = Some((v, Instant::now())); }
    }
}

// ---------------------------------------------------------------- the live file

fn file() -> PathBuf { galaxy_window_state::app_dir("live").join("Lounge.json") }

fn local_time() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}:{:02}", t.wHour, t.wMinute)
}

fn unix_ms(t: SystemTime) -> u64 { t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64 }

/// Never who is in the call. `text` and `actions` are for a taskbar that shows any activity as text with
/// buttons; one that knows calls takes `place`, the clock (`clock_ms` at the Unix time `clock_at`), each
/// button's `icon`, `state` and `pill` (also on the bar), and the buttons in `more` (only on the card).
/// `state`: "" as usual, "muted" crossed out on red, "off" crossed out, "on" lit, "end" red.
fn describe(began: SystemTime, clock: &str, now: &Seen) -> Value {
    let mut text = if now.place.is_empty() { format!("Since {clock}") } else { format!("{} · since {clock}", now.place) };
    // deafened includes muted
    let state = if now.deafened { "Deafened" } else if now.muted { "Muted" } else { "" };
    if !state.is_empty() { text = format!("{state} · {text}"); }
    let act = |id: &str, label: &str, icon: &str, state: &str, pill: bool| json!({ "id": id, "label": label, "icon": icon, "state": state, "pill": pill });
    let mut more = Vec::new();
    if let Some(on) = now.camera {
        more.push(if on { act("camera_off", "Turn camera off", "\u{E714}", "on", false) } else { act("camera_on", "Turn camera on", "\u{E714}", "off", false) });
    }
    if let Some(on) = now.screen {
        more.push(if on { act("screen_off", "Stop sharing", "\u{E7F4}", "on", false) } else { act("screen_on", "Share your screen", "\u{E7F4}", "", false) });
    }
    json!({
        "id": ID, "app": "Lounge", "icon": "\u{E717}", "title": "Voice Connected", "text": text, "place": now.place, "accent": "#22C7D6",
        "mode": "call", "clock_ms": 0, "clock_at": unix_ms(began),
        "actions": [
            if now.muted { act("unmute", "Unmute", "\u{E720}", "muted", true) } else { act("mute", "Mute", "\u{E720}", "", true) },
            if now.deafened { act("undeafen", "Undeafen", "\u{E7F6}", "muted", true) } else { act("deafen", "Deafen", "\u{E7F6}", "", true) },
            act("hang_up", "Hang up", "\u{E778}", "end", true),
            act("open", "Open", "\u{E8A7}", "", false),
        ],
        "more": more,
    })
}

fn write(v: &Value) -> std::io::Result<()> {
    let (path, mut v) = (file(), v.clone());
    v["expires"] = json!(unix_ms(SystemTime::now() + LASTS));
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, v.to_string())?;
    std::fs::rename(&tmp, &path)
}

/// Also for a button pressed after Lounge has gone.
pub fn remove() { let _ = std::fs::remove_file(file()); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_ends_only_when_certain() {
        let (mut c, yes) = (Calls::new(), Some(Seen::default()));
        assert!(!c.watching());
        assert_eq!([None, yes.clone(), None, yes.clone(), yes.clone(), None, None, None, yes].map(|s| c.step(s)), [false, true, true, true, true, true, false, false, true]);
        c.hung_up();
        assert!(!c.step(None));
        c.heard();
        assert!(!c.on() && c.watching());
    }

    #[test]
    fn answers_of_the_page() {
        assert_eq!(seen("null"), None);
        assert_eq!(seen(""), None);
        assert_eq!(seen("{}"), None);
        let json = r#"{"muted":true,"deafened":false,"pressed":true,"camera":false,"screen":null,"place":"General / Friends"}"#;
        let want = Some(Seen { muted: true, pressed: true, camera: Some(false), place: "General / Friends".into(), ..Default::default() });
        assert_eq!(seen(json), want);
        assert_eq!(clicked(&format!(r#"{{"result":{{"type":"object","value":{json}}}}}"#)), want);
        assert_eq!(clicked(r#"{"result":{"type":"object","subtype":"null","value":null}}"#), None);
        assert_eq!(clicked(r#"{"result":{"type":"object","subtype":"error"},"exceptionDetails":{}}"#), None);
        assert_eq!(clicked(""), None);
    }

    #[test]
    fn only_known_buttons_are_pressed() {
        assert!(script(None).starts_with("((press, on) => {") && script(None).ends_with("})(null, null)"));
        assert!(script(Press::from_action("unmute")).ends_with("})(\"mute\", false)"));
        assert!(script(Press::from_action("deafen")).ends_with("})(\"deafen\", true)"));
        assert!(script(Press::from_action("hang_up")).ends_with("})(\"hang_up\", null)"));
        assert!(script(Press::from_action("screen_on")).ends_with("})(\"screen\", true)"));
        assert!(script(Press::from_action("camera_off")).ends_with("})(\"camera\", false)"));
        let v: Value = serde_json::from_str(&click_params(Press::HangUp)).unwrap();
        assert_eq!((v["expression"].as_str().unwrap(), &v["userGesture"]), (script(Some(Press::HangUp)).as_str(), &json!(true)));
        assert_eq!(Press::from_action("open"), None);
        assert_eq!(Press::from_action("\"); alert(1)"), None);
    }

    #[test]
    fn buttons_say_what_they_do() {
        let ids = |v: &Value| v.as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap()).collect::<Vec<_>>().join(" ");
        let v = describe(UNIX_EPOCH + Duration::from_secs(5), "2:41", &Seen::default());
        assert_eq!((v["text"].as_str().unwrap(), ids(&v["actions"]).as_str(), ids(&v["more"]).as_str()), ("Since 2:41", "mute deafen hang_up open", ""));
        assert_eq!(v["clock_at"], 5000);
        let mut s = Seen { muted: true, camera: Some(false), screen: Some(true), place: "General / Friends".into(), ..Default::default() };
        let v = describe(UNIX_EPOCH, "2:41", &s);
        assert_eq!((v["text"].as_str().unwrap(), ids(&v["actions"]).as_str(), ids(&v["more"]).as_str()), ("Muted · General / Friends · since 2:41", "unmute deafen hang_up open", "camera_on screen_off"));
        s.deafened = true;
        let v = describe(UNIX_EPOCH, "2:41", &s);
        assert_eq!((v["text"].as_str().unwrap(), ids(&v["actions"]).as_str()), ("Deafened · General / Friends · since 2:41", "unmute undeafen hang_up open"));
        for a in v["actions"].as_array().unwrap().iter().chain(v["more"].as_array().unwrap()) { assert_eq!(a["icon"].as_str().unwrap().chars().count(), 1); }
    }
}
