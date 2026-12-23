//! Background work for the window, one job at a time per kind (so two installs never race):
//! - the Cosmos worker: check the server, download, install, restart, roll back;
//! - the winget worker: list other apps' updates, update the ones the user pressed.
//!
//! Both report into `Shared`, which the UI reads every frame, and wake the UI when something changed.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use galaxy_update::lifecycle::{self, Restart};
use galaxy_update::manifest::{self, Manifest, Release};
use galaxy_update::paths::{self, Paths};
use galaxy_update::{sideload, signing};
use galaxy_update::status::StatusApp;
use galaxy_update::suite::{self, Status};
use galaxy_update::transport::{self, Transport};
use galaxy_update::winget::{self, Package};
use galaxy_update::{Config, Error, State, stage, sys};

use crate::gui::ops;
use crate::rows::{self, Inputs, Row, Verified};

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// The window's own settings (`Update\settings.json`), shared with the background checker.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    /// First start: the background checker was switched on (the default) once.
    pub background_default_applied: bool,
    /// "Add Cosmos Studio apps to the Start menu".
    pub start_menu: bool,
}
impl Default for Settings { fn default() -> Self { Settings { background_default_applied: false, start_menu: true } } }
impl Settings {
    fn file(p: &Paths) -> std::path::PathBuf { galaxy_update::status::dir(p).join("settings.json") }
    pub fn load(p: &Paths) -> Settings { paths::read_json(&Self::file(p)).unwrap_or_default() }
    pub fn save(&self, p: &Paths) { let _ = paths::write_json(&Self::file(p), self); }
}

/// Start menu entries in line with what's installed (if switched on).
pub fn sync_start_menu(p: &Paths, root: &Path) { crate::gui::startmenu::sync(p, root, Settings::load(p).start_menu); }

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Queued,
    Downloading(f32),
    /// "Closing Cosmos Video…", "Installing…"
    Working(String),
    Failed(String),
}

/// A question for the user in the middle of a job ("Close by force?").
pub struct Ask { pub title: String, pub body: String, pub yes: String, pub reply: Sender<bool> }

#[derive(Default)]
pub struct WingetRun { pub running: bool, pub output: String, pub code: Option<i32> }

#[derive(Default)]
pub struct WingetState {
    pub checking: bool,
    /// A list was read at least once.
    pub listed: bool,
    pub list: Vec<Package>,
    pub error: Option<String>,
    pub missing: bool,
    pub agreement: bool,
    pub checked_at: u64,
    pub runs: HashMap<String, WingetRun>,
    /// The ids that were updated successfully in this session.
    pub done: Vec<String>,
    /// false once winget said it doesn't know --disable-interactivity
    pub no_interactivity_flag: bool,
}

#[derive(Default)]
pub struct Shared {
    pub manifest: Option<Manifest>,
    /// The list was fetched and verified in this session.
    pub checked: bool,
    pub signature_failed: bool,
    pub checking: bool,
    pub check_error: Option<String>,
    /// How the server was reached: "home network", "internet", "SSH".
    pub via: &'static str,
    transport: Option<Transport>,
    pub jobs: HashMap<String, JobState>,
    /// The Cosmos worker is in the middle of a job.
    pub working: bool,
    /// The window was closed: finish what's being installed, start nothing new.
    pub closing: bool,
    pub verified: Verified,
    pub ask: Option<Ask>,
    /// Something on disk changed: recompute the rows.
    pub dirty: bool,
    /// Cosmos Update replaced itself with this version: offer "Restart Cosmos Update".
    pub self_updated: Option<String>,
    /// Plain-language results to show briefly ("Cosmos Video 1.2.0 is installed.").
    pub notices: Vec<(bool, String)>,
    /// Lists on GitHub that wait for this PC's signature (only on the PC with the key).
    pub waiting: Vec<signing::Waiting>,
    pub w: WingetState,
    pub waker: Option<Waker>,
}

impl Shared {
    pub fn wake(&self) { if let Some(w) = &self.waker { w(); } }
}

