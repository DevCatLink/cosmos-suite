//! Now Bar live activity (SUITE.md "Now Bar / live activities"): while recording, Cosmos Taskbar
//! shows the timer and the quality with Pause, microphone, pen and Stop. We publish
//! %LOCALAPPDATA%\GalaxyStudio\live\Record.json (atomic write) and delete it when the recording
//! ends. The taskbar counts the time on from `clock_ms`/`clock_at` by itself, so the file is only
//! written when something changes and every ten seconds. It sends actions back with
//! `GalaxyRecord.exe --live-action <id> stop|pause|resume|mic_on|mic_off|
//! pen_on|pen_off|pen_color:<n>|pen_undo|pen_clear|cam_on|cam_off`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn dir() -> PathBuf { crate::config::suite_dir().join("live") }

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// Who is recording: the small recorder, or the big window (its own process, its own file).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who { Recorder, Studio }

impl Who {
    fn file(self) -> &'static str { match self { Who::Recorder => "Record.json", Who::Studio => "RecordStudio.json" } }
    /// Activity ids start with this; it tells GalaxyRecord.exe whom an action is for.
    pub fn prefix(self) -> &'static str { match self { Who::Recorder => "record-", Who::Studio => "studio-" } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode { Recording, Streaming, Both }

/// What the Now Bar shows besides the time.
#[derive(Clone, PartialEq, Debug)]
pub struct Look {
    pub mode: Mode,
    pub detail: String,
    pub paused: bool,
    /// Standing still for another reason (the PC is locked).
    pub held: bool,
    /// Microphone on or off; None = this recording has no sound track.
    pub mic: Option<bool>,
    /// Drawing on the screen right now, and the chosen colour (index into `pill::PENS`); None = no pen here.
    pub pen: Option<(bool, usize)>,
    /// Webcam bubble shown or hidden; None = it is switched off in Settings.
    pub cam: Option<bool>,
}

struct Shown { look: Look, clock: (f64, Instant), written: Instant }

pub struct Live { pub id: String, who: Who, shown: RefCell<Option<Shown>> }

const REFRESH: Duration = Duration::from_secs(10);

impl Shown {
    /// Would a reader that counts on by itself show something wrong by now?
    fn stale(&self, clock: (f64, Instant), look: &Look, now: Instant) -> bool {
        if self.look != *look || now.duration_since(self.written) >= REFRESH { return true; }
        let still = look.paused || look.held;
        let expect = self.clock.0 + if still { 0.0 } else { clock.1.saturating_duration_since(self.clock.1).as_secs_f64() };
        (expect - clock.0).abs() > if still { 0.05 } else { 0.5 }
    }
}

fn json(id: &str, clock_ms: u64, clock_at: u64, l: &Look) -> serde_json::Value {
    use crate::ui::ic;
    let pause = if l.paused { serde_json::json!({"id": "resume", "label": "Resume", "icon": ic::PLAY}) }
        else { serde_json::json!({"id": "pause", "label": "Pause", "icon": ic::PAUSE}) };
    // a stream can't stand still
    let mut actions = if l.mode == Mode::Streaming { Vec::new() } else { vec![pause] };
    match l.mic {
        Some(true) => actions.push(serde_json::json!({"id": "mic_off", "label": "Mute microphone", "icon": ic::MIC, "on": true})),
        Some(false) => actions.push(serde_json::json!({"id": "mic_on", "label": "Turn microphone on", "icon": ic::MIC, "on": false})),
        None => {}
    }
    match l.pen {
        Some((true, _)) => actions.push(serde_json::json!({"id": "pen_off", "label": "Stop drawing", "icon": ic::PEN, "on": true})),
        Some((false, _)) => actions.push(serde_json::json!({"id": "pen_on", "label": "Draw on the screen", "icon": ic::PEN, "on": false})),
        None => {}
    }
    match l.cam {
        Some(true) => actions.push(serde_json::json!({"id": "cam_off", "label": "Hide webcam", "icon": ic::WEBCAM, "on": true})),
        Some(false) => actions.push(serde_json::json!({"id": "cam_on", "label": "Show webcam", "icon": ic::WEBCAM, "on": false})),
        None => {}
    }
    let pen = l.pen.map(|(_, color)| {
        let colors: Vec<String> = crate::ui::pill::PENS.iter().map(|c| format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())).collect();
        serde_json::json!({"color": color.min(colors.len() - 1), "colors": colors})
    });
    actions.push(serde_json::json!({"id": "stop", "label": "Stop", "icon": ic::STOP}));
    serde_json::json!({
        "id": id,
        "app": "Record",
        "icon": ic::VIDEO,
        "title": match (l.mode, l.paused) {
            (Mode::Recording, false) => "Recording", (Mode::Recording, true) => "Recording paused",
            (Mode::Streaming, _) => "Live", (Mode::Both, false) => "Live and recording", (Mode::Both, true) => "Live, recording paused",
        },
        // the taskbar puts the running time in front
        "text": l.detail,
        "mode": match l.mode { Mode::Recording => "recording", Mode::Streaming => "streaming", Mode::Both => "both" },
        "paused": l.paused || l.held,
        "clock_ms": clock_ms,
        "clock_at": clock_at,
        "progress": null,
        "accent": "#E5484D",
        "actions": actions,
        "pen": pen,
        "updated": now_ms(),
        "expires": null,
    })
}

