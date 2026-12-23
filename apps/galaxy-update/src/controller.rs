//! The updater state behind every app's "Updates" UI, independent of the UI toolkit: the egui
//! card (`ui::Updater`) draws it, and non-egui apps (Cosmos Chat's HTML settings page) use
//! `state_json` + `handle`. Network work runs on one background EcoQoS thread at a time.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::config::{Config, State};
use crate::lifecycle;
use crate::manifest::Release;
use crate::paths::{self, Paths};
use crate::rules::Decision;
use crate::transport::{self, WebDir};
use crate::{stage, sys};

/// What should happen when the app closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Exit { Normal, RestartToUpdate, RollBack }

type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Shared {
    busy: Option<&'static str>,
    progress: Option<f32>,
    msg: Option<(bool, String)>,
    found: Option<Vec<WebDir>>,
    finished: bool,
    waker: Option<Waker>,
}

impl Shared {
    fn wake(&self) { if let Some(w) = &self.waker { w(); } }
}

pub struct Controller {
    pub app: String,
    pub version: String,
    /// Server settings (shared by all apps). Change it, then call `save_config`.
    pub cfg: Config,
    /// Candidates from "Find web folder" when more than one was found.
    pub found: Vec<WebDir>,
    shared: Arc<Mutex<Shared>>,
    ready: Option<Release>,
    can_roll_back: bool,
    helper: bool,
    state: State,
    refreshed: Instant,
    marked: bool,
    exit: Exit,
    /// Server settings are open in this app: `cfg` belongs to its text fields.
    pub(crate) editing: bool,
}

impl Controller {
    /// Create once at start-up (after `app_start`). Starts the automatic check in the background
    /// if the rules allow it (once a day, plugged in, not metered, no game).
    pub fn new(app: &str, version: &str) -> Controller {
        let mut c = Controller {
            app: app.into(), version: version.into(), cfg: Config::load(), found: vec![], shared: Default::default(),
            ready: None, can_roll_back: false, helper: false, state: State::default(), refreshed: Instant::now(), marked: false, exit: Exit::Normal, editing: false,
        };
        c.refresh();
        c.check(false);
        c
    }