pub type Sh = Arc<Mutex<Shared>>;

fn set_job(sh: &Sh, app: &str, j: Option<JobState>) {
    let mut s = sh.lock().unwrap();
    match j { Some(j) => { s.jobs.insert(app.into(), j); } None => { s.jobs.remove(app); } }
    s.wake();
}

fn notice(sh: &Sh, ok: bool, msg: String) {
    let mut s = sh.lock().unwrap();
    s.notices.push((ok, msg));
    s.dirty = true;
    s.wake();
}

#[derive(Clone, Debug)]
pub enum Job {
    Check,
    /// Do what the row needs: download (+ install when the app isn't running).
    Update(String),
    /// Install what's downloaded / side-loaded now; a running app is closed and started again.
    Install(String),
    Rollback(String),
    UpdateAll,
    /// "Add Cosmos Studio apps to the Start menu" switched.
    StartMenu(bool),
}

#[derive(Clone, Debug)]
pub enum WJob { List, Upgrade(Vec<Package>) }

pub fn spawn_galaxy(sh: Sh, p: Paths, root: std::path::PathBuf) -> Sender<Job> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("galaxy-jobs".into()).spawn(move || galaxy_loop(rx, sh, p, root)).ok();
    tx
}

pub fn spawn_winget(sh: Sh, p: Paths) -> Sender<WJob> {
    let (tx, rx) = channel();
    std::thread::Builder::new().name("winget-jobs".into()).spawn(move || winget_loop(rx, sh, p)).ok();
    tx
}

// ---------------------------------------------------------------- the ways to the server