impl Live {
    pub fn new(who: Who) -> Self { Live { id: format!("{}{}", who.prefix(), now_ms()), who, shown: RefCell::new(None) } }

    /// Publish the activity if what is shown would be wrong otherwise. `clock`: the recorded time
    /// and the moment it was true.
    pub fn publish(&self, clock: (f64, Instant), look: &Look) {
        let now = Instant::now();
        if self.shown.borrow().as_ref().is_some_and(|s| !s.stale(clock, look, now)) { return; }
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        let at = now_ms().saturating_sub(now.saturating_duration_since(clock.1).as_millis() as u64);
        let v = json(&self.id, (clock.0 * 1000.0).max(0.0) as u64, at, look);
        let tmp = d.join(format!("{}.tmp", self.who.file()));
        // on failure (the file is being read right now) the next second tries again
        if std::fs::write(&tmp, v.to_string()).is_ok() && std::fs::rename(tmp, d.join(self.who.file())).is_ok() {
            *self.shown.borrow_mut() = Some(Shown { look: look.clone(), clock, written: now });
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) { clear(self.who); }
}

/// Is there an activity right now?
pub fn exists(who: Who) -> bool { dir().join(who.file()).exists() }

/// Remove a leftover activity (start-up).
pub fn clear(who: Who) {
    let _ = std::fs::remove_file(dir().join(who.file()));
    let _ = std::fs::remove_file(dir().join(format!("{}.tmp", who.file())));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Look { Look { mode: Mode::Recording, detail: "1080p60 · Balanced".into(), paused: false, held: false, mic: Some(true), pen: Some((false, 0)), cam: None } }
    fn ids(l: &Look) -> Vec<String> { json("record-1", 83_000, 5, l)["actions"].as_array().unwrap().iter().map(|a| a["id"].as_str().unwrap().to_string()).collect() }

    #[test]
    fn buttons_follow_the_state() {
        assert_eq!(ids(&look()), ["pause", "mic_off", "pen_on", "stop"]);
        assert_eq!(ids(&Look { paused: true, mic: Some(false), ..look() }), ["resume", "mic_on", "pen_on", "stop"]);
        assert_eq!(ids(&Look { mic: None, ..look() }), ["pause", "pen_on", "stop"]);
        let d = Look { pen: Some((true, 2)), cam: Some(true), ..look() };
        assert_eq!(ids(&d), ["pause", "mic_off", "pen_off", "cam_off", "stop"]);
        assert_eq!(json("record-1", 0, 0, &d)["pen"], serde_json::json!({"colors": ["#FF453A", "#FFD60A", "#3E91FF", "#30D158", "#FFFFFF"], "color": 2}));
        assert_eq!(ids(&Look { mode: Mode::Streaming, pen: None, ..look() }), ["mic_off", "stop"]);
        // locked: the time stands still, but it isn't a pause Resume could end
        let v = json("record-1", 83_000, 5, &Look { held: true, ..look() });
        assert_eq!((v["paused"].as_bool(), v["actions"][0]["id"].as_str(), v["text"].as_str()), (Some(true), Some("pause"), Some("1080p60 · Balanced")));
    }

    #[test]
    fn written_only_when_needed() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let s = Shown { look: look(), clock: (5.0, t), written: t };
        assert!(!s.stale((8.0, at(3)), &look(), at(3)));
        assert!(s.stale((15.0, at(10)), &look(), at(10)));
        assert!(s.stale((5.0, at(3)), &look(), at(3)), "time stood still");
        assert!(s.stale((8.0, at(3)), &Look { mic: Some(false), ..look() }, at(3)));
        let p = Look { paused: true, ..look() };
        let s = Shown { look: p.clone(), clock: (5.0, t), written: t };
        assert!(!s.stale((5.0, at(2)), &p, at(2)));
        assert!(s.stale((5.4, at(1)), &p, at(1)), "the last part before the pause arrived");
    }
}