    /// Called (on the worker thread) when a job progresses or finishes, so the UI can redraw.
    pub fn set_waker(&self, f: impl Fn() + Send + Sync + 'static) { self.shared.lock().unwrap().waker = Some(Arc::new(f)); }

    fn refresh(&mut self) {
        let p = Paths::system();
        self.ready = stage::ready_in(&p, &self.app, &self.version);
        self.helper = lifecycle::helper_installed();
        self.can_roll_back = self.helper && lifecycle::can_roll_back(&p, &self.app, &self.version);
        self.state = State::load_from(&p);
        if !self.editing { self.cfg = Config::load_from(&p); }
        self.refreshed = Instant::now();
    }

    /// Call when the app has shown itself (cheap, may be called every frame). The first call marks
    /// this version as started fine. Returns true when a background job finished.
    pub fn tick(&mut self) -> bool {
        if !self.marked {
            self.marked = true;
            lifecycle::mark_started_ok(&self.app);
        }
        let (finished, found) = {
            let mut s = self.shared.lock().unwrap();
            (std::mem::take(&mut s.finished), s.found.take())
        };
        if let Some(f) = found {
            let with_zips: Vec<&WebDir> = f.iter().filter(|d| d.has_releases).collect();
            if with_zips.len() == 1 { let d = with_zips[0].path.clone(); self.use_web_dir(&d); } else { self.found = f; }
        }
        // the taskbar's daily check may have staged something meanwhile: look again now and then
        if finished || self.refreshed.elapsed() > Duration::from_secs(300) { self.refresh(); }
        finished
    }

    pub fn ready(&self) -> Option<&Release> { self.ready.as_ref() }
    /// GalaxyUpdate.exe is installed next to the app (needed to install anything).
    pub fn helper(&self) -> bool { self.helper }
    pub fn can_roll_back(&self) -> bool { self.can_roll_back }
    pub fn state(&self) -> &State { &self.state }
    pub fn busy(&self) -> (Option<&'static str>, Option<f32>) { let s = self.shared.lock().unwrap(); (s.busy, s.progress) }
    pub fn message(&self) -> Option<(bool, String)> { self.shared.lock().unwrap().msg.clone() }
    pub fn exit_intent(&self) -> Exit { self.exit }
    /// The app couldn't close after all (e.g. saving was cancelled): forget the restart.
    pub fn cancel_exit(&mut self) { self.exit = Exit::Normal; }

    /// Ask to close for "Restart to update" / "Roll back". True = the app should save and close now.
    pub fn request(&mut self, e: Exit) -> bool {
        let ok = match e { Exit::RestartToUpdate => self.helper && self.ready.is_some(), Exit::RollBack => self.can_roll_back, Exit::Normal => false };
        if ok { self.exit = e; }
        ok
    }

    /// Spawn the helper as the app closes: install now (restarting if asked), or roll back.
    /// `restart_args` go to the restarted app (e.g. the open document).
    pub fn on_exit(&self, restart_args: &[String]) -> bool {
        if !self.helper { return false; }
        match self.exit {
            Exit::RollBack => lifecycle::spawn_rollback(&self.app),
            Exit::RestartToUpdate => lifecycle::spawn_apply(&self.app, true, restart_args),
            Exit::Normal if self.ready.is_some() => lifecycle::spawn_apply(&self.app, false, &[]),
            Exit::Normal => true,
        }
    }

    /// One plain-language status line: (ok, text).
    pub fn status_line(&self) -> (bool, String) {
        let (busy, progress) = self.busy();
        if let Some(b) = busy.filter(|b| !b.is_empty()) {
            return (true, match progress { Some(f) => format!("{b} {:.0}%", f * 100.0), None => b.into() });
        }
        if let Some(r) = &self.ready { return (true, format!("Version {} is ready to install.", r.version)); }
        if let Some(m) = self.message() { return m; }
        (self.state.last_ok || self.state.last_result.is_empty(), self.state.last_result.clone())
    }

    pub fn checked_text(&self) -> String {
        if self.state.last_check == 0 { "Not checked yet".into() } else { format!("Checked {}", ago(self.state.last_check)) }
    }

    // ------------------------------------------------------------ actions

    pub fn check_now(&mut self) { self.shared.lock().unwrap().msg = None; self.check(true); }
    pub fn set_auto(&mut self, on: bool) { self.cfg.auto = on; self.change(|c| c.auto = on); }
    pub fn set_channel(&mut self, ch: &str) {
        if crate::manifest::valid_channel(ch) { self.cfg.channel = ch.into(); self.change(|c| c.channel = ch.into()); }
    }
    /// Another app may have changed the settings since this one read them.
    #[cfg(feature = "egui")]
    pub(crate) fn reload_config(&mut self) { self.cfg = Config::load(); }
    /// Write the Server settings the user edited in `cfg` (all fields but `auto` and `channel`).
    pub fn save_config(&mut self) {
        let mine = self.cfg.clone();
        self.change(|c| *c = Config { auto: c.auto, channel: c.channel.clone(), ..mine });
    }
    /// Only this change goes to the file: another app may have changed the rest since we read it.
    fn change(&mut self, f: impl FnOnce(&mut Config)) {
        match Config::change(&Paths::system(), f) {
            Ok(c) => self.cfg = c,
            Err(e) => self.shared.lock().unwrap().msg = Some((false, format!("Couldn't save the update settings: {e}"))),
        }
    }

    pub fn test_connection(&mut self) {
        let cfg = self.cfg.clone();
        self.shared.lock().unwrap().msg = None;
        self.job("Connecting…", move |_| Some(match transport::test_connection(&cfg) { Ok(m) => (true, m), Err(e) => (false, e.to_string()) }));
    }

    /// Read-only search for the web server's folder (holds ping.json and .zip releases).
    pub fn find_web_folder(&mut self) {
        let cfg = self.cfg.clone();
        self.found.clear();
        self.shared.lock().unwrap().msg = None;
        self.job("Looking for the web folder…", move |sh| match transport::find_web_folder(&cfg) {
            Ok(v) if v.is_empty() => Some((false, "Couldn't find it. Type the folder your web server shares, followed by /galaxy-studio.".into())),
            Ok(v) => {
                let one = v.iter().filter(|d| d.has_releases).count() == 1;
                sh.lock().unwrap().found = Some(v);
                (!one).then(|| (true, "Pick the folder your web server shares:".into()))
            }
            Err(e) => Some((false, e.to_string())),
        });
    }

    pub fn use_web_dir(&mut self, dir: &str) {
        self.cfg.folder = transport::folder_in(dir);
        self.save_config();
        self.found.clear();
        self.shared.lock().unwrap().msg = Some((true, format!("Updates will go to {}.", self.cfg.folder)));
    }

    fn job(&self, label: &'static str, f: impl FnOnce(&Arc<Mutex<Shared>>) -> Option<(bool, String)> + Send + 'static) {
        {
            let mut s = self.shared.lock().unwrap();
            if s.busy.is_some() { return; }
            s.busy = Some(label);
            s.progress = None;
        }
        let sh = self.shared.clone();
        std::thread::spawn(move || {
            sys::eco_thread();
            let msg = f(&sh);
            let mut s = sh.lock().unwrap();
            s.busy = None;
            s.progress = None;
            if msg.is_some() { s.msg = msg; }
            s.finished = true;
            s.wake();
        });
    }

    /// Check (and download what's new). `forced` = "Check now".
    fn check(&mut self, forced: bool) {
        if !forced && !self.cfg.auto { return; }
        let (app, version) = (self.app.clone(), self.version.clone());
        self.job(if forced { "Checking…" } else { "" }, move |sh| {
            if let Decision::Skip(why) = crate::check_decision(forced) {
                return forced.then(|| (false, format!("Can't check: {why}.")));
            }
            match crate::check(&app, &version) {
                Ok(None) => forced.then(|| (true, "You have the latest version.".into())),
                Ok(Some(rel)) => {
                    if stage::staged_in(&Paths::system(), &app).is_some_and(|s| s.version == rel.version) {
                        return Some((true, format!("Version {} is ready. Restart to install it.", rel.version)));
                    }
                    sh.lock().unwrap().busy = Some("Downloading…");
                    let sh2 = sh.clone();
                    let mut last = Instant::now();
                    let r = crate::download(&rel, move |d, t| {
                        let mut s = sh2.lock().unwrap();
                        s.progress = Some(d as f32 / t.max(1) as f32);
                        if last.elapsed() >= Duration::from_millis(500) { last = Instant::now(); s.wake(); }
                    });
                    Some(match r {
                        Ok(_) => (true, format!("Version {} is ready. Restart to install it.", rel.version)),
                        Err(e) => (false, e.to_string()),
                    })
                }
                Err(e) => forced.then(|| (false, e.to_string())),
            }
        });
    }

    // ------------------------------------------------------------ for HTML / non-egui settings pages

    /// Everything an "Updates" section needs, as JSON.
    pub fn state_json(&self) -> Value {
        let (ok, status) = self.status_line();
        let (busy, _) = self.busy();
        json!({
            "app": self.app, "version": self.version, "checked": self.checked_text(),
            "status": status, "ok": ok, "busy": busy.filter(|b| !b.is_empty()),
            "ready": self.ready.as_ref().filter(|_| self.helper).map(|r| json!({"version": r.version, "notes": r.notes})),
            "helper": self.helper, "canRollBack": self.can_roll_back, "auto": self.cfg.auto, "channel": self.cfg.channel,
        })
    }

    /// `{"cmd":"check"|"restart"|"rollback"|"auto"|"channel", "value":…}`. True = close the app now.
    pub fn handle(&mut self, v: &Value) -> bool {
        match v.get("cmd").and_then(Value::as_str).unwrap_or("") {
            "check" => { self.check_now(); false }
            "restart" => self.request(Exit::RestartToUpdate),
            "rollback" => self.request(Exit::RollBack),
            "auto" => { self.set_auto(v.get("value").and_then(Value::as_bool).unwrap_or(true)); false }
            "channel" => { self.set_channel(v.get("value").and_then(Value::as_str).unwrap_or("stable")); false }
            _ => false,
        }
    }
}

/// "just now", "5 min ago", "3 h ago", "yesterday", "4 days ago".
pub fn ago(unix: u64) -> String {
    let s = paths::now_secs().saturating_sub(unix);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}