/// Web addresses first (home network, then internet; no SSH key needed), Windows' ssh last.
/// Always in this order: remembering "internet worked last time" would never try home again.
pub fn candidates(cfg: &Config) -> Vec<(Transport, &'static str)> {
    let mut v: Vec<(Transport, &'static str)> = transport::web_candidates(cfg).into_iter().map(|w| { let via = w.via(); (Transport::Web(w), via) }).collect();
    if cfg.github.trim().is_empty() && let Ok(t) = Transport::from_config(cfg) { v.push((t, "SSH")); }
    v
}

/// One way to the server tried during the last check, for "Connection details".
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Attempt { pub way: String, pub outcome: String, pub ms: u64 }

pub fn attempts_file(p: &Paths) -> std::path::PathBuf { galaxy_update::status::dir(p).join("connection.json") }

/// Fetch and verify the update list (window and background checker). Every way tried is logged in
/// Updates\update.log and kept in Update\connection.json. `asked` = from the window, not the background checker.
pub fn fetch(p: &Paths, asked: bool) -> galaxy_update::Result<(Option<Manifest>, Transport, &'static str)> {
    let mut r = fetch_once(p);
    if let Err(e) = &r && galaxy_update::home::learn(p, e, asked) { r = fetch_once(p); }
    match &r {
        Ok((m, _, via)) => {
            if let Some(m) = m { rows::cache_manifest(p, m); }
            State::record(p, true, &format!("Checked via {via}"));
        }
        Err(e) => State::record(p, false, &e.to_string()),
    }
    r
}

fn fetch_once(p: &Paths) -> galaxy_update::Result<(Option<Manifest>, Transport, &'static str)> {
    let cfg = Config::load_from(p);
    let mut tried: Vec<Attempt> = vec![];
    let mut t0 = Instant::now();
    let r = galaxy_update::fetch_first_logged(candidates(&cfg), &cfg.channel, manifest::PUBLIC_KEY, &mut |t, outcome| {
        let a = Attempt { way: t.describe(), outcome: outcome.to_string(), ms: t0.elapsed().as_millis() as u64 };
        paths::log(p, &format!("check: {} → {} ({} ms)", a.way, a.outcome, a.ms));
        tried.push(a);
        t0 = Instant::now();
    });
    let _ = paths::write_json(&attempts_file(p), &tried);
    r
}

/// Which side-loaded builds are byte-for-byte a signed release (hashing a few MB each, off the UI thread).
pub fn verify_sideloads(p: &Paths, root: &Path, m: Option<&Manifest>) -> Verified {
    let rows = rows::compute(p, root, &Inputs { manifest: m, checked: false, signature_failed: false, verified: &Verified::new(), running: None });
    rows.iter().filter_map(|r| {
        let s = r.sideload.as_ref()?;
        let v = r.release.as_ref().filter(|rel| sideload::matches_release(s, rel)).map(|rel| rel.version.clone());
        Some((r.app.to_string(), (s.size, s.modified, v)))
    }).collect()
}

// ---------------------------------------------------------------- Cosmos worker

struct Ctx { sh: Sh, p: Paths, root: std::path::PathBuf }

fn galaxy_loop(rx: Receiver<Job>, sh: Sh, p: Paths, root: std::path::PathBuf) {
    let c = Ctx { sh, p, root };
    lifecycle::recover_all(&c.p);
    for job in rx {
        { let mut s = c.sh.lock().unwrap(); if s.closing { return; } s.working = true; }
        match job {
            Job::Check => c.check(),
            Job::Update(app) => { let r = c.update(&app, true); c.finish(&app, r); }
            Job::Install(app) => { let r = c.install(&app); c.finish(&app, r); }
            Job::Rollback(app) => { let r = c.rollback(&app); c.finish(&app, r); }
            Job::UpdateAll => { c.update_all(); sync_start_menu(&c.p, &c.root); }
            Job::StartMenu(on) => {
                let mut st = Settings::load(&c.p);
                st.start_menu = on;
                st.save(&c.p);
                crate::gui::startmenu::sync(&c.p, &c.root, on);
            }
        }
        let mut s = c.sh.lock().unwrap();
        s.working = false;
        s.dirty = true;
        s.wake();
    }
}

/// The window has closed. An install under way is finished first: leaving now could stop it between
/// taking the old program away and putting the new one there. Downloads just end (nothing is lost).
pub fn finish(sh: &Sh) {
    for _ in 0..1800 {
        {
            let mut s = sh.lock().unwrap();
            s.closing = true;
            // nobody can answer any more: leave the app open
            if let Some(a) = s.ask.take() { let _ = a.reply.send(false); }
            if !s.working || !s.jobs.values().any(|j| matches!(j, JobState::Working(_))) { return; }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl Ctx {
    fn rows(&self) -> Vec<Row> {
        let running = ops::running_exes(); // before taking the lock: the UI reads it every frame
        let s = self.sh.lock().unwrap();
        rows::compute(&self.p, &self.root, &Inputs { manifest: s.manifest.as_ref(), checked: s.checked, signature_failed: s.signature_failed, verified: &s.verified, running: Some(&running) })
    }
    fn row(&self, app: &str) -> Option<Row> { self.rows().into_iter().find(|r| r.app == app) }

    fn finish(&self, app: &str, r: Result<Option<String>, String>) {
        match r {
            Ok(msg) => { set_job(&self.sh, app, None); if let Some(m) = msg { notice(&self.sh, true, m); } }
            Err(e) => set_job(&self.sh, app, Some(JobState::Failed(e))),
        }
        sync_start_menu(&self.p, &self.root);
        rows::write_status(&self.p, &self.rows(), None, None, None);
    }

    fn check(&self) {
        { let mut s = self.sh.lock().unwrap(); s.checking = true; s.check_error = None; s.wake(); }
        sys::eco_thread();
        let r = fetch(&self.p, true);
        let mut error = None;
        {
            let mut s = self.sh.lock().unwrap();
            match r {
                Ok((m, t, via)) => {
                    s.manifest = m; s.transport = Some(t); s.via = via; s.checked = true; s.signature_failed = false;
                }
                Err(Error::BadSignature) => {
                    s.signature_failed = true; s.checked = false; s.manifest = None; s.transport = None;
                    let e = "Signature check failed: the update list isn't signed with your Cosmos Suite key, so nothing from it is installed.".to_string();
                    s.check_error = Some(e.clone());
                    error = Some(e);
                }
                Err(e) => { s.check_error = Some(e.to_string()); error = Some(e.to_string()); }
            }
        }
        let cfg = Config::load_from(&self.p);
        if let Some(web) = transport::web_candidates(&cfg).into_iter().find(|w| w.github()) {
            match signing::waiting(&self.p, &web, &cfg.channel) {
                Ok(w) => self.sh.lock().unwrap().waiting = w,
                Err(e) => paths::log(&self.p, &format!("updates to sign: {e}")),
            }
        }
        let m = self.sh.lock().unwrap().manifest.clone();
        rows::reconcile_versions(&self.p, &self.root, m.as_ref());
        sync_start_menu(&self.p, &self.root);
        let verified = verify_sideloads(&self.p, &self.root, m.as_ref());
        {
            let mut s = self.sh.lock().unwrap();
            s.verified = verified;
            s.checking = false;
            s.dirty = true;
        }
        rows::write_status(&self.p, &self.rows(), None, None, error);
    }

    /// The verified list and the way it came; checks first if this session has none yet.
    fn source(&self) -> Result<(Transport, String), String> {
        if self.sh.lock().unwrap().transport.is_none() { self.check(); }
        let s = self.sh.lock().unwrap();
        if s.signature_failed { return Err("Signature check failed: nothing was installed.".into()); }
        match &s.transport { Some(t) => Ok((t.clone(), Config::load_from(&self.p).channel)), None => Err(s.check_error.clone().unwrap_or_else(|| "Couldn't reach the update server.".into())) }
    }

    fn download(&self, app: &str, rel: &Release) -> Result<(), String> {
        let (t, channel) = self.source()?;
        set_job(&self.sh, app, Some(JobState::Downloading(0.0)));
        let sh = self.sh.clone();
        let a = app.to_string();
        let r = stage::download_with(&self.p, &t, &channel, rel, &mut |d, tot| {
            let mut s = sh.lock().unwrap();
            s.jobs.insert(a.clone(), JobState::Downloading(d as f32 / tot.max(1) as f32));
            s.wake();
        });
        stage::write_ready(&self.p);
        r.map(|_| ()).map_err(|e| match e {
            Error::HashMismatch(f) => format!("Signature check failed: the download of {f} didn't match the signed checksum, so it was thrown away. Nothing was installed."),
            e => e.to_string(),
        })
    }

    /// `install_now` = install right after downloading when the app isn't running.
    fn update(&self, app: &str, install_now: bool) -> Result<Option<String>, String> {
        // the list shown at first is only the remembered one: what's installed comes from a checked one
        if self.row(app).is_some_and(|r| matches!(r.status, Status::UpdateAvailable { .. } | Status::NotInstalled { .. })) { self.source()?; }
        let row = self.row(app).ok_or("Unknown app")?;
        match row.status.clone() {
            Status::ReadyToInstall | Status::Downloaded { .. } => {
                if row.running { return Ok(None); } // needs "Restart to update"
                self.install_row(&row)
            }
            Status::UpdateAvailable { .. } | Status::NotInstalled { available: Some(_) } => {
                let rel = row.release.clone().ok_or("Nothing to download")?;
                self.download(app, &rel)?;
                let row = self.row(app).ok_or("Unknown app")?;
                if app == suite::SELF || (install_now && !row.running) { return self.install_row(&row); }
                set_job(&self.sh, app, None);
                Ok(Some(if row.integrated { format!("{} {} is downloaded. It installs the next time you close it.", row.name, rel.version) }
                    else { format!("{} {} is downloaded. Press Restart to update to install it.", row.name, rel.version) }))
            }
            Status::SignatureFailed => Err("Signature check failed: nothing was installed.".into()),
            _ => Ok(None),
        }
    }

    fn update_all(&self) {
        for r in self.rows().into_iter().filter(|r| r.status.actionable()) {
            // a running app only downloads now; it shows "Restart to update" afterwards
            if r.running && !matches!(r.status, Status::UpdateAvailable { .. }) { continue; }
            if self.sh.lock().unwrap().closing { return; }
            set_job(&self.sh, r.app, Some(JobState::Queued));
            let res = self.update(r.app, true);
            self.finish(r.app, res);
        }
    }

    fn install(&self, app: &str) -> Result<Option<String>, String> {
        let row = self.row(app).ok_or("Unknown app")?;
        self.install_row(&row)
    }

    /// Install what's downloaded or side-loaded, closing and restarting the app if it's running.
    fn install_row(&self, row: &Row) -> Result<Option<String>, String> {
        let app = row.app;
        if app == suite::SELF { return self.install_self(row); }
        let was_running = ops::is_running(&row.exe);
        if was_running { self.close(row)?; }
        set_job(&self.sh, app, Some(JobState::Working("Installing…".into())));
        let r = if let Some(s) = &row.sideload {
            sideload::install(&self.p, s, row.sideload_version.as_deref()).inspect(|_| if was_running { ops::spawn(&row.exe, &[]); })
        } else if row.integrated {
            // the restarted app is watched: if it doesn't start twice, the old version comes back
            let restart = was_running.then(|| Restart { exe: row.exe.clone(), args: vec![] });
            lifecycle::apply(&self.p, app, &row.dir(), None, restart, &mut |_| {})
        } else {
            // without the updater built in the app never says "started fine": don't watch, just start it
            lifecycle::apply(&self.p, app, &row.dir(), None, None, &mut |_| {}).inspect(|_| if was_running { ops::spawn(&row.exe, &[]); })
        };
        match r {
            Ok(m) => Ok(Some(m)),
            Err(e) => {
                if app == suite::TASKBAR { self.taskbar_fallback(row, was_running); }
                else if was_running && !ops::is_running(&row.exe) { ops::spawn(&row.exe, &[]); }
                Err(e.to_string())
            }
        }
    }

    fn install_self(&self, row: &Row) -> Result<Option<String>, String> {
        set_job(&self.sh, row.app, Some(JobState::Working("Installing…".into())));
        // the background checker runs from this exe too: stop it, so the file can be swapped
        // (and the one before can be removed), then start it again from the new file
        let tray = ops::tray_running();
        if tray { ops::stop_tray(); std::thread::sleep(Duration::from_millis(1500)); }
        let r = self.swap_self(row);
        if tray { ops::spawn(&ops::exe_path(), &["--tray"]); }
        r
    }

    fn swap_self(&self, row: &Row) -> Result<Option<String>, String> {
        let version = if let Some(s) = &row.sideload {
            sideload::install(&self.p, s, row.sideload_version.as_deref()).map_err(|e| e.to_string())?;
            row.sideload_version.clone().unwrap_or_else(|| "new build".into())
        } else {
            let rel = row.staged.clone().ok_or("Nothing downloaded")?;
            crate::cli::install_self(&self.p, &rel).map_err(|e| e.to_string())?;
            rel.version
        };
        self.sh.lock().unwrap().self_updated = Some(version.clone());
        Ok(Some(format!("Cosmos Update {version} is installed. Restart Cosmos Update to use it.")))
    }

    /// Close the app the polite way (taskbar: `--quit`), wait up to 10 s, then ask before forcing.
    fn close(&self, row: &Row) -> Result<(), String> {
        set_job(&self.sh, row.app, Some(JobState::Working(format!("Closing {}…", row.name))));
        if row.app == suite::TASKBAR {
            ops::run_wait(&row.exe, &["--quit"], Duration::from_secs(20));
        } else {
            ops::post_close(&row.exe);
        }
        if sys::wait_exit(&row.exe, None, Duration::from_secs(10)) { return Ok(()); }
        let (tx, rx) = channel();
        {
            let mut s = self.sh.lock().unwrap();
            s.ask = Some(Ask {
                title: format!("{} is still open", row.name),
                body: "It didn't close within 10 seconds. It may be waiting for you, for example to save something. \
                    Switch to it and close it yourself, or close it by force (anything unsaved in it is lost).".into(),
                yes: "Close by force".into(),
                reply: tx,
            });
            s.wake();
        }
        // for up to 10 minutes; closing the app by hand answers it too
        let force = (0..1200).find_map(|_| match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(a) => Some(a),
            Err(_) => (!ops::is_running(&row.exe)).then_some(false),
        }).unwrap_or(false);
        self.sh.lock().unwrap().ask = None;
        // closed by hand meanwhile?
        if !ops::is_running(&row.exe) { return Ok(()); }
        if !force { return Err(format!("Not installed: {} is still open.", row.name)); }
        ops::kill_all(&row.exe);
        if sys::wait_exit(&row.exe, None, Duration::from_secs(5)) { Ok(()) } else { Err(format!("{} couldn't be closed.", row.name)) }
    }

    /// Like "GalaxyTaskbar update.bat": if anything went wrong, give the Windows taskbar back, then
    /// start the (old) Cosmos Taskbar again if it was running.
    fn taskbar_fallback(&self, row: &Row, was_running: bool) {
        ops::run_wait(&row.exe, &["--restore"], Duration::from_secs(15));
        if was_running && !ops::is_running(&row.exe) { ops::spawn(&row.exe, &[]); }
    }

    fn rollback(&self, app: &str) -> Result<Option<String>, String> {
        let row = self.row(app).ok_or("Unknown app")?;
        if row.previous.is_none() || app == suite::SELF { return Err("There's no previous version to go back to.".into()); }
        let was_running = ops::is_running(&row.exe);
        if was_running { self.close(&row)?; }
        set_job(&self.sh, app, Some(JobState::Working("Going back…".into())));
        let restart = was_running.then(|| Restart { exe: row.exe.clone(), args: vec![] });
        match lifecycle::rollback(&self.p, app, None, restart, &mut |_| {}) {
            Ok(m) => Ok(Some(m)),
            Err(e) => {
                if app == suite::TASKBAR { self.taskbar_fallback(&row, was_running); }
                else if was_running && !ops::is_running(&row.exe) { ops::spawn(&row.exe, &[]); }
                Err(e.to_string())
            }
        }
    }
}

// ---------------------------------------------------------------- winget worker

const LIST_TIMEOUT: Duration = Duration::from_secs(300);
const UPGRADE_TIMEOUT: Duration = Duration::from_secs(3600);

/// Run `winget upgrade` and parse it. `low_priority` for the background checker.
pub fn list_packages(no_flag: &mut bool, low_priority: bool) -> Result<Vec<Package>, ListError> {
    loop {
        let args = winget::list_args(!*no_flag);
        let (code, out) = ops::run_winget(&args, LIST_TIMEOUT, low_priority, |_| {}).map_err(|e| {
            paths::log(&Paths::system(), &format!("winget didn't start: {e}"));
            if e.kind() == std::io::ErrorKind::NotFound { ListError::Missing } else { ListError::Other(e.to_string()) }
        })?;
        let text = winget::clean(&out);
        if winget::has_table(&text) { return Ok(winget::parse_upgrade(&text)); }
        if !*no_flag && winget::rejects_interactivity_flag(&text) { *no_flag = true; continue; }
        if code == -1 { return Err(ListError::Other("winget took more than 5 minutes and was stopped.".into())); }
        if winget::needs_agreement(&text) { return Err(ListError::Agreement); }
        // no table: nothing to upgrade ("No installed package found…", "No available upgrade found.")
        if code == 0 || [0x8A15_0014u32, 0x8A15_002B].contains(&(code as u32)) { return Ok(vec![]); }
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
        return Err(ListError::Other(format!("winget failed ({}): {last}", winget::format_exit(code))));
    }
}

pub enum ListError { Missing, Agreement, Other(String) }

pub fn other_status(list: &[Package]) -> Vec<StatusApp> {
    list.iter().filter(|p| !p.from_store()).map(|p| StatusApp {
        kind: "other".into(), id: p.id.clone(), name: p.name.clone(), installed: p.version.clone(), available: p.available.clone(), state: "available".into(),
    }).collect()
}

fn winget_loop(rx: Receiver<WJob>, sh: Sh, p: Paths) {
    for job in rx {
        match job {
            WJob::List => {
                { let mut s = sh.lock().unwrap(); s.w.checking = true; s.wake(); }
                let mut no_flag = sh.lock().unwrap().w.no_interactivity_flag;
                let r = list_packages(&mut no_flag, false);
                let mut s = sh.lock().unwrap();
                s.w.no_interactivity_flag = no_flag;
                s.w.checking = false;
                s.w.missing = false;
                s.w.agreement = false;
                s.w.error = None;
                match r {
                    Ok(list) => {
                        s.w.list = list; s.w.listed = true; s.w.checked_at = paths::now_secs();
                        let done = s.w.done.clone();
                        s.w.list.retain(|p| !done.contains(&p.id));
                    }
                    Err(ListError::Missing) => s.w.missing = true,
                    Err(ListError::Agreement) => s.w.agreement = true,
                    Err(ListError::Other(e)) => s.w.error = Some(e),
                }
                let other = s.w.listed.then(|| other_status(&s.w.list));
                let at = s.w.checked_at;
                s.dirty = true;
                s.wake();
                drop(s);
                if let Some(o) = other { update_other_status(&p, o, at); }
            }
            WJob::Upgrade(list) => {
                for pkg in list {
                    let no_flag = sh.lock().unwrap().w.no_interactivity_flag;
                    let Some(args) = winget::upgrade_args(&pkg, !no_flag) else { continue };
                    {
                        let mut s = sh.lock().unwrap();
                        s.w.runs.insert(pkg.id.clone(), WingetRun { running: true, output: format!("winget {}\n", args.join(" ")), code: None });
                        s.wake();
                    }
                    let sh2 = sh.clone();
                    let id = pkg.id.clone();
                    let mut raw = vec![];
                    let mut last = Instant::now();
                    let r = ops::run_winget(&args, UPGRADE_TIMEOUT, false, |chunk| {
                        raw.extend_from_slice(chunk);
                        if last.elapsed() >= Duration::from_millis(500) {
                            last = Instant::now();
                            let mut s = sh2.lock().unwrap();
                            if let Some(run) = s.w.runs.get_mut(&id) { run.output = tail(&winget::clean(&raw), 40); }
                            s.wake();
                        }
                    });
                    let mut s = sh.lock().unwrap();
                    let run = s.w.runs.entry(pkg.id.clone()).or_default();
                    run.running = false;
                    match r {
                        Ok((code, out)) => {
                            run.output = tail(&winget::clean(&out), 40);
                            run.code = Some(code);
                            if code == 0 { s.w.done.push(pkg.id.clone()); s.w.list.retain(|p| p.id != pkg.id); }
                        }
                        Err(e) => { run.output = format!("Couldn't start winget: {e}"); run.code = Some(-1); }
                    }
                    s.dirty = true;
                    s.wake();
                    let other = other_status(&s.w.list);
                    let at = s.w.checked_at;
                    drop(s);
                    update_other_status(&p, other, at);
                }
            }
        }
    }
}

/// Rewrite status.json's "other" part, keeping the Cosmos part as it is.
fn update_other_status(p: &Paths, other: Vec<StatusApp>, at: u64) {
    let prev = galaxy_update::status::read(p).unwrap_or_default();
    let galaxy: Vec<StatusApp> = prev.apps.iter().filter(|a| a.kind == "galaxy").cloned().collect();
    let mut s = galaxy_update::status::StatusFile::new(galaxy, Some(other), prev.checked_at, Some(at), Some(&prev));
    s.error = prev.error;
    let _ = galaxy_update::status::write(p, &s);
}

fn tail(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}
